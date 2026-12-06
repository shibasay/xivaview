//! Asynchronous full-resolution image decoding, neighbor prefetching,
//! and EXIF metadata management for `ViXmodoki`.

use std::collections::{HashSet, VecDeque};
use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;

use crossbeam_channel::unbounded;
use log::debug;

use crate::decoder::{decode_full_media, DecodedMedia};
use crate::exif_info::{extract_metadata, ImageMetadata};
use crate::model::{EntrySource, MediaEntry, MediaKind};
use crate::win_shell::ComStaGuard;

const FULL_IMAGE_LRU_CAP: usize = 12;
const EXIF_LRU_CAP: usize = 256;
const MAX_IMAGE_QUEUE: usize = 16;
const MAX_IMAGE_UPLOADS_PER_FRAME: usize = 2;

/// A single decoded frame ready for `egui` rendering.
pub struct LoadedFrame {
    /// `egui` texture holding RGBA8 pixels.
    pub texture: egui::TextureHandle,
    /// Display delay in milliseconds (`0` for still images).
    pub delay_ms: u32,
}

/// A decoded entry: one or more frames plus pixel dimensions.
pub struct LoadedImage {
    /// Decoded frames (`len == 1` for still images).
    pub frames: Vec<LoadedFrame>,
    /// `[width, height]` in pixels.
    pub size: [u32; 2],
}

/// Status reported by [`ImageManager::request_or_get`].
pub enum ImageStatus<'a> {
    /// A cached image is available.
    Ready(&'a LoadedImage),
    /// Decoding has been requested and is in progress.
    Loading,
    /// Decoding failed with an error message.
    Failed(&'a str),
}

enum CachedFullImage {
    Ready(LoadedImage),
    Failed(String),
}

struct ImageJob {
    entry: MediaEntry,
    generation: u64,
    high_priority: bool,
}

struct ImageResult {
    source: EntrySource,
    generation: u64,
    outcome: Result<DecodedMedia, String>,
}

struct MetaJob {
    entry: MediaEntry,
    generation: u64,
}

struct MetaResult {
    source: EntrySource,
    generation: u64,
    metadata: ImageMetadata,
}

/// Coordinates dedicated full-image worker threads, ±2 prefetching,
/// and asynchronous EXIF metadata extraction.
pub struct ImageManager {
    textures: lru::LruCache<EntrySource, CachedFullImage>,
    in_flight: HashSet<EntrySource>,
    image_queue: Arc<(Mutex<VecDeque<ImageJob>>, Condvar)>,
    image_result_rx: crossbeam_channel::Receiver<ImageResult>,
    metadata_cache: lru::LruCache<EntrySource, ImageMetadata>,
    metadata_in_flight: HashSet<EntrySource>,
    meta_tx: Option<crossbeam_channel::Sender<MetaJob>>,
    meta_result_rx: crossbeam_channel::Receiver<MetaResult>,
    generation: Arc<AtomicU64>,
    shutdown: Arc<AtomicBool>,
    image_workers: Vec<thread::JoinHandle<()>>,
    meta_worker: Option<thread::JoinHandle<()>>,
}

impl ImageManager {
    /// Creates a new manager and spawns its worker threads.
    pub fn new(ctx: egui::Context) -> Self {
        let generation = Arc::new(AtomicU64::new(0));
        let shutdown = Arc::new(AtomicBool::new(false));
        let image_queue: Arc<(Mutex<VecDeque<ImageJob>>, Condvar)> =
            Arc::new((Mutex::new(VecDeque::new()), Condvar::new()));

        let (image_result_tx, image_result_rx) = unbounded::<ImageResult>();
        let (meta_job_tx, meta_job_rx) = unbounded::<MetaJob>();
        let (meta_result_tx, meta_result_rx) = unbounded::<MetaResult>();

        let mut image_workers = Vec::with_capacity(2);
        for i in 0..2 {
            let queue = Arc::clone(&image_queue);
            let shutdown = Arc::clone(&shutdown);
            let generation = Arc::clone(&generation);
            let result_tx = image_result_tx.clone();
            let ctx = ctx.clone();

            let handle = thread::Builder::new()
                .name(format!("vix-image-{}", i))
                .spawn(move || image_worker_loop(&queue, &shutdown, &generation, &result_tx, &ctx))
                .expect("failed to spawn image worker thread");
            image_workers.push(handle);
        }

        let meta_ctx = ctx.clone();
        let meta_worker = thread::Builder::new()
            .name("vix-exif".to_string())
            .spawn(move || {
                let _guard = ComStaGuard::init();
                while let Ok(job) = meta_job_rx.recv() {
                    let metadata = extract_metadata(&job.entry);
                    let _ = meta_result_tx.send(MetaResult {
                        source: job.entry.source,
                        generation: job.generation,
                        metadata,
                    });
                    meta_ctx.request_repaint();
                }
                debug!("metadata worker exiting");
            })
            .expect("failed to spawn metadata worker thread");

        Self {
            textures: lru::LruCache::new(NonZeroUsize::new(FULL_IMAGE_LRU_CAP).unwrap()),
            in_flight: HashSet::new(),
            image_queue,
            image_result_rx,
            metadata_cache: lru::LruCache::new(NonZeroUsize::new(EXIF_LRU_CAP).unwrap()),
            metadata_in_flight: HashSet::new(),
            meta_tx: Some(meta_job_tx),
            meta_result_rx,
            generation,
            shutdown,
            image_workers,
            meta_worker: Some(meta_worker),
        }
    }

    /// Discards pending decode jobs when changing folders/archives while keeping
    /// the LRU caches intact.
    pub fn on_location_changed(&mut self) {
        self.generation.fetch_add(1, Ordering::Relaxed);
        self.in_flight.clear();
        {
            let mut queue = self.image_queue.0.lock().unwrap();
            queue.clear();
        }
        self.metadata_in_flight.clear();
    }

    /// Ensures full-resolution decoding is queued (or promoted to high priority)
    /// for `entry` without returning a borrow.
    pub fn ensure_requested(&mut self, entry: &MediaEntry) {
        if entry.kind != MediaKind::Image || self.textures.contains(&entry.source) {
            return;
        }

        if !self.in_flight.contains(&entry.source) {
            self.push_job(entry, true);
        } else {
            let mut queue = self.image_queue.0.lock().unwrap();
            if let Some(pos) = queue.iter().position(|job| job.entry.source == entry.source) {
                if let Some(mut job) = queue.remove(pos) {
                    job.high_priority = true;
                    queue.push_back(job);
                    self.image_queue.1.notify_one();
                }
            }
        }
    }

    /// Returns `true` if a decoded full-resolution image is already cached.
    pub fn is_ready(&self, source: &EntrySource) -> bool {
        matches!(self.textures.peek(source), Some(CachedFullImage::Ready(_)))
    }

    /// Returns the first frame's texture handle if already cached in memory
    /// without mutating LRU order or queuing a decode.
    pub fn get_ready_texture(&self, source: &EntrySource) -> Option<&egui::TextureHandle> {
        match self.textures.peek(source) {
            Some(CachedFullImage::Ready(img)) => img.frames.first().map(|f| &f.texture),
            _ => None,
        }
    }

    /// Requests full-resolution decoding of `entry`, or returns its cached status.
    pub fn request_or_get(&mut self, entry: &MediaEntry) -> ImageStatus<'_> {
        if entry.kind != MediaKind::Image {
            return ImageStatus::Failed("画像ファイルではありません");
        }

        if !self.textures.contains(&entry.source) {
            self.ensure_requested(entry);
            return ImageStatus::Loading;
        }

        match self.textures.get(&entry.source) {
            Some(CachedFullImage::Ready(img)) => ImageStatus::Ready(img),
            Some(CachedFullImage::Failed(msg)) => ImageStatus::Failed(msg.as_str()),
            None => ImageStatus::Loading,
        }
    }

    /// Queues a low-priority prefetch job for an image `entry`.
    pub fn prefetch_entry(&mut self, entry: &MediaEntry) {
        if entry.kind != MediaKind::Image
            || self.textures.contains(&entry.source)
            || self.in_flight.contains(&entry.source)
        {
            return;
        }
        self.push_job(entry, false);
    }

    /// Prefetches up to 2 image entries before and 2 after `current_pos`.
    pub fn prefetch_neighbors(
        &mut self,
        entries: &[MediaEntry],
        filtered_indices: &[usize],
        current_pos: usize,
    ) {
        let mut back_queued = 0usize;
        let mut i = current_pos;
        while i > 0 && back_queued < 2 {
            i -= 1;
            back_queued += self.prefetch_indexed_entry(entries, filtered_indices, i);
        }

        let mut fwd_queued = 0usize;
        let mut j = current_pos;
        let n = filtered_indices.len();
        while j + 1 < n && fwd_queued < 2 {
            j += 1;
            fwd_queued += self.prefetch_indexed_entry(entries, filtered_indices, j);
        }
    }

    /// Requests EXIF metadata for `entry`, returning a cached result if present.
    pub fn request_or_get_metadata(&mut self, entry: &MediaEntry) -> Option<&ImageMetadata> {
        if entry.kind != MediaKind::Image {
            return None;
        }

        if !self.metadata_cache.contains(&entry.source) {
            if !self.metadata_in_flight.contains(&entry.source) {
                if let Some(tx) = self.meta_tx.as_ref() {
                    let job = MetaJob {
                        entry: entry.clone(),
                        generation: self.current_generation(),
                    };
                    if tx.send(job).is_ok() {
                        self.metadata_in_flight.insert(entry.source.clone());
                    }
                }
            }
            return None;
        }

        self.metadata_cache.get(&entry.source)
    }

    /// Drains completed worker results and uploads textures to `egui`.
    pub fn poll_results(&mut self, ctx: &egui::Context) {
        let current_gen = self.current_generation();

        for _ in 0..MAX_IMAGE_UPLOADS_PER_FRAME {
            let Ok(result) = self.image_result_rx.try_recv() else {
                break;
            };

            if result.generation != current_gen {
                continue;
            }

            self.in_flight.remove(&result.source);

            let cached = match result.outcome {
                Ok(media) => {
                    let frames = match media {
                        DecodedMedia::Static(img) => vec![LoadedFrame {
                            texture: upload_texture(
                                ctx,
                                &result.source,
                                0,
                                img.width,
                                img.height,
                                &img.rgba,
                            ),
                            delay_ms: 0,
                        }],
                        DecodedMedia::Animated(animated) => animated
                            .into_iter()
                            .enumerate()
                            .map(|(idx, frame)| LoadedFrame {
                                texture: upload_texture(
                                    ctx,
                                    &result.source,
                                    idx,
                                    frame.image.width,
                                    frame.image.height,
                                    &frame.image.rgba,
                                ),
                                delay_ms: frame.delay_ms,
                            })
                            .collect(),
                    };

                    let size = frames
                        .first()
                        .map(|f| f.texture.size())
                        .unwrap_or([0, 0]);

                    CachedFullImage::Ready(LoadedImage {
                        frames,
                        size: [size[0] as u32, size[1] as u32],
                    })
                }
                Err(msg) => CachedFullImage::Failed(msg),
            };

            self.textures.put(result.source, cached);
        }

        if !self.image_result_rx.is_empty() {
            ctx.request_repaint();
        }

        for _ in 0..16 {
            let Ok(result) = self.meta_result_rx.try_recv() else {
                break;
            };

            if result.generation != current_gen {
                continue;
            }

            self.metadata_in_flight.remove(&result.source);
            self.metadata_cache.put(result.source, result.metadata);
        }
    }

    fn prefetch_indexed_entry(
        &mut self,
        entries: &[MediaEntry],
        filtered_indices: &[usize],
        filtered_pos: usize,
    ) -> usize {
        match filtered_indices
            .get(filtered_pos)
            .and_then(|&idx| entries.get(idx))
        {
            Some(entry) if entry.kind == MediaKind::Image => {
                self.prefetch_entry(entry);
                1
            }
            _ => 0,
        }
    }

    fn current_generation(&self) -> u64 {
        self.generation.load(Ordering::Relaxed)
    }

    fn push_job(&mut self, entry: &MediaEntry, high_priority: bool) {
        self.in_flight.insert(entry.source.clone());
        let job = ImageJob {
            entry: entry.clone(),
            generation: self.current_generation(),
            high_priority,
        };

        let mut queue = self.image_queue.0.lock().unwrap();
        trim_queue_for_push(&mut queue, &mut self.in_flight);
        if job.high_priority {
            queue.push_back(job);
        } else {
            queue.push_front(job);
        }
        self.image_queue.1.notify_one();
    }
}

impl Drop for ImageManager {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
        {
            let mut queue = self.image_queue.0.lock().unwrap();
            queue.clear();
        }
        self.image_queue.1.notify_all();
        self.meta_tx.take();

        for worker in self.image_workers.drain(..) {
            let _ = worker.join();
        }
        if let Some(worker) = self.meta_worker.take() {
            let _ = worker.join();
        }
    }
}

fn trim_queue_for_push(queue: &mut VecDeque<ImageJob>, in_flight: &mut HashSet<EntrySource>) {
    while queue.len() >= MAX_IMAGE_QUEUE {
        if let Some(pos) = queue.iter().position(|job| !job.high_priority) {
            if let Some(old) = queue.remove(pos) {
                in_flight.remove(&old.entry.source);
            }
        } else if let Some(old) = queue.pop_front() {
            in_flight.remove(&old.entry.source);
        } else {
            break;
        }
    }
}

fn image_worker_loop(
    work_queue: &(Mutex<VecDeque<ImageJob>>, Condvar),
    shutdown: &AtomicBool,
    generation: &AtomicU64,
    result_tx: &crossbeam_channel::Sender<ImageResult>,
    ctx: &egui::Context,
) {
    let _guard = ComStaGuard::init();

    loop {
        let job = {
            let mut queue = work_queue.0.lock().unwrap();
            while queue.is_empty() && !shutdown.load(Ordering::Relaxed) {
                queue = work_queue.1.wait(queue).unwrap();
            }
            if shutdown.load(Ordering::Relaxed) {
                break;
            }
            queue.pop_back()
        };

        let Some(job) = job else {
            break;
        };

        if job.generation != generation.load(Ordering::Relaxed) {
            continue;
        }

        let outcome = decode_full_media(&job.entry);

        if job.generation != generation.load(Ordering::Relaxed) {
            continue;
        }

        let _ = result_tx.send(ImageResult {
            source: job.entry.source,
            generation: job.generation,
            outcome,
        });
        ctx.request_repaint();
    }
}

fn upload_texture(
    ctx: &egui::Context,
    source: &EntrySource,
    frame_idx: usize,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> egui::TextureHandle {
    ctx.load_texture(
        format!("ViXmodoki::full::{}#{}", source.display_path(), frame_idx),
        egui::ColorImage::from_rgba_unmultiplied([width as usize, height as usize], rgba),
        egui::TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear)),
    )
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn image_entry(name: &str) -> MediaEntry {
        MediaEntry {
            source: EntrySource::File(PathBuf::from(name)),
            name: name.to_string(),
            kind: MediaKind::Image,
            size: 0,
            modified_unix: 0,
            extension: name.rsplit('.').next().unwrap_or("").to_string(),
        }
    }

    fn other_entry(name: &str) -> MediaEntry {
        MediaEntry {
            kind: MediaKind::Video,
            ..image_entry(name)
        }
    }

    fn archive_entry(name: &str) -> MediaEntry {
        MediaEntry {
            kind: MediaKind::Archive,
            ..image_entry(name)
        }
    }

    fn test_manager() -> ImageManager {
        let (_image_result_tx, image_result_rx) = unbounded::<ImageResult>();
        let (_meta_result_tx, meta_result_rx) = unbounded::<MetaResult>();

        ImageManager {
            textures: lru::LruCache::new(NonZeroUsize::new(FULL_IMAGE_LRU_CAP).unwrap()),
            in_flight: HashSet::new(),
            image_queue: Arc::new((Mutex::new(VecDeque::new()), Condvar::new())),
            image_result_rx,
            metadata_cache: lru::LruCache::new(NonZeroUsize::new(EXIF_LRU_CAP).unwrap()),
            metadata_in_flight: HashSet::new(),
            meta_tx: None,
            meta_result_rx,
            generation: Arc::new(AtomicU64::new(0)),
            shutdown: Arc::new(AtomicBool::new(false)),
            image_workers: Vec::new(),
            meta_worker: None,
        }
    }

    #[test]
    fn prefetch_neighbors_queues_two_backward_and_two_forward_images() {
        let mut manager = test_manager();

        let entries = vec![
            image_entry("one.png"),
            other_entry("movie.mp4"),
            image_entry("two.png"),
            image_entry("three.png"),
            other_entry("another.mp4"),
            image_entry("four.png"),
            image_entry("five.png"),
            archive_entry("bundle.zip"),
            image_entry("six.png"),
        ];
        let filtered: Vec<usize> = (0..entries.len()).collect();

        manager.prefetch_neighbors(&entries, &filtered, 3);

        let queue = manager.image_queue.0.lock().unwrap();
        let sources: Vec<EntrySource> = queue.iter().map(|job| job.entry.source.clone()).collect();

        assert_eq!(sources.len(), 4);
        assert!(sources.contains(&entries[0].source));
        assert!(sources.contains(&entries[2].source));
        assert!(sources.contains(&entries[5].source));
        assert!(sources.contains(&entries[6].source));
        assert!(!sources.contains(&entries[1].source));
        assert!(!sources.contains(&entries[4].source));
        assert!(!sources.contains(&entries[7].source));
    }

    #[test]
    fn ensure_requested_promotes_prefetched_job_to_high_priority_back() {
        let mut manager = test_manager();
        let a = image_entry("a.png");
        let b = image_entry("b.png");

        manager.prefetch_entry(&a);
        manager.prefetch_entry(&b);

        {
            let queue = manager.image_queue.0.lock().unwrap();
            assert_eq!(queue.back().unwrap().entry.source, a.source);
            assert!(!queue.back().unwrap().high_priority);
        }

        manager.ensure_requested(&b);

        let queue = manager.image_queue.0.lock().unwrap();
        let promoted = queue.back().expect("promoted job missing");
        assert_eq!(promoted.entry.source, b.source);
        assert!(promoted.high_priority);
    }
}

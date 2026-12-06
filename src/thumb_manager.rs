//! Background thumbnail pipeline for `ViXmodoki`.
//!
//! Coordinates a pool of worker threads that decode thumbnails off the UI
//! thread, maintains an in-memory GPU texture LRU, and persists thumbnails
//! through [`ThumbDiskCache`].

use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use crate::decoder::RgbaImageData;
use crate::model::{EntrySource, MediaEntry, MediaKind};
use crate::thumb_cache::ThumbDiskCache;

/// Longest side (in pixels) that thumbnails are decoded at.
pub const THUMB_DECODE_DIM: u32 = 256;

/// Upper bound on how many decoded textures we keep in the in-memory LRU.
const GPU_TEXTURE_LRU_CAP: usize = 1024;

/// Upper bound on how many decode jobs may be queued before older ones are
/// discarded to make room for visible items.
const MAX_PENDING_JOBS: usize = 256;

/// Maximum number of worker results uploaded to `egui` per frame.
const MAX_UPLOADS_PER_FRAME: usize = 24;

/// Current state of a thumbnail for a given [`EntrySource`].
pub enum ThumbStatus<'a> {
    /// A decoded texture is available.
    Ready(&'a egui::TextureHandle),
    /// Decoding has been requested and is in progress.
    Loading,
    /// Decoding failed (or the entry is not a decodable media item).
    Failed,
}

enum CachedTex {
    Ready(egui::TextureHandle),
    Failed,
}

struct ThumbJob {
    entry: MediaEntry,
    generation: u64,
}

struct ThumbResult {
    source: EntrySource,
    generation: u64,
    outcome: Result<RgbaImageData, String>,
}

/// Coordinates background thumbnail decoding, an in-memory GPU texture LRU,
/// and the on-disk thumbnail cache.
pub struct ThumbManager {
    textures: lru::LruCache<EntrySource, CachedTex>,
    in_flight: HashSet<EntrySource>,
    generation: Arc<AtomicU64>,
    work_queue: Arc<(Mutex<VecDeque<ThumbJob>>, Condvar)>,
    shutdown: Arc<AtomicBool>,
    result_rx: crossbeam_channel::Receiver<ThumbResult>,
    cache: Arc<ThumbDiskCache>,
    disk_count: Arc<AtomicUsize>,
    workers: Vec<std::thread::JoinHandle<()>>,
}

impl ThumbManager {
    /// Creates a new manager and spawns its worker threads.
    pub fn new(ctx: egui::Context) -> Self {
        let cache = Arc::new(ThumbDiskCache::open_default());
        let disk_count = Arc::new(AtomicUsize::new(cache.entry_count()));
        let (result_tx, result_rx) = crossbeam_channel::unbounded();

        let generation = Arc::new(AtomicU64::new(0));
        let shutdown = Arc::new(AtomicBool::new(false));
        let work_queue: Arc<(Mutex<VecDeque<ThumbJob>>, Condvar)> =
            Arc::new((Mutex::new(VecDeque::new()), Condvar::new()));

        let num_workers = std::thread::available_parallelism()
            .map(|n| n.get().clamp(2, 6))
            .unwrap_or(4);

        let mut workers = Vec::with_capacity(num_workers);

        for i in 0..num_workers {
            let generation = Arc::clone(&generation);
            let shutdown = Arc::clone(&shutdown);
            let work_queue = Arc::clone(&work_queue);
            let result_tx = result_tx.clone();
            let cache = Arc::clone(&cache);
            let disk_count = Arc::clone(&disk_count);
            let ctx = ctx.clone();

            let handle = std::thread::Builder::new()
                .name(format!("vix-thumb-{}", i))
                .spawn(move || {
                    worker_main(
                        &work_queue,
                        &shutdown,
                        &generation,
                        &cache,
                        &disk_count,
                        &result_tx,
                        &ctx,
                    )
                })
                .expect("failed to spawn thumbnail worker thread");

            workers.push(handle);
        }

        let cap = std::num::NonZeroUsize::new(GPU_TEXTURE_LRU_CAP).unwrap();

        Self {
            textures: lru::LruCache::new(cap),
            in_flight: HashSet::new(),
            generation,
            work_queue,
            shutdown,
            result_rx,
            cache,
            disk_count,
            workers,
        }
    }

    /// Discards all queued work and marks all in-flight results as stale.
    ///
    /// The in-memory GPU texture LRU is kept intact so Back/Forward stays instant.
    pub fn on_location_changed(&mut self) {
        self.generation.fetch_add(1, Ordering::Relaxed);
        self.in_flight.clear();

        let mut queue = self.work_queue.0.lock().unwrap();
        queue.clear();
    }

    /// Invalidates all cached thumbnails, in-flight state, and the disk cache.
    pub fn clear_all_cache(&mut self) {
        self.generation.fetch_add(1, Ordering::Relaxed);
        self.textures.clear();
        self.in_flight.clear();

        {
            let mut queue = self.work_queue.0.lock().unwrap();
            queue.clear();
        }

        let _ = self.cache.clear();
        self.disk_count.store(0, Ordering::Relaxed);
    }

    /// Requests decoding of `entry`'s thumbnail, or returns an existing one.
    pub fn request_or_get(&mut self, entry: &MediaEntry) -> ThumbStatus<'_> {
        if entry.kind == MediaKind::Archive {
            return ThumbStatus::Failed;
        }

        if !self.textures.contains(&entry.source) {
            if !self.in_flight.contains(&entry.source) {
                self.enqueue_job(entry);
            }
            return ThumbStatus::Loading;
        }

        match self.textures.get(&entry.source) {
            Some(CachedTex::Ready(tex)) => ThumbStatus::Ready(tex),
            Some(CachedTex::Failed) | None => ThumbStatus::Failed,
        }
    }

    /// Queues a thumbnail decode for `entry` without returning a reference
    /// (used for overscan prefetching).
    pub fn prefetch_entry(&mut self, entry: &MediaEntry) {
        if entry.kind == MediaKind::Archive {
            return;
        }
        if self.textures.contains(&entry.source) {
            return;
        }
        if !self.in_flight.contains(&entry.source) {
            self.enqueue_job(entry);
        }
    }

    /// Returns a handle to an already-decoded texture, if available.
    pub fn get_ready_texture(&mut self, source: &EntrySource) -> Option<&egui::TextureHandle> {
        match self.textures.get(source) {
            Some(CachedTex::Ready(tex)) => Some(tex),
            _ => None,
        }
    }

    /// Transfers completed worker results into the egui texture cache.
    pub fn poll_results(&mut self, ctx: &egui::Context) {
        let current_gen = self.generation.load(Ordering::Relaxed);

        for _ in 0..MAX_UPLOADS_PER_FRAME {
            let Ok(res) = self.result_rx.try_recv() else {
                break;
            };

            if res.generation != current_gen {
                continue;
            }

            self.in_flight.remove(&res.source);

            match res.outcome {
                Ok(img) => {
                    let size = [img.width as usize, img.height as usize];
                    let name = res.source.display_path();
                    let handle = ctx.load_texture(
                        name,
                        egui::ColorImage::from_rgba_unmultiplied(size, &img.rgba),
                        egui::TextureOptions::LINEAR
                            .with_mipmap_mode(Some(egui::TextureFilter::Linear)),
                    );
                    self.textures.put(res.source, CachedTex::Ready(handle));
                }
                Err(e) => {
                    log::debug!(
                        "thumbnail decode failed for '{}': {}",
                        res.source.display_path(),
                        e
                    );
                    self.textures.put(res.source, CachedTex::Failed);
                }
            }
        }

        if !self.result_rx.is_empty() {
            ctx.request_repaint();
        }
    }

    /// Number of thumbnail decodes currently pending.
    pub fn pending_count(&self) -> usize {
        self.in_flight.len()
    }

    /// Number of thumbnails currently stored in the on-disk cache.
    pub fn disk_cache_count(&self) -> usize {
        self.disk_count.load(Ordering::Relaxed)
    }

    fn enqueue_job(&mut self, entry: &MediaEntry) {
        self.in_flight.insert(entry.source.clone());

        let mut queue = self.work_queue.0.lock().unwrap();
        while queue.len() >= MAX_PENDING_JOBS {
            if let Some(evicted) = queue.pop_front() {
                self.in_flight.remove(&evicted.entry.source);
            }
        }

        queue.push_back(ThumbJob {
            entry: entry.clone(),
            generation: self.generation.load(Ordering::Relaxed),
        });

        self.work_queue.1.notify_one();
    }
}

impl Drop for ThumbManager {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
        self.work_queue.1.notify_all();

        for handle in self.workers.drain(..) {
            let _ = handle.join();
        }
    }
}

fn worker_main(
    work_queue: &(Mutex<VecDeque<ThumbJob>>, Condvar),
    shutdown: &AtomicBool,
    generation: &AtomicU64,
    cache: &ThumbDiskCache,
    disk_count: &AtomicUsize,
    result_tx: &crossbeam_channel::Sender<ThumbResult>,
    ctx: &egui::Context,
) {
    let _com = crate::win_shell::ComStaGuard::init();

    loop {
        let job = {
            let mut queue = work_queue.0.lock().unwrap();

            while queue.is_empty() && !shutdown.load(Ordering::Relaxed) {
                queue = work_queue.1.wait(queue).unwrap();
            }

            if shutdown.load(Ordering::Relaxed) {
                break;
            }

            // LIFO pop prioritizes the most recently visible thumbnails.
            queue.pop_back()
        };

        let Some(job) = job else {
            break;
        };

        if job.generation != generation.load(Ordering::Relaxed) {
            continue;
        }

        let key = ThumbDiskCache::make_cache_key(&job.entry, THUMB_DECODE_DIM);

        let outcome = match cache.get(&key) {
            Some(img) => Ok(img),
            None => match crate::decoder::generate_thumbnail(&job.entry, THUMB_DECODE_DIM) {
                Ok(img) => {
                    cache.put(&key, &img);
                    disk_count.fetch_add(1, Ordering::Relaxed);
                    Ok(img)
                }
                Err(e) => Err(e),
            },
        };

        if job.generation != generation.load(Ordering::Relaxed) {
            continue;
        }

        let _ = result_tx.send(ThumbResult {
            source: job.entry.source,
            generation: job.generation,
            outcome,
        });

        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn entry(name: &str, kind: MediaKind) -> MediaEntry {
        MediaEntry {
            source: EntrySource::File(PathBuf::from(name)),
            name: name.to_string(),
            kind,
            size: 0,
            modified_unix: 0,
            extension: name.rsplit('.').next().unwrap_or("").to_string(),
        }
    }

    #[test]
    fn archive_entries_are_not_queued() {
        let mut manager = ThumbManager {
            textures: lru::LruCache::new(std::num::NonZeroUsize::new(8).unwrap()),
            in_flight: HashSet::new(),
            generation: Arc::new(AtomicU64::new(0)),
            work_queue: Arc::new((Mutex::new(VecDeque::new()), Condvar::new())),
            shutdown: Arc::new(AtomicBool::new(false)),
            result_rx: crossbeam_channel::unbounded().1,
            cache: Arc::new(ThumbDiskCache::disabled()),
            disk_count: Arc::new(AtomicUsize::new(0)),
            workers: Vec::new(),
        };

        match manager.request_or_get(&entry("comic.cbz", MediaKind::Archive)) {
            ThumbStatus::Failed => {}
            ThumbStatus::Ready(_) => panic!("expected Failed, got Ready"),
            ThumbStatus::Loading => panic!("expected Failed, got Loading"),
        }

        assert_eq!(manager.pending_count(), 0);
    }
}

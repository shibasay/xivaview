//! On-disk cache for generated thumbnails (`XiVaView`).
//!
//! The cache is backed by an embedded [`redb`] database stored in the user's
//! cache directory. Everything is best-effort: any I/O or storage failure is
//! logged and swallowed so that a corrupt or inaccessible cache never aborts a
//! thumbnail request.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{RecvTimeoutError, Sender};
use redb::{ReadableTableMetadata, TableHandle};

use crate::decoder::RgbaImageData;
use crate::model::{EntrySource, MediaEntry};

/// Name of the single `redb` table that holds encoded thumbnails.
pub const THUMB_TABLE: redb::TableDefinition<&str, &[u8]> =
    redb::TableDefinition::new("thumbnails");

/// Maximum number of thumbnails accumulated before forcing a single `redb` commit.
const WRITE_BATCH_MAX_ITEMS: usize = 32;

/// Maximum time a thumbnail waits in the write buffer before being committed.
const WRITE_BATCH_WINDOW: Duration = Duration::from_millis(120);

enum WriteCmd {
    Put {
        key: String,
        blob: Vec<u8>,
    },
    Flush(Sender<()>),
    Clear(Sender<Result<(), String>>),
}

/// Disk-backed cache for [`RgbaImageData`] thumbnails.
///
/// Writes are coalesced on a dedicated background writer thread so worker
/// threads never block on per-thumbnail `redb` write locks / `fsync` commits.
/// If the database cannot be opened, all cache accessors silently degrade to
/// "cache miss" behaviour (`None` on [`Self::get`], no-op on [`Self::put`]).
pub struct ThumbDiskCache {
    db: Option<Arc<redb::Database>>,
    pending: Arc<Mutex<HashMap<String, Vec<u8>>>>,
    write_tx: Mutex<Option<Sender<WriteCmd>>>,
    writer_handle: Mutex<Option<thread::JoinHandle<()>>>,
}

impl ThumbDiskCache {
    /// Opens the cache at the default platform cache location.
    pub fn open_default() -> Self {
        let Some(project_dirs) = directories::ProjectDirs::from("", "", "XiVaView") else {
            log::warn!("could not determine the cache directory; thumbnail disk cache disabled");
            return Self::disabled_inner();
        };

        let path = project_dirs.cache_dir().join("thumbnails.redb");

        match Self::open_at(&path) {
            Ok(cache) => cache,
            Err(e) => {
                log::warn!(
                    "failed to open thumbnail cache at '{}': {}; thumbnail disk cache disabled",
                    path.display(),
                    e
                );
                Self::disabled_inner()
            }
        }
    }

    /// Creates a disabled (in-memory no-op) cache handle.
    #[cfg(test)]
    pub fn disabled() -> Self {
        Self::disabled_inner()
    }

    fn disabled_inner() -> Self {
        Self {
            db: None,
            pending: Arc::new(Mutex::new(HashMap::new())),
            write_tx: Mutex::new(None),
            writer_handle: Mutex::new(None),
        }
    }

    /// Opens (or creates) a cache database at `path`.
    pub fn open_at(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| {
                format!(
                    "failed to create cache directory '{}': {}",
                    parent.display(),
                    e
                )
            })?;
        }

        let db = redb::Database::create(path).map_err(|e| {
            format!(
                "failed to open redb database at '{}': {}",
                path.display(),
                e
            )
        })?;

        Self::ensure_table(&db).map_err(|e| {
            format!(
                "failed to initialise '{}' thumbnail table: {}",
                path.display(),
                e
            )
        })?;

        let db = Arc::new(db);
        let pending: Arc<Mutex<HashMap<String, Vec<u8>>>> = Arc::new(Mutex::new(HashMap::new()));
        let (tx, rx) = crossbeam_channel::unbounded::<WriteCmd>();

        let writer_db = Arc::clone(&db);
        let writer_pending = Arc::clone(&pending);
        let handle = thread::Builder::new()
            .name("thumb-cache-writer".to_string())
            .spawn(move || writer_loop(writer_db, writer_pending, rx))
            .map_err(|e| format!("failed to spawn thumbnail cache writer thread: {}", e))?;

        Ok(Self {
            db: Some(db),
            pending,
            write_tx: Mutex::new(Some(tx)),
            writer_handle: Mutex::new(Some(handle)),
        })
    }

    /// Builds the cache key for an entry.
    pub fn make_cache_key(entry: &MediaEntry, max_dim: u32) -> String {
        match &entry.source {
            EntrySource::File(p) => {
                format!(
                    "f|{}|{}|{}|{}",
                    p.display(),
                    entry.size,
                    entry.modified_unix,
                    max_dim
                )
            }
            EntrySource::ArchiveEntry {
                archive,
                inner_path,
            } => format!(
                "a|{}|{}|{}|{}",
                archive.display(),
                inner_path,
                entry.size,
                max_dim
            ),
        }
    }

    /// Fetches a cached thumbnail, returning `None` on any miss or failure.
    pub fn get(&self, key: &str) -> Option<RgbaImageData> {
        if self.db.is_none() {
            return None;
        }

        if let Some(blob) = self.pending.lock().unwrap().get(key).cloned() {
            return crate::decoder::decode_cached_thumb(&blob).ok();
        }

        let db = self.db.as_ref()?;
        let tx = db.begin_read().ok()?;
        let table = tx.open_table(THUMB_TABLE).ok()?;
        let guard = table.get(key).ok()??;
        let owned = guard.value().to_vec();

        crate::decoder::decode_cached_thumb(&owned).ok()
    }

    /// Enqueues a thumbnail to be persisted by the batched background writer.
    pub fn put(&self, key: &str, img: &RgbaImageData) {
        if self.db.is_none() {
            return;
        }

        let Ok(blob) = crate::decoder::encode_cached_thumb(img) else {
            log::debug!("refusing to cache thumbnail for '{}': encode failed", key);
            return;
        };

        let key_owned = key.to_string();
        self.pending
            .lock()
            .unwrap()
            .insert(key_owned.clone(), blob.clone());

        if let Some(tx) = self.write_tx.lock().unwrap().as_ref() {
            let _ = tx.send(WriteCmd::Put {
                key: key_owned,
                blob,
            });
        }
    }

    /// Waits until all queued thumbnail writes have been committed to disk.
    pub fn flush(&self) {
        let Some(tx) = self.write_tx.lock().unwrap().clone() else {
            return;
        };
        let (reply_tx, reply_rx) = crossbeam_channel::bounded(1);
        if tx.send(WriteCmd::Flush(reply_tx)).is_ok() {
            let _ = reply_rx.recv();
        }
    }

    /// Drops all cached thumbnails.
    pub fn clear(&self) -> Result<(), String> {
        let Some(tx) = self.write_tx.lock().unwrap().clone() else {
            return Ok(());
        };

        self.pending.lock().unwrap().clear();
        let (reply_tx, reply_rx) = crossbeam_channel::bounded(1);
        tx.send(WriteCmd::Clear(reply_tx))
            .map_err(|_| "thumbnail cache writer thread is not running".to_string())?;
        reply_rx
            .recv()
            .map_err(|_| "thumbnail cache clear was interrupted".to_string())?
    }

    /// Number of thumbnails currently stored. Returns `0` when the cache is
    /// disabled or cannot be inspected.
    pub fn entry_count(&self) -> usize {
        let Some(db) = self.db.as_ref() else {
            return 0;
        };

        self.flush();

        match db.begin_read() {
            Ok(tx) => match tx.open_table(THUMB_TABLE) {
                Ok(table) => table.len().unwrap_or(0) as usize,
                Err(_) => 0,
            },
            Err(_) => 0,
        }
    }

    /// Ensures the thumbnail table exists in `db`.
    fn ensure_table(db: &redb::Database) -> Result<(), String> {
        let tx = db.begin_write().map_err(|e| e.to_string())?;
        {
            let _ = tx.open_table(THUMB_TABLE).map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())
    }
}

impl Drop for ThumbDiskCache {
    fn drop(&mut self) {
        let _ = self.write_tx.lock().unwrap().take();
        if let Some(handle) = self.writer_handle.lock().unwrap().take() {
            let _ = handle.join();
        }
    }
}

fn commit_batch(
    db: &redb::Database,
    pending: &Mutex<HashMap<String, Vec<u8>>>,
    batch: &mut HashMap<String, Vec<u8>>,
) {
    if batch.is_empty() {
        return;
    }

    let drained: Vec<(String, Vec<u8>)> = batch.drain().collect();
    match db.begin_write() {
        Ok(tx) => {
            let result = tx.open_table(THUMB_TABLE).and_then(|mut table| {
                for (key, blob) in &drained {
                    table.insert(key.as_str(), blob.as_slice())?;
                }
                Ok(())
            });

            match result {
                Ok(()) => {
                    if let Err(e) = tx.commit() {
                        log::debug!("thumbnail cache batch commit failed: {}", e);
                    }
                }
                Err(e) => log::debug!("thumbnail cache batch write failed: {}", e),
            }
        }
        Err(e) => {
            log::debug!("thumbnail cache batch write aborted: could not begin transaction: {}", e);
        }
    }

    let mut pending_guard = pending.lock().unwrap();
    for (key, blob) in drained {
        if pending_guard.get(&key).is_some_and(|v| v == &blob) {
            pending_guard.remove(&key);
        }
    }
}

fn clear_db_table(db: &redb::Database) -> Result<(), String> {
    let tx = db
        .begin_write()
        .map_err(|e| format!("failed to begin thumbnail cache clear: {}", e))?;

    let _ = tx.delete_table(THUMB_TABLE);
    tx.open_table(THUMB_TABLE).map_err(|e| {
        format!(
            "failed to recreate '{}' thumbnail table: {}",
            THUMB_TABLE.name(),
            e
        )
    })?;

    tx.commit()
        .map_err(|e| format!("failed to commit thumbnail cache clear: {}", e))?;

    Ok(())
}

fn writer_loop(
    db: Arc<redb::Database>,
    pending: Arc<Mutex<HashMap<String, Vec<u8>>>>,
    rx: crossbeam_channel::Receiver<WriteCmd>,
) {
    let mut batch: HashMap<String, Vec<u8>> = HashMap::new();
    let mut deadline: Option<Instant> = None;

    loop {
        let cmd = match deadline {
            Some(dl) => match rx.recv_deadline(dl) {
                Ok(cmd) => Some(cmd),
                Err(RecvTimeoutError::Timeout) => {
                    commit_batch(&db, &pending, &mut batch);
                    deadline = None;
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => None,
            },
            None => rx.recv().ok(),
        };

        let Some(cmd) = cmd else {
            commit_batch(&db, &pending, &mut batch);
            break;
        };

        match cmd {
            WriteCmd::Put { key, blob } => {
                if batch.is_empty() {
                    deadline = Some(Instant::now() + WRITE_BATCH_WINDOW);
                }
                batch.insert(key, blob);
                if batch.len() >= WRITE_BATCH_MAX_ITEMS {
                    commit_batch(&db, &pending, &mut batch);
                    deadline = None;
                }
            }
            WriteCmd::Flush(reply) => {
                commit_batch(&db, &pending, &mut batch);
                deadline = None;
                let _ = reply.send(());
            }
            WriteCmd::Clear(reply) => {
                batch.clear();
                deadline = None;
                pending.lock().unwrap().clear();
                let res = clear_db_table(&db);
                let _ = reply.send(res);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use crate::decoder::RgbaImageData;
    use crate::model::{EntrySource, MediaEntry, MediaKind};

    use super::ThumbDiskCache;

    static COUNTER: AtomicUsize = AtomicUsize::new(0);

    /// Ensures the temporary database is always closed and removed on drop.
    struct TempCache(PathBuf, Option<ThumbDiskCache>);

    impl TempCache {
        fn new(tag: &str) -> Self {
            let path = unique_temp_path(tag);
            let cache = ThumbDiskCache::open_at(&path).expect("failed to open test cache");
            Self(path, Some(cache))
        }

        fn db(&self) -> &ThumbDiskCache {
            self.1.as_ref().expect("cache was not opened")
        }
    }

    impl Drop for TempCache {
        fn drop(&mut self) {
            self.1 = None;
            let _ = std::fs::remove_file(&self.0);
        }
    }

    fn unique_temp_path(tag: &str) -> PathBuf {
        let pid = std::process::id();
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "xivaview_thumb_cache_test_{tag}_{pid}_{nanos}_{seq}.redb"
        ))
    }

    fn file_entry(name: &str, size: u64, modified_unix: i64) -> MediaEntry {
        MediaEntry {
            source: EntrySource::File(PathBuf::from(name)),
            name: name.to_string(),
            kind: MediaKind::Image,
            size,
            modified_unix,
            extension: name.rsplit('.').next().unwrap_or("").to_string(),
        }
    }

    fn archive_entry(inner_path: &str) -> MediaEntry {
        MediaEntry {
            source: EntrySource::ArchiveEntry {
                archive: PathBuf::from("comic.cbz"),
                inner_path: inner_path.to_string(),
            },
            name: inner_path.to_string(),
            kind: MediaKind::Image,
            size: 0,
            modified_unix: 0,
            extension: "png".to_string(),
        }
    }

    fn opaque_image(w: u32, h: u32) -> RgbaImageData {
        RgbaImageData {
            width: w,
            height: h,
            rgba: vec![128u8; (w as usize) * (h as usize) * 4],
        }
    }

    #[test]
    fn cache_round_trip_and_clear() {
        let tmp = TempCache::new("roundtrip");
        let cache = tmp.db();

        assert_eq!(cache.entry_count(), 0);

        let img = opaque_image(8, 4);
        cache.put("key-one", &img);

        let loaded = cache.get("key-one").expect("cached thumbnail missing");
        assert_eq!(loaded.width, img.width);
        assert_eq!(loaded.height, img.height);
        assert_eq!(loaded.rgba.len(), img.rgba.len());

        assert_eq!(cache.entry_count(), 1);

        cache.clear().expect("cache clear failed");

        assert_eq!(cache.entry_count(), 0);
        assert!(cache.get("key-one").is_none());
    }

    #[test]
    fn put_and_get_are_no_ops_on_disabled_cache() {
        let cache = ThumbDiskCache::disabled();

        assert_eq!(cache.entry_count(), 0);
        cache.put("ignored", &opaque_image(4, 4));
        assert!(cache.get("ignored").is_none());
        assert_eq!(cache.entry_count(), 0);
        assert!(cache.clear().is_ok());
    }

    #[test]
    fn batch_writes_persist_across_reopen() {
        let path = unique_temp_path("batch_reopen");
        let img = opaque_image(8, 8);

        {
            let cache = ThumbDiskCache::open_at(&path).expect("failed to open cache");
            for i in 0..40 {
                cache.put(&format!("batch-key-{i}"), &img);
            }
            // Drop flushes any remaining buffered items to disk before closing.
        }

        let reopened = ThumbDiskCache::open_at(&path).expect("failed to reopen cache");
        assert_eq!(reopened.entry_count(), 40);
        assert!(reopened.get("batch-key-0").is_some());
        assert!(reopened.get("batch-key-39").is_some());
        drop(reopened);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn make_cache_key_distinguishes_entries() {
        let base = file_entry("pic.png", 1000, 1_700_000_000);

        let key = ThumbDiskCache::make_cache_key(&base, 256);
        assert!(key.starts_with("f|"));

        let larger =
            ThumbDiskCache::make_cache_key(&file_entry("pic.png", 2000, 1_700_000_000), 256);
        assert_ne!(key, larger);

        let newer =
            ThumbDiskCache::make_cache_key(&file_entry("pic.png", 1000, 1_800_000_000), 256);
        assert_ne!(key, newer);

        let bigger_thumb = ThumbDiskCache::make_cache_key(&base, 512);
        assert_ne!(key, bigger_thumb);

        let archive_key = ThumbDiskCache::make_cache_key(&archive_entry("page/1.png"), 256);
        assert!(archive_key.starts_with("a|"));
        assert!(archive_key.contains("page/1.png"));
        assert_ne!(key, archive_key);
    }
}

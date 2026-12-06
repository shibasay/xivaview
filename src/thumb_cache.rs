//! On-disk cache for generated thumbnails (`ViXmodoki`).
//!
//! The cache is backed by an embedded [`redb`] database stored in the user's
//! cache directory. Everything is best-effort: any I/O or storage failure is
//! logged and swallowed so that a corrupt or inaccessible cache never aborts a
//! thumbnail request.

use std::path::Path;

use redb::{ReadableTableMetadata, TableHandle};

use crate::decoder::RgbaImageData;
use crate::model::{EntrySource, MediaEntry};

/// Name of the single `redb` table that holds encoded thumbnails.
pub const THUMB_TABLE: redb::TableDefinition<&str, &[u8]> =
    redb::TableDefinition::new("thumbnails");

/// Disk-backed cache for [`RgbaImageData`] thumbnails.
///
/// If the database cannot be opened, all cache accessors silently degrade to
/// "cache miss" behaviour (`None` on [`Self::get`], no-op on [`Self::put`]).
pub struct ThumbDiskCache {
    db: Option<redb::Database>,
}

impl ThumbDiskCache {
    /// Opens the cache at the default platform cache location.
    pub fn open_default() -> Self {
        let Some(project_dirs) = directories::ProjectDirs::from("", "", "ViXmodoki") else {
            log::warn!("could not determine the cache directory; thumbnail disk cache disabled");
            return Self { db: None };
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
                Self { db: None }
            }
        }
    }

    /// Creates a disabled (in-memory no-op) cache handle.
    #[cfg(test)]
    pub fn disabled() -> Self {
        Self { db: None }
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

        Ok(Self { db: Some(db) })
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
        let db = self.db.as_ref()?;

        let tx = db.begin_read().ok()?;
        let table = tx.open_table(THUMB_TABLE).ok()?;
        let guard = table.get(key).ok()??;
        let owned = guard.value().to_vec();

        crate::decoder::decode_cached_thumb(&owned).ok()
    }

    /// Stores a thumbnail in the cache.
    pub fn put(&self, key: &str, img: &RgbaImageData) {
        let Some(db) = self.db.as_ref() else {
            return;
        };

        let Ok(blob) = crate::decoder::encode_cached_thumb(img) else {
            log::debug!("refusing to cache thumbnail for '{}': encode failed", key);
            return;
        };

        let Ok(tx) = db.begin_write() else {
            log::debug!("thumbnail cache write aborted: could not begin transaction");
            return;
        };

        let result = tx.open_table(THUMB_TABLE).and_then(|mut table| {
            table.insert(key, blob.as_slice())?;
            Ok(())
        });

        match result {
            Ok(()) => {
                if let Err(e) = tx.commit() {
                    log::debug!("thumbnail cache commit failed for '{}': {}", key, e);
                }
            }
            Err(e) => log::debug!("thumbnail cache write failed for '{}': {}", key, e),
        }
    }

    /// Drops all cached thumbnails.
    pub fn clear(&self) -> Result<(), String> {
        let Some(db) = self.db.as_ref() else {
            return Ok(());
        };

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

    /// Number of thumbnails currently stored. Returns `0` when the cache is
    /// disabled or cannot be inspected.
    pub fn entry_count(&self) -> usize {
        let Some(db) = self.db.as_ref() else {
            return 0;
        };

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
            "vixmodoki_thumb_cache_test_{tag}_{pid}_{nanos}_{seq}.redb"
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
        let cache = ThumbDiskCache { db: None };

        assert_eq!(cache.entry_count(), 0);
        cache.put("ignored", &opaque_image(4, 4));
        assert!(cache.get("ignored").is_none());
        assert_eq!(cache.entry_count(), 0);
        assert!(cache.clear().is_ok());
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

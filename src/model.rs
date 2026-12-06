//! Data model for the `ViXmodoki` native image browser and viewer.
//!
//! This module contains the core types used to represent browse locations,
//! media entries, and sorting/filtering/formatting helpers.

use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use serde::{Deserialize, Serialize};

/// Identifies where a media entry came from: either a plain file on disk or
/// an entry nested inside an archive.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EntrySource {
    /// A regular file on the filesystem.
    File(PathBuf),
    /// An entry located inside an archive.
    ArchiveEntry {
        /// Path to the archive containing the entry.
        archive: PathBuf,
        /// Path of the entry relative to the archive root.
        inner_path: String,
    },
}

impl EntrySource {
    /// Human-readable representation of this source.
    pub fn display_path(&self) -> String {
        match self {
            EntrySource::File(p) => p.display().to_string(),
            EntrySource::ArchiveEntry {
                archive,
                inner_path,
            } => format!("{}::{}", archive.display(), inner_path),
        }
    }

    /// Returns the underlying file path, or `None` for archive entries.
    pub fn as_file_path(&self) -> Option<&Path> {
        match self {
            EntrySource::File(p) => Some(p.as_path()),
            EntrySource::ArchiveEntry { .. } => None,
        }
    }
}

/// A location currently being browsed: a directory or an archive.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum BrowseLocation {
    /// A directory on the filesystem.
    Folder(PathBuf),
    /// An archive on the filesystem.
    Archive(PathBuf),
}

impl BrowseLocation {
    /// Path of the folder or archive.
    pub fn path(&self) -> &Path {
        match self {
            BrowseLocation::Folder(p) | BrowseLocation::Archive(p) => p.as_path(),
        }
    }

    /// The parent folder of this location, if it has one.
    pub fn parent(&self) -> Option<BrowseLocation> {
        match self {
            BrowseLocation::Folder(p) | BrowseLocation::Archive(p) => p
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .map(|parent| BrowseLocation::Folder(parent.to_path_buf())),
        }
    }
}

/// Normalizes a Windows path by stripping redundant trailing separators on
/// non-root directories while preserving drive roots such as `C:\`.
pub fn normalize_windows_path(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    let trimmed = raw.trim();
    if trimmed.len() <= 3 {
        // e.g. "C:" -> "C:\\" or already "C:\\"
        if trimmed.len() == 2 && trimmed.as_bytes()[1] == b':' {
            return PathBuf::from(format!("{}\\", trimmed));
        }
        return PathBuf::from(trimmed);
    }

    let stripped = trimmed.trim_end_matches(['\\', '/']);
    if stripped.len() == 2 && stripped.as_bytes()[1] == b':' {
        PathBuf::from(format!("{}\\", stripped))
    } else if stripped.is_empty() {
        path.to_path_buf()
    } else {
        PathBuf::from(stripped)
    }
}

/// The broad category of a media entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MediaKind {
    /// Still image.
    Image,
    /// Video file.
    Video,
    /// Archive (e.g. zip / cbz).
    Archive,
}

/// Maps a file extension to a [`MediaKind`].
///
/// The extension is trimmed of surrounding whitespace and any leading `.`.
/// Matching is ASCII case-insensitive. RAW camera formats return `None`.
pub fn classify_extension(ext: &str) -> Option<MediaKind> {
    let ext = ext.trim();
    let ext = ext.strip_prefix('.').unwrap_or(ext);
    let ext = ext.to_ascii_lowercase();
    match ext.as_str() {
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "ico" | "tif" | "tiff" | "avif"
        | "heic" | "heif" | "svg" => Some(MediaKind::Image),
        "mp4" | "mkv" | "webm" | "mov" | "avi" | "wmv" | "m4v" | "mpg" | "mpeg" => {
            Some(MediaKind::Video)
        }
        "zip" | "cbz" => Some(MediaKind::Archive),
        _ => None,
    }
}

/// A single browsable media item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaEntry {
    /// Origin of the entry.
    pub source: EntrySource,
    /// Display name (file name or inner archive path).
    pub name: String,
    /// Detected kind from the extension.
    pub kind: MediaKind,
    /// Size in bytes.
    pub size: u64,
    /// Last-modified time, seconds since the Unix epoch.
    pub modified_unix: i64,
    /// File extension (lowercase, no leading dot) or empty.
    pub extension: String,
}

/// Sort key used by [`sort_entries`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SortKey {
    /// Sort by name using natural ordering.
    #[default]
    Name,
    /// Sort by last-modified timestamp.
    Modified,
    /// Sort by size in bytes.
    Size,
    /// Sort by file extension.
    Extension,
}

/// Sort direction used by [`sort_entries`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SortOrder {
    /// Ascending.
    #[default]
    Asc,
    /// Descending.
    Desc,
}

/// Compares two strings using case-insensitive natural (human) ordering.
///
/// ASCII digit runs are compared numerically without parsing, so arbitrarily
/// long digit strings never overflow.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    fn fold(c: char) -> char {
        if c.is_ascii() {
            c.to_ascii_lowercase()
        } else {
            c.to_lowercase().next().unwrap_or(c)
        }
    }

    fn collect_digits(first: char, chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> String {
        let mut s = String::new();
        s.push(first);
        while let Some(&c) = chars.peek() {
            if c.is_ascii_digit() {
                s.push(c);
                chars.next();
            } else {
                break;
            }
        }
        s
    }

    fn compare_digit_runs(ra: &str, rb: &str) -> Ordering {
        let ta = ra.trim_start_matches('0');
        let tb = rb.trim_start_matches('0');
        let by_len = ta.len().cmp(&tb.len());
        if by_len != Ordering::Equal {
            return by_len;
        }
        let lex = ta.cmp(tb);
        if lex != Ordering::Equal {
            return lex;
        }
        // Deterministic tie-break for runs that differ only in leading zeros.
        ra.len().cmp(&rb.len())
    }

    let mut ia = a.chars().peekable();
    let mut ib = b.chars().peekable();

    loop {
        match (ia.next(), ib.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(ca), Some(cb)) => {
                if ca.is_ascii_digit() && cb.is_ascii_digit() {
                    let ra = collect_digits(ca, &mut ia);
                    let rb = collect_digits(cb, &mut ib);
                    let ord = compare_digit_runs(&ra, &rb);
                    if ord != Ordering::Equal {
                        return ord;
                    }
                } else {
                    let la = fold(ca);
                    let lb = fold(cb);
                    if la != lb {
                        return la.cmp(&lb);
                    }
                }
            }
        }
    }
}

/// Sorts `entries` in place according to `key` and `order`.
///
/// Ties are always broken by `natural_cmp(&a.name, &b.name)`.
pub fn sort_entries(entries: &mut [MediaEntry], key: SortKey, order: SortOrder) {
    entries.sort_by(|a, b| {
        let ord = match key {
            SortKey::Name => natural_cmp(&a.name, &b.name),
            SortKey::Modified => a
                .modified_unix
                .cmp(&b.modified_unix)
                .then_with(|| natural_cmp(&a.name, &b.name)),
            SortKey::Size => a
                .size
                .cmp(&b.size)
                .then_with(|| natural_cmp(&a.name, &b.name)),
            SortKey::Extension => a
                .extension
                .to_ascii_lowercase()
                .cmp(&b.extension.to_ascii_lowercase())
                .then_with(|| natural_cmp(&a.name, &b.name)),
        };
        match order {
            SortOrder::Asc => ord,
            SortOrder::Desc => ord.reverse(),
        }
    });
}

/// Returns the indices of entries whose name contains `query`
/// (case-insensitive trimmed substring match).
pub fn filter_entries(entries: &[MediaEntry], query: &str) -> Vec<usize> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return (0..entries.len()).collect();
    }
    entries
        .iter()
        .enumerate()
        .filter(|(_, e)| e.name.to_lowercase().contains(&query))
        .map(|(i, _)| i)
        .collect()
}

/// Formats a byte count into a human-readable string.
pub fn format_file_size(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = 1024 * 1024;
    const GB: u64 = 1024 * 1024 * 1024;

    if bytes < KB {
        format!("{} B", bytes)
    } else if bytes < MB {
        format!("{:.1} KB", bytes as f64 / KB as f64)
    } else if bytes < GB {
        format!("{:.2} MB", bytes as f64 / MB as f64)
    } else {
        format!("{:.2} GB", bytes as f64 / GB as f64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ext(kind: MediaKind, name: &str) -> MediaEntry {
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
    fn classify_extension_images() {
        for e in [
            "jpg", "jpeg", "png", "gif", "webp", "bmp", "ico", "tif", "tiff", "avif", "heic",
            "heif", "svg",
        ] {
            assert_eq!(classify_extension(e), Some(MediaKind::Image), "{}", e);
        }
    }

    #[test]
    fn classify_extension_videos() {
        for e in ["mp4", "mkv", "webm", "mov", "avi", "wmv", "m4v", "mpg", "mpeg"] {
            assert_eq!(classify_extension(e), Some(MediaKind::Video), "{}", e);
        }
    }

    #[test]
    fn classify_extension_archives() {
        assert_eq!(classify_extension("zip"), Some(MediaKind::Archive));
        assert_eq!(classify_extension("cbz"), Some(MediaKind::Archive));
    }

    #[test]
    fn classify_extension_dot_prefix_and_case() {
        assert_eq!(classify_extension(".PNG"), Some(MediaKind::Image));
        assert_eq!(classify_extension("  .MP4  "), Some(MediaKind::Video));
        assert_eq!(classify_extension(".ZIP"), Some(MediaKind::Archive));
    }

    #[test]
    fn classify_extension_raw_excluded() {
        for e in ["cr2", "nef", "arw", "dng", "raf", "txt", "pdf", ""] {
            assert_eq!(classify_extension(e), None, "{}", e);
        }
    }

    #[test]
    fn natural_cmp_numeric_ordering() {
        assert_eq!(natural_cmp("img2.jpg", "img10.jpg"), Ordering::Less);
        assert_eq!(natural_cmp("img10.jpg", "img2.jpg"), Ordering::Greater);
        assert_eq!(natural_cmp("01", "1"), Ordering::Greater);
        assert_eq!(natural_cmp("file02.png", "file10.png"), Ordering::Less);
    }

    #[test]
    fn natural_cmp_huge_numbers_no_overflow() {
        let big = "9".repeat(40);
        let bigger = "9".repeat(41);
        assert_eq!(natural_cmp(&big, &(big.clone() + "x0")), Ordering::Less);
        assert_eq!(natural_cmp(&bigger, &big), Ordering::Greater);
        assert_eq!(natural_cmp(&big, &big), Ordering::Equal);
    }

    #[test]
    fn natural_cmp_case_insensitive() {
        assert_eq!(natural_cmp("IMG.PNG", "img.png"), Ordering::Equal);
        assert_eq!(natural_cmp("a.png", "b.png"), Ordering::Less);
    }

    #[test]
    fn sort_entries_all_keys() {
        let mut entries = vec![
            MediaEntry {
                source: EntrySource::File(PathBuf::from("b.png")),
                name: "b.png".to_string(),
                kind: MediaKind::Image,
                size: 500,
                modified_unix: 10,
                extension: "png".to_string(),
            },
            MediaEntry {
                source: EntrySource::File(PathBuf::from("a.png")),
                name: "a.png".to_string(),
                kind: MediaKind::Image,
                size: 1500,
                modified_unix: 5,
                extension: "png".to_string(),
            },
            MediaEntry {
                source: EntrySource::File(PathBuf::from("a.gif")),
                name: "a.gif".to_string(),
                kind: MediaKind::Image,
                size: 10,
                modified_unix: 20,
                extension: "GIF".to_string(),
            },
        ];

        sort_entries(&mut entries, SortKey::Name, SortOrder::Asc);
        assert_eq!(entries[0].name, "a.gif");

        sort_entries(&mut entries, SortKey::Modified, SortOrder::Asc);
        assert_eq!(entries[0].name, "a.png");

        sort_entries(&mut entries, SortKey::Size, SortOrder::Asc);
        assert_eq!(entries[0].name, "a.gif");

        sort_entries(&mut entries, SortKey::Extension, SortOrder::Asc);
        assert!(entries[0].extension.eq_ignore_ascii_case("gif"));
    }

    #[test]
    fn sort_entries_desc() {
        let mut entries = vec![ext(MediaKind::Image, "a.png"), ext(MediaKind::Image, "b.png")];
        sort_entries(&mut entries, SortKey::Name, SortOrder::Desc);
        assert_eq!(entries[0].name, "b.png");
    }

    #[test]
    fn filter_entries_works() {
        let entries = vec![
            ext(MediaKind::Image, "Vacation.jpg"),
            ext(MediaKind::Image, "work.png"),
            ext(MediaKind::Image, "vacation.txt"),
        ];
        assert_eq!(filter_entries(&entries, "   "), vec![0, 1, 2]);
        assert_eq!(filter_entries(&entries, "vacation"), vec![0, 2]);
        assert_eq!(filter_entries(&entries, " VAC "), vec![0, 2]);
    }

    #[test]
    fn format_file_size_boundaries() {
        assert_eq!(format_file_size(0), "0 B");
        assert_eq!(format_file_size(1023), "1023 B");
        assert_eq!(format_file_size(1024), "1.0 KB");
        assert_eq!(format_file_size(1536), "1.5 KB");
        assert_eq!(format_file_size(1024 * 1024), "1.00 MB");
        assert_eq!(format_file_size(1024 * 1024 * 1024), "1.00 GB");
    }

    #[test]
    fn browse_location_parent() {
        let root = BrowseLocation::Archive(PathBuf::from(r"C:\tmp\x.zip"));
        assert_eq!(
            root.parent(),
            Some(BrowseLocation::Folder(PathBuf::from(r"C:\tmp")))
        );

        let folder = BrowseLocation::Folder(PathBuf::from(r"C:\tmp\pics"));
        assert_eq!(
            folder.parent(),
            Some(BrowseLocation::Folder(PathBuf::from(r"C:\tmp")))
        );

        let alone = BrowseLocation::Folder(PathBuf::from(r"C:\"));
        assert_eq!(alone.parent(), None);
    }
}

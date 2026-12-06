//! Archive listing helpers for `ViXmodoki`.
//!
//! Provides functions to enumerate image entries inside ZIP-style archives
//! (`zip` / `cbz`) and to read individual entry bytes.

use std::fs;
use std::io::Read;
use std::path::Path;

use zip::ZipArchive;

use crate::model::{classify_extension, natural_cmp, EntrySource, MediaEntry, MediaKind};

/// Returns true when the entry name is macOS metadata that should not be
/// surfaced as user-visible media (AppleDouble files and the `__MACOSX` folder).
fn is_macos_metadata(name: &str) -> bool {
    let normalized = name.replace('\\', "/");
    if normalized.starts_with("__MACOSX/") || normalized == "__MACOSX" {
        return true;
    }
    match normalized.rsplit('/').next() {
        Some(base) if base.starts_with("._") => true,
        Some(_) => false,
        None => true,
    }
}

/// Enumerates the image entries inside the archive at `archive_path`.
///
/// Directory entries, macOS metadata entries, and non-image files are skipped.
/// Results are sorted by natural (human) name ordering.
pub fn list_archive_media(archive_path: &Path) -> Result<Vec<MediaEntry>, String> {
    let file = fs::File::open(archive_path)
        .map_err(|e| format!("Failed to open archive '{}': {}", archive_path.display(), e))?;
    let mut archive = ZipArchive::new(file)
        .map_err(|e| format!("Failed to read archive '{}': {}", archive_path.display(), e))?;

    let mut out = Vec::new();

    for i in 0..archive.len() {
        let file = match archive.by_index(i) {
            Ok(f) => f,
            Err(_) => continue,
        };

        if file.is_dir() {
            continue;
        }

        let raw_name = file.name().to_string();
        if is_macos_metadata(&raw_name) {
            continue;
        }

        let normalized = raw_name.replace('\\', "/");

        let ext = Path::new(&normalized)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("");

        let ext_lower = ext.to_ascii_lowercase();
        if !matches!(classify_extension(&ext_lower), Some(MediaKind::Image)) {
            continue;
        }

        out.push(MediaEntry {
            source: EntrySource::ArchiveEntry {
                archive: archive_path.to_path_buf(),
                inner_path: raw_name,
            },
            name: normalized,
            kind: MediaKind::Image,
            size: file.size(),
            modified_unix: 0,
            extension: ext_lower,
        });
    }

    out.sort_by(|a, b| natural_cmp(&a.name, &b.name));
    Ok(out)
}

/// Reads the raw bytes of the archive entry identified by `inner_path`.
pub fn read_archive_entry_bytes(archive_path: &Path, inner_path: &str) -> Result<Vec<u8>, String> {
    let file = fs::File::open(archive_path)
        .map_err(|e| format!("Failed to open archive '{}': {}", archive_path.display(), e))?;
    let mut archive = ZipArchive::new(file)
        .map_err(|e| format!("Failed to read archive '{}': {}", archive_path.display(), e))?;

    let mut file = archive
        .by_name(inner_path)
        .map_err(|e| format!("Entry '{}' not found: {}", inner_path, e))?;

    let mut buf = Vec::new();
    file.read_to_end(&mut buf)
        .map_err(|e| format!("Failed to read entry '{}': {}", inner_path, e))?;
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::time::{SystemTime, UNIX_EPOCH};
    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    use super::*;

    #[test]
    fn list_and_read_archive_media() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "vixmodoki_test_archive_{}_{}.zip",
            std::process::id(),
            nanos
        ));

        {
            let file = fs::File::create(&path).expect("create temp zip");
            let mut writer = ZipWriter::new(file);
            let opts = SimpleFileOptions::default();

            writer.start_file("page2.jpg", opts).unwrap();
            writer.write_all(b"AAA").unwrap();

            writer.start_file("page10.png", opts).unwrap();
            writer.write_all(b"BBBBBB").unwrap();

            writer.start_file("readme.txt", opts).unwrap();
            writer.write_all(b"note").unwrap();

            writer.start_file("__MACOSX/._page2.jpg", opts).unwrap();
            writer.write_all(b"x").unwrap();

            writer.finish().unwrap();
        }

        let media = list_archive_media(&path).expect("list archive media");
        let names: Vec<&str> = media.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["page2.jpg", "page10.png"]);
        assert!(media.iter().all(|e| e.kind == MediaKind::Image));

        let bytes = read_archive_entry_bytes(&path, "page10.png").expect("read entry");
        assert_eq!(bytes, b"BBBBBB");

        let bytes = read_archive_entry_bytes(&path, "page2.jpg").expect("read entry");
        assert_eq!(bytes, b"AAA");

        let _ = fs::remove_file(&path);
    }
}

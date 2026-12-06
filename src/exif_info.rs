//! Read-only metadata extraction for images and SVG documents.
//!
//! Provides [`extract_metadata`], which returns the upright pixel dimensions
//! of a raster image or SVG plus an ordered list of EXIF metadata fields.

use std::io::{BufReader, Cursor};

use crate::archive::read_archive_entry_bytes;
use crate::model::{EntrySource, MediaEntry, MediaKind};

/// Extracted metadata for a single image entry.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImageMetadata {
    /// `(width, height)` in pixels, swapped for upright display when EXIF
    /// orientation indicates a 90°/270° rotation.
    pub dimensions: Option<(u32, u32)>,
    /// Ordered `(label, value)` pairs of EXIF fields, Japanese labels first.
    pub exif_fields: Vec<(String, String)>,
}

const MAX_EXIF_VALUE_LEN: usize = 120;

fn raster_dimensions_from_file(path: &std::path::Path) -> Option<(u32, u32)> {
    image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()
}

fn raster_dimensions_from_bytes(bytes: &[u8]) -> Option<(u32, u32)> {
    image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()
}

fn exif_from_file(path: &std::path::Path) -> Option<exif::Exif> {
    let file = std::fs::File::open(path).ok()?;
    let mut reader = BufReader::new(file);
    exif::Reader::new().read_from_container(&mut reader).ok()
}

fn exif_from_bytes(bytes: &[u8]) -> Option<exif::Exif> {
    exif::Reader::new()
        .read_from_container(&mut Cursor::new(bytes))
        .ok()
}

fn truncate_value(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.chars().count() <= MAX_EXIF_VALUE_LEN {
        return trimmed.to_string();
    }
    let mut out: String = trimmed.chars().take(MAX_EXIF_VALUE_LEN).collect();
    out.push_str("...");
    out
}

fn tag_value_string(exif_data: &exif::Exif, tag: exif::Tag) -> Option<String> {
    exif_data
        .get_field(tag, exif::In::PRIMARY)
        .map(|f| truncate_value(&f.display_value().with_unit(exif_data).to_string()))
}

fn orientation_value(exif_data: &exif::Exif) -> Option<u32> {
    exif_data
        .get_field(exif::Tag::Orientation, exif::In::PRIMARY)
        .and_then(|f| f.value.get_uint(0))
}

fn format_exif_fields(exif_data: &exif::Exif) -> Vec<(String, String)> {
    const PRIORITY_TAGS: [(exif::Tag, &str); 11] = [
        (exif::Tag::DateTimeOriginal, "撮影日時"),
        (exif::Tag::Make, "メーカー"),
        (exif::Tag::Model, "カメラ"),
        (exif::Tag::LensModel, "レンズ"),
        (exif::Tag::ExposureTime, "シャッター速度"),
        (exif::Tag::FNumber, "絞り (F値)"),
        (exif::Tag::PhotographicSensitivity, "ISO 感度"),
        (exif::Tag::FocalLength, "焦点距離"),
        (exif::Tag::Orientation, "向き"),
        (exif::Tag::ColorSpace, "色空間"),
        (exif::Tag::Software, "ソフトウェア"),
    ];

    const NOISY_TAGS: [exif::Tag; 2] = [exif::Tag::MakerNote, exif::Tag::UserComment];

    let mut fields: Vec<(String, String)> = Vec::new();
    let mut emitted_tags: Vec<exif::Tag> = Vec::new();

    for (tag, label) in PRIORITY_TAGS {
        if let Some(value) = tag_value_string(exif_data, tag) {
            fields.push((label.to_string(), value));
            emitted_tags.push(tag);
        }
    }

    let mut rest: Vec<(String, String)> = exif_data
        .fields()
        .filter(|f| f.ifd_num == exif::In::PRIMARY)
        .filter(|f| !NOISY_TAGS.contains(&f.tag))
        .filter(|f| !emitted_tags.contains(&f.tag))
        .filter_map(|f| {
            let tag_name = format!("{}", f.tag);
            if tag_name.contains("PrintImageMatching") {
                return None;
            }
            let value = truncate_value(&f.display_value().with_unit(exif_data).to_string());
            Some((tag_name, value))
        })
        .collect();

    rest.sort_by(|a, b| a.0.cmp(&b.0));
    fields.extend(rest);
    fields
}

fn svg_metadata_from_bytes(bytes: &[u8]) -> ImageMetadata {
    match resvg::usvg::Tree::from_data(bytes, &resvg::usvg::Options::default()) {
        Ok(tree) => {
            let size = tree.size();
            let w = size.width().round().max(1.0) as u32;
            let h = size.height().round().max(1.0) as u32;
            ImageMetadata {
                dimensions: Some((w, h)),
                exif_fields: Vec::new(),
            }
        }
        Err(_) => ImageMetadata::default(),
    }
}

fn raster_metadata(entry: &MediaEntry) -> ImageMetadata {
    let (dimensions, exif_opt) = match &entry.source {
        EntrySource::File(path) => (raster_dimensions_from_file(path), exif_from_file(path)),
        EntrySource::ArchiveEntry {
            archive,
            inner_path,
        } => match read_archive_entry_bytes(archive, inner_path) {
            Ok(bytes) => (raster_dimensions_from_bytes(&bytes), exif_from_bytes(&bytes)),
            Err(_) => (None, None),
        },
    };

    let orientation = exif_opt.as_ref().and_then(orientation_value).unwrap_or(1);
    let dimensions = if matches!(orientation, 5..=8) {
        dimensions.map(|(w, h)| (h, w))
    } else {
        dimensions
    };

    let exif_fields = exif_opt
        .as_ref()
        .map(format_exif_fields)
        .unwrap_or_default();

    ImageMetadata {
        dimensions,
        exif_fields,
    }
}

/// Extracts [`ImageMetadata`] for a media entry.
///
/// Non-image entries yield empty metadata. Read/parse failures are ignored.
pub fn extract_metadata(entry: &MediaEntry) -> ImageMetadata {
    if entry.kind != MediaKind::Image {
        return ImageMetadata::default();
    }

    if entry.extension.eq_ignore_ascii_case("svg") {
        return match &entry.source {
            EntrySource::File(path) => std::fs::read(path)
                .map(|bytes| svg_metadata_from_bytes(&bytes))
                .unwrap_or_default(),
            EntrySource::ArchiveEntry {
                archive,
                inner_path,
            } => read_archive_entry_bytes(archive, inner_path)
                .map(|bytes| svg_metadata_from_bytes(&bytes))
                .unwrap_or_default(),
        };
    }

    raster_metadata(entry)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn tmp_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("vixmodoki_exif_test_{}_{}", std::process::id(), name))
    }

    #[test]
    fn extract_metadata_reads_png_dimensions() {
        let path = tmp_path("sample.png");
        let image = image::RgbImage::new(16, 10);
        image.save(&path).expect("failed to write temporary PNG");

        let entry = MediaEntry {
            source: EntrySource::File(path.clone()),
            name: "sample.png".to_string(),
            kind: MediaKind::Image,
            size: 0,
            modified_unix: 0,
            extension: "png".to_string(),
        };

        let meta = extract_metadata(&entry);
        assert_eq!(meta.dimensions, Some((16, 10)));
        assert!(meta.exif_fields.is_empty());

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn extract_metadata_reads_svg_dimensions() {
        let path = tmp_path("sample.svg");
        std::fs::write(
            &path,
            br#"<svg xmlns="http://www.w3.org/2000/svg" width="320" height="240"></svg>"#,
        )
        .expect("failed to write temporary SVG");

        let entry = MediaEntry {
            source: EntrySource::File(path.clone()),
            name: "sample.svg".to_string(),
            kind: MediaKind::Image,
            size: 0,
            modified_unix: 0,
            extension: "svg".to_string(),
        };

        let meta = extract_metadata(&entry);
        assert_eq!(meta.dimensions, Some((320, 240)));

        let _ = std::fs::remove_file(&path);
    }
}

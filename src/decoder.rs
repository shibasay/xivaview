//! Thumbnail decoding helpers for `XiVaView`.
//!
//! This module turns raw media bytes (files on disk, or entries inside an
//! archive) into compact `RgbaImageData` thumbnails that can be cached on
//! disk, and provides a small binary container format for that cache.

use image::ImageEncoder;

use crate::model::{EntrySource, MediaEntry, MediaKind};

/// A decoded image in straight (unpremultiplied) RGBA8 format.
///
/// Invariant: `rgba.len() == (width * height * 4) as usize`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RgbaImageData {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Straight RGBA8 pixels, row-major (`width * height` pixels).
    pub rgba: Vec<u8>,
}

/// Computes the dimensions of a thumbnail that fits inside a `max_dim` box.
///
/// No upscaling is performed: if the source already fits, its dimensions are
/// returned unchanged. Otherwise the image is scaled proportionally so that
/// `max(out_w, out_h) == max_dim`, with both results clamped to at least `1`.
pub fn fit_dimensions(src_w: u32, src_h: u32, max_dim: u32) -> (u32, u32) {
    let src_w = src_w.max(1);
    let src_h = src_h.max(1);
    let max_dim = max_dim.max(1);

    if src_w <= max_dim && src_h <= max_dim {
        return (src_w, src_h);
    }

    let long_side = src_w.max(src_h);
    let out_w = (((src_w as u128) * (max_dim as u128)) / (long_side as u128)).max(1) as u32;
    let out_h = (((src_h as u128) * (max_dim as u128)) / (long_side as u128)).max(1) as u32;

    (out_w.max(1), out_h.max(1))
}

/// Reads the EXIF orientation tag from raw media bytes.
///
/// Returns a value in `1..=8` when present and valid, otherwise `1`.
pub fn read_exif_orientation(bytes: &[u8]) -> u32 {
    let Ok(reader) = exif::Reader::new().read_from_container(&mut std::io::Cursor::new(bytes))
    else {
        return 1;
    };

    if let Some(field) = reader.get_field(exif::Tag::Orientation, exif::In::PRIMARY) {
        if let Some(v) = field.value.get_uint(0) {
            if (1..=8).contains(&v) {
                return v;
            }
        }
    }

    1
}

/// Applies an EXIF orientation value (`1..=8`) to a decoded image.
pub fn apply_exif_orientation(img: image::DynamicImage, orientation: u32) -> image::DynamicImage {
    match orientation {
        2 => img.fliph(),
        3 => img.rotate180(),
        4 => img.flipv(),
        5 => img.rotate90().fliph(),
        6 => img.rotate90(),
        7 => img.rotate270().fliph(),
        8 => img.rotate270(),
        _ => img,
    }
}

/// Resizes raw RGBA8 pixels down to fit inside a `max_dim` box.
pub fn resize_rgba_fast(src: RgbaImageData, max_dim: u32) -> Result<RgbaImageData, String> {
    if src.width == 0 || src.height == 0 {
        return Err("cannot resize an image with a zero dimension".to_string());
    }
    if src.rgba.len() != (src.width as usize) * (src.height as usize) * 4 {
        return Err(format!(
            "buffer length mismatch: got {} bytes, expected {}",
            src.rgba.len(),
            (src.width as usize) * (src.height as usize) * 4
        ));
    }

    let (dst_w, dst_h) = fit_dimensions(src.width, src.height, max_dim);

    if (dst_w, dst_h) == (src.width, src.height) {
        return Ok(src);
    }

    let src_img = fast_image_resize::images::Image::from_vec_u8(
        src.width,
        src.height,
        src.rgba,
        fast_image_resize::PixelType::U8x4,
    )
    .map_err(|e| format!("fast_image_resize src error: {}", e))?;

    let mut dst_img =
        fast_image_resize::images::Image::new(dst_w, dst_h, fast_image_resize::PixelType::U8x4);

    thread_local! {
        static RESIZER: std::cell::RefCell<fast_image_resize::Resizer> =
            std::cell::RefCell::new(fast_image_resize::Resizer::new());
    }

    let opts = fast_image_resize::ResizeOptions::new().resize_alg(
        fast_image_resize::ResizeAlg::Convolution(fast_image_resize::FilterType::CatmullRom),
    );
    RESIZER
        .with(|resizer| resizer.borrow_mut().resize(&src_img, &mut dst_img, &opts))
        .map_err(|e| format!("fast_image_resize failed: {}", e))?;

    Ok(RgbaImageData {
        width: dst_w,
        height: dst_h,
        rgba: dst_img.into_vec(),
    })
}

/// Renders an SVG document into an RGBA8 thumbnail.
pub fn decode_svg_thumbnail(bytes: &[u8], max_dim: u32) -> Result<RgbaImageData, String> {
    let tree = resvg::usvg::Tree::from_data(bytes, &resvg::usvg::Options::default())
        .map_err(|e| format!("failed to parse SVG: {}", e))?;

    let size = tree.size();
    let src_w = size.width().ceil().max(1.0) as u32;
    let src_h = size.height().ceil().max(1.0) as u32;
    let (dst_w, dst_h) = fit_dimensions(src_w, src_h, max_dim);

    let mut pixmap = resvg::tiny_skia::Pixmap::new(dst_w, dst_h)
        .ok_or_else(|| "failed to allocate pixmap".to_string())?;

    let sx = dst_w as f32 / size.width().max(1.0);
    let sy = dst_h as f32 / size.height().max(1.0);

    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(sx, sy),
        &mut pixmap.as_mut(),
    );

    // `tiny_skia` produces premultiplied alpha; convert to straight alpha.
    let mut straight: Vec<u8> = pixmap.data().to_vec();
    for px in straight.chunks_exact_mut(4) {
        let a = px[3];
        if a == 0 {
            px[0] = 0;
            px[1] = 0;
            px[2] = 0;
        } else if a != 255 {
            px[0] = ((px[0] as u16 * 255 + (a as u16 / 2)) / a as u16).min(255) as u8;
            px[1] = ((px[1] as u16 * 255 + (a as u16 / 2)) / a as u16).min(255) as u8;
            px[2] = ((px[2] as u16 * 255 + (a as u16 / 2)) / a as u16).min(255) as u8;
        }
    }

    Ok(RgbaImageData {
        width: dst_w,
        height: dst_h,
        rgba: straight,
    })
}

/// Decodes raster/SVG bytes into an RGBA8 thumbnail, honoring EXIF orientation.
pub fn decode_raster_thumbnail_from_bytes(
    bytes: &[u8],
    ext: &str,
    max_dim: u32,
) -> Result<RgbaImageData, String> {
    if ext.eq_ignore_ascii_case("svg") {
        return decode_svg_thumbnail(bytes, max_dim);
    }

    let orientation = read_exif_orientation(bytes);

    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| format!("failed to detect image format: {}", e))?;
    reader.no_limits();
    let img = reader
        .decode()
        .map_err(|e| format!("failed to decode image: {}", e))?;

    let img = apply_exif_orientation(img, orientation);

    let rgba_img = img.to_rgba8();
    let data = RgbaImageData {
        width: rgba_img.width(),
        height: rgba_img.height(),
        rgba: rgba_img.into_raw(),
    };

    resize_rgba_fast(data, max_dim)
}

/// Orchestrates hybrid thumbnail generation for a [`MediaEntry`].
pub fn generate_thumbnail(entry: &MediaEntry, max_dim: u32) -> Result<RgbaImageData, String> {
    match &entry.source {
        EntrySource::File(path) => match entry.kind {
            MediaKind::Video => crate::win_shell::extract_shell_thumbnail(path, max_dim),
            MediaKind::Image => {
                if entry.extension.eq_ignore_ascii_case("svg") {
                    let bytes = std::fs::read(path)
                        .map_err(|e| format!("failed to read SVG '{}': {}", path.display(), e))?;
                    return decode_svg_thumbnail(&bytes, max_dim);
                }

                if let Ok(img) = crate::win_shell::extract_shell_thumbnail(path, max_dim) {
                    return Ok(img);
                }

                let bytes = std::fs::read(path)
                    .map_err(|e| format!("failed to read '{}': {}", path.display(), e))?;
                if let Ok(img) =
                    decode_raster_thumbnail_from_bytes(&bytes, &entry.extension, max_dim)
                {
                    return Ok(img);
                }

                crate::win_shell::decode_wic_from_file(path, max_dim)
            }
            MediaKind::Archive => Err("archive thumbnails are rendered as badges".to_string()),
        },
        EntrySource::ArchiveEntry {
            archive,
            inner_path,
        } => {
            let bytes = crate::archive::read_archive_entry_bytes(archive, inner_path)?;
            if let Ok(img) = decode_raster_thumbnail_from_bytes(&bytes, &entry.extension, max_dim) {
                return Ok(img);
            }
            crate::win_shell::decode_wic_from_bytes(&bytes, max_dim)
        }
    }
}

/// Encodes an [`RgbaImageData`] into a compact byte blob for on-disk caching.
///
/// The first byte is a format tag: `0` for JPEG (opaque thumbnails), `1` for
/// PNG (thumbnails containing transparency).
pub fn encode_cached_thumb(img: &RgbaImageData) -> Result<Vec<u8>, String> {
    if img.width == 0 || img.height == 0 {
        return Err("cannot encode an image with a zero dimension".to_string());
    }
    if img.rgba.len() != (img.width as usize) * (img.height as usize) * 4 {
        return Err(format!(
            "buffer length mismatch: got {} bytes, expected {}",
            img.rgba.len(),
            (img.width as usize) * (img.height as usize) * 4
        ));
    }

    let mut out: Vec<u8> = Vec::from([0u8]);

    let has_transparency = img.rgba.chunks_exact(4).any(|px| px[3] != 255);

    if has_transparency {
        out[0] = 1;
        let encoder = image::codecs::png::PngEncoder::new(&mut out);
        encoder
            .write_image(
                &img.rgba,
                img.width,
                img.height,
                image::ExtendedColorType::Rgba8,
            )
            .map_err(|e| format!("failed to encode PNG thumbnail: {}", e))?;
    } else {
        let mut rgb: Vec<u8> = Vec::with_capacity((img.rgba.len() / 4) * 3);
        for px in img.rgba.chunks_exact(4) {
            rgb.push(px[0]);
            rgb.push(px[1]);
            rgb.push(px[2]);
        }

        let mut jpeg: Vec<u8> = Vec::new();
        let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 82);
        encoder
            .encode(&rgb, img.width, img.height, image::ExtendedColorType::Rgb8)
            .map_err(|e| format!("failed to encode JPEG thumbnail: {}", e))?;

        out.extend_from_slice(&jpeg);
    }

    Ok(out)
}

/// Decodes a blob produced by [`encode_cached_thumb`] back into [`RgbaImageData`].
pub fn decode_cached_thumb(blob: &[u8]) -> Result<RgbaImageData, String> {
    let (tag, payload) = blob
        .split_first()
        .ok_or_else(|| "cached thumbnail blob is empty".to_string())?;

    let format = match tag {
        0 => image::ImageFormat::Jpeg,
        1 => image::ImageFormat::Png,
        other => return Err(format!("unknown cached thumbnail format tag: {}", other)),
    };

    let dyn_img = image::load_from_memory_with_format(payload, format)
        .map_err(|e| format!("failed to decode cached thumbnail: {}", e))?;

    let rgba_img = dyn_img.to_rgba8();

    Ok(RgbaImageData {
        width: rgba_img.width(),
        height: rgba_img.height(),
        rgba: rgba_img.into_raw(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_dimensions_downscales_landscape() {
        assert_eq!(fit_dimensions(4000, 2000, 256), (256, 128));
    }

    #[test]
    fn fit_dimensions_downscales_portrait() {
        assert_eq!(fit_dimensions(1000, 3000, 256), (85, 256));
    }

    #[test]
    fn fit_dimensions_never_upscales() {
        assert_eq!(fit_dimensions(100, 50, 256), (100, 50));
    }

    #[test]
    fn resize_rgba_fast_downscales() {
        let src = RgbaImageData {
            width: 512,
            height: 256,
            rgba: vec![128u8; (512usize) * (256usize) * 4],
        };

        let out = resize_rgba_fast(src, 128).expect("resize failed");
        assert_eq!(out.width, 128);
        assert_eq!(out.height, 64);
        assert_eq!(out.rgba.len(), 128 * 64 * 4);
    }

    #[test]
    fn decode_svg_thumbnail_renders() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100"><rect width="200" height="100" fill="#ff0000"/></svg>"##;

        let img = decode_svg_thumbnail(svg, 64).expect("svg decode failed");
        assert_eq!(img.width, 64);
        assert_eq!(img.height, 32);

        let px = img.rgba.chunks_exact(4).next().expect("no pixels");
        assert!(px[0] > 128, "expected a red-ish pixel, got {:?}", px);
        assert!(px[1] < 128, "expected a red-ish pixel, got {:?}", px);
        assert!(px[2] < 128, "expected a red-ish pixel, got {:?}", px);
    }

    #[test]
    fn cache_round_trip_opaque() {
        let img = RgbaImageData {
            width: 3,
            height: 2,
            rgba: vec![
                10, 20, 30, 255, 40, 50, 60, 255, 70, 80, 90, 255, 100, 110, 120, 255, 130, 140,
                150, 255, 160, 170, 180, 255,
            ],
        };

        let blob = encode_cached_thumb(&img).expect("encode failed");
        assert_eq!(blob[0], 0, "expected JPEG tag for opaque image");

        let decoded = decode_cached_thumb(&blob).expect("decode failed");
        assert_eq!(decoded.width, img.width);
        assert_eq!(decoded.height, img.height);
        assert_eq!(decoded.rgba.len(), img.rgba.len());
        assert!(decoded.rgba.chunks_exact(4).all(|px| px[3] == 255));
    }

    #[test]
    fn cache_round_trip_transparent() {
        let img = RgbaImageData {
            width: 2,
            height: 2,
            rgba: vec![
                0, 0, 0, 128, 255, 255, 255, 128, 12, 34, 56, 255, 200, 100, 40, 64,
            ],
        };

        let blob = encode_cached_thumb(&img).expect("encode failed");
        assert_eq!(blob[0], 1, "expected PNG tag for transparent image");

        let decoded = decode_cached_thumb(&blob).expect("decode failed");
        assert_eq!(decoded.width, img.width);
        assert_eq!(decoded.height, img.height);
        assert_eq!(decoded.rgba, img.rgba);
    }
}


/// Upper bound applied to the longest edge when decoding full-resolution images.
pub const FULL_IMAGE_MAX_EDGE: u32 = 8192;

/// Upper bound applied to the longest edge when decoding full-resolution SVGs.
pub const SVG_FULL_MAX_EDGE: u32 = 2048;

/// Maximum number of GIF frames decoded into memory.
const MAX_GIF_FRAMES: usize = 300;

/// A single decoded frame of an animated image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnimatedFrame {
    pub image: RgbaImageData,
    pub delay_ms: u32,
}

/// Full-resolution decoded media (either a static frame or animated frames).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodedMedia {
    Static(RgbaImageData),
    Animated(Vec<AnimatedFrame>),
}

/// Decodes full-resolution image/GIF bytes into [`DecodedMedia`].
pub fn decode_full_from_bytes(
    bytes: &[u8],
    ext: &str,
    max_edge: u32,
) -> Result<DecodedMedia, String> {
    if ext.eq_ignore_ascii_case("svg") {
        return decode_svg_thumbnail(bytes, max_edge.min(SVG_FULL_MAX_EDGE))
            .map(DecodedMedia::Static);
    }

    if ext.eq_ignore_ascii_case("gif") {
        use image::AnimationDecoder;

        let decoder = image::codecs::gif::GifDecoder::new(std::io::Cursor::new(bytes))
            .map_err(|e| format!("failed to create GIF decoder: {}", e))?;

        let mut frames: Vec<AnimatedFrame> = Vec::new();

        for frame_res in decoder.into_frames() {
            let frame = frame_res.map_err(|e| format!("failed to decode GIF frame: {}", e))?;

            let (numer, denom) = frame.delay().numer_denom_ms();
            let raw_ms = if denom == 0 { 100 } else { numer / denom };
            let delay_ms = if raw_ms == 0 { 100 } else { raw_ms.max(20) };

            let rgba_img = frame.into_buffer();
            let data = RgbaImageData {
                width: rgba_img.width(),
                height: rgba_img.height(),
                rgba: rgba_img.into_raw(),
            };

            let resized = resize_rgba_fast(data, max_edge)?;
            frames.push(AnimatedFrame {
                image: resized,
                delay_ms,
            });

            if frames.len() >= MAX_GIF_FRAMES {
                break;
            }
        }

        if frames.is_empty() {
            return Err("GIF contained no frames".to_string());
        }

        if frames.len() == 1 {
            return Ok(DecodedMedia::Static(frames.remove(0).image));
        }

        return Ok(DecodedMedia::Animated(frames));
    }

    let orientation = read_exif_orientation(bytes);

    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| format!("failed to detect image format: {}", e))?;
    reader.no_limits();
    let img = reader
        .decode()
        .map_err(|e| format!("failed to decode image: {}", e))?;

    let img = apply_exif_orientation(img, orientation);

    let rgba_img = img.to_rgba8();
    let data = RgbaImageData {
        width: rgba_img.width(),
        height: rgba_img.height(),
        rgba: rgba_img.into_raw(),
    };

    let resized = resize_rgba_fast(data, max_edge)?;
    Ok(DecodedMedia::Static(resized))
}

/// Decodes full-resolution media for a [`MediaEntry`], falling back to WIC
/// when pure-Rust decoders cannot handle the payload (e.g. HEIC / AVIF).
pub fn decode_full_media(entry: &MediaEntry) -> Result<DecodedMedia, String> {
    match &entry.source {
        EntrySource::File(path) => {
            let bytes = std::fs::read(path)
                .map_err(|e| format!("failed to read '{}': {}", path.display(), e))?;

            match decode_full_from_bytes(&bytes, &entry.extension, FULL_IMAGE_MAX_EDGE) {
                Ok(media) => Ok(media),
                Err(rust_err) => crate::win_shell::decode_wic_from_file(path, FULL_IMAGE_MAX_EDGE)
                    .map(DecodedMedia::Static)
                    .map_err(|wic_err| format!("{}; WIC fallback: {}", rust_err, wic_err)),
            }
        }
        EntrySource::ArchiveEntry {
            archive,
            inner_path,
        } => {
            let bytes = crate::archive::read_archive_entry_bytes(archive, inner_path)?;

            match decode_full_from_bytes(&bytes, &entry.extension, FULL_IMAGE_MAX_EDGE) {
                Ok(media) => Ok(media),
                Err(rust_err) => {
                    crate::win_shell::decode_wic_from_bytes(&bytes, FULL_IMAGE_MAX_EDGE)
                        .map(DecodedMedia::Static)
                        .map_err(|wic_err| format!("{}; WIC fallback: {}", rust_err, wic_err))
                }
            }
        }
    }
}

#[cfg(test)]
mod full_decode_tests {
    use super::*;
    use image::codecs::gif::{GifEncoder, Repeat};
    use image::{Delay, Frame, ImageBuffer, Rgba};

    #[test]
    fn decode_full_from_bytes_static_png() {
        let rgba: Vec<u8> = vec![
            10, 20, 30, 255, 40, 50, 60, 255, 70, 80, 90, 255, 100, 110, 120, 255,
        ];

        let mut png_bytes: Vec<u8> = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png_bytes)
            .write_image(&rgba, 2, 2, image::ExtendedColorType::Rgba8)
            .expect("PNG encode failed");

        let media = decode_full_from_bytes(&png_bytes, "png", 8192).expect("full decode failed");

        match media {
            DecodedMedia::Static(img) => {
                assert_eq!(img.width, 2);
                assert_eq!(img.height, 2);
                assert_eq!(img.rgba, rgba);
            }
            DecodedMedia::Animated(_) => panic!("expected a static PNG decode result"),
        }
    }

    #[test]
    fn decode_full_from_bytes_animated_gif() {
        let mut buf: Vec<u8> = Vec::new();

        let frames = vec![
            Frame::from_parts(
                ImageBuffer::<Rgba<u8>, Vec<u8>>::from_raw(2, 2, vec![255, 0, 0, 255].repeat(4))
                    .unwrap(),
                0,
                0,
                Delay::from_numer_denom_ms(120, 1),
            ),
            Frame::from_parts(
                ImageBuffer::<Rgba<u8>, Vec<u8>>::from_raw(2, 2, vec![0, 255, 0, 255].repeat(4))
                    .unwrap(),
                0,
                0,
                Delay::from_numer_denom_ms(120, 1),
            ),
        ];

        {
            let mut encoder = GifEncoder::new(&mut buf);
            encoder.set_repeat(Repeat::Infinite).unwrap();
            encoder.encode_frames(frames).expect("GIF encode failed");
        }

        let media = decode_full_from_bytes(&buf, "gif", 8192).expect("full GIF decode failed");

        match media {
            DecodedMedia::Animated(frames) => {
                assert_eq!(frames.len(), 2);
                assert!(frames.iter().all(|f| f.delay_ms >= 20));
                assert!(frames
                    .iter()
                    .all(|f| f.image.width == 2 && f.image.height == 2));
                assert!(frames.iter().all(|f| f.image.rgba.len() == 16));
            }
            DecodedMedia::Static(_) => panic!("expected an animated GIF decode result"),
        }
    }
}

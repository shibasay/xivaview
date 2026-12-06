//! Japanese font registration for `ViXmodoki`.
//!
//! egui ships only ASCII/Latin fonts, so CJK glyphs would render as boxes by
//! default. This module registers one of the Windows system Japanese fonts as
//! the fallback for proportional and monospace text, without requiring a bundled
//! font file.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use egui::Context;
use egui::FontData;
use egui::FontDefinitions;
use egui::FontFamily;

/// Name under which the registered Japanese font is exposed to egui.
pub const JP_FONT_FAMILY: &str = "jp_system";

/// Returns the first readable candidate Windows Japanese font, in priority order.
///
/// Returns `None` when no candidate exists or every candidate failed to read.
pub fn first_available_japanese_font() -> Option<Vec<u8>> {
    const CANDIDATES: &[&str] = &[
        r"C:\Windows\Fonts\YuGothM.ttc",
        r"C:\Windows\Fonts\YuGothR.ttc",
        r"C:\Windows\Fonts\meiryo.ttc",
        r"C:\Windows\Fonts\msgothic.ttc",
    ];

    CANDIDATES
        .iter()
        .map(PathBuf::from)
        .find_map(|path| match fs::read(&path) {
            Ok(bytes) => Some(bytes),
            Err(err) => {
                log::debug!("ViXmodoki: could not read font {:?}: {err}", path);
                None
            }
        })
}

/// Registers a Japanese system font with egui's font atlas.
///
/// If no Windows Japanese font can be found or read, a warning is logged and
/// egui's fonts are left untouched; this function never panics.
pub fn configure_japanese_fonts(ctx: &Context) {
    let Some(bytes) = first_available_japanese_font() else {
        log::warn!("ViXmodoki: no Japanese system font found; CJK glyphs may render as boxes");
        return;
    };

    let mut fonts = FontDefinitions::default();

    fonts.font_data.insert(
        JP_FONT_FAMILY.to_owned(),
        Arc::new(FontData::from_owned(bytes)),
    );

    let proportional = fonts
        .families
        .entry(FontFamily::Proportional)
        .or_default();
    proportional.insert(0, JP_FONT_FAMILY.to_owned());

    fonts
        .families
        .entry(FontFamily::Monospace)
        .or_default()
        .push(JP_FONT_FAMILY.to_owned());

    ctx.set_fonts(fonts);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_available_japanese_font_never_panics() {
        // On machines without Windows fonts this simply returns None.
        let _ = first_available_japanese_font();
    }

    #[test]
    fn jp_font_family_is_non_empty() {
        assert!(!JP_FONT_FAMILY.is_empty());
    }
}

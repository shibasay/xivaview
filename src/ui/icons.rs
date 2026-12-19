//! Crisp monochrome vector icons for `XiVaView`.
//!
//! Icons are defined as lightweight 24×24 Lucide-style stroke SVGs in pure white,
//! rasterized once via `resvg` into GPU textures, and cached inside `egui::Context`.
//! Rendering with `.tint(color)` adapts every icon seamlessly to inactive, hovered,
//! active/toggled, and disabled monochrome states.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use egui::{Color32, CornerRadius, Image, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2};

/// Rasterization size in physical pixels (oversampled for crisp HiDPI rendering).
const ICON_RASTER_PX: u32 = 64;

/// Default logical size for toolbar icon-only buttons.
pub const TOOLBAR_ICON_SIZE: f32 = 24.0;
/// Default logical size for inline icon+text buttons.
pub const INLINE_ICON_SIZE: f32 = 20.0;
/// Default logical box size for square-ish toolbar icon buttons.
pub const TOOLBAR_BTN_SIZE: Vec2 = Vec2::new(40.0, 36.0);

/// Every monochrome icon used across the `XiVaView` UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Icon {
    ArrowLeft,
    ArrowRight,
    ArrowUp,
    ChevronLeft,
    ChevronRight,
    Refresh,
    Star,
    StarFilled,
    SortAsc,
    SortDesc,
    Search,
    X,
    Copy,
    Scissors,
    ClipboardPaste,
    Trash,
    Grid,
    PanelList,
    PanelRight,
    Settings,
    HelpCircle,
    ZoomIn,
    ZoomOut,
    FitScreen,
    ActualSize,
    RotateCw,
    Info,
    Maximize,
    Minimize,
    ExternalLink,
    Play,
    Archive,
    FolderOpen,
    Rename,
    FolderMove,
    FolderCopy,
}

impl Icon {
    /// All icon variants (used by unit tests to verify every SVG parses cleanly).
    #[cfg(test)]
    pub const ALL: &'static [Icon] = &[
        Icon::ArrowLeft,
        Icon::ArrowRight,
        Icon::ArrowUp,
        Icon::ChevronLeft,
        Icon::ChevronRight,
        Icon::Refresh,
        Icon::Star,
        Icon::StarFilled,
        Icon::SortAsc,
        Icon::SortDesc,
        Icon::Search,
        Icon::X,
        Icon::Copy,
        Icon::Scissors,
        Icon::ClipboardPaste,
        Icon::Trash,
        Icon::Grid,
        Icon::PanelList,
        Icon::PanelRight,
        Icon::Settings,
        Icon::HelpCircle,
        Icon::ZoomIn,
        Icon::ZoomOut,
        Icon::FitScreen,
        Icon::ActualSize,
        Icon::RotateCw,
        Icon::Info,
        Icon::Maximize,
        Icon::Minimize,
        Icon::ExternalLink,
        Icon::Play,
        Icon::Archive,
        Icon::FolderOpen,
        Icon::Rename,
        Icon::FolderMove,
        Icon::FolderCopy,
    ];

    /// Inner SVG elements placed inside a standard 24×24 white stroke canvas.
    fn svg_body(self) -> &'static str {
        match self {
            Icon::ArrowLeft => {
                r#"<path d="M19 12H5"/><path d="m12 19-7-7 7-7"/>"#
            }
            Icon::ArrowRight => {
                r#"<path d="M5 12h14"/><path d="m12 5 7 7-7 7"/>"#
            }
            Icon::ArrowUp => {
                r#"<path d="M12 19V5"/><path d="m5 12 7-7 7 7"/>"#
            }
            Icon::ChevronLeft => {
                r#"<path d="m15 18-6-6 6-6"/>"#
            }
            Icon::ChevronRight => {
                r#"<path d="m9 18 6-6-6-6"/>"#
            }
            Icon::Refresh => {
                r#"<path d="M21 12a9 9 0 1 1-2.64-6.36"/><path d="M21 3v6h-6"/>"#
            }
            Icon::Star => {
                r#"<polygon points="12 2 15.09 8.26 22 9.27 17 14.14 18.18 21.02 12 17.77 5.82 21.02 7 14.14 2 9.27 8.91 8.26 12 2"/>"#
            }
            Icon::StarFilled => {
                r#"<polygon points="12 2 15.09 8.26 22 9.27 17 14.14 18.18 21.02 12 17.77 5.82 21.02 7 14.14 2 9.27 8.91 8.26 12 2" fill="white"/>"#
            }
            Icon::SortAsc => {
                r#"<path d="m3 8 4-4 4 4"/><path d="M7 4v16"/><path d="M11 12h4"/><path d="M11 16h7"/><path d="M11 20h10"/>"#
            }
            Icon::SortDesc => {
                r#"<path d="m3 16 4 4 4-4"/><path d="M7 20V4"/><path d="M11 4h10"/><path d="M11 8h7"/><path d="M11 12h4"/>"#
            }
            Icon::Search => {
                r#"<circle cx="11" cy="11" r="7"/><path d="m20 20-3.5-3.5"/>"#
            }
            Icon::X => {
                r#"<path d="M18 6 6 18"/><path d="m6 6 12 12"/>"#
            }
            Icon::Copy => {
                r#"<rect x="9" y="9" width="12" height="12" rx="2"/><path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1"/>"#
            }
            Icon::Scissors => {
                r#"<circle cx="6" cy="6" r="3"/><circle cx="6" cy="18" r="3"/><path d="M20 4 8.12 15.88"/><path d="M14.47 14.48 20 20"/><path d="M8.12 8.12 12 12"/>"#
            }
            Icon::ClipboardPaste => {
                r#"<path d="M15 2H9a1 1 0 0 0-1 1v2a1 1 0 0 0 1 1h6a1 1 0 0 0 1-1V3a1 1 0 0 0-1-1Z"/><path d="M8 4H6a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-2"/><path d="M16 4h2a2 2 0 0 1 2 2v2"/><path d="M11 14h10"/><path d="m17 10 4 4-4 4"/>"#
            }
            Icon::Trash => {
                r#"<path d="M3 6h18"/><path d="M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2"/><path d="M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6"/><path d="M10 11v6"/><path d="M14 11v6"/>"#
            }
            Icon::Grid => {
                r#"<rect x="3" y="3" width="7" height="7" rx="1"/><rect x="14" y="3" width="7" height="7" rx="1"/><rect x="3" y="14" width="7" height="7" rx="1"/><rect x="14" y="14" width="7" height="7" rx="1"/>"#
            }
            Icon::PanelList => {
                r#"<rect x="3" y="3" width="18" height="18" rx="2"/><path d="M9 3v18"/><path d="M13 8h5"/><path d="M13 12h5"/><path d="M13 16h5"/>"#
            }
            Icon::PanelRight => {
                r#"<rect x="3" y="3" width="18" height="18" rx="2"/><path d="M15 3v18"/>"#
            }
            Icon::Settings => {
                r#"<circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 0 1-4 0v-.09a1.65 1.65 0 0 0-1-1.51 1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 0 1 0-4h.09a1.65 1.65 0 0 0 1.51-1 1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33h.08a1.65 1.65 0 0 0 1-1.51V3a2 2 0 0 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82v.08a1.65 1.65 0 0 0 1.51 1H21a2 2 0 0 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1Z"/>"#
            }
            Icon::HelpCircle => {
                r#"<circle cx="12" cy="12" r="9"/><path d="M9.09 9a3 3 0 0 1 5.83 1c0 2-3 3-3 3"/><circle cx="12" cy="17" r="0.6" fill="white"/>"#
            }
            Icon::ZoomIn => {
                r#"<circle cx="11" cy="11" r="7"/><path d="m20 20-3.5-3.5"/><path d="M11 8v6"/><path d="M8 11h6"/>"#
            }
            Icon::ZoomOut => {
                r#"<circle cx="11" cy="11" r="7"/><path d="m20 20-3.5-3.5"/><path d="M8 11h6"/>"#
            }
            Icon::FitScreen => {
                r#"<path d="M4 9V5a1 1 0 0 1 1-1h4"/><path d="M20 9V5a1 1 0 0 0-1-1h-4"/><path d="M4 15v4a1 1 0 0 0 1 1h4"/><path d="M20 15v4a1 1 0 0 1-1 1h-4"/><rect x="8" y="8" width="8" height="8" rx="1"/>"#
            }
            Icon::ActualSize => {
                r#"<path d="M5 8.5 7 7v10"/><path d="M17 8.5 19 7v10"/><circle cx="12" cy="9.5" r="0.9" fill="white"/><circle cx="12" cy="14.5" r="0.9" fill="white"/>"#
            }
            Icon::RotateCw => {
                r#"<path d="M21 12a9 9 0 1 1-3-6.7L21 8"/><path d="M21 3v5h-5"/>"#
            }
            Icon::Info => {
                r#"<circle cx="12" cy="12" r="9"/><path d="M12 16v-4"/><circle cx="12" cy="8" r="0.6" fill="white"/>"#
            }
            Icon::Maximize => {
                r#"<path d="M8 3H5a2 2 0 0 0-2 2v3"/><path d="M21 8V5a2 2 0 0 0-2-2h-3"/><path d="M3 16v3a2 2 0 0 0 2 2h3"/><path d="M16 21h3a2 2 0 0 0 2-2v-3"/>"#
            }
            Icon::Minimize => {
                r#"<path d="M8 3v3a2 2 0 0 1-2 2H3"/><path d="M21 8h-3a2 2 0 0 1-2-2V3"/><path d="M3 16h3a2 2 0 0 1 2 2v3"/><path d="M16 21v-3a2 2 0 0 1 2-2h3"/>"#
            }
            Icon::ExternalLink => {
                r#"<path d="M15 3h6v6"/><path d="M10 14 21 3"/><path d="M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6"/>"#
            }
            Icon::Play => {
                r#"<polygon points="6 4 20 12 6 20 6 4"/>"#
            }
            Icon::Archive => {
                r#"<rect x="3" y="4" width="18" height="4" rx="1"/><path d="M5 8v11a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8"/><path d="M10 13h4"/>"#
            }
            Icon::FolderOpen => {
                r#"<path d="m6 14 1.5-2.9A2 2 0 0 1 9.24 10H20a2 2 0 0 1 1.94 2.5l-1.54 6a2 2 0 0 1-1.95 1.5H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h3.9a2 2 0 0 1 1.69.9l.81 1.2a2 2 0 0 0 1.67.9H18a2 2 0 0 1 2 2v2"/>"#
            }
            Icon::Rename => {
                r#"<path d="M17 3a2.85 2.85 0 1 1 4 4L7.5 20.5 2 22l1.5-5.5Z"/><path d="m15 5 4 4"/>"#
            }
            Icon::FolderMove => {
                r#"<path d="M2 6a2 2 0 0 1 2-2h4l2 2h10a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V6Z"/><path d="M9 13h6"/><path d="m12 10 3 3-3 3"/>"#
            }
            Icon::FolderCopy => {
                r#"<path d="M2 6a2 2 0 0 1 2-2h4l2 2h10a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V6Z"/><path d="M12 10v6"/><path d="M9 13h6"/>"#
            }
        }
    }

    /// Full standalone SVG document for this icon.
    pub fn to_svg_string(self) -> String {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="white" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round">{}</svg>"#,
            self.svg_body()
        )
    }
}

/// Rasterizes an [`Icon`] into an `egui::ColorImage` of `px × px` pixels.
pub fn rasterize_icon(icon: Icon, px: u32) -> Result<egui::ColorImage, String> {
    let svg = icon.to_svg_string();
    let tree = resvg::usvg::Tree::from_data(svg.as_bytes(), &resvg::usvg::Options::default())
        .map_err(|e| format!("SVG parse failed for {:?}: {}", icon, e))?;

    let mut pixmap = resvg::tiny_skia::Pixmap::new(px, px)
        .ok_or_else(|| format!("Pixmap allocation failed for {:?}", icon))?;

    let size = tree.size();
    let sx = px as f32 / size.width().max(1.0);
    let sy = px as f32 / size.height().max(1.0);
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(sx, sy),
        &mut pixmap.as_mut(),
    );

    Ok(egui::ColorImage::from_rgba_premultiplied(
        [px as usize, px as usize],
        pixmap.data(),
    ))
}

#[derive(Default)]
struct IconTextureCache {
    textures: Mutex<HashMap<Icon, egui::TextureHandle>>,
}

/// Retrieves (or lazily rasterizes and uploads) the GPU texture for `icon`.
pub fn icon_texture(ctx: &egui::Context, icon: Icon) -> egui::TextureHandle {
    let cache_id = egui::Id::new("xivaview_monochrome_icon_cache");
    let cache: Arc<IconTextureCache> = ctx.data_mut(|d| {
        d.get_temp_mut_or_default::<Arc<IconTextureCache>>(cache_id)
            .clone()
    });

    let mut map = cache.textures.lock().expect("icon cache mutex poisoned");
    if let Some(handle) = map.get(&icon) {
        return handle.clone();
    }

    let image = rasterize_icon(icon, ICON_RASTER_PX)
        .unwrap_or_else(|_| egui::ColorImage::new([1, 1], Color32::TRANSPARENT));
    let handle = ctx.load_texture(
        format!("xivaview_icon_{:?}", icon),
        image,
        egui::TextureOptions::LINEAR,
    );
    map.insert(icon, handle.clone());
    handle
}

/// Computes monochrome `(bg_fill, border_stroke, fg_tint)` for a button state.
fn monochrome_colors(
    enabled: bool,
    active: bool,
    hovered: bool,
    pressed: bool,
    framed: bool,
) -> (Color32, Stroke, Color32) {
    if !enabled {
        let bg = if framed {
            Color32::from_gray(36)
        } else {
            Color32::TRANSPARENT
        };
        return (bg, Stroke::NONE, Color32::from_gray(88));
    }

    if active {
        let bg = if pressed {
            Color32::from_gray(82)
        } else if hovered {
            Color32::from_gray(74)
        } else {
            Color32::from_gray(62)
        };
        let stroke = Stroke::new(1.0_f32, Color32::from_gray(120));
        return (bg, stroke, Color32::WHITE);
    }

    if pressed {
        return (
            Color32::from_gray(72),
            Stroke::new(1.0_f32, Color32::from_gray(105)),
            Color32::WHITE,
        );
    }

    if hovered {
        return (
            Color32::from_gray(54),
            Stroke::new(1.0_f32, Color32::from_gray(88)),
            Color32::from_gray(246),
        );
    }

    let bg = if framed {
        Color32::from_gray(42)
    } else {
        Color32::TRANSPARENT
    };
    let stroke = if framed {
        Stroke::new(1.0_f32, Color32::from_gray(62))
    } else {
        Stroke::NONE
    };
    (bg, stroke, Color32::from_gray(205))
}

/// Renders a compact monochrome icon-only button (ideal for toolbars).
pub fn icon_button(ui: &mut Ui, icon: Icon, tooltip: &str) -> Response {
    icon_button_ex(ui, icon, true, false, TOOLBAR_BTN_SIZE, TOOLBAR_ICON_SIZE)
        .on_hover_text(tooltip)
}

/// Renders an enableable monochrome icon-only button.
pub fn icon_button_enabled(ui: &mut Ui, enabled: bool, icon: Icon, tooltip: &str) -> Response {
    icon_button_ex(ui, icon, enabled, false, TOOLBAR_BTN_SIZE, TOOLBAR_ICON_SIZE)
        .on_hover_text(tooltip)
}

/// Renders a monochrome toggleable icon-only button (active state gets a crisp pill).
pub fn icon_toggle_button(ui: &mut Ui, active: bool, icon: Icon, tooltip: &str) -> Response {
    icon_button_ex(ui, icon, true, active, TOOLBAR_BTN_SIZE, TOOLBAR_ICON_SIZE)
        .on_hover_text(tooltip)
}

/// Renders a monochrome icon-only button with explicit enabled + active state.
pub fn icon_button_state(
    ui: &mut Ui,
    enabled: bool,
    active: bool,
    icon: Icon,
    tooltip: &str,
) -> Response {
    icon_button_ex(ui, icon, enabled, active, TOOLBAR_BTN_SIZE, TOOLBAR_ICON_SIZE)
        .on_hover_text(tooltip)
}

fn icon_button_ex(
    ui: &mut Ui,
    icon: Icon,
    enabled: bool,
    active: bool,
    btn_size: Vec2,
    icon_size: f32,
) -> Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(btn_size, sense);

    if ui.is_rect_visible(rect) {
        let hovered = enabled && response.hovered();
        let pressed = enabled && response.is_pointer_button_down_on();
        let (bg, stroke, fg) = monochrome_colors(enabled, active, hovered, pressed, false);

        if bg != Color32::TRANSPARENT {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(5), bg);
        }
        if stroke != Stroke::NONE {
            ui.painter()
                .rect_stroke(rect, CornerRadius::same(5), stroke, StrokeKind::Inside);
        }

        let tex = icon_texture(ui.ctx(), icon);
        let icon_rect = Rect::from_center_size(rect.center(), Vec2::splat(icon_size));
        Image::new(&tex).tint(fg).paint_at(ui, icon_rect);
    }

    response
}

/// Renders a non-interactive monochrome icon (e.g., beside a slider or input).
pub fn paint_small_icon(ui: &mut Ui, icon: Icon, size: f32, tint: Color32) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    if ui.is_rect_visible(rect) {
        let tex = icon_texture(ui.ctx(), icon);
        Image::new(&tex).tint(tint).paint_at(ui, rect);
    }
    response
}

/// Renders a framed monochrome button with a leading icon and concise text label.
pub fn icon_text_button(ui: &mut Ui, icon: Icon, text: &str) -> Response {
    icon_text_button_ex(ui, icon, text, true, false)
}

fn icon_text_button_ex(
    ui: &mut Ui,
    icon: Icon,
    text: &str,
    enabled: bool,
    active: bool,
) -> Response {
    let font_id = egui::TextStyle::Button.resolve(ui.style());
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), font_id, Color32::PLACEHOLDER);

    let pad_x = 10.0;
    let pad_y = 6.0;
    let gap = 6.0;
    let icon_size = INLINE_ICON_SIZE;
    let content_h = icon_size.max(galley.size().y);
    let desired = Vec2::new(
        pad_x * 2.0 + icon_size + gap + galley.size().x,
        (content_h + pad_y * 2.0).max(34.0),
    );

    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(desired, sense);

    if ui.is_rect_visible(rect) {
        let hovered = enabled && response.hovered();
        let pressed = enabled && response.is_pointer_button_down_on();
        let (bg, stroke, fg) = monochrome_colors(enabled, active, hovered, pressed, true);

        ui.painter()
            .rect_filled(rect, CornerRadius::same(5), bg);
        if stroke != Stroke::NONE {
            ui.painter()
                .rect_stroke(rect, CornerRadius::same(5), stroke, StrokeKind::Inside);
        }

        let icon_center = Pos2::new(rect.left() + pad_x + icon_size * 0.5, rect.center().y);
        let icon_rect = Rect::from_center_size(icon_center, Vec2::splat(icon_size));
        let tex = icon_texture(ui.ctx(), icon);
        Image::new(&tex).tint(fg).paint_at(ui, icon_rect);

        let text_pos = Pos2::new(
            icon_rect.right() + gap,
            rect.center().y - galley.size().y * 0.5,
        );
        ui.painter().galley(text_pos, galley, fg);
    }

    response
}

/// Embedded SVG source for the `XiVaView` application icon.
const APP_ICON_SVG: &[u8] = include_bytes!("../../assets/icon.svg");

/// Rasterizes the embedded application SVG icon into straight RGBA8 pixels (`px × px`).
pub fn rasterize_app_icon_rgba(px: u32) -> Result<Vec<u8>, String> {
    let tree = resvg::usvg::Tree::from_data(APP_ICON_SVG, &resvg::usvg::Options::default())
        .map_err(|e| format!("App icon SVG parse failed: {}", e))?;

    let mut pixmap = resvg::tiny_skia::Pixmap::new(px, px)
        .ok_or_else(|| "App icon pixmap allocation failed".to_string())?;

    let size = tree.size();
    let sx = px as f32 / size.width().max(1.0);
    let sy = px as f32 / size.height().max(1.0);
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(sx, sy),
        &mut pixmap.as_mut(),
    );

    let mut out = Vec::with_capacity((px * px * 4) as usize);
    for chunk in pixmap.data().chunks_exact(4) {
        let a = chunk[3];
        if a == 0 {
            out.extend_from_slice(&[0, 0, 0, 0]);
        } else if a == 255 {
            out.extend_from_slice(chunk);
        } else {
            let a32 = a as u32;
            let unpremul = |c: u8| -> u8 { ((c as u32 * 255 + a32 / 2) / a32).min(255) as u8 };
            out.push(unpremul(chunk[0]));
            out.push(unpremul(chunk[1]));
            out.push(unpremul(chunk[2]));
            out.push(a);
        }
    }
    Ok(out)
}

/// Builds the window / taskbar icon (`egui::IconData`) for `eframe::ViewportBuilder`.
pub fn load_window_icon() -> Option<egui::IconData> {
    let px = 64u32;
    let rgba = rasterize_app_icon_rgba(px).ok()?;
    Some(egui::IconData {
        rgba,
        width: px,
        height: px,
    })
}

/// Retrieves (or lazily rasterizes at 256×256 and caches) the high-DPI GPU
/// texture for the `XiVaView` application icon (used in the About dialog).
pub fn app_icon_texture(ctx: &egui::Context) -> egui::TextureHandle {
    let cache_id = egui::Id::new("xivaview_app_icon_256_cache");
    if let Some(handle) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(cache_id)) {
        return handle;
    }

    let px = 256u32;
    let image = match rasterize_app_icon_rgba(px) {
        Ok(rgba) => egui::ColorImage::from_rgba_unmultiplied([px as usize, px as usize], &rgba),
        Err(_) => egui::ColorImage::new([1, 1], Color32::TRANSPARENT),
    };
    let handle = ctx.load_texture(
        "xivaview_app_icon_256",
        image,
        egui::TextureOptions::LINEAR,
    );
    ctx.data_mut(|d| d.insert_temp(cache_id, handle.clone()));
    handle
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_icons_rasterize_cleanly() {
        for &icon in Icon::ALL {
            let img = rasterize_icon(icon, ICON_RASTER_PX)
                .unwrap_or_else(|e| panic!("failed to rasterize {:?}: {}", icon, e));
            assert_eq!(img.size, [ICON_RASTER_PX as usize, ICON_RASTER_PX as usize]);
            assert!(
                img.pixels.iter().any(|p| p.a() > 0),
                "icon {:?} rendered completely empty",
                icon
            );
        }
    }

    #[test]
    fn app_icon_rasterizes_cleanly() {
        let icon = load_window_icon().expect("load_window_icon should succeed");
        assert_eq!(icon.width, 64);
        assert_eq!(icon.height, 64);
        assert_eq!(icon.rgba.len(), 64 * 64 * 4);
        assert!(icon.rgba.chunks_exact(4).any(|px| px[3] > 0));
    }

    #[test]
    #[ignore = "utility to regenerate assets/icon.ico from assets/icon.svg"]
    fn generate_app_icon_ico() {
        let sizes: &[u32] = &[16, 24, 32, 48, 64, 128, 256];
        let mut pngs: Vec<(u32, Vec<u8>)> = Vec::with_capacity(sizes.len());

        for &px in sizes {
            let rgba = rasterize_app_icon_rgba(px).expect("rasterize app icon");
            let mut png_bytes = Vec::new();
            let mut cursor = std::io::Cursor::new(&mut png_bytes);
            image::write_buffer_with_format(
                &mut cursor,
                &rgba,
                px,
                px,
                image::ColorType::Rgba8,
                image::ImageFormat::Png,
            )
            .expect("encode png");
            pngs.push((px, png_bytes));
        }

        // Standard Windows ICO header + PNG-encoded entries.
        let count = pngs.len() as u16;
        let mut ico = Vec::new();
        ico.extend_from_slice(&0u16.to_le_bytes()); // reserved
        ico.extend_from_slice(&1u16.to_le_bytes()); // type = ICON
        ico.extend_from_slice(&count.to_le_bytes());

        let mut offset = 6u32 + 16u32 * (count as u32);
        for (px, data) in &pngs {
            let dim: u8 = if *px >= 256 { 0 } else { *px as u8 };
            ico.push(dim); // width (0 means 256)
            ico.push(dim); // height
            ico.push(0); // color count
            ico.push(0); // reserved
            ico.extend_from_slice(&1u16.to_le_bytes()); // color planes
            ico.extend_from_slice(&32u16.to_le_bytes()); // bits per pixel
            ico.extend_from_slice(&(data.len() as u32).to_le_bytes());
            ico.extend_from_slice(&offset.to_le_bytes());
            offset += data.len() as u32;
        }
        for (_, data) in &pngs {
            ico.extend_from_slice(data);
        }

        let ico_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("assets")
            .join("icon.ico");
        std::fs::write(&ico_path, ico).expect("write assets/icon.ico");
    }

    #[test]
    fn render_icon_widgets_headless_smoke_test() {
        let ctx = egui::Context::default();
        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::pos2(0.0, 0.0),
                egui::vec2(1280.0, 800.0),
            )),
            ..Default::default()
        };
        let _ = ctx.run(raw_input, |ctx| {
            egui::TopBottomPanel::top("test_toolbar").show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let _ = icon_button(ui, Icon::ArrowLeft, "back");
                    let _ = icon_button_enabled(ui, false, Icon::Copy, "copy");
                    let _ = icon_toggle_button(ui, true, Icon::StarFilled, "fav");
                    let _ = icon_button_state(ui, true, true, Icon::ClipboardPaste, "paste");
                    let _ = paint_small_icon(ui, Icon::Search, 14.0, Color32::GRAY);
                    let _ = icon_text_button(ui, Icon::Maximize, "拡大表示");
                });
            });
        });
    }
}

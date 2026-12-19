//! Full-size image viewer used both inside the main window overlay and in
//! dedicated detached viewer windows.
//!
//! Supports fit-to-window / actual-size zooming, cursor-anchored zoom, mouse
//! panning, 90° CW rotation, animated GIF playback, an EXIF HUD overlay,
//! borderless fullscreen (`F11`), and keyboard shortcuts.

use std::time::{Duration, Instant};

use egui::Color32;

use crate::exif_info::ImageMetadata;
use crate::image_manager::ImageStatus;
use crate::model::{format_file_size, EntrySource, MediaEntry};
use crate::ui::icons::{icon_button, icon_toggle_button, Icon};

const TOOLBAR_MAX_Y: f32 = 64.0;
const CANVAS_BG: Color32 = Color32::from_gray(18);
const HUD_BORDER: Color32 = Color32::from_gray(70);

/// Persistent view state for the media viewer.
#[derive(Debug)]
pub struct ViewerState {
    /// Pixel-to-logical zoom factor.
    pub zoom: f32,
    /// When `true` the image is scaled to fit the available canvas.
    pub fit_mode: bool,
    /// User pan offset in logical pixels.
    pub pan: egui::Vec2,
    /// Clockwise rotation in quarter turns (`0..4`).
    pub rotation_quarters: u8,
    /// Whether the translucent EXIF HUD overlay is visible.
    pub show_exif_overlay: bool,
    /// Whether the viewer window is currently fullscreen.
    pub is_fullscreen: bool,
    /// Index of the currently displayed frame of an animated image.
    pub anim_frame_idx: usize,
    /// Timestamp of the last animated frame advance.
    pub anim_last_advance: Instant,
    /// Source that `zoom`/`pan`/`rotation_quarters` belong to.
    pub current_source: Option<EntrySource>,
    /// Transient feedback banner shown inside the viewer (message + creation time).
    pub toast: Option<(String, Instant)>,
}

impl Default for ViewerState {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            fit_mode: true,
            pan: egui::Vec2::ZERO,
            rotation_quarters: 0,
            show_exif_overlay: false,
            is_fullscreen: false,
            anim_frame_idx: 0,
            anim_last_advance: Instant::now(),
            current_source: None,
            toast: None,
        }
    }
}

impl ViewerState {
    /// Restores the default view (`fit`, 100% zoom, no pan/rotation).
    pub fn reset_view(&mut self) {
        self.zoom = 1.0;
        self.fit_mode = true;
        self.pan = egui::Vec2::ZERO;
        self.rotation_quarters = 0;
        self.anim_frame_idx = 0;
        self.anim_last_advance = Instant::now();
    }

    /// Resets the view whenever the browsed media entry changes.
    pub fn sync_source(&mut self, source: Option<&EntrySource>) {
        if self.current_source.as_ref() != source {
            self.current_source = source.cloned();
            self.reset_view();
        }
    }

    /// Rotates the image 90° clockwise.
    pub fn rotate_cw(&mut self) {
        self.rotation_quarters = (self.rotation_quarters + 1) % 4;
    }

    /// Switches back to fit-to-window mode.
    pub fn set_fit(&mut self) {
        self.fit_mode = true;
        self.pan = egui::Vec2::ZERO;
    }

    /// Switches to actual-size rendering using the given scale (`1.0 / pixels_per_point`).
    pub fn set_actual_size(&mut self, actual_scale: f32) {
        self.fit_mode = false;
        self.zoom = actual_scale.clamp(0.05, 32.0);
        self.pan = egui::Vec2::ZERO;
    }

    /// Shows a brief on-canvas toast banner (e.g. after `Insert` quick copy).
    pub fn show_toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now()));
    }

    /// Applies a multiplicative zoom step while keeping `anchor` (or the centre
    /// of the canvas) fixed under the cursor.
    pub fn zoom_by(
        &mut self,
        factor: f32,
        current_effective_scale: f32,
        canvas_center: egui::Pos2,
        anchor: Option<egui::Pos2>,
    ) {
        if self.fit_mode {
            self.zoom = current_effective_scale;
            self.fit_mode = false;
        }

        let new_zoom = (self.zoom * factor).clamp(0.05, 32.0);
        if new_zoom <= 0.0 || self.zoom <= 0.0 {
            return;
        }

        let anchor = anchor.unwrap_or(canvas_center);
        let rel = anchor - canvas_center - self.pan;
        let ratio = new_zoom / self.zoom;
        self.pan += rel * (1.0 - ratio);
        self.zoom = new_zoom;
    }
}

/// Actions the host application must handle from the viewer UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewerAction {
    /// Close the viewer.
    Close,
    /// Go to the previous image.
    Prev,
    /// Go to the next image.
    Next,
    /// Open the current image in a dedicated detached window.
    PopOutDetached,
    /// Request deletion (`RecycleBin` by default, `Permanent` on `Shift`) of the current image.
    DeleteCurrent { permanent: bool },
    /// Quick-copy current image to the pre-configured `Insert` folder.
    QuickCopyCurrent,
    /// Reveal the current file in Windows Explorer.
    RevealInExplorer,
}

/// Presentation options for the viewer chrome.
#[derive(Debug)]
pub struct ViewerChromeOptions<'a> {
    /// `true` when the viewer lives in its own detached window.
    pub is_detached: bool,
    /// Position label, e.g. `"3 / 42"`.
    pub index_display: &'a str,
    /// `true` when a modal dialog owns keyboard/wheel focus.
    pub input_blocked: bool,
}

/// Paints `tex_id` into `rect`, rotating it by `rotation_quarters` (×90° CW)
/// by remapping UV coordinates.
pub fn paint_rotated_texture(
    painter: &egui::Painter,
    rect: egui::Rect,
    tex_id: egui::TextureId,
    rotation_quarters: u8,
) {
    let mut mesh = egui::Mesh::with_texture(tex_id);

    let uv = match rotation_quarters % 4 {
        0 => [
            egui::pos2(0.0, 0.0),
            egui::pos2(1.0, 0.0),
            egui::pos2(1.0, 1.0),
            egui::pos2(0.0, 1.0),
        ],
        1 => [
            egui::pos2(0.0, 1.0),
            egui::pos2(0.0, 0.0),
            egui::pos2(1.0, 0.0),
            egui::pos2(1.0, 1.0),
        ],
        2 => [
            egui::pos2(1.0, 1.0),
            egui::pos2(0.0, 1.0),
            egui::pos2(0.0, 0.0),
            egui::pos2(1.0, 0.0),
        ],
        _ => [
            egui::pos2(1.0, 0.0),
            egui::pos2(1.0, 1.0),
            egui::pos2(0.0, 1.0),
            egui::pos2(0.0, 0.0),
        ],
    };

    let positions = [
        rect.left_top(),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
    ];

    for (pos, uv_pos) in positions.iter().zip(uv.iter()) {
        mesh.vertices.push(egui::epaint::Vertex {
            uv: *uv_pos,
            pos: *pos,
            color: Color32::WHITE,
        });
    }
    mesh.indices.extend_from_slice(&[0u32, 1, 2, 0, 2, 3]);

    painter.add(egui::Shape::mesh(mesh));
}

/// Renders the viewer toolbar + interactive image canvas and returns actions
/// triggered by the user in this frame.
#[allow(clippy::too_many_arguments)]
pub fn render_viewer(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    state: &mut ViewerState,
    entry: Option<&MediaEntry>,
    full_status: ImageStatus<'_>,
    fallback_thumb: Option<(egui::TextureId, egui::Vec2)>,
    metadata: Option<&ImageMetadata>,
    chrome: &ViewerChromeOptions<'_>,
) -> Vec<ViewerAction> {
    state.sync_source(entry.map(|e| &e.source));

    let mut actions: Vec<ViewerAction> = Vec::new();
    let mut toggle_fullscreen = false;

    let show_bar = !state.is_fullscreen
        || ctx.input(|i| i.pointer.hover_pos().map(|p| p.y < TOOLBAR_MAX_Y).unwrap_or(false));

    let viewport_rect = ui.available_rect_before_wrap();
    let canvas_rect_est = egui::Rect::from_min_max(
        egui::pos2(
            viewport_rect.min.x,
            viewport_rect.min.y + if show_bar { 46.0 } else { 0.0 },
        ),
        viewport_rect.max,
    );

    // ── Resolve active texture (full-res / animated GIF / fallback thumb) ──
    let mut active_tex: Option<(egui::TextureId, egui::Vec2)> = None;
    let mut is_fallback = false;
    let mut is_loading_full = false;
    let mut load_error: Option<String> = None;
    let mut status_message: Option<String> = None;

    match &full_status {
        ImageStatus::Ready(loaded) => {
            if loaded.frames.is_empty() {
                status_message = Some("表示できるフレームがありません".to_string());
            } else {
                if state.anim_frame_idx >= loaded.frames.len() {
                    state.anim_frame_idx %= loaded.frames.len();
                }

                if loaded.frames.len() > 1 {
                    let frame = &loaded.frames[state.anim_frame_idx];
                    let delay =
                        Duration::from_millis(frame.delay_ms as u64).max(Duration::from_millis(1));
                    let elapsed = state.anim_last_advance.elapsed();
                    if elapsed >= delay {
                        state.anim_frame_idx = (state.anim_frame_idx + 1) % loaded.frames.len();
                        state.anim_last_advance = Instant::now();
                        ctx.request_repaint_after(delay);
                    } else {
                        ctx.request_repaint_after(delay.saturating_sub(elapsed));
                    }
                }

                let frame = &loaded.frames[state.anim_frame_idx.min(loaded.frames.len() - 1)];
                active_tex = Some((frame.texture.id(), frame.texture.size_vec2()));
            }
        }
        ImageStatus::Loading => {
            is_loading_full = true;
            if let Some((tid, size)) = fallback_thumb {
                active_tex = Some((tid, size));
                is_fallback = true;
            } else {
                status_message = Some("画像を読み込み中...".to_string());
            }
        }
        ImageStatus::Failed(msg) => {
            load_error = Some((*msg).to_string());
            if let Some((tid, size)) = fallback_thumb {
                active_tex = Some((tid, size));
                is_fallback = true;
            } else {
                status_message = Some(format!("フル解像度の読み込みに失敗しました: {}", msg));
            }
        }
    }

    let ppp = ctx.pixels_per_point().max(0.5);
    let actual_pixel_scale = 1.0 / ppp;

    let tex_size = active_tex
        .map(|(_, s)| s)
        .unwrap_or_else(|| egui::vec2(1.0, 1.0));

    // ── Top control bar ─────────────────────────────────────────────────────
    if show_bar {
        let rotated_size_est = if state.rotation_quarters % 2 == 1 {
            egui::vec2(tex_size.y, tex_size.x)
        } else {
            tex_size
        };
        let fit_scale_est = (canvas_rect_est.width() / rotated_size_est.x.max(1.0))
            .min(canvas_rect_est.height() / rotated_size_est.y.max(1.0));
        let fit_scale_est = if fit_scale_est.is_finite() {
            fit_scale_est.clamp(0.01, 64.0)
        } else {
            1.0
        };
        let bar_scale = if state.fit_mode {
            fit_scale_est
        } else {
            state.zoom
        };

        egui::Frame::new()
            .fill(Color32::from_gray(28))
            .inner_margin(egui::Margin::symmetric(8, 4))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;

                    let (close_icon, close_tip) = if chrome.is_detached {
                        (Icon::X, "閉じる (Esc)")
                    } else {
                        (Icon::ArrowLeft, "一覧へ戻る (Esc)")
                    };
                    if icon_button(ui, close_icon, close_tip).clicked() {
                        actions.push(ViewerAction::Close);
                    }

                    ui.separator();

                    let filename = entry.map(|e| e.name.as_str()).unwrap_or("(メディアなし)");
                    ui.label(
                        egui::RichText::new(format!("{} {}", filename, chrome.index_display))
                            .strong()
                            .color(Color32::LIGHT_GRAY),
                    );
                    if load_error.is_some() {
                        ui.label(
                            egui::RichText::new("読込失敗")
                                .small()
                                .color(Color32::from_rgb(255, 110, 110)),
                        );
                    } else if is_loading_full {
                        ui.label(
                            egui::RichText::new("サムネ表示中…")
                                .small()
                                .color(Color32::from_rgb(240, 200, 90)),
                        );
                    } else if !is_fallback {
                        if let Some((_, s)) = active_tex {
                            ui.label(
                                egui::RichText::new(format!(
                                    "{}×{}",
                                    s.x.round() as u32,
                                    s.y.round() as u32
                                ))
                                .small()
                                .color(Color32::GRAY),
                            );
                        }
                    }

                    ui.separator();

                    if icon_button(ui, Icon::ChevronLeft, "前の画像 (← / Backspace)").clicked() {
                        actions.push(ViewerAction::Prev);
                    }
                    if icon_button(ui, Icon::ChevronRight, "次の画像 (→ / Space)").clicked() {
                        actions.push(ViewerAction::Next);
                    }

                    ui.separator();

                    if icon_button(ui, Icon::ZoomOut, "縮小 (-)").clicked() {
                        state.zoom_by(1.0 / 1.25, fit_scale_est, canvas_rect_est.center(), None);
                    }
                    ui.label(
                        egui::RichText::new(format!("{:.0}%", bar_scale * ppp * 100.0))
                            .color(Color32::from_gray(205)),
                    );
                    if icon_button(ui, Icon::ZoomIn, "拡大 (+)").clicked() {
                        state.zoom_by(1.25, fit_scale_est, canvas_rect_est.center(), None);
                    }
                    if icon_toggle_button(
                        ui,
                        state.fit_mode,
                        Icon::FitScreen,
                        "ウィンドウにフィット (0)",
                    )
                    .clicked()
                    {
                        state.set_fit();
                    }
                    if icon_button(ui, Icon::ActualSize, "等倍表示 100% (1)").clicked() {
                        state.set_actual_size(actual_pixel_scale);
                    }

                    ui.separator();

                    if icon_button(ui, Icon::RotateCw, "時計回りに90°回転 (R)").clicked() {
                        state.rotate_cw();
                    }

                    if icon_toggle_button(
                        ui,
                        state.show_exif_overlay,
                        Icon::Info,
                        "EXIF 情報オーバーレイ (I)",
                    )
                    .clicked()
                    {
                        state.show_exif_overlay = !state.show_exif_overlay;
                    }

                    let (fs_icon, fs_tip) = if state.is_fullscreen {
                        (Icon::Minimize, "全画面を解除 (F11 / Esc)")
                    } else {
                        (Icon::Maximize, "全画面表示 (F11)")
                    };
                    if icon_toggle_button(ui, state.is_fullscreen, fs_icon, fs_tip).clicked() {
                        toggle_fullscreen = true;
                    }

                    let has_file_path = entry.is_some_and(|e| e.source.as_file_path().is_some());

                    if has_file_path {
                        ui.separator();
                        if icon_button(ui, Icon::FolderOpen, "Explorer で表示").clicked() {
                            actions.push(ViewerAction::RevealInExplorer);
                        }
                        if !chrome.is_detached
                            && icon_button(
                                ui,
                                Icon::Trash,
                                "ゴミ箱へ移動 (Del)\n※ Shift+クリック または Shift+Del で完全削除",
                            )
                            .clicked()
                        {
                            let permanent = ctx.input(|i| i.modifiers.shift);
                            actions.push(ViewerAction::DeleteCurrent { permanent });
                        }
                    }

                    if !chrome.is_detached
                        && icon_button(ui, Icon::ExternalLink, "別ウィンドウで開く").clicked()
                    {
                        actions.push(ViewerAction::PopOutDetached);
                    }
                });
            });
    }

    // ── Interactive Canvas ──────────────────────────────────────────────────
    let response = ui.allocate_response(ui.available_size(), egui::Sense::click_and_drag());
    let canvas_rect = response.rect;

    let rotated_size = if state.rotation_quarters % 2 == 1 {
        egui::vec2(tex_size.y, tex_size.x)
    } else {
        tex_size
    };

    let fit_scale = (canvas_rect.width() / rotated_size.x.max(1.0))
        .min(canvas_rect.height() / rotated_size.y.max(1.0));
    let fit_scale = if fit_scale.is_finite() {
        fit_scale.clamp(0.01, 64.0)
    } else {
        1.0
    };

    let effective_scale = if state.fit_mode {
        fit_scale
    } else {
        state.zoom
    };

    // ── Keyboard shortcuts (read inputs first, apply viewport commands after) ─
    if !chrome.input_blocked && !ctx.wants_keyboard_input() {
        let (
            esc,
            prev_k,
            next_k,
            fit_k,
            actual_k,
            zoom_in_k,
            zoom_out_k,
            rot_k,
            exif_k,
            f11_k,
            del_k,
            insert_k,
            shift_held,
            hover_pos,
        ) = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::Escape),
                i.key_pressed(egui::Key::ArrowLeft) || i.key_pressed(egui::Key::Backspace),
                i.key_pressed(egui::Key::ArrowRight) || i.key_pressed(egui::Key::Space),
                i.key_pressed(egui::Key::Num0) || i.key_pressed(egui::Key::Home),
                i.key_pressed(egui::Key::Num1),
                i.key_pressed(egui::Key::Plus) || i.key_pressed(egui::Key::Equals),
                i.key_pressed(egui::Key::Minus),
                i.key_pressed(egui::Key::R),
                i.key_pressed(egui::Key::I),
                i.key_pressed(egui::Key::F11),
                i.key_pressed(egui::Key::Delete),
                i.key_pressed(egui::Key::Insert),
                i.modifiers.shift,
                i.pointer.hover_pos(),
            )
        });

        if esc {
            if state.is_fullscreen {
                toggle_fullscreen = true;
            } else {
                actions.push(ViewerAction::Close);
            }
        }
        if prev_k {
            actions.push(ViewerAction::Prev);
        }
        if next_k {
            actions.push(ViewerAction::Next);
        }
        if fit_k {
            state.set_fit();
        }
        if actual_k {
            state.set_actual_size(actual_pixel_scale);
        }
        let anchor = hover_pos.filter(|p| canvas_rect.contains(*p));
        if zoom_in_k {
            state.zoom_by(1.25, effective_scale, canvas_rect.center(), anchor);
        }
        if zoom_out_k {
            state.zoom_by(1.0 / 1.25, effective_scale, canvas_rect.center(), anchor);
        }
        if rot_k {
            state.rotate_cw();
        }
        if exif_k {
            state.show_exif_overlay = !state.show_exif_overlay;
        }
        if f11_k {
            toggle_fullscreen = true;
        }
        if del_k && !chrome.is_detached && entry.is_some_and(|e| e.source.as_file_path().is_some()) {
            actions.push(ViewerAction::DeleteCurrent {
                permanent: shift_held,
            });
        }
        if insert_k && entry.is_some() {
            actions.push(ViewerAction::QuickCopyCurrent);
        }
    }

    if toggle_fullscreen {
        state.is_fullscreen = !state.is_fullscreen;
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(state.is_fullscreen));
    }

    // ── Mouse interactions ──────────────────────────────────────────────────
    if !chrome.input_blocked && response.hovered() {
        let (ctrl, smooth_y, raw_y, hover_pos) = ctx.input(|i| {
            (
                i.modifiers.ctrl,
                i.smooth_scroll_delta.y,
                i.raw_scroll_delta.y,
                i.pointer.hover_pos(),
            )
        });

        if ctrl && smooth_y.abs() > 0.1 {
            let factor = (1.0 + smooth_y * 0.0025).clamp(0.5, 2.0);
            state.zoom_by(factor, effective_scale, canvas_rect.center(), hover_pos);
        } else if !ctrl && raw_y.abs() > 0.1 {
            if raw_y > 0.0 {
                actions.push(ViewerAction::Prev);
            } else {
                actions.push(ViewerAction::Next);
            }
        }
    }

    if !chrome.input_blocked && response.dragged() {
        if state.fit_mode {
            state.zoom = effective_scale;
            state.fit_mode = false;
        }
        state.pan += response.drag_delta();
    }

    if !chrome.input_blocked && response.double_clicked() {
        if state.fit_mode {
            state.set_actual_size(actual_pixel_scale);
        } else {
            state.set_fit();
        }
    }

    // ── Painting ────────────────────────────────────────────────────────────
    let painter = ui.painter().with_clip_rect(canvas_rect);
    painter.rect_filled(canvas_rect, egui::CornerRadius::ZERO, CANVAS_BG);

    let effective_scale_now = if state.fit_mode {
        fit_scale
    } else {
        state.zoom
    };

    if let Some((tex_id, _tex_size)) = active_tex {
        let draw_rect = egui::Rect::from_center_size(
            canvas_rect.center() + state.pan,
            rotated_size * effective_scale_now.max(0.01),
        );

        if draw_rect.intersects(canvas_rect) {
            paint_rotated_texture(&painter, draw_rect, tex_id, state.rotation_quarters);
        }
    } else if let Some(msg) = status_message.as_deref() {
        painter.text(
            canvas_rect.center(),
            egui::Align2::CENTER_CENTER,
            msg,
            egui::FontId::proportional(15.0),
            Color32::LIGHT_GRAY,
        );
    }

    if is_fallback && is_loading_full {
        let pill_size = egui::vec2(120.0, 22.0);
        let pill_rect = egui::Rect::from_min_size(
            egui::pos2(
                canvas_rect.max.x - pill_size.x - 10.0,
                canvas_rect.max.y - pill_size.y - 10.0,
            ),
            pill_size,
        );
        let hint_bg = Color32::from_rgba_unmultiplied(20, 20, 20, 200);
        painter.rect_filled(pill_rect, egui::CornerRadius::same(4), hint_bg);
        painter.text(
            pill_rect.center(),
            egui::Align2::CENTER_CENTER,
            "高精細読込中...",
            egui::FontId::proportional(12.0),
            Color32::WHITE,
        );
    }

    if let Some(err) = load_error.as_deref() {
        if active_tex.is_some() {
            let msg = format!("フル解像度読込失敗: {}", err);
            let banner_w = (canvas_rect.width() - 24.0).clamp(220.0, 720.0);
            let banner_rect = egui::Rect::from_center_size(
                egui::pos2(canvas_rect.center().x, canvas_rect.max.y - 22.0),
                egui::vec2(banner_w, 24.0),
            );
            painter.rect_filled(
                banner_rect,
                egui::CornerRadius::same(4),
                Color32::from_rgba_unmultiplied(120, 24, 24, 225),
            );
            painter.text(
                banner_rect.center(),
                egui::Align2::CENTER_CENTER,
                msg,
                egui::FontId::proportional(12.0),
                Color32::WHITE,
            );
        }
    }

    // ── EXIF HUD overlay ────────────────────────────────────────────────────
    if state.show_exif_overlay {
        let filename = entry.map(|e| e.name.as_str()).unwrap_or("(メディアなし)");
        let dims = metadata
            .and_then(|m| m.dimensions)
            .or_else(|| active_tex.map(|(_, s)| (s.x.round() as u32, s.y.round() as u32)));
        let dimensions_text = match dims {
            Some((w, h)) => format!("{} × {} px", w, h),
            None => "不明".to_string(),
        };
        let size_text = entry
            .map(|e| format_file_size(e.size))
            .unwrap_or_else(|| "-".to_string());

        let mut lines: Vec<String> = Vec::with_capacity(16);
        lines.push(format!("ファイル: {}", filename));
        lines.push(format!("解像度: {}", dimensions_text));
        lines.push(format!("容量: {}", size_text));
        lines.push(format!("ズーム: {:.0}%", effective_scale_now * ppp * 100.0));

        if let Some(meta) = metadata {
            for (label, value) in meta.exif_fields.iter().take(10) {
                lines.push(format!("{}: {}", label, value));
            }
        }

        let line_height = 18.0;
        let pad = 12.0;

        let widest = lines
            .iter()
            .map(|line| line.chars().count() as f32 * 7.5)
            .fold(0.0_f32, f32::max);
        let hud_width = widest.clamp(220.0, (canvas_rect.width() - pad * 2.0).max(220.0)) + pad * 2.0;
        let hud_height = (lines.len() as f32 * line_height + pad * 2.0)
            .min((canvas_rect.height() - pad * 2.0).max(line_height * 2.0));

        let hud_rect = egui::Rect::from_min_size(
            egui::pos2(canvas_rect.min.x + pad, canvas_rect.max.y - hud_height - pad),
            egui::vec2(hud_width, hud_height),
        );

        let hud_bg = Color32::from_rgba_unmultiplied(12, 12, 12, 215);
        painter.rect_filled(hud_rect, egui::CornerRadius::same(6), hud_bg);
        painter.rect_stroke(
            hud_rect,
            egui::CornerRadius::same(6),
            egui::Stroke::new(1.0_f32, HUD_BORDER),
            egui::StrokeKind::Inside,
        );

        let clip_rect = egui::Rect::from_min_max(
            hud_rect.min + egui::vec2(pad, pad),
            hud_rect.max - egui::vec2(pad, pad),
        );
        let clip = painter.with_clip_rect(clip_rect);

        let mut y = hud_rect.min.y + pad;
        for line in &lines {
            clip.text(
                egui::pos2(hud_rect.min.x + pad, y),
                egui::Align2::LEFT_TOP,
                line,
                egui::FontId::proportional(13.0),
                Color32::LIGHT_GRAY,
            );
            y += line_height;
        }
    }

    // ── Transient quick-copy toast banner ───────────────────────────────────
    let mut clear_toast = false;
    if let Some((msg, ts)) = state.toast.as_ref() {
        if ts.elapsed() < Duration::from_secs(2) {
            let toast_w = (msg.chars().count() as f32 * 9.0 + 28.0)
                .clamp(220.0, (canvas_rect.width() - 24.0).max(220.0));
            let toast_rect = egui::Rect::from_center_size(
                egui::pos2(canvas_rect.center().x, canvas_rect.min.y + 22.0),
                egui::vec2(toast_w, 28.0),
            );
            painter.rect_filled(
                toast_rect,
                egui::CornerRadius::same(6),
                Color32::from_rgba_unmultiplied(18, 92, 54, 230),
            );
            painter.rect_stroke(
                toast_rect,
                egui::CornerRadius::same(6),
                egui::Stroke::new(1.0_f32, Color32::from_rgb(70, 195, 130)),
                egui::StrokeKind::Inside,
            );
            painter.text(
                toast_rect.center(),
                egui::Align2::CENTER_CENTER,
                msg,
                egui::FontId::proportional(13.0),
                Color32::WHITE,
            );
            ctx.request_repaint_after(Duration::from_millis(100));
        } else {
            clear_toast = true;
        }
    }
    if clear_toast {
        state.toast = None;
    }

    actions
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn viewer_state_defaults() {
        let s = ViewerState::default();
        assert_eq!(s.zoom, 1.0);
        assert!(s.fit_mode);
        assert_eq!(s.pan, egui::Vec2::ZERO);
        assert_eq!(s.rotation_quarters, 0);
        assert!(!s.show_exif_overlay);
        assert!(!s.is_fullscreen);
        assert_eq!(s.anim_frame_idx, 0);
        assert!(s.current_source.is_none());
    }

    #[test]
    fn reset_view_restores_defaults() {
        let mut s = ViewerState::default();
        s.zoom = 4.0;
        s.fit_mode = false;
        s.pan = egui::vec2(10.0, -10.0);
        s.rotation_quarters = 3;
        s.anim_frame_idx = 7;

        s.reset_view();

        assert_eq!(s.zoom, 1.0);
        assert!(s.fit_mode);
        assert_eq!(s.pan, egui::Vec2::ZERO);
        assert_eq!(s.rotation_quarters, 0);
        assert_eq!(s.anim_frame_idx, 0);
    }

    #[test]
    fn sync_source_resets_only_on_change() {
        let src = EntrySource::File(PathBuf::from("a.png"));
        let mut s = ViewerState::default();

        s.sync_source(Some(&src));
        assert!(s.current_source.is_some());

        s.zoom = 5.0;
        s.sync_source(Some(&src));
        assert_eq!(s.zoom, 5.0);

        s.zoom = 5.0;
        s.sync_source(None);
        assert_eq!(s.zoom, 1.0);
        assert!(s.current_source.is_none());
    }

    #[test]
    fn rotate_wraps_at_four() {
        let mut s = ViewerState::default();
        for i in 0..8u8 {
            s.rotate_cw();
            assert_eq!(s.rotation_quarters, ((i + 1) % 4) as u8);
        }
    }

    #[test]
    fn set_fit_and_actual_size() {
        let mut s = ViewerState::default();
        s.zoom = 3.0;
        s.pan = egui::vec2(4.0, 4.0);
        s.fit_mode = false;

        s.set_actual_size(1.0);
        assert!(!s.fit_mode);
        assert_eq!(s.zoom, 1.0);
        assert_eq!(s.pan, egui::Vec2::ZERO);

        s.set_actual_size(0.5);
        assert!(!s.fit_mode);
        assert_eq!(s.zoom, 0.5);
        assert_eq!(s.pan, egui::Vec2::ZERO);

        s.zoom = 3.0;
        s.set_fit();
        assert!(s.fit_mode);
        assert_eq!(s.pan, egui::Vec2::ZERO);
    }

    #[test]
    fn zoom_by_exits_fit_mode_and_clamps() {
        let mut s = ViewerState::default();
        let center = egui::pos2(100.0, 100.0);

        s.zoom_by(2.0, 0.5, center, None);
        assert!(!s.fit_mode);
        assert!((s.zoom - 1.0).abs() < f32::EPSILON);

        s.zoom_by(2.0, 0.5, center, None);
        assert!((s.zoom - 2.0).abs() < f32::EPSILON);

        for _ in 0..64 {
            s.zoom_by(4.0, 0.5, center, None);
        }
        assert!(s.zoom <= 32.0 + f32::EPSILON);

        for _ in 0..64 {
            s.zoom_by(0.1, 0.5, center, None);
        }
        assert!(s.zoom >= 0.05);
    }

    #[test]
    fn viewer_toolbar_renders_explorer_button_for_local_files_only() {
        use crate::model::MediaKind;

        let render_with_entry = |entry: MediaEntry, is_detached: bool| -> usize {
            let ctx = egui::Context::default();
            let mut state = ViewerState::default();
            let chrome = ViewerChromeOptions {
                is_detached,
                index_display: "1 / 1",
                input_blocked: false,
            };
            let output = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    render_viewer(
                        ui,
                        ctx,
                        &mut state,
                        Some(&entry),
                        ImageStatus::Loading,
                        None,
                        None,
                        &chrome,
                    );
                });
            });
            output.textures_delta.set.len()
        };

        let file_entry = MediaEntry {
            name: "sample.png".to_string(),
            extension: "png".to_string(),
            source: EntrySource::File(PathBuf::from("C:\\pics\\sample.png")),
            kind: MediaKind::Image,
            size: 1024,
            modified_unix: 0,
        };
        let archive_entry = MediaEntry {
            name: "inside.png".to_string(),
            extension: "png".to_string(),
            source: EntrySource::ArchiveEntry {
                archive: PathBuf::from("C:\\pics\\pack.zip"),
                inner_path: "inside.png".to_string(),
            },
            kind: MediaKind::Image,
            size: 1024,
            modified_unix: 0,
        };

        // Detached viewer has only the Explorer icon extra for local files
        // (Trash and PopOutDetached are hidden when detached).
        let detached_file_textures = render_with_entry(file_entry.clone(), true);
        let detached_archive_textures = render_with_entry(archive_entry.clone(), true);
        assert_eq!(detached_file_textures, detached_archive_textures + 1);

        // In-window viewer also renders cleanly with both FolderOpen and Trash.
        let main_file_textures = render_with_entry(file_entry, false);
        let main_archive_textures = render_with_entry(archive_entry, false);
        assert_eq!(main_file_textures, main_archive_textures + 2);
    }
}

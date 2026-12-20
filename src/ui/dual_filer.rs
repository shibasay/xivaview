//! Dual-Pane Filer Mode UI: mirrored two-pane layout with a centre action
//! bar, file-list interactions, drag & drop between panes, and modal dialogs.

#![allow(dead_code)]

use std::path::{Path, PathBuf};

use egui::Color32;

use crate::config::AppConfig;
use crate::dual_filer::{
    DragPayload, DualFilerDialog, DualFilerState, FilerPaneState, FilerRow, PaneSide,
};
use crate::exif_info::ImageMetadata;
use crate::image_manager::{ImageManager, ImageStatus};
use crate::model::{
    format_file_size, normalize_windows_path, BrowseLocation, MediaEntry, MediaKind, SortKey,
    SortOrder,
};
use crate::thumb_manager::{ThumbManager, ThumbStatus};
use crate::ui::file_list::file_list_row_height;
use crate::ui::icons::{icon_button, icon_button_state, Icon};
use crate::ui::preview_pane::render_metadata_with_id;
use crate::ui::thumb_grid::fit_rect;

/// Accent colour used to highlight the active pane's chrome.
const ACTIVE_ACCENT: Color32 = Color32::from_rgb(74, 144, 226);
/// Width of the centre action bar (fixed).
const CENTER_BAR_WIDTH: f32 = 96.0;
/// Gap between the panes and the centre bar.
const SPACING: f32 = 8.0;
/// Muted text colour.
const MUTED_TEXT: Color32 = Color32::GRAY;
/// Warning-red tint for the destructive Delete button.
const WARN_RED: Color32 = Color32::from_rgb(175, 65, 65);
/// Card fill colour.
const CARD_FILL: Color32 = Color32::from_gray(30);
/// Card border colour.
const CARD_BORDER: Color32 = Color32::from_gray(64);
/// Thickness of draggable pane splitters (logical px).
const SPLITTER_GAP: f32 = 6.0;

/// Actions produced by the Dual-Pane Filer UI that the host application must
/// handle.
#[derive(Debug, Clone)]
pub enum DualFilerUiAction {
    /// Switch back to the regular Viewer Mode.
    SwitchToViewerMode,
    /// Toggle the favorite state of `path`.
    ToggleFavorite(PathBuf),
    /// Open `path` with its default external application (e.g. video player).
    OpenExternal(PathBuf),
    /// Reveal `path` in Windows Explorer.
    RevealInExplorer(PathBuf),
    /// Re-scan the available logical drives.
    RefreshDrives,
    /// Open the settings dialog.
    OpenSettings,
    /// Show the help dialog.
    ShowHelp,
    /// Show the About dialog.
    ShowAbout,
}

/// Commands dispatched onto a specific pane's state.
enum PaneCommand {
    GoBack,
    GoForward,
    GoUp,
    Refresh,
}

/// Deferred mutations collected during rendering so pane borrows never alias
/// other [`DualFilerState`] fields.
#[derive(Default)]
struct PaneEvents {
    navigate: Option<(PaneSide, BrowseLocation)>,
    pane_command: Option<(PaneSide, PaneCommand)>,
    sync_side: Option<PaneSide>,
    transfer_paths: Option<(Vec<PathBuf>, PaneSide, bool)>,
    delete: Option<(PaneSide, Vec<PathBuf>, bool)>,
    create_new_folder: Option<(PaneSide, PathBuf)>,
    open_dialog: Option<DualFilerDialog>,
    expand_viewer: Option<(PaneSide, bool)>,
    sort: Option<(PaneSide, SortKey, SortOrder)>,
    start_drag: Option<(PaneSide, Vec<PathBuf>)>,
    drop_request: Option<(PaneSide, Vec<PathBuf>, bool)>,
    set_active: Option<PaneSide>,
}

fn apply_events(state: &mut DualFilerState, events: PaneEvents) {
    for (side, loc) in events.navigate.into_iter() {
        if let Err(err) = state.pane_mut(side).navigate_to(loc, true) {
            state.status_message = format!("移動失敗: {}", err);
        }
    }

    for (side, cmd) in events.pane_command.into_iter() {
        let pane = state.pane_mut(side);
        match cmd {
            PaneCommand::GoBack => {
                if let Err(err) = pane.go_back() {
                    state.status_message = format!("移動失敗: {}", err);
                }
            }
            PaneCommand::GoForward => {
                if let Err(err) = pane.go_forward() {
                    state.status_message = format!("移動失敗: {}", err);
                }
            }
            PaneCommand::GoUp => {
                if let Err(err) = pane.go_up() {
                    state.status_message = format!("移動失敗: {}", err);
                }
            }
            PaneCommand::Refresh => {
                if let Err(err) = pane.refresh() {
                    state.status_message = format!("更新失敗: {}", err);
                }
            }
        }
    }

    if let Some(from) = events.sync_side {
        state.sync_opposite_to(from);
    }

    if let Some((paths, from, is_move)) = events.transfer_paths {
        state.transfer_paths(&paths, from, is_move);
    }

    if let Some((side, paths, permanent)) = events.delete {
        if !paths.is_empty() {
            state.dialog = DualFilerDialog::ConfirmDelete {
                side,
                paths,
                permanent,
                confirm_checked: false,
            };
        }
    }

    if let Some((side, parent_dir)) = events.create_new_folder {
        if let Err(err) = state.execute_new_folder_default(side, &parent_dir) {
            state.status_message = err;
        }
    }

    if let Some(dialog) = events.open_dialog {
        state.dialog = dialog;
    }

    if let Some((side, open)) = events.expand_viewer {
        state.pane_mut(side).expanded_viewer = open;
    }

    if let Some((side, key, order)) = events.sort {
        let pane = state.pane_mut(side);
        pane.sort_key = key;
        pane.sort_order = order;
        pane.apply_sort();
    }

    if let Some((side, paths)) = events.start_drag {
        if state.drag_payload.is_none() {
            state.drag_payload = Some(DragPayload {
                source_side: side,
                paths,
            });
        }
    }

    if let Some((source_side, paths, is_copy)) = events.drop_request {
        if !paths.is_empty() {
            state.transfer_paths(&paths, source_side, !is_copy);
        }
    }

    if let Some(side) = events.set_active {
        state.active_side = side;
    }
}

/// Renders the Dual-Pane Filer top bar, status bar and central panels, then
/// applies every interaction captured during this frame. Returns the actions
/// the host application must handle.
#[allow(clippy::too_many_arguments)]
pub fn render_dual_filer_ui(
    ctx: &egui::Context,
    state: &mut DualFilerState,
    config: &mut AppConfig,
    image_manager: &mut ImageManager,
    thumb_manager: &mut ThumbManager,
    any_other_modal_open: bool,
) -> Vec<DualFilerUiAction> {
    let mut actions: Vec<DualFilerUiAction> = Vec::new();
    let mut events = PaneEvents::default();
    let mut list_rects: [Option<egui::Rect>; 2] = [None, None];

    egui::TopBottomPanel::top("dual_filer_top_bar").show(ctx, |ui| {
        render_top_bar(ui, ctx, state, config, &mut actions, &mut events);
    });

    egui::TopBottomPanel::bottom("dual_filer_status_bar").show(ctx, |ui| {
        render_status_bar(ui, state);
    });

    egui::CentralPanel::default().show(ctx, |ui| {
        let full_rect = ui.available_rect_before_wrap();
        let total_w = full_rect.width().max(240.0);
        let pane_w = ((total_w - CENTER_BAR_WIDTH - SPACING * 2.0) / 2.0).max(80.0);

        let left_rect = egui::Rect::from_min_max(
            full_rect.min,
            egui::pos2(full_rect.left() + pane_w, full_rect.bottom()),
        );
        let center_left = left_rect.right() + SPACING;
        let center_rect = egui::Rect::from_min_max(
            egui::pos2(center_left, full_rect.top()),
            egui::pos2(center_left + CENTER_BAR_WIDTH, full_rect.bottom()),
        );
        let right_left = center_rect.right() + SPACING;
        let right_rect = egui::Rect::from_min_max(
            egui::pos2(right_left, full_rect.top()),
            full_rect.max,
        );

        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(left_rect)
                .layout(egui::Layout::top_down(egui::Align::LEFT)),
            |ui| {
                ui.set_clip_rect(left_rect);
                render_pane_side(
                    ui,
                    ctx,
                    state,
                    config,
                    image_manager,
                    thumb_manager,
                    &mut actions,
                    &mut events,
                    PaneSide::Left,
                    &mut list_rects,
                    0,
                    any_other_modal_open,
                );
            },
        );

        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(center_rect)
                .layout(egui::Layout::top_down(egui::Align::LEFT)),
            |ui| {
                ui.set_clip_rect(center_rect);
                render_center_bar(ui, ctx, state, &mut events);
            },
        );

        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(right_rect)
                .layout(egui::Layout::top_down(egui::Align::LEFT)),
            |ui| {
                ui.set_clip_rect(right_rect);
                render_pane_side(
                    ui,
                    ctx,
                    state,
                    config,
                    image_manager,
                    thumb_manager,
                    &mut actions,
                    &mut events,
                    PaneSide::Right,
                    &mut list_rects,
                    1,
                    any_other_modal_open,
                );
            },
        );

        ui.allocate_rect(full_rect, egui::Sense::hover());
    });

    handle_drag_drop(ctx, state, &mut events, &list_rects);
    apply_events(state, events);
    render_dual_filer_dialogs(ctx, state);

    actions
}

// ─────────────────────────── Top bar ─────────────────────────────────────────

#[allow(clippy::too_many_arguments)]
fn render_top_bar(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    state: &mut DualFilerState,
    config: &AppConfig,
    actions: &mut Vec<DualFilerUiAction>,
    events: &mut PaneEvents,
) {
    let row_h = 34.0;
    let (full_rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), row_h), egui::Sense::hover());
    let center_w = 188.0;
    let half_w = ((full_rect.width() - center_w - SPACING * 2.0) / 2.0).max(120.0);

    let left_rect = egui::Rect::from_min_max(
        full_rect.min,
        egui::pos2(full_rect.left() + half_w, full_rect.bottom()),
    );
    let center_left = left_rect.right() + SPACING;
    let center_rect = egui::Rect::from_min_max(
        egui::pos2(center_left, full_rect.top()),
        egui::pos2(center_left + center_w, full_rect.bottom()),
    );
    let right_rect = egui::Rect::from_min_max(
        egui::pos2(center_rect.right() + SPACING, full_rect.top()),
        full_rect.max,
    );

    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(left_rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
        |ui| {
            ui.set_clip_rect(left_rect);
            render_pane_top_half(ui, ctx, state, config, actions, events, PaneSide::Left);
        },
    );

    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(center_rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
        |ui| {
            ui.set_clip_rect(center_rect);
            ui.separator();
            if icon_button(ui, Icon::Grid, "通常ビューアーモードへ切替 (Ctrl+2)").clicked() {
                actions.push(DualFilerUiAction::SwitchToViewerMode);
            }
            if icon_button(ui, Icon::Settings, "設定 (Ctrl+,)").clicked() {
                actions.push(DualFilerUiAction::OpenSettings);
            }
            if icon_button(ui, Icon::HelpCircle, "ヘルプ (F1)").clicked() {
                actions.push(DualFilerUiAction::ShowHelp);
            }
            if icon_button(ui, Icon::Info, "XiVaView について (About)").clicked() {
                actions.push(DualFilerUiAction::ShowAbout);
            }
            ui.separator();
        },
    );

    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(right_rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
        |ui| {
            ui.set_clip_rect(right_rect);
            render_pane_top_half(ui, ctx, state, config, actions, events, PaneSide::Right);
        },
    );
}

#[allow(clippy::too_many_arguments)]
fn render_pane_top_half(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    state: &mut DualFilerState,
    config: &AppConfig,
    actions: &mut Vec<DualFilerUiAction>,
    events: &mut PaneEvents,
    side: PaneSide,
) {
    let is_active = state.active_side == side;
    let nav_enabled = state.pane(side).location.is_some();
    let has_forward = !state.pane(side).forward_stack.is_empty();
    let fav_path = state
        .pane(side)
        .current_folder_path()
        .map(|p| p.to_path_buf());
    let is_favorite = fav_path
        .as_ref()
        .is_some_and(|p| config.is_favorite(p));

    let tag = match side {
        PaneSide::Left => "[左]",
        PaneSide::Right => "[右]",
    };
    let accent = if is_active { ACTIVE_ACCENT } else { Color32::GRAY };
    ui.colored_label(accent, tag);

    // ── Navigation buttons ──
    if icon_button(ui, Icon::ArrowLeft, "戻る").clicked() && nav_enabled {
        events.pane_command = Some((side, PaneCommand::GoBack));
    }
    if icon_button(ui, Icon::ArrowRight, "進む").clicked() && has_forward {
        events.pane_command = Some((side, PaneCommand::GoForward));
    }
    if icon_button(ui, Icon::ArrowUp, "親フォルダへ").clicked() && nav_enabled {
        events.pane_command = Some((side, PaneCommand::GoUp));
    }
    if icon_button(ui, Icon::Refresh, "再読み込み").clicked() {
        events.pane_command = Some((side, PaneCommand::Refresh));
    }

    // ── Favorite toggle ──
    if icon_button_state(ui, fav_path.is_some(), is_favorite, Icon::StarFilled, "お気に入り")
        .clicked()
    {
        if let Some(p) = fav_path {
            actions.push(DualFilerUiAction::ToggleFavorite(p));
        }
    }

    // ── Sync opposite path button ──
    let sync_label = match side {
        PaneSide::Left => "=→",
        PaneSide::Right => "=←",
    };
    let sync_tip = "反対ペインをこのフォルダに揃える";
    if ui.button(sync_label).on_hover_text(sync_tip).clicked() {
        events.sync_side = Some(side);
    }

    // ── Path input + Filter input ──
    let submitted_path: Option<PathBuf>;
    let filter_changed: Option<String>;
    {
        let pane = state.pane_mut(side);
        let filter_w = 120.0;
        let clear_w = if pane.filter_query.is_empty() { 0.0 } else { 26.0 };
        let path_w = (ui.available_width() - filter_w - clear_w - 16.0).max(100.0);
        let path_resp = ui.add(
            egui::TextEdit::singleline(&mut pane.path_input)
                .desired_width(path_w)
                .hint_text("パスを入力してEnter"),
        );
        submitted_path = if path_resp.lost_focus() && ctx.input(|i| i.key_pressed(egui::Key::Enter))
        {
            Some(normalize_windows_path(Path::new(&pane.path_input)))
        } else {
            None
        };

        let filter_resp = ui.add(
            egui::TextEdit::singleline(&mut pane.filter_query)
                .desired_width(filter_w)
                .hint_text("Filter"),
        );
        if pane.focus_filter {
            filter_resp.request_focus();
            pane.focus_filter = false;
        }
        filter_changed = filter_resp.changed().then(|| pane.filter_query.clone());
    }

    if let Some(target) = submitted_path {
        match state
            .pane_mut(side)
            .navigate_to(BrowseLocation::Folder(target), true)
        {
            Ok(()) => {}
            Err(err) => state.status_message = format!("移動失敗: {}", err),
        }
    }
    if let Some(text) = filter_changed {
        let pane = state.pane_mut(side);
        pane.filter_query = text;
        pane.apply_filter();
    }

    // ── Filter clear ──
    if !state.pane(side).filter_query.is_empty()
        && ui.button("×").on_hover_text("フィルタをクリア").clicked()
    {
        let pane = state.pane_mut(side);
        pane.filter_query.clear();
        pane.apply_filter();
    }
}

// ───────────────────────── Status bar ────────────────────────────────────────

fn render_status_bar(ui: &mut egui::Ui, state: &DualFilerState) {
    ui.horizontal(|ui| {
        let active_label = match state.active_side {
            PaneSide::Left => "[左]",
            PaneSide::Right => "[右]",
        };
        ui.label(format!("アクティブペイン: {}", active_label));
        ui.separator();
        if !state.status_message.is_empty() {
            ui.label(&state.status_message);
        }
        ui.separator();
        let selected = state.active_pane().selected_rows.len();
        ui.label(format!("選択: {} 件", selected));
    });
}

// ───────────────────────── Panes ─────────────────────────────────────────────

#[allow(clippy::too_many_arguments)]
fn render_pane_side(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    state: &mut DualFilerState,
    config: &mut AppConfig,
    image_manager: &mut ImageManager,
    thumb_manager: &mut ThumbManager,
    actions: &mut Vec<DualFilerUiAction>,
    events: &mut PaneEvents,
    side: PaneSide,
    list_rects_out: &mut [Option<egui::Rect>; 2],
    rect_index: usize,
    any_other_modal_open: bool,
) {
    let pane_rect = ui.available_rect_before_wrap();
    let is_active = state.active_side == side;

    // Active-pane accent border.
    let border = if is_active {
        egui::Stroke::new(1.5_f32, ACTIVE_ACCENT)
    } else {
        egui::Stroke::new(1.0_f32, Color32::from_gray(58))
    };
    ui.painter()
        .rect_stroke(pane_rect, egui::CornerRadius::same(4), border, egui::StrokeKind::Inside);

    let expanded = state.pane(side).expanded_viewer;

    if expanded {
        render_expanded_pane(
            ui,
            ctx,
            state,
            image_manager,
            thumb_manager,
            actions,
            events,
            side,
            any_other_modal_open,
        );
        register_leftover_click(ui, pane_rect, events, side);
        return;
    }

    let inner_pane_rect = pane_rect.shrink(6.0);
    let col_gap = SPLITTER_GAP;
    let usable_w = (inner_pane_rect.width() - col_gap).max(160.0);

    let outer_ratio = match side {
        PaneSide::Left => config.dual_left_outer_ratio,
        PaneSide::Right => config.dual_right_outer_ratio,
    }
    .clamp(0.18, 0.72);
    let outer_w = (usable_w * outer_ratio).round().clamp(80.0, (usable_w - 80.0).max(80.0));

    let has_image_cursor = matches!(
        state.pane(side).cursor_media_entry().map(|e| e.kind),
        Some(MediaKind::Image)
    );

    let cursor_entry: Option<MediaEntry> = state.pane(side).cursor_media_entry().cloned();
    let metadata: Option<ImageMetadata> = if has_image_cursor {
        cursor_entry.as_ref().and_then(|e| image_manager.request_or_get_metadata(e).cloned())
    } else {
        None
    };

    // Mirrored layout:
    //   Left pane  = [ Outer (Preview + EXIF) | splitter | Inner (Fav/Drives + FileList) ]
    //   Right pane = [ Inner (Fav/Drives + FileList) | splitter | Outer (Preview + EXIF) ]
    let (outer_rect, splitter_rect, inner_rect) = match side {
        PaneSide::Left => {
            let outer = egui::Rect::from_min_max(
                inner_pane_rect.min,
                egui::pos2(inner_pane_rect.left() + outer_w, inner_pane_rect.bottom()),
            );
            let splitter = egui::Rect::from_min_max(
                egui::pos2(outer.right(), inner_pane_rect.top()),
                egui::pos2(outer.right() + col_gap, inner_pane_rect.bottom()),
            );
            let inner = egui::Rect::from_min_max(
                egui::pos2(splitter.right(), inner_pane_rect.top()),
                inner_pane_rect.max,
            );
            (outer, splitter, inner)
        }
        PaneSide::Right => {
            let inner_w = (usable_w - outer_w).max(80.0);
            let inner = egui::Rect::from_min_max(
                inner_pane_rect.min,
                egui::pos2(inner_pane_rect.left() + inner_w, inner_pane_rect.bottom()),
            );
            let splitter = egui::Rect::from_min_max(
                egui::pos2(inner.right(), inner_pane_rect.top()),
                egui::pos2(inner.right() + col_gap, inner_pane_rect.bottom()),
            );
            let outer = egui::Rect::from_min_max(
                egui::pos2(splitter.right(), inner_pane_rect.top()),
                inner_pane_rect.max,
            );
            (outer, splitter, inner)
        }
    };

    // Draggable vertical splitter between Outer (preview) and Inner (file list).
    let v_salt = match side {
        PaneSide::Left => "dual_left_outer_splitter",
        PaneSide::Right => "dual_right_outer_splitter",
    };
    let dx = render_vertical_splitter(ui, v_salt, splitter_rect);
    if dx.abs() > 0.0 {
        let new_outer_w = match side {
            PaneSide::Left => outer_w + dx,
            PaneSide::Right => outer_w - dx,
        };
        let new_ratio = (new_outer_w / usable_w).clamp(0.18, 0.72);
        match side {
            PaneSide::Left => config.dual_left_outer_ratio = new_ratio,
            PaneSide::Right => config.dual_right_outer_ratio = new_ratio,
        }
    }

    let preview_ratio = match side {
        PaneSide::Left => &mut config.dual_left_preview_ratio,
        PaneSide::Right => &mut config.dual_right_preview_ratio,
    };

    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(outer_rect)
            .layout(egui::Layout::top_down(egui::Align::LEFT)),
        |ui| {
            ui.set_clip_rect(outer_rect);
            render_outer_column(
                ui,
                outer_rect,
                preview_ratio,
                state,
                cursor_entry.as_ref(),
                metadata.as_ref(),
                image_manager,
                thumb_manager,
                actions,
                events,
                side,
            );
        },
    );

    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(inner_rect)
            .layout(egui::Layout::top_down(egui::Align::LEFT)),
        |ui| {
            ui.set_clip_rect(inner_rect);
            render_inner_column(
                ui,
                inner_rect,
                state,
                config,
                image_manager,
                actions,
                events,
                side,
                list_rects_out,
                rect_index,
            );
        },
    );

    // Activate pane on click inside (covered by row clicks, but also catch
    // clicks on leftover space for convenience).
    register_leftover_click(ui, pane_rect, events, side);
}

/// Renders a draggable vertical splitter and returns the horizontal drag delta.
fn render_vertical_splitter(ui: &mut egui::Ui, id_salt: &str, rect: egui::Rect) -> f32 {
    let resp = ui.interact(rect, ui.make_persistent_id(id_salt), egui::Sense::drag());
    if resp.hovered() || resp.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    let line_color = if resp.dragged() {
        ACTIVE_ACCENT
    } else if resp.hovered() {
        Color32::from_gray(135)
    } else {
        Color32::from_gray(52)
    };
    let x = rect.center().x;
    ui.painter().line_segment(
        [egui::pos2(x, rect.top() + 4.0), egui::pos2(x, rect.bottom() - 4.0)],
        egui::Stroke::new(if resp.hovered() || resp.dragged() { 2.0 } else { 1.0_f32 }, line_color),
    );
    if resp.dragged() {
        resp.drag_delta().x
    } else {
        0.0
    }
}

/// Renders a draggable horizontal splitter and returns the vertical drag delta.
fn render_horizontal_splitter(ui: &mut egui::Ui, id_salt: &str, rect: egui::Rect) -> f32 {
    let resp = ui.interact(rect, ui.make_persistent_id(id_salt), egui::Sense::drag());
    if resp.hovered() || resp.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
    }
    let line_color = if resp.dragged() {
        ACTIVE_ACCENT
    } else if resp.hovered() {
        Color32::from_gray(135)
    } else {
        Color32::from_gray(52)
    };
    let y = rect.center().y;
    ui.painter().line_segment(
        [egui::pos2(rect.left() + 4.0, y), egui::pos2(rect.right() - 4.0, y)],
        egui::Stroke::new(if resp.hovered() || resp.dragged() { 2.0 } else { 1.0_f32 }, line_color),
    );
    if resp.dragged() {
        resp.drag_delta().y
    } else {
        0.0
    }
}

/// Renders the Outer column of a pane: image preview card (top) plus the
/// file info & EXIF panel (bottom), separated by a draggable splitter.
#[allow(clippy::too_many_arguments)]
fn render_outer_column(
    child: &mut egui::Ui,
    col_rect: egui::Rect,
    preview_ratio: &mut f32,
    state: &DualFilerState,
    entry: Option<&MediaEntry>,
    metadata: Option<&ImageMetadata>,
    image_manager: &mut ImageManager,
    thumb_manager: &mut ThumbManager,
    actions: &mut Vec<DualFilerUiAction>,
    events: &mut PaneEvents,
    side: PaneSide,
) {
    let gap = SPLITTER_GAP;
    let usable_h = (col_rect.height() - gap).max(140.0);
    let top_h = (usable_h * preview_ratio.clamp(0.20, 0.82))
        .round()
        .clamp(70.0, (usable_h - 60.0).max(70.0));

    let preview_rect = egui::Rect::from_min_max(
        col_rect.min,
        egui::pos2(col_rect.right(), col_rect.top() + top_h),
    );
    let splitter_rect = egui::Rect::from_min_max(
        egui::pos2(col_rect.left(), preview_rect.bottom()),
        egui::pos2(col_rect.right(), preview_rect.bottom() + gap),
    );
    let info_rect = egui::Rect::from_min_max(
        egui::pos2(col_rect.left(), splitter_rect.bottom()),
        col_rect.max,
    );

    let h_salt = match side {
        PaneSide::Left => "dual_left_preview_splitter",
        PaneSide::Right => "dual_right_preview_splitter",
    };
    let dy = render_horizontal_splitter(child, h_salt, splitter_rect);
    if dy.abs() > 0.0 {
        *preview_ratio = ((top_h + dy) / usable_h).clamp(0.20, 0.82);
    }

    child.scope_builder(
        egui::UiBuilder::new()
            .max_rect(preview_rect)
            .layout(egui::Layout::top_down(egui::Align::LEFT)),
        |ui| {
            ui.set_clip_rect(preview_rect);
            render_preview_card(
                ui,
                state,
                entry,
                image_manager,
                thumb_manager,
                actions,
                events,
                side,
            );
        },
    );

    child.scope_builder(
        egui::UiBuilder::new()
            .max_rect(info_rect)
            .layout(egui::Layout::top_down(egui::Align::LEFT)),
        |ui| {
            ui.set_clip_rect(info_rect);
            render_file_info(ui, side, entry, metadata);
        },
    );
}

/// Renders the Inner column of a pane: Favorites & Drives (top) plus the
/// file list (bottom), separated by a draggable splitter.
#[allow(clippy::too_many_arguments)]
fn render_inner_column(
    child: &mut egui::Ui,
    col_rect: egui::Rect,
    state: &mut DualFilerState,
    config: &mut AppConfig,
    image_manager: &mut ImageManager,
    actions: &mut Vec<DualFilerUiAction>,
    events: &mut PaneEvents,
    side: PaneSide,
    list_rects_out: &mut [Option<egui::Rect>; 2],
    rect_index: usize,
) {
    let gap = SPLITTER_GAP;
    let max_fav_h = (col_rect.height() - gap - 100.0).max(60.0).min(420.0);
    let stored_fav_h = match side {
        PaneSide::Left => config.dual_left_fav_height,
        PaneSide::Right => config.dual_right_fav_height,
    };
    let fav_h = stored_fav_h.clamp(60.0, max_fav_h);

    let fav_rect = egui::Rect::from_min_max(
        col_rect.min,
        egui::pos2(col_rect.right(), col_rect.top() + fav_h),
    );
    let splitter_rect = egui::Rect::from_min_max(
        egui::pos2(col_rect.left(), fav_rect.bottom()),
        egui::pos2(col_rect.right(), fav_rect.bottom() + gap),
    );
    let list_rect = egui::Rect::from_min_max(
        egui::pos2(col_rect.left(), splitter_rect.bottom()),
        col_rect.max,
    );

    let fav_salt = match side {
        PaneSide::Left => "dual_left_fav_splitter",
        PaneSide::Right => "dual_right_fav_splitter",
    };
    let dy = render_horizontal_splitter(child, fav_salt, splitter_rect);
    if dy.abs() > 0.0 {
        let new_h = (fav_h + dy).clamp(60.0, max_fav_h);
        match side {
            PaneSide::Left => config.dual_left_fav_height = new_h,
            PaneSide::Right => config.dual_right_fav_height = new_h,
        }
    }

    let font_size = config.file_list_font_size;

    child.scope_builder(
        egui::UiBuilder::new()
            .max_rect(fav_rect)
            .layout(egui::Layout::top_down(egui::Align::LEFT)),
        |ui| {
            ui.set_clip_rect(fav_rect);
            render_favorites_and_drives(ui, state, config, events, side);
        },
    );

    list_rects_out[rect_index] = Some(list_rect);

    child.scope_builder(
        egui::UiBuilder::new()
            .max_rect(list_rect)
            .layout(egui::Layout::top_down(egui::Align::LEFT)),
        |ui| {
            ui.set_clip_rect(list_rect);
            render_file_list(ui, state, image_manager, actions, events, side, font_size);
        },
    );

    // Highlight the drop target while dragging into this pane.
    let hovering_target = state.drag_payload.as_ref().is_some_and(|p| {
        p.source_side != side
            && child.input(|i| {
                i.pointer
                    .hover_pos()
                    .map_or(false, |pos| list_rect.contains(pos))
            })
    });
    if hovering_target {
        child.painter().rect_stroke(
            list_rect.shrink(1.0),
            egui::CornerRadius::same(4),
            egui::Stroke::new(2.0_f32, ACTIVE_ACCENT),
            egui::StrokeKind::Inside,
        );
    }
}

fn render_preview_card(
    ui: &mut egui::Ui,
    _state: &DualFilerState,
    entry: Option<&MediaEntry>,
    image_manager: &mut ImageManager,
    thumb_manager: &mut ThumbManager,
    actions: &mut Vec<DualFilerUiAction>,
    events: &mut PaneEvents,
    side: PaneSide,
) {
    let Some(entry) = entry else {
        ui.centered_and_justified(|ui| {
            ui.colored_label(MUTED_TEXT, "メディアを選択してください");
        });
        return;
    };

    let desired = egui::vec2(ui.available_width(), ui.available_height());
    let (rect, response) = ui.allocate_exact_size(desired, egui::Sense::click());
    let painter = ui.painter();

    painter.rect_filled(rect, egui::CornerRadius::same(6), CARD_FILL);
    painter.rect_stroke(
        rect,
        egui::CornerRadius::same(6),
        egui::Stroke::new(1.0_f32, CARD_BORDER),
        egui::StrokeKind::Inside,
    );

    // Resolve the texture to draw (full-res frame preferred, thumb fallback).
    let mut tex: Option<egui::TextureHandle> = None;
    match entry.kind {
        MediaKind::Image => {
            image_manager.ensure_requested(entry);
            let mut full_ready = false;
            tex = match image_manager.request_or_get(entry) {
                ImageStatus::Ready(loaded) => {
                    full_ready = true;
                    loaded.frames.first().map(|f| f.texture.clone())
                }
                ImageStatus::Failed(_) => None,
                ImageStatus::Loading => None,
            };
            if full_ready {
                prefetch_pane_neighbors(_state.pane(side), image_manager);
            }
            if tex.is_none() {
                if let ThumbStatus::Ready(t) = thumb_manager.request_or_get(entry) {
                    tex = Some(t.clone());
                }
            }
        }
        MediaKind::Video => {
            if let ThumbStatus::Ready(t) = thumb_manager.request_or_get(entry) {
                tex = Some(t.clone());
            }
        }
        MediaKind::Archive => {}
    }

    if let Some(tex) = tex {
        let image_rect = fit_rect(rect.shrink(6.0), tex.size_vec2());
        painter.image(
            tex.id(),
            image_rect,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    } else {
        let label = match entry.kind {
            MediaKind::Archive => format!("[{}] {}", kind_badge(entry.kind), entry.name),
            MediaKind::Image | MediaKind::Video => {
                format!("[{}] {} (プレビュー生成中...)", kind_badge(entry.kind), entry.name)
            }
        };
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            label,
            egui::FontId::proportional(13.0),
            MUTED_TEXT,
        );
    }

    if response.double_clicked() {
        match entry.kind {
            MediaKind::Image => events.expand_viewer = Some((side, true)),
            MediaKind::Video => actions.push(DualFilerUiAction::OpenExternal(
                entry
                    .source
                    .as_file_path()
                    .map(PathBuf::from)
                    .unwrap_or_default(),
            )),
            MediaKind::Archive => {
                if let Some(path) = entry.source.as_file_path() {
                    events.navigate = Some((side, BrowseLocation::Archive(path.to_path_buf())));
                    events.set_active = Some(side);
                }
            }
        }
    }
}

fn render_file_info(
    ui: &mut egui::Ui,
    side: PaneSide,
    entry: Option<&MediaEntry>,
    metadata: Option<&ImageMetadata>,
) {
    let Some(entry) = entry else {
        ui.centered_and_justified(|ui| {
            ui.colored_label(MUTED_TEXT, "項目を選択してください");
        });
        return;
    };

    let salt = match side {
        PaneSide::Left => "dual_left_info",
        PaneSide::Right => "dual_right_info",
    };

    egui::ScrollArea::vertical()
        .id_salt(format!("{salt}_scroll"))
        .auto_shrink([false, false])
        .show(ui, |ui| render_metadata_with_id(ui, salt, entry, metadata));
}

fn render_favorites_and_drives(
    ui: &mut egui::Ui,
    state: &mut DualFilerState,
    config: &AppConfig,
    events: &mut PaneEvents,
    side: PaneSide,
) {
    let rect = ui.available_rect_before_wrap();
    ui.painter()
        .rect_filled(rect, egui::CornerRadius::same(4), Color32::from_gray(30));
    ui.painter().rect_stroke(
        rect,
        egui::CornerRadius::same(4),
        egui::Stroke::new(1.0_f32, CARD_BORDER),
        egui::StrokeKind::Inside,
    );

    let inner_rect = rect.shrink(6.0);
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(inner_rect)
            .layout(egui::Layout::top_down(egui::Align::LEFT)),
        |ui| {
            ui.set_clip_rect(inner_rect);
            ui.label(
                egui::RichText::new("お気に入り / ドライブ")
                    .small()
                    .strong()
                    .color(Color32::from_gray(190)),
            );
            ui.add_space(2.0);

            let pane = state.pane(side);
            let current = pane.location.as_ref().map(|l| l.path().to_path_buf());
            let drives: Vec<crate::fs_win::DriveInfo> = state.drives.clone();
            let favorites: Vec<PathBuf> = config.favorites.clone();

            let mut navigate: Option<PathBuf> = None;

            let salt = match side {
                PaneSide::Left => "dual_left_fav_drives",
                PaneSide::Right => "dual_right_fav_drives",
            };

            egui::ScrollArea::vertical()
                .id_salt(salt)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for fav in &favorites {
                        let is_current = current.as_ref().is_some_and(|p| {
                            p.to_string_lossy()
                                .eq_ignore_ascii_case(&fav.to_string_lossy())
                        });
                        let label = format!("★ {}", fav.display());
                        if ui.selectable_label(is_current, label).clicked() {
                            navigate = Some(fav.clone());
                        }
                    }

                    if !favorites.is_empty() && !drives.is_empty() {
                        ui.separator();
                    }

                    for drive in &drives {
                        let is_current = current.as_ref().is_some_and(|p| {
                            p.to_string_lossy()
                                .eq_ignore_ascii_case(&drive.path.to_string_lossy())
                        });
                        let label = format!("{} ({})", drive.name, drive.path.display());
                        if ui.selectable_label(is_current, label).clicked() {
                            navigate = Some(drive.path.clone());
                        }
                    }
                });

            if let Some(path) = navigate {
                events.navigate = Some((side, BrowseLocation::Folder(path)));
                events.set_active = Some(side);
            }
        },
    );
}

#[derive(Clone, Copy)]
struct FileListColumns {
    name_w: f32,
    date_w: f32,
    show_size: bool,
    size_w: f32,
}

impl FileListColumns {
    fn compute(avail_w: f32, font_size: f32) -> Self {
        let scale = (font_size / 12.5).max(0.85);
        let date_w = (116.0 * scale).round();
        let raw_size_w = (68.0 * scale).round();
        let show_size = avail_w >= (date_w + raw_size_w + 110.0);
        let size_w = if show_size { raw_size_w } else { 0.0 };
        let name_w = (avail_w - date_w - size_w - 14.0).max(80.0);
        Self {
            name_w,
            date_w,
            show_size,
            size_w,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_file_list(
    ui: &mut egui::Ui,
    state: &mut DualFilerState,
    _image_manager: &mut ImageManager,
    actions: &mut Vec<DualFilerUiAction>,
    events: &mut PaneEvents,
    side: PaneSide,
    font_size: f32,
) {
    let font_size = font_size.clamp(9.0, 22.0);
    let row_height = file_list_row_height(font_size);
    let avail_w = ui.available_width().max(180.0);
    let cols = FileListColumns::compute(avail_w, font_size);
    let pane = state.pane_mut(side);

    // Column headers aligned with row columns (click toggles sort order).
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        sort_header(
            ui,
            pane.sort_key,
            pane.sort_order,
            SortKey::Name,
            "名前",
            cols.name_w,
            events,
            side,
        );
        sort_header(
            ui,
            pane.sort_key,
            pane.sort_order,
            SortKey::Modified,
            "更新日時",
            cols.date_w,
            events,
            side,
        );
        if cols.show_size {
            sort_header(
                ui,
                pane.sort_key,
                pane.sort_order,
                SortKey::Size,
                "サイズ",
                cols.size_w,
                events,
                side,
            );
        }
    });
    ui.separator();

    let filtered: Vec<usize> = pane.filtered_indices.clone();
    let cursor_pos = pane.cursor_pos;
    let scroll_to_cursor = pane.pending_scroll_to_cursor;
    pane.pending_scroll_to_cursor = false;

    let row_step = row_height + ui.spacing().item_spacing.y;

    let list_scroll_salt = match side {
        PaneSide::Left => "dual_left_file_list_scroll",
        PaneSide::Right => "dual_right_file_list_scroll",
    };

    egui::ScrollArea::vertical()
        .id_salt(list_scroll_salt)
        .auto_shrink([false, false])
        .max_height(ui.available_height().max(40.0))
        .show(ui, |ui| {
            for (pos, &row_idx) in filtered.iter().enumerate() {
                render_row(
                    ui,
                    row_idx,
                    pos,
                    pane,
                    actions,
                    events,
                    side,
                    font_size,
                    row_height,
                    cols,
                );
            }

            if scroll_to_cursor {
                if let Some(pos) = cursor_pos.filter(|p| *p < filtered.len()) {
                    let target_y = ui.max_rect().top() + pos as f32 * row_step;
                    let target_rect = egui::Rect::from_min_size(
                        egui::pos2(ui.max_rect().left(), target_y),
                        egui::vec2(1.0, row_height),
                    );
                    ui.scroll_to_rect(target_rect, None);
                }
            }
        });
}

#[allow(clippy::too_many_arguments)]
fn render_row(
    ui: &mut egui::Ui,
    row_idx: usize,
    filtered_pos: usize,
    pane: &mut FilerPaneState,
    actions: &mut Vec<DualFilerUiAction>,
    events: &mut PaneEvents,
    side: PaneSide,
    font_size: f32,
    row_height: f32,
    cols: FileListColumns,
) {
    let row = match pane.rows.get(row_idx) {
        Some(row) => row.clone(),
        None => return,
    };

    let selected = pane.selected_rows.contains(&row_idx);
    let is_cursor = pane.cursor_pos == Some(filtered_pos);
    let sub_font_size = (font_size - 1.0).max(8.5);

    let resp = ui.allocate_response(
        egui::vec2(ui.available_width(), row_height),
        egui::Sense::click_and_drag(),
    );
    let rect = resp.rect;

    let hovered = resp.hovered() && !resp.clicked();
    let bg = if selected {
        ACTIVE_ACCENT.linear_multiply(0.45)
    } else if is_cursor {
        Color32::from_gray(55)
    } else if hovered {
        Color32::from_gray(46)
    } else if filtered_pos % 2 == 1 {
        Color32::from_gray(32)
    } else {
        Color32::TRANSPARENT
    };
    if bg != Color32::TRANSPARENT {
        ui.painter()
            .rect_filled(rect, egui::CornerRadius::ZERO, bg);
    }
    if is_cursor {
        ui.painter().rect_stroke(
            rect,
            egui::CornerRadius::ZERO,
            egui::Stroke::new(1.0_f32, ACTIVE_ACCENT.linear_multiply(0.75)),
            egui::StrokeKind::Inside,
        );
    }

    let name_rect = egui::Rect::from_min_size(rect.min, egui::vec2(cols.name_w, rect.height()));
    let date_rect = egui::Rect::from_min_size(
        egui::pos2(rect.min.x + cols.name_w, rect.min.y),
        egui::vec2(cols.date_w, rect.height()),
    );

    let (name_text, date_text, size_text, name_color) = match &row {
        FilerRow::ParentDir => (
            "..".to_string(),
            String::new(),
            "<UP>".to_string(),
            MUTED_TEXT,
        ),
        FilerRow::SubFolder(entry) => {
            let (prefix, tag, col) = if entry.is_archive {
                ("[書庫] ", "<ZIP>", Color32::from_rgb(175, 205, 240))
            } else {
                ("[DIR] ", "<DIR>", Color32::from_rgb(235, 210, 140))
            };
            (
                format!("{}{}", prefix, entry.name),
                String::new(),
                tag.to_string(),
                if selected { Color32::WHITE } else { col },
            )
        }
        FilerRow::Media(entry) => {
            let prefix = match entry.kind {
                MediaKind::Video => "[動] ",
                MediaKind::Archive => "[書庫] ",
                MediaKind::Image => "",
            };
            (
                format!("{}{}", prefix, entry.name),
                crate::fs_win::format_modified_local(entry.modified_unix, false),
                format_file_size(entry.size),
                if selected { Color32::WHITE } else { Color32::LIGHT_GRAY },
            )
        }
    };

    let sub_color = if selected {
        Color32::WHITE
    } else {
        Color32::from_gray(175)
    };

    let painter = ui.painter();
    painter.with_clip_rect(name_rect).text(
        egui::pos2(name_rect.min.x + 6.0, name_rect.center().y),
        egui::Align2::LEFT_CENTER,
        &name_text,
        egui::FontId::proportional(font_size),
        name_color,
    );

    if !date_text.is_empty() {
        painter.with_clip_rect(date_rect).text(
            egui::pos2(date_rect.min.x + 4.0, date_rect.center().y),
            egui::Align2::LEFT_CENTER,
            &date_text,
            egui::FontId::monospace(sub_font_size),
            sub_color,
        );
    }

    if cols.show_size && !size_text.is_empty() {
        let size_rect = egui::Rect::from_min_size(
            egui::pos2(rect.min.x + cols.name_w + cols.date_w, rect.min.y),
            egui::vec2(cols.size_w, rect.height()),
        );
        painter.with_clip_rect(size_rect).text(
            egui::pos2(size_rect.max.x - 4.0, size_rect.center().y),
            egui::Align2::RIGHT_CENTER,
            &size_text,
            egui::FontId::proportional(sub_font_size),
            sub_color,
        );
    }

    let resp = match &row {
        FilerRow::Media(entry) => resp.on_hover_text(format!(
            "{}\n更新日時: {}\nサイズ: {}",
            entry.name,
            crate::fs_win::format_modified_local(entry.modified_unix, true),
            format_file_size(entry.size),
        )),
        FilerRow::SubFolder(entry) => resp.on_hover_text(entry.path.display().to_string()),
        FilerRow::ParentDir => resp,
    };

    if resp.drag_started() && !row.is_parent() {
        events.set_active = Some(side);
        events.start_drag = Some((side, drag_paths_for_row(pane, row_idx)));
    }

    if !row.is_parent() {
        let paths = selection_or_row_paths(pane, row_idx);
        resp.context_menu(|ui| {
            if !paths.is_empty() {
                if ui.button("反対ペインへコピー").clicked() {
                    events.transfer_paths = Some((paths.clone(), side, false));
                    ui.close_menu();
                }
                if ui.button("反対ペインへ移動").clicked() {
                    events.transfer_paths = Some((paths.clone(), side, true));
                    ui.close_menu();
                }
                ui.separator();
                if ui.button("リネーム...").clicked() {
                    if let Some(path) = paths.first().cloned() {
                        let name = path
                            .file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_else(|| path.display().to_string());
                        events.open_dialog = Some(DualFilerDialog::Rename {
                            side,
                            target_path: path,
                            new_name: name,
                            error: None,
                            focus_requested: true,
                        });
                    }
                    ui.close_menu();
                }
                if ui.button("削除 (ゴミ箱へ)").clicked() {
                    events.delete = Some((side, paths.clone(), false));
                    ui.close_menu();
                }
                ui.separator();
                if ui.button("Explorer で表示").clicked() {
                    if let Some(path) = paths.first().cloned() {
                        actions.push(DualFilerUiAction::RevealInExplorer(path));
                    }
                    ui.close_menu();
                }
            }
        });
    }

    if resp.double_clicked() {
        match &row {
            FilerRow::ParentDir => events.pane_command = Some((side, PaneCommand::GoUp)),
            FilerRow::SubFolder(entry) => {
                let loc = if entry.is_archive {
                    BrowseLocation::Archive(entry.path.clone())
                } else {
                    BrowseLocation::Folder(entry.path.clone())
                };
                events.navigate = Some((side, loc));
                events.set_active = Some(side);
            }
            FilerRow::Media(entry) => match entry.kind {
                MediaKind::Image => events.expand_viewer = Some((side, true)),
                MediaKind::Video => actions.push(DualFilerUiAction::OpenExternal(
                    entry
                        .source
                        .as_file_path()
                        .map(PathBuf::from)
                        .unwrap_or_default(),
                )),
                MediaKind::Archive => {
                    if let Some(path) = entry.source.as_file_path() {
                        events.navigate = Some((side, BrowseLocation::Archive(path.to_path_buf())));
                        events.set_active = Some(side);
                    }
                }
            },
        }
        return;
    }

    if resp.clicked() {
        events.set_active = Some(side);
        let mods = ui.input(|i| (i.modifiers.ctrl || i.modifiers.command, i.modifiers.shift));
        match row {
            FilerRow::ParentDir => {
                pane.cursor_pos = Some(filtered_pos);
                pane.selected_rows.clear();
                pane.selection_anchor = None;
            }
            _ => {
                if mods.1 {
                    pane.select_range_with_mode(filtered_pos, mods.0);
                } else if mods.0 {
                    pane.toggle_select(filtered_pos);
                } else {
                    pane.select_single(filtered_pos);
                }
            }
        }
    }
}

fn drag_paths_for_row(pane: &FilerPaneState, row_idx: usize) -> Vec<PathBuf> {
    selection_or_row_paths(pane, row_idx)
}

fn selection_or_row_paths(pane: &FilerPaneState, row_idx: usize) -> Vec<PathBuf> {
    if pane.selected_rows.contains(&row_idx) {
        pane.selected_file_paths()
    } else {
        pane.rows
            .get(row_idx)
            .and_then(|r| r.as_file_path())
            .map(|p| vec![p.to_path_buf()])
            .unwrap_or_default()
    }
}

#[allow(clippy::too_many_arguments)]
fn sort_header(
    ui: &mut egui::Ui,
    active_key: SortKey,
    active_order: SortOrder,
    key: SortKey,
    label: &str,
    width: f32,
    events: &mut PaneEvents,
    side: PaneSide,
) {
    let active = active_key == key;
    let arrow = if active {
        if matches!(active_order, SortOrder::Asc) {
            " ▲"
        } else {
            " ▼"
        }
    } else {
        ""
    };
    let color = if active {
        Color32::from_rgb(150, 200, 255)
    } else {
        Color32::from_gray(196)
    };
    let btn = egui::Button::new(egui::RichText::new(format!("{}{}", label, arrow)).color(color).strong())
        .frame(false);
    if ui.add_sized([width, 22.0], btn).clicked() {
        let new_order = if active {
            match active_order {
                SortOrder::Asc => SortOrder::Desc,
                SortOrder::Desc => SortOrder::Asc,
            }
        } else {
            match key {
                SortKey::Modified | SortKey::Size => SortOrder::Desc,
                SortKey::Name | SortKey::Extension => SortOrder::Asc,
            }
        };
        events.sort = Some((side, key, new_order));
    }
}

// ───────────────────────── Center action bar ─────────────────────────────────

fn render_center_bar(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    state: &mut DualFilerState,
    events: &mut PaneEvents,
) {
    let pane_rect = ui.available_rect_before_wrap();
    ui.painter()
        .rect_filled(pane_rect, egui::CornerRadius::same(4), Color32::from_gray(24));
    ui.painter().rect_stroke(
        pane_rect,
        egui::CornerRadius::same(4),
        egui::Stroke::new(1.0_f32, Color32::from_gray(52)),
        egui::StrokeKind::Inside,
    );

    let btn_w = (pane_rect.width() - 12.0).max(40.0);
    let btn_size = egui::vec2(btn_w, 30.0);

    let bottom_zone_h = 48.0;
    let group_h = 30.0 * 4.0 + 8.0 * 3.0 + 18.0; // 4 buttons + spacings + separator
    let usable_bottom = (pane_rect.bottom() - bottom_zone_h - 8.0).max(pane_rect.top() + 60.0);
    let center_top = ((pane_rect.top() + usable_bottom - group_h) * 0.5)
        .max(pane_rect.top() + 12.0);
    let top_rect = egui::Rect::from_min_max(
        egui::pos2(pane_rect.left() + 6.0, center_top),
        egui::pos2(pane_rect.right() - 6.0, usable_bottom),
    );
    let bottom_rect = egui::Rect::from_min_max(
        egui::pos2(pane_rect.left() + 6.0, pane_rect.bottom() - bottom_zone_h),
        egui::pos2(pane_rect.right() - 6.0, pane_rect.bottom() - 8.0),
    );

    let pane = state.active_pane();
    let has_selection = !pane.selected_file_paths().is_empty();
    let is_folder_pane = pane.current_folder_path().is_some();
    let opposite_is_folder = state
        .pane(state.active_side.opposite())
        .current_folder_path()
        .is_some();

    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(top_rect)
            .layout(egui::Layout::top_down(egui::Align::Center)),
        |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;

            let copy_label = match state.active_side {
                PaneSide::Left => "Copy →",
                PaneSide::Right => "← Copy",
            };
            if ui
                .add_enabled(
                    has_selection && opposite_is_folder,
                    egui::Button::new(copy_label).min_size(btn_size),
                )
                .on_hover_text("反対ペインへコピー (F5 / C)")
                .clicked()
            {
                events.transfer_paths = Some((
                    state.active_pane().selected_file_paths(),
                    state.active_side,
                    false,
                ));
            }

            let move_label = match state.active_side {
                PaneSide::Left => "Move →",
                PaneSide::Right => "← Move",
            };
            if ui
                .add_enabled(
                    has_selection && opposite_is_folder,
                    egui::Button::new(move_label).min_size(btn_size),
                )
                .on_hover_text("反対ペインへ移動 (F6 / M)")
                .clicked()
            {
                events.transfer_paths = Some((
                    state.active_pane().selected_file_paths(),
                    state.active_side,
                    true,
                ));
            }

            ui.add_space(4.0);
            ui.separator();
            ui.add_space(4.0);

            if ui
                .add_enabled(has_selection, egui::Button::new("リネーム").min_size(btn_size))
                .on_hover_text("名前の変更 (F2)")
                .clicked()
            {
                if let Some(path) = active_pane_first_path(state) {
                    let name = path
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_else(|| path.display().to_string());
                    events.open_dialog = Some(DualFilerDialog::Rename {
                        side: state.active_side,
                        target_path: path,
                        new_name: name,
                        error: None,
                        focus_requested: true,
                    });
                }
            }

            if ui
                .add_enabled(
                    is_folder_pane,
                    egui::Button::new("新規フォルダ").min_size(btn_size),
                )
                .on_hover_text("「新規フォルダ」を作成 (F7)")
                .clicked()
            {
                if let Some(dir) = state
                    .active_pane()
                    .current_folder_path()
                    .map(|p| p.to_path_buf())
                {
                    events.create_new_folder = Some((state.active_side, dir));
                }
            }
        },
    );

    // Delete sits isolated at the very bottom of the centre bar (anti-mis-click).
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(bottom_rect)
            .layout(egui::Layout::bottom_up(egui::Align::Center)),
        |ui| {
            let del = ui
                .add_enabled(
                    has_selection,
                    egui::Button::new(egui::RichText::new("Del").color(WARN_RED))
                        .min_size(btn_size)
                        .stroke(egui::Stroke::new(1.2_f32, WARN_RED)),
                )
                .on_hover_text("ゴミ箱へ移動 (Del)\n※ Shift+クリックで完全削除");
            if del.clicked() {
                let permanent = ctx.input(|i| i.modifiers.shift);
                let paths = state.active_pane().selected_file_paths();
                if !paths.is_empty() {
                    events.delete = Some((state.active_side, paths, permanent));
                }
            }
        },
    );
}

fn active_pane_first_path(state: &DualFilerState) -> Option<PathBuf> {
    state
        .active_pane()
        .selected_file_paths()
        .into_iter()
        .next()
        .filter(|p| p.exists())
}

// ───────────────────────── Expanded viewer pane ──────────────────────────────

/// Prefetches up to 2 image entries before and 2 after the pane's current cursor.
fn prefetch_pane_neighbors(pane: &FilerPaneState, image_manager: &mut ImageManager) {
    let Some(cur) = pane.cursor_pos else {
        return;
    };
    let n = pane.filtered_indices.len();
    if cur >= n {
        return;
    }

    let mut back = 0usize;
    let mut i = cur;
    while i > 0 && back < 2 {
        i -= 1;
        if let Some(FilerRow::Media(entry)) = pane.filtered_indices.get(i).and_then(|&idx| pane.rows.get(idx)) {
            if entry.kind == MediaKind::Image {
                image_manager.prefetch_entry(entry);
                back += 1;
            }
        }
    }

    let mut fwd = 0usize;
    let mut j = cur;
    while j + 1 < n && fwd < 2 {
        j += 1;
        if let Some(FilerRow::Media(entry)) = pane.filtered_indices.get(j).and_then(|&idx| pane.rows.get(idx)) {
            if entry.kind == MediaKind::Image {
                image_manager.prefetch_entry(entry);
                fwd += 1;
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_expanded_pane(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    state: &mut DualFilerState,
    image_manager: &mut ImageManager,
    thumb_manager: &mut ThumbManager,
    actions: &mut Vec<DualFilerUiAction>,
    events: &mut PaneEvents,
    side: PaneSide,
    any_other_modal_open: bool,
) {
    let input_blocked = any_other_modal_open
        || !matches!(state.dialog, DualFilerDialog::None)
        || state.active_side != side;

    let pane = state.pane_mut(side);
    let Some(entry) = pane.cursor_media_entry().cloned() else {
        ui.centered_and_justified(|ui| {
            ui.colored_label(MUTED_TEXT, "メディアを選択してください");
        });
        events.expand_viewer = Some((side, false));
        return;
    };

    let (idx, total) = pane.media_position_info();
    let idx_display = format!("{} / {}", idx.max(1), total.max(idx.max(1)));

    image_manager.ensure_requested(&entry);
    if image_manager.is_ready(&entry.source) {
        prefetch_pane_neighbors(pane, image_manager);
    }

    let metadata = image_manager.request_or_get_metadata(&entry).cloned();
    let fallback_thumb = thumb_manager
        .get_ready_texture(&entry.source)
        .map(|t| (t.id(), t.size_vec2()))
        .or_else(|| match thumb_manager.request_or_get(&entry) {
            ThumbStatus::Ready(t) => Some((t.id(), t.size_vec2())),
            _ => None,
        });
    let full_status = image_manager.request_or_get(&entry);

    let chrome = crate::ui::viewer::ViewerChromeOptions {
        is_detached: false,
        index_display: &idx_display,
        input_blocked,
    };

    let viewer_actions = crate::ui::viewer::render_viewer(
        ui,
        ctx,
        &mut pane.viewer_state,
        Some(&entry),
        full_status,
        fallback_thumb,
        metadata.as_ref(),
        &chrome,
    );

    for action in viewer_actions {
        match action {
            crate::ui::viewer::ViewerAction::Close => {
                events.expand_viewer = Some((side, false));
            }
            crate::ui::viewer::ViewerAction::Prev => {
                pane.goto_prev_media();
            }
            crate::ui::viewer::ViewerAction::Next => {
                pane.goto_next_media();
            }
            crate::ui::viewer::ViewerAction::DeleteCurrent { permanent } => {
                let paths = pane.selected_file_paths();
                if !paths.is_empty() {
                    events.delete = Some((side, paths, permanent));
                }
            }
            crate::ui::viewer::ViewerAction::RevealInExplorer => {
                if let Some(path) = entry.source.as_file_path() {
                    actions.push(DualFilerUiAction::RevealInExplorer(path.to_path_buf()));
                }
            }
            _ => {}
        }
    }
}

fn kind_badge(kind: MediaKind) -> &'static str {
    match kind {
        MediaKind::Image => "IMG",
        MediaKind::Video => "VIDEO",
        MediaKind::Archive => "ZIP",
    }
}

fn register_leftover_click(
    ui: &mut egui::Ui,
    pane_rect: egui::Rect,
    events: &mut PaneEvents,
    side: PaneSide,
) {
    let clicked_inside = ui.input(|i| {
        let pos = i.pointer.latest_pos();
        pos.map_or(false, |p| pane_rect.contains(p) && i.pointer.any_released())
    });
    if clicked_inside {
        events.set_active = Some(side);
    }
}

// ───────────────────────── Drag & drop ───────────────────────────────────────

fn handle_drag_drop(
    ctx: &egui::Context,
    state: &mut DualFilerState,
    events: &mut PaneEvents,
    list_rects: &[Option<egui::Rect>; 2],
) {
    let Some(payload) = state.drag_payload.clone() else {
        return;
    };

    let is_copy = ctx.input(|i| i.modifiers.ctrl);
    let pointer_pos = ctx.input(|i| i.pointer.hover_pos());

    let target_rect = match payload.source_side {
        PaneSide::Left => list_rects[1],
        PaneSide::Right => list_rects[0],
    };

    let hovering_target = pointer_pos
        .and_then(|p| target_rect.filter(|r| r.contains(p)))
        .is_some();

    // Floating drag badge.
    let badge_pos = pointer_pos.unwrap_or_else(|| egui::pos2(160.0, 160.0))
        + egui::vec2(14.0, 10.0);
    let badge_text = if is_copy {
        format!("{} 件をコピー", payload.paths.len())
    } else {
        format!("{} 件を移動 (Ctrlでコピー)", payload.paths.len())
    };

    egui::Area::new(egui::Id::new("dual_filer_drag_badge"))
        .order(egui::Order::Tooltip)
        .fixed_pos(badge_pos)
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(if is_copy {
                    Color32::from_rgb(24, 92, 54)
                } else {
                    Color32::from_rgb(28, 60, 120)
                })
                .stroke(egui::Stroke::new(1.0_f32, ACTIVE_ACCENT))
                .show(ui, |ui| {
                    ui.label(egui::RichText::new(badge_text).color(Color32::WHITE));
                });
        });

    // Drop handling.
    if ctx.input(|i| i.pointer.any_released()) {
        if hovering_target {
            events.drop_request = Some((payload.source_side, payload.paths, is_copy));
        }
        state.drag_payload = None;
    }
}

// ───────────────────────── Dialogs ───────────────────────────────────────────

/// Renders all modal dialogs owned by [`DualFilerState::dialog`].
pub fn render_dual_filer_dialogs(ctx: &egui::Context, state: &mut DualFilerState) {
    let dialog = state.dialog.clone();

    match dialog {
        DualFilerDialog::Rename {
            side,
            target_path,
            new_name,
            error,
            focus_requested,
        } => {
            let mut name = new_name;
            let mut want_focus = focus_requested;
            let mut err = error;
            let mut action: Option<DialogOutcome> = None;

            egui::Window::new("リネーム")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    let mut output = egui::TextEdit::singleline(&mut name)
                        .desired_width(280.0)
                        .show(ui);
                    if want_focus {
                        output.response.request_focus();
                        let stem_len = crate::ui::file_dialogs::rename_stem_char_len(
                            &name,
                            target_path.is_dir(),
                        );
                        output.state.cursor.set_char_range(Some(
                            egui::text::CCursorRange::two(
                                egui::text::CCursor::new(0),
                                egui::text::CCursor::new(stem_len),
                            ),
                        ));
                        output.state.store(ui.ctx(), output.response.id);
                        want_focus = false;
                    }
                    if output.response.changed() {
                        err = None;
                    }

                    if let Some(msg) = err.as_deref() {
                        ui.colored_label(Color32::LIGHT_RED, msg);
                    }

                    let enter = ctx.input(|i| i.key_pressed(egui::Key::Enter));
                    let cancel = ctx.input(|i| i.key_pressed(egui::Key::Escape));

                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.button("OK (Enter)").clicked() || enter {
                            action = Some(DialogOutcome::Rename {
                                side,
                                target_path: target_path.clone(),
                                name: name.clone(),
                            });
                        }
                        if ui.button("キャンセル (Esc)").clicked() || cancel {
                            action = Some(DialogOutcome::Cancel);
                        }
                    });
                });

            match action {
                Some(DialogOutcome::Rename {
                    side,
                    target_path,
                    name: submitted,
                }) => match state.execute_rename(side, &target_path, &submitted) {
                    Ok(msg) => {
                        state.status_message = msg;
                        state.dialog = DualFilerDialog::None;
                    }
                    Err(err_msg) => {
                        if let DualFilerDialog::Rename {
                            new_name: stored_name,
                            error: stored_err,
                            focus_requested: stored_focus,
                            ..
                        } = &mut state.dialog
                        {
                            *stored_name = submitted;
                            *stored_err = Some(err_msg);
                            *stored_focus = want_focus;
                        }
                    }
                },
                Some(DialogOutcome::Cancel) => state.dialog = DualFilerDialog::None,
                None => {
                    if let DualFilerDialog::Rename {
                        new_name: stored_name,
                        error: stored_err,
                        focus_requested: stored_focus,
                        ..
                    } = &mut state.dialog
                    {
                        *stored_name = name;
                        *stored_err = err;
                        *stored_focus = want_focus;
                    }
                }
            }
        }

        DualFilerDialog::ConfirmDelete {
            side,
            paths,
            permanent,
            confirm_checked,
        } => {
            let mut checked = confirm_checked;
            let mut confirmed = false;
            let mut cancelled = false;

            let title = if permanent {
                "完全削除の確認"
            } else {
                "削除の確認"
            };
            let verb = if permanent {
                "完全に削除"
            } else {
                "ゴミ箱へ移動"
            };

            egui::Window::new(title)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label(format!("{} 件の項目を{}しますか？", paths.len(), verb));

                    ui.add_space(4.0);
                    ui.separator();

                    for path in paths.iter().take(5) {
                        let name = path
                            .file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_else(|| path.display().to_string());
                        ui.label(format!("・{}", name));
                    }
                    if paths.len() > 5 {
                        ui.label(format!("・...他 {} 件", paths.len() - 5));
                    }

                    ui.add_space(6.0);
                    if permanent {
                        ui.checkbox(
                            &mut checked,
                            "完全に削除することを理解しました（元に戻せません）",
                        );
                        ui.add_space(4.0);
                    }

                    let cancel = ctx.input(|i| i.key_pressed(egui::Key::Escape));
                    ui.horizontal(|ui| {
                        if permanent {
                            if ui
                                .add_enabled(checked, egui::Button::new("完全に削除"))
                                .clicked()
                            {
                                confirmed = true;
                            }
                        } else if ui.button("ゴミ箱へ移動").clicked() {
                            confirmed = true;
                        }

                        if ui.button("キャンセル (Esc)").clicked() || cancel {
                            cancelled = true;
                        }
                    });
                });

            if confirmed {
                state.execute_delete(side, &paths, permanent);
                state.dialog = DualFilerDialog::None;
            } else if cancelled {
                state.dialog = DualFilerDialog::None;
            } else if let DualFilerDialog::ConfirmDelete {
                confirm_checked, ..
            } = &mut state.dialog
            {
                *confirm_checked = checked;
            }
        }

        DualFilerDialog::ConfirmConflict(pending) => {
            let mut rename_input = pending.rename_input.clone();
            let mut apply_to_all = pending.apply_to_all;
            let mut err = pending.error.clone();
            let mut chosen: Option<crate::file_ops::ConflictResolution> = None;
            let mut cancelled = false;

            let verb = if pending.is_move { "移動" } else { "コピー" };
            let file_name = pending
                .current_src
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| pending.current_src.display().to_string());
            let same_path = crate::file_ops::is_same_path_ci(
                &pending.current_src,
                &pending.conflict_dest,
            );
            let is_dir_merge =
                pending.current_src.is_dir() && pending.conflict_dest.is_dir();
            let remaining_count = pending.remaining.len();

            egui::Window::new(format!("同名項目の確認 ({})", verb))
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.set_min_width(360.0);
                    ui.label(format!(
                        "{}先に同名の項目が既に存在します:",
                        verb
                    ));
                    ui.label(egui::RichText::new(&file_name).strong());
                    ui.label(
                        egui::RichText::new(pending.dest_dir.display().to_string())
                            .small()
                            .color(MUTED_TEXT),
                    );

                    if is_dir_merge {
                        ui.add_space(4.0);
                        ui.label(
                            egui::RichText::new(
                                "※「統合して上書き」を選ぶと、既存フォルダ内の別ファイルは保持され、同名のファイルのみ上書きされます。",
                            )
                            .small()
                            .color(Color32::from_rgb(235, 210, 140)),
                        );
                    }

                    ui.add_space(6.0);
                    ui.label("リネーム後の名前:");
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut rename_input).desired_width(320.0),
                    );
                    if resp.changed() {
                        err = None;
                    }

                    if remaining_count > 0 {
                        ui.add_space(4.0);
                        ui.checkbox(
                            &mut apply_to_all,
                            format!(
                                "以降の重複にも同じ操作を適用（残り {} 件）",
                                remaining_count
                            ),
                        );
                    }

                    if let Some(msg) = err.as_deref() {
                        ui.add_space(4.0);
                        ui.colored_label(Color32::LIGHT_RED, msg);
                    }

                    ui.add_space(8.0);
                    let cancel_key = ctx.input(|i| i.key_pressed(egui::Key::Escape));
                    let overwrite_label = if is_dir_merge {
                        "統合して上書き"
                    } else {
                        "上書き"
                    };
                    ui.horizontal(|ui| {
                        let overwrite_btn = ui
                            .add_enabled(
                                !same_path,
                                egui::Button::new(overwrite_label),
                            )
                            .on_disabled_hover_text("同一ファイルには上書きできません");
                        if overwrite_btn.clicked() {
                            chosen = Some(crate::file_ops::ConflictResolution::Overwrite);
                        }
                        if ui.button("リネーム").clicked() {
                            chosen = Some(crate::file_ops::ConflictResolution::RenameTo(
                                rename_input.clone(),
                            ));
                        }
                        if ui.button("スキップ").clicked() {
                            chosen = Some(crate::file_ops::ConflictResolution::Skip);
                        }
                        if ui.button("キャンセル (Esc)").clicked() || cancel_key {
                            cancelled = true;
                        }
                    });
                });

            if let Some(resolution) = chosen {
                if let DualFilerDialog::ConfirmConflict(ref mut p) = state.dialog {
                    p.rename_input = rename_input;
                    p.apply_to_all = apply_to_all;
                    p.error = err;
                }
                state.resolve_transfer_conflict(resolution, apply_to_all);
            } else if cancelled {
                state.cancel_transfer_conflict();
            } else if let DualFilerDialog::ConfirmConflict(ref mut p) = state.dialog {
                p.rename_input = rename_input;
                p.apply_to_all = apply_to_all;
                p.error = err;
            }
        }

        DualFilerDialog::None => {}
    }
}

enum DialogOutcome {
    Rename {
        side: PaneSide,
        target_path: PathBuf,
        name: String,
    },
    Cancel,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};

    #[test]
    fn rename_dialog_accepts_keyboard_input_and_persists_across_frames() {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "xivaview_ui_rename_{}_{}",
            std::process::id(),
            id
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let src = dir.join("old.png");
        fs::write(&src, b"img").unwrap();

        let mut state = DualFilerState::new();
        state
            .pane_mut(PaneSide::Left)
            .navigate_to(BrowseLocation::Folder(dir.clone()), true)
            .unwrap();
        state.dialog = DualFilerDialog::Rename {
            side: PaneSide::Left,
            target_path: src.clone(),
            new_name: "old.png".to_string(),
            error: None,
            focus_requested: true,
        };

        let ctx = egui::Context::default();

        // Frame 1: requests focus on the TextEdit.
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            render_dual_filer_dialogs(ctx, &mut state);
        });
        match &state.dialog {
            DualFilerDialog::Rename {
                focus_requested, ..
            } => assert!(!focus_requested, "focus_requested should be cleared after frame 1"),
            other => panic!("expected Rename dialog, got {:?}", other),
        }

        // Frame 2: type text into the focused TextEdit.
        let mut input = egui::RawInput::default();
        input.events.push(egui::Event::Text("_v2".to_string()));
        let _ = ctx.run(input, |ctx| {
            render_dual_filer_dialogs(ctx, &mut state);
        });

        // Frame 3: idle frame must retain the edited text (not reset it).
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            render_dual_filer_dialogs(ctx, &mut state);
        });
        let edited_name = match &state.dialog {
            DualFilerDialog::Rename { new_name, .. } => new_name.clone(),
            other => panic!("expected Rename dialog, got {:?}", other),
        };
        assert!(
            edited_name.contains("_v2"),
            "expected typed text to persist, got {:?}",
            edited_name
        );

        // Frame 4: pressing Enter submits the rename and closes the dialog.
        let mut submit = egui::RawInput::default();
        submit.events.push(egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        });
        let _ = ctx.run(submit, |ctx| {
            render_dual_filer_dialogs(ctx, &mut state);
        });
        assert!(matches!(state.dialog, DualFilerDialog::None));
        assert!(dir.join(&edited_name).is_file());
        assert!(!src.exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn drop_request_executes_move_and_copy_transfer() {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let base = std::env::temp_dir().join(format!(
            "xivaview_ui_dnd_{}_{}",
            std::process::id(),
            id
        ));
        let left_dir = base.join("left");
        let right_dir = base.join("right");
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&left_dir).unwrap();
        fs::create_dir_all(&right_dir).unwrap();
        let photo = left_dir.join("dragged.png");
        fs::write(&photo, b"img").unwrap();

        let mut state = DualFilerState::new();
        state
            .pane_mut(PaneSide::Left)
            .navigate_to(BrowseLocation::Folder(left_dir.clone()), true)
            .unwrap();
        state
            .pane_mut(PaneSide::Right)
            .navigate_to(BrowseLocation::Folder(right_dir.clone()), true)
            .unwrap();

        // Copy via Ctrl+drop
        let mut events = PaneEvents::default();
        events.drop_request = Some((PaneSide::Left, vec![photo.clone()], true));
        apply_events(&mut state, events);
        assert!(photo.is_file());
        assert!(right_dir.join("dragged.png").is_file());

        // Move via normal drop
        let photo2 = left_dir.join("moved.png");
        fs::write(&photo2, b"img2").unwrap();
        let mut events = PaneEvents::default();
        events.drop_request = Some((PaneSide::Left, vec![photo2.clone()], false));
        apply_events(&mut state, events);
        assert!(!photo2.exists());
        assert!(right_dir.join("moved.png").is_file());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn delete_event_opens_confirm_dialog_instead_of_immediate_delete() {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "xivaview_ui_del_confirm_{}_{}",
            std::process::id(),
            id
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("keep.png");
        fs::write(&file, b"img").unwrap();

        let mut state = DualFilerState::new();
        state
            .pane_mut(PaneSide::Left)
            .navigate_to(BrowseLocation::Folder(dir.clone()), true)
            .unwrap();

        let mut events = PaneEvents::default();
        events.delete = Some((PaneSide::Left, vec![file.clone()], true));
        apply_events(&mut state, events);

        assert!(file.is_file(), "file must not be deleted before confirmation");
        match &state.dialog {
            DualFilerDialog::ConfirmDelete {
                side,
                paths,
                permanent,
                confirm_checked,
            } => {
                assert_eq!(*side, PaneSide::Left);
                assert_eq!(paths, &vec![file.clone()]);
                assert!(*permanent);
                assert!(!confirm_checked);
            }
            other => panic!("expected ConfirmDelete dialog, got {:?}", other),
        }

        let _ = fs::remove_dir_all(&dir);
    }
}
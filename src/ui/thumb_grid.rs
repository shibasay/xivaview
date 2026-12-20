//! Virtualized thumbnail grid for `XiVaView`.

use std::path::Path;

use crate::model::{format_file_size, MediaEntry, MediaKind};
use crate::thumb_manager::{ThumbManager, ThumbStatus};

/// Accent colour used to highlight the selected card.
const ACCENT: egui::Color32 = egui::Color32::from_rgb(0, 120, 212);
/// Normal card border colour.
const CARD_BORDER: egui::Color32 = egui::Color32::from_gray(64);
/// Card background colour.
const CARD_FILL: egui::Color32 = egui::Color32::from_gray(44);
/// Thumbnail container background colour.
const THUMB_FILL: egui::Color32 = egui::Color32::from_gray(30);
/// Muted label colour.
const MUTED_TEXT: egui::Color32 = egui::Color32::GRAY;
/// Gap between neighbouring cards.
const SPACING: f32 = 8.0;
/// Horizontal padding around the whole grid.
const GRID_PADDING: f32 = 6.0;

/// Actions produced by the thumbnail grid.
///
/// Indices refer to positions inside `filtered_indices` (i.e. `filtered_pos`).
#[derive(Debug, Clone)]
pub enum GridAction {
    /// Select the card at `filtered_pos`.
    Select(usize),
    /// Open the card at `filtered_pos` (double click).
    Activate(usize),
    /// Open the image at `filtered_pos` in a separate window.
    OpenDetached(usize),
    /// Reveal the file at `filtered_pos` in Explorer.
    RevealInExplorer(usize),
    /// Rename the file at `filtered_pos`.
    Rename(usize),
    /// Move the file at `filtered_pos` to another folder.
    Move(usize),
    /// Copy the file at `filtered_pos` to another folder.
    Copy(usize),
    /// Move the file at `filtered_pos` to the Recycle Bin.
    Delete(usize),
    /// Copy the file at `filtered_pos` to the in-app clipboard (`Ctrl+C`).
    CopyClipboard(usize),
    /// Cut (prepare move) the file at `filtered_pos` to the in-app clipboard (`Ctrl+X`).
    CutClipboard(usize),
    /// Paste the in-app clipboard entry into the current folder (`Ctrl+V`).
    PasteHere,
    /// Permanently delete the file at `filtered_pos` (`Shift+Del`).
    PermanentDelete(usize),
}

/// Number of whole columns that fit in `available_width`.
pub fn calc_columns(available_width: f32, thumb_size: f32, spacing: f32) -> usize {
    ((available_width + spacing) / (thumb_size + spacing))
        .floor()
        .max(1.0) as usize
}

/// Computes an aspect-ratio-fitted [`egui::Rect`] centered inside `bounds`.
pub fn fit_rect(bounds: egui::Rect, tex_size: egui::Vec2) -> egui::Rect {
    if tex_size.x <= 0.0 || tex_size.y <= 0.0 || bounds.width() <= 0.0 || bounds.height() <= 0.0 {
        return bounds;
    }
    let scale = (bounds.width() / tex_size.x).min(bounds.height() / tex_size.y);
    let size = tex_size * scale;
    egui::Rect::from_center_size(bounds.center(), size)
}

/// Renders the virtualized thumbnail grid and returns every action triggered by
/// the user.
#[allow(clippy::too_many_arguments)]
pub fn render_thumb_grid(
    ui: &mut egui::Ui,
    entries: &[MediaEntry],
    filtered_indices: &[usize],
    selected_filtered_pos: Option<usize>,
    thumb_size: f32,
    thumb_manager: &mut ThumbManager,
    can_paste: bool,
    cut_path: Option<&Path>,
    scroll_to_selection: bool,
) -> Vec<GridAction> {
    let mut actions: Vec<GridAction> = Vec::new();

    if filtered_indices.is_empty() {
        ui.centered_and_justified(|ui| {
            ui.colored_label(MUTED_TEXT, "表示できるメディアがありません");
        });
        return actions;
    }

    let columns = calc_columns(ui.available_width() - (GRID_PADDING * 2.0), thumb_size, SPACING);
    let num_rows = filtered_indices.len().div_ceil(columns);
    let row_height = thumb_size + 32.0;

    let mut overscan_prev_row: Option<usize> = None;
    let mut overscan_next_row: Option<usize> = None;

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show_viewport(ui, |ui, viewport| {
            let spacing_y = ui.spacing().item_spacing.y;
            let row_step = row_height + spacing_y;
            ui.set_height((row_step * num_rows as f32 - spacing_y).max(0.0));

            if scroll_to_selection {
                if let Some(pos) = selected_filtered_pos.filter(|&p| p < filtered_indices.len()) {
                    let target_row = pos / columns;
                    let target_y = ui.max_rect().top() + target_row as f32 * row_step;
                    let target_rect = egui::Rect::from_min_size(
                        egui::pos2(ui.max_rect().left(), target_y),
                        egui::vec2(1.0, row_height),
                    );
                    ui.scroll_to_rect(target_rect, None);
                }
            }

            let min_row = ((viewport.min.y / row_step).floor().max(0.0) as usize).min(num_rows);
            let max_row =
                ((viewport.max.y / row_step).ceil().max(0.0) as usize + 1).min(num_rows);
            if min_row > 0 {
                overscan_prev_row = Some(min_row - 1);
            }
            if max_row < num_rows {
                overscan_next_row = Some(max_row);
            }

            let y_min = ui.max_rect().top() + min_row as f32 * row_step;
            let y_max = ui.max_rect().top() + max_row as f32 * row_step;
            let area_rect = egui::Rect::from_x_y_ranges(ui.max_rect().x_range(), y_min..=y_max);

            ui.allocate_new_ui(egui::UiBuilder::new().max_rect(area_rect), |ui| {
                ui.skip_ahead_auto_ids(min_row);
                for row in min_row..max_row {
                    ui.horizontal(|ui| {
                        ui.add_space(GRID_PADDING);

                        for col in 0..columns {
                            let filtered_pos = row.saturating_mul(columns) + col;
                            let Some(&entry_index) = filtered_indices.get(filtered_pos) else {
                                break;
                            };
                            let Some(entry) = entries.get(entry_index) else {
                                continue;
                            };

                            render_card(
                                ui,
                                &mut actions,
                                entry,
                                filtered_pos,
                                thumb_size,
                                selected_filtered_pos,
                                thumb_manager,
                                can_paste,
                                cut_path,
                            );

                            ui.add_space(SPACING);
                        }
                    });
                }
            });
        });

    for overscan_row in [overscan_prev_row, overscan_next_row].into_iter().flatten() {
        for col in 0..columns {
            let filtered_pos = overscan_row.saturating_mul(columns) + col;
            let Some(&entry_index) = filtered_indices.get(filtered_pos) else {
                break;
            };
            if let Some(entry) = entries.get(entry_index) {
                thumb_manager.prefetch_entry(entry);
            }
        }
    }

    actions
}

fn render_card(
    ui: &mut egui::Ui,
    actions: &mut Vec<GridAction>,
    entry: &MediaEntry,
    filtered_pos: usize,
    thumb_size: f32,
    selected_filtered_pos: Option<usize>,
    thumb_manager: &mut ThumbManager,
    can_paste: bool,
    cut_path: Option<&Path>,
) {
    let card_size = egui::vec2(thumb_size, thumb_size + 24.0);
    let response = ui.allocate_response(card_size, egui::Sense::click());
    let rect = response.rect;

    let is_selected = selected_filtered_pos == Some(filtered_pos);
    let is_cut = cut_path.is_some_and(|cut| {
        entry
            .source
            .as_file_path()
            .is_some_and(|p| p.to_string_lossy().eq_ignore_ascii_case(&cut.to_string_lossy()))
    });
    let border_color = if is_cut {
        egui::Color32::from_rgb(235, 175, 65)
    } else if is_selected {
        ACCENT
    } else {
        CARD_BORDER
    };
    let border_width = if is_selected || is_cut { 2.0 } else { 1.0_f32 };

    let thumb_height = (thumb_size * 0.78).clamp(40.0, thumb_size.max(40.0));
    let thumb_rect = egui::Rect::from_min_max(
        rect.min + egui::vec2(4.0, 4.0),
        egui::pos2(rect.max.x - 4.0, rect.min.y + thumb_height),
    );

    // Draw background & thumbnail container before mutably borrowing thumb_manager.
    {
        let painter = ui.painter();
        painter.rect_filled(rect, egui::CornerRadius::same(6), CARD_FILL);
        painter.rect_filled(thumb_rect, egui::CornerRadius::same(4), THUMB_FILL);
    }

    let mut is_loading = false;
    let tex_info = match thumb_manager.request_or_get(entry) {
        ThumbStatus::Ready(tex) => Some((tex.id(), tex.size_vec2())),
        ThumbStatus::Loading => {
            is_loading = true;
            None
        }
        ThumbStatus::Failed => None,
    };

    {
        let painter = ui.painter();
        if let Some((tex_id, tex_size)) = tex_info {
            let image_rect = fit_rect(thumb_rect.shrink(2.0), tex_size);
            painter.image(
                tex_id,
                image_rect,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );

            if entry.kind == MediaKind::Video {
                draw_video_pill(painter, thumb_rect);
            }
            if is_cut {
                draw_cut_pill(painter, thumb_rect);
            }
        } else {
            let placeholder_text = if entry.kind == MediaKind::Archive {
                if entry.extension.is_empty() {
                    "ZIP".to_string()
                } else {
                    entry.extension.to_ascii_uppercase()
                }
            } else if is_loading {
                "...".to_string()
            } else {
                let badge = kind_badge(entry.kind);
                if entry.extension.is_empty() {
                    badge.to_string()
                } else {
                    format!("{} · .{}", badge, entry.extension)
                }
            };

            let badge_color = if entry.kind == MediaKind::Archive {
                egui::Color32::from_rgb(235, 190, 90)
            } else {
                MUTED_TEXT
            };

            painter.text(
                thumb_rect.center(),
                egui::Align2::CENTER_CENTER,
                placeholder_text,
                egui::FontId::proportional(13.0),
                badge_color,
            );
            if is_cut {
                draw_cut_pill(painter, thumb_rect);
            }
        }

        let max_chars = ((thumb_size / 8.0).floor() as usize).max(10);
        let filename = truncate_with_ellipsis(&entry.name, max_chars);
        let label_pos = egui::pos2(rect.center().x, rect.max.y - 12.0);
        painter.text(
            label_pos,
            egui::Align2::CENTER_CENTER,
            filename,
            egui::FontId::proportional(12.0),
            if is_selected {
                egui::Color32::WHITE
            } else {
                egui::Color32::LIGHT_GRAY
            },
        );

        painter.rect_stroke(
            rect,
            egui::CornerRadius::same(6),
            egui::Stroke::new(border_width, border_color),
            egui::StrokeKind::Inside,
        );
    }

    let tooltip = format!("{} ({})", entry.name, format_file_size(entry.size));
    let response = response.on_hover_text(tooltip);

    if response.clicked() {
        actions.push(GridAction::Select(filtered_pos));
    }
    if response.double_clicked() {
        actions.push(GridAction::Activate(filtered_pos));
    }

    response.context_menu(|ui| {
        if ui.button("開く").clicked() {
            actions.push(GridAction::Activate(filtered_pos));
            ui.close_menu();
        }
        if entry.kind == MediaKind::Image && ui.button("別ウィンドウで開く").clicked() {
            actions.push(GridAction::OpenDetached(filtered_pos));
            ui.close_menu();
        }
        if entry.source.as_file_path().is_some() {
            if ui.button("Explorer で表示").clicked() {
                actions.push(GridAction::RevealInExplorer(filtered_pos));
                ui.close_menu();
            }
            ui.separator();
            if ui.button("コピー (Ctrl+C)").clicked() {
                actions.push(GridAction::CopyClipboard(filtered_pos));
                ui.close_menu();
            }
            if ui.button("移動 / 切り取り (Ctrl+X)").clicked() {
                actions.push(GridAction::CutClipboard(filtered_pos));
                ui.close_menu();
            }
            if ui
                .add_enabled(can_paste, egui::Button::new("ここへ貼り付け (Ctrl+V)"))
                .clicked()
            {
                actions.push(GridAction::PasteHere);
                ui.close_menu();
            }
            ui.separator();
            if ui.button("名前の変更 (F2)").clicked() {
                actions.push(GridAction::Rename(filtered_pos));
                ui.close_menu();
            }
            if ui.button("フォルダへ移動… (M)").clicked() {
                actions.push(GridAction::Move(filtered_pos));
                ui.close_menu();
            }
            if ui.button("フォルダへコピー… (C)").clicked() {
                actions.push(GridAction::Copy(filtered_pos));
                ui.close_menu();
            }
            ui.separator();
            if ui
                .button(
                    egui::RichText::new("削除 (ゴミ箱へ) (Del)")
                        .color(egui::Color32::from_rgb(255, 130, 130)),
                )
                .clicked()
            {
                actions.push(GridAction::Delete(filtered_pos));
                ui.close_menu();
            }
            if ui
                .button(
                    egui::RichText::new("完全削除 (復元不可)… (Shift+Del)")
                        .color(egui::Color32::from_rgb(255, 90, 90)),
                )
                .clicked()
            {
                actions.push(GridAction::PermanentDelete(filtered_pos));
                ui.close_menu();
            }
        }
    });
}

fn draw_video_pill(painter: &egui::Painter, thumb_rect: egui::Rect) {
    let pill_size = egui::vec2(46.0, 18.0);
    let pill_rect = egui::Rect::from_min_size(
        egui::pos2(
            thumb_rect.max.x - pill_size.x - 4.0,
            thumb_rect.max.y - pill_size.y - 4.0,
        ),
        pill_size,
    );
    painter.rect_filled(
        pill_rect,
        egui::CornerRadius::same(4),
        egui::Color32::from_rgba_unmultiplied(15, 15, 15, 210),
    );
    painter.text(
        pill_rect.center(),
        egui::Align2::CENTER_CENTER,
        "VIDEO",
        egui::FontId::proportional(10.0),
        egui::Color32::WHITE,
    );
}

fn draw_cut_pill(painter: &egui::Painter, thumb_rect: egui::Rect) {
    let pill_size = egui::vec2(34.0, 18.0);
    let pill_rect = egui::Rect::from_min_size(
        egui::pos2(thumb_rect.min.x + 4.0, thumb_rect.min.y + 4.0),
        pill_size,
    );
    painter.rect_filled(
        pill_rect,
        egui::CornerRadius::same(4),
        egui::Color32::from_rgba_unmultiplied(190, 125, 20, 225),
    );
    painter.text(
        pill_rect.center(),
        egui::Align2::CENTER_CENTER,
        "切取",
        egui::FontId::proportional(10.0),
        egui::Color32::WHITE,
    );
}

fn kind_badge(kind: MediaKind) -> &'static str {
    match kind {
        MediaKind::Image => "IMG",
        MediaKind::Video => "VIDEO",
        MediaKind::Archive => "ZIP",
    }
}

/// Shortens `text` to at most `max_chars` characters, appending an ellipsis.
fn truncate_with_ellipsis(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }

    let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

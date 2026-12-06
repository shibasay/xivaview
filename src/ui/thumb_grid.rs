//! Virtualized thumbnail grid for `ViXmodoki`.

use crate::model::{format_file_size, MediaEntry, MediaKind};

/// Accent colour used to highlight the selected card.
const ACCENT: egui::Color32 = egui::Color32::from_rgb(0, 120, 212);
/// Normal card border colour.
const CARD_BORDER: egui::Color32 = egui::Color32::from_gray(64);
/// Card background colour.
const CARD_FILL: egui::Color32 = egui::Color32::from_gray(44);
/// Placeholder thumbnail area colour.
const THUMB_FILL: egui::Color32 = egui::Color32::from_gray(34);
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
}

/// Number of whole columns that fit in `available_width`.
pub fn calc_columns(available_width: f32, thumb_size: f32, spacing: f32) -> usize {
    ((available_width + spacing) / (thumb_size + spacing))
        .floor()
        .max(1.0) as usize
}

/// Renders the virtualized thumbnail grid and returns every action triggered by
/// the user.
pub fn render_thumb_grid(
    ui: &mut egui::Ui,
    entries: &[MediaEntry],
    filtered_indices: &[usize],
    selected_filtered_pos: Option<usize>,
    thumb_size: f32,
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

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show_rows(ui, row_height, num_rows, |ui, row_range| {
            for row in row_range {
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
                        );

                        ui.add_space(SPACING);
                    }
                });
            }
        });

    actions
}

fn render_card(
    ui: &mut egui::Ui,
    actions: &mut Vec<GridAction>,
    entry: &MediaEntry,
    filtered_pos: usize,
    thumb_size: f32,
    selected_filtered_pos: Option<usize>,
) {
    let card_size = egui::vec2(thumb_size, thumb_size + 24.0);
    let response = ui.allocate_response(card_size, egui::Sense::click());
    let rect = response.rect;
    let painter = ui.painter();

    let is_selected = selected_filtered_pos == Some(filtered_pos);
    let border_color = if is_selected { ACCENT } else { CARD_BORDER };
    let border_width = if is_selected { 2.0 } else { 1.0 };

    painter.rect_filled(rect, egui::CornerRadius::same(6), CARD_FILL);

    let thumb_height = (thumb_size * 0.78).clamp(40.0, thumb_size.max(40.0));
    let thumb_rect = egui::Rect::from_min_max(
        rect.min + egui::vec2(4.0, 4.0),
        egui::pos2(rect.max.x - 4.0, rect.min.y + thumb_height),
    );
    painter.rect_filled(thumb_rect, egui::CornerRadius::same(4), THUMB_FILL);

    let badge = kind_badge(entry.kind);
    let ext = if entry.extension.is_empty() {
        badge.to_string()
    } else {
        format!("{} · .{}", badge, entry.extension)
    };
    painter.text(
        thumb_rect.center(),
        egui::Align2::CENTER_CENTER,
        ext,
        egui::FontId::proportional(13.0),
        MUTED_TEXT,
    );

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
        if entry.source.as_file_path().is_some() && ui.button("Explorer で表示").clicked() {
            actions.push(GridAction::RevealInExplorer(filtered_pos));
            ui.close_menu();
        }
    });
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

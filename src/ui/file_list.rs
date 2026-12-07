//! Virtualized file list pane showing full file names, local
//! modified dates, file sizes, sortable column headers, and Explorer actions.

use std::path::Path;

use egui::{Align2, Color32, FontId, RichText};

use crate::fs_win::format_modified_local;
use crate::model::{format_file_size, MediaEntry, MediaKind, SortKey, SortOrder};
use crate::ui::thumb_grid::GridAction;

const HEADER_HEIGHT: f32 = 24.0;
const DATE_COL_W: f32 = 116.0;
const SIZE_COL_W: f32 = 66.0;

/// Computes a comfortable row height for a given file list font size.
pub fn file_list_row_height(font_size: f32) -> f32 {
    (font_size * 1.65).round().max(font_size + 7.0)
}

/// Result returned from [`render_file_list`].
pub struct FileListResult {
    /// Selection, activation, and Explorer-style file actions emitted this frame.
    pub actions: Vec<GridAction>,
    /// `true` when the user clicked a column header to change sort key/order.
    pub sort_changed: bool,
}

/// Toggles the active sort column, or flips its direction when clicked again.
pub fn toggle_sort(sort_key: &mut SortKey, sort_order: &mut SortOrder, clicked: SortKey) {
    if *sort_key == clicked {
        *sort_order = match *sort_order {
            SortOrder::Asc => SortOrder::Desc,
            SortOrder::Desc => SortOrder::Asc,
        };
    } else {
        *sort_key = clicked;
        *sort_order = match clicked {
            SortKey::Modified | SortKey::Size => SortOrder::Desc,
            SortKey::Name | SortKey::Extension => SortOrder::Asc,
        };
    }
}

fn header_label(base: &str, key: SortKey, active_key: SortKey, order: SortOrder) -> String {
    if key == active_key {
        match order {
            SortOrder::Asc => format!("{base} ▲"),
            SortOrder::Desc => format!("{base} ▼"),
        }
    } else {
        base.to_string()
    }
}

fn render_header(
    ui: &mut egui::Ui,
    sort_key: &mut SortKey,
    sort_order: &mut SortOrder,
    name_w: f32,
    date_w: f32,
    show_size: bool,
    size_w: f32,
) -> bool {
    let mut changed = false;
    let active_key = *sort_key;
    let order = *sort_order;

    let mut add_header = |ui: &mut egui::Ui, base: &str, key: SortKey, width: f32| {
        let label = header_label(base, key, active_key, order);
        let active = key == active_key;
        let color = if active {
            Color32::from_rgb(150, 200, 255)
        } else {
            Color32::from_gray(196)
        };
        let btn = egui::Button::new(RichText::new(label).color(color).strong()).frame(false);
        if ui.add_sized([width, HEADER_HEIGHT], btn).clicked() {
            toggle_sort(sort_key, sort_order, key);
            changed = true;
            ui.ctx().request_repaint();
        }
    };

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        add_header(ui, "名前", SortKey::Name, name_w);
        add_header(ui, "更新日時", SortKey::Modified, date_w);
        if show_size {
            add_header(ui, "サイズ", SortKey::Size, size_w);
        }
    });

    changed
}

/// Renders the virtualized file list pane and returns triggered actions.
#[allow(clippy::too_many_arguments)]
pub fn render_file_list(
    ui: &mut egui::Ui,
    entries: &[MediaEntry],
    filtered_indices: &[usize],
    selected_filtered_pos: Option<usize>,
    sort_key: &mut SortKey,
    sort_order: &mut SortOrder,
    can_paste: bool,
    cut_path: Option<&Path>,
    scroll_to_selection: bool,
    font_size: f32,
) -> FileListResult {
    let font_size = font_size.clamp(9.0, 22.0);
    let row_height = file_list_row_height(font_size);
    let sub_font_size = (font_size - 1.0).max(8.5);
    let avail_w = ui.available_width().max(180.0);
    let show_size = avail_w >= 290.0;
    let size_w = if show_size { SIZE_COL_W } else { 0.0 };
    let date_w = DATE_COL_W;
    let name_w = (avail_w - date_w - size_w - 14.0).max(80.0);

    let mut actions: Vec<GridAction> = Vec::new();
    let sort_changed = render_header(
        ui,
        sort_key,
        sort_order,
        name_w,
        date_w,
        show_size,
        size_w,
    );

    ui.separator();

    if filtered_indices.is_empty() {
        ui.centered_and_justified(|ui| {
            ui.colored_label(Color32::GRAY, "表示できるメディアがありません");
        });
        return FileListResult {
            actions,
            sort_changed,
        };
    }

    let total = filtered_indices.len();
    egui::ScrollArea::vertical()
        .id_salt("file_list_scroll")
        .auto_shrink([false, false])
        .show_viewport(ui, |ui, viewport| {
            let spacing_y = ui.spacing().item_spacing.y;
            let row_step = row_height + spacing_y;
            ui.set_height((row_step * total as f32 - spacing_y).max(0.0));

            if scroll_to_selection {
                if let Some(pos) = selected_filtered_pos.filter(|&p| p < total) {
                    let target_y = ui.max_rect().top() + pos as f32 * row_step;
                    let target_rect = egui::Rect::from_min_size(
                        egui::pos2(ui.max_rect().left(), target_y),
                        egui::vec2(1.0, row_height),
                    );
                    ui.scroll_to_rect(target_rect, None);
                }
            }

            let min_row = ((viewport.min.y / row_step).floor().max(0.0) as usize).min(total);
            let max_row = ((viewport.max.y / row_step).ceil().max(0.0) as usize + 1).min(total);
            let y_min = ui.max_rect().top() + min_row as f32 * row_step;
            let y_max = ui.max_rect().top() + max_row as f32 * row_step;
            let area_rect = egui::Rect::from_x_y_ranges(ui.max_rect().x_range(), y_min..=y_max);

            ui.allocate_new_ui(egui::UiBuilder::new().max_rect(area_rect), |ui| {
                ui.skip_ahead_auto_ids(min_row);
                for filtered_pos in min_row..max_row {
                let row_width = ui.available_width().max(avail_w);
                let Some(entry) = filtered_indices
                    .get(filtered_pos)
                    .and_then(|&idx| entries.get(idx))
                else {
                    ui.allocate_exact_size(egui::vec2(row_width, row_height), egui::Sense::hover());
                    continue;
                };

                let (rect, response) =
                    ui.allocate_exact_size(egui::vec2(row_width, row_height), egui::Sense::click());

                let is_selected = selected_filtered_pos == Some(filtered_pos);
                let is_cut = cut_path.is_some_and(|cut| {
                    entry.source.as_file_path().is_some_and(|p| {
                        p.to_string_lossy()
                            .eq_ignore_ascii_case(&cut.to_string_lossy())
                    })
                });

                {
                    let painter = ui.painter();

                    let bg = if is_selected {
                        Some(Color32::from_rgb(0, 100, 180))
                    } else if response.hovered() {
                        Some(Color32::from_gray(52))
                    } else if filtered_pos % 2 == 1 {
                        Some(Color32::from_gray(34))
                    } else {
                        None
                    };
                    if let Some(color) = bg {
                        painter.rect_filled(rect, egui::CornerRadius::ZERO, color);
                    }

                    if is_cut {
                        let cut_bar = egui::Rect::from_min_size(
                            rect.min,
                            egui::vec2(3.0, rect.height()),
                        );
                        painter.rect_filled(
                            cut_bar,
                            egui::CornerRadius::ZERO,
                            Color32::from_rgb(235, 175, 65),
                        );
                    }

                    let name_rect = egui::Rect::from_min_size(
                        rect.min,
                        egui::vec2(name_w, rect.height()),
                    );
                    let date_rect = egui::Rect::from_min_size(
                        egui::pos2(rect.min.x + name_w, rect.min.y),
                        egui::vec2(date_w, rect.height()),
                    );

                    let prefix = if is_cut {
                        "[切取] "
                    } else if matches!(entry.kind, MediaKind::Video) {
                        "[動] "
                    } else if matches!(entry.kind, MediaKind::Archive) {
                        "[書庫] "
                    } else {
                        ""
                    };
                    let text_color = if is_selected {
                        Color32::WHITE
                    } else if is_cut {
                        Color32::from_rgb(245, 195, 95)
                    } else {
                        Color32::LIGHT_GRAY
                    };

                    painter.with_clip_rect(name_rect).text(
                        egui::pos2(name_rect.min.x + 6.0, name_rect.center().y),
                        Align2::LEFT_CENTER,
                        format!("{}{}", prefix, entry.name),
                        FontId::proportional(font_size),
                        text_color,
                    );

                    let date_color = if is_selected {
                        Color32::WHITE
                    } else {
                        Color32::from_gray(180)
                    };
                    let date_str = format_modified_local(entry.modified_unix, false);
                    painter.with_clip_rect(date_rect).text(
                        egui::pos2(date_rect.min.x + 4.0, date_rect.center().y),
                        Align2::LEFT_CENTER,
                        date_str,
                        FontId::monospace(sub_font_size),
                        date_color,
                    );

                    if show_size {
                        let size_rect = egui::Rect::from_min_size(
                            egui::pos2(rect.min.x + name_w + date_w, rect.min.y),
                            egui::vec2(size_w, rect.height()),
                        );
                        painter.with_clip_rect(size_rect).text(
                            egui::pos2(size_rect.max.x - 4.0, size_rect.center().y),
                            Align2::RIGHT_CENTER,
                            format_file_size(entry.size),
                            FontId::proportional(sub_font_size),
                            date_color,
                        );
                    }
                }

                let tooltip = format!(
                    "{}\n更新日時: {}\nサイズ: {}",
                    entry.name,
                    format_modified_local(entry.modified_unix, true),
                    format_file_size(entry.size)
                );
                let response = response.on_hover_text(tooltip);

                if response.clicked() {
                    actions.push(GridAction::Select(filtered_pos));
                }
                if response.double_clicked() {
                    actions.push(GridAction::Activate(filtered_pos));
                }

                let is_image = matches!(entry.kind, MediaKind::Image);
                let has_file_path = entry.source.as_file_path().is_some();

                response.context_menu(|ui| {
                    if ui.button("開く").clicked() {
                        actions.push(GridAction::Activate(filtered_pos));
                        ui.close_menu();
                    }
                    if is_image && ui.button("別ウィンドウで開く").clicked() {
                        actions.push(GridAction::OpenDetached(filtered_pos));
                        ui.close_menu();
                    }
                    if has_file_path {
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
                                RichText::new("削除 (ゴミ箱へ) (Del)")
                                    .color(Color32::from_rgb(255, 130, 130)),
                            )
                            .clicked()
                        {
                            actions.push(GridAction::Delete(filtered_pos));
                            ui.close_menu();
                        }
                        if ui
                            .button(
                                RichText::new("完全削除 (復元不可)… (Shift+Del)")
                                    .color(Color32::from_rgb(255, 90, 90)),
                            )
                            .clicked()
                        {
                            actions.push(GridAction::PermanentDelete(filtered_pos));
                            ui.close_menu();
                        }
                    }
                });
            }
            });
        });

    FileListResult {
        actions,
        sort_changed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggle_sort_flips_order_for_active_key() {
        let mut key = SortKey::Name;
        let mut order = SortOrder::Asc;

        toggle_sort(&mut key, &mut order, SortKey::Name);
        assert!(matches!(key, SortKey::Name));
        assert!(matches!(order, SortOrder::Desc));

        toggle_sort(&mut key, &mut order, SortKey::Name);
        assert!(matches!(key, SortKey::Name));
        assert!(matches!(order, SortOrder::Asc));
    }

    #[test]
    fn toggle_sort_defaults_new_keys() {
        let mut key = SortKey::Name;
        let mut order = SortOrder::Desc;

        toggle_sort(&mut key, &mut order, SortKey::Modified);
        assert!(matches!(key, SortKey::Modified));
        assert!(matches!(order, SortOrder::Desc));

        toggle_sort(&mut key, &mut order, SortKey::Size);
        assert!(matches!(key, SortKey::Size));
        assert!(matches!(order, SortOrder::Desc));

        toggle_sort(&mut key, &mut order, SortKey::Name);
        assert!(matches!(key, SortKey::Name));
        assert!(matches!(order, SortOrder::Asc));

        toggle_sort(&mut key, &mut order, SortKey::Extension);
        assert!(matches!(key, SortKey::Extension));
        assert!(matches!(order, SortOrder::Asc));
    }
}

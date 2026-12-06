//! Right-hand preview and metadata pane for `ViXmodoki`.

use crate::exif_info::ImageMetadata;
use crate::model::{format_file_size, MediaEntry, MediaKind};
use crate::ui::thumb_grid::fit_rect;

/// Muted label colour.
const MUTED_TEXT: egui::Color32 = egui::Color32::GRAY;
/// Preview card fill colour.
const CARD_FILL: egui::Color32 = egui::Color32::from_gray(30);
/// Card border colour.
const CARD_BORDER: egui::Color32 = egui::Color32::from_gray(64);
/// Height reserved for the preview area.
const PREVIEW_CARD_HEIGHT: f32 = 240.0;

/// Actions produced by the preview pane.
#[derive(Debug, Clone)]
pub enum PreviewAction {
    /// Open the entry inline (large viewer or archive).
    OpenInWindow,
    /// Open the entry in a separate window.
    OpenDetached,
    /// Hand the entry off to an external player.
    OpenExternal,
    /// Reveal the entry in Explorer.
    RevealInExplorer,
    /// Rename the current file.
    Rename,
    /// Move the current file to another folder.
    Move,
    /// Copy the current file to another folder.
    Copy,
    /// Move the current file to the Recycle Bin.
    Delete,
    /// Copy the current file to the in-app clipboard (`Ctrl+C`).
    CopyClipboard,
    /// Cut (prepare move) the current file to the in-app clipboard (`Ctrl+X`).
    CutClipboard,
    /// Paste clipboard file into current folder (`Ctrl+V`).
    Paste,
    /// Permanently delete the current file (`Shift+Del`).
    PermanentDelete,
}

/// Renders the preview pane for `entry` and returns every action triggered by
/// the user.
pub fn render_preview_pane(
    ui: &mut egui::Ui,
    entry: Option<&MediaEntry>,
    preview_texture: Option<&egui::TextureHandle>,
    metadata: Option<&ImageMetadata>,
    can_paste: bool,
) -> Vec<PreviewAction> {
    let mut actions: Vec<PreviewAction> = Vec::new();

    let Some(entry) = entry else {
        ui.centered_and_justified(|ui| {
            ui.colored_label(MUTED_TEXT, "項目を選択するとプレビューと詳細を表示します");
        });
        return actions;
    };

    render_preview_card(ui, entry, preview_texture);
    ui.add_space(6.0);
    render_action_buttons(ui, entry, can_paste, &mut actions);

    ui.add_space(6.0);
    ui.separator();
    ui.heading("メタデータ");
    ui.add_space(4.0);

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| render_metadata(ui, entry, metadata));

    actions
}

fn render_preview_card(
    ui: &mut egui::Ui,
    entry: &MediaEntry,
    preview_texture: Option<&egui::TextureHandle>,
) {
    let desired = egui::vec2(ui.available_width(), PREVIEW_CARD_HEIGHT);
    let (rect, _) = ui.allocate_exact_size(desired, egui::Sense::hover());
    let painter = ui.painter();

    painter.rect_filled(rect, egui::CornerRadius::same(6), CARD_FILL);
    painter.rect_stroke(
        rect,
        egui::CornerRadius::same(6),
        egui::Stroke::new(1.0, CARD_BORDER),
        egui::StrokeKind::Inside,
    );

    if let Some(tex) = preview_texture {
        let image_rect = fit_rect(rect.shrink(6.0), tex.size_vec2());
        painter.image(
            tex.id(),
            image_rect,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            egui::Color32::WHITE,
        );
    } else {
        let label = match entry.kind {
            MediaKind::Archive => format!("[{}] {}", kind_badge(entry.kind), entry.name),
            MediaKind::Image | MediaKind::Video => {
                format!("[{}]\nサムネイル準備中...", kind_badge(entry.kind))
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
}

fn render_action_buttons(
    ui: &mut egui::Ui,
    entry: &MediaEntry,
    can_paste: bool,
    actions: &mut Vec<PreviewAction>,
) {
    ui.horizontal_wrapped(|ui| {
        match entry.kind {
            MediaKind::Image => {
                if ui.button("拡大表示 (Enter)").clicked() {
                    actions.push(PreviewAction::OpenInWindow);
                }
                if ui.button("別ウィンドウで開く").clicked() {
                    actions.push(PreviewAction::OpenDetached);
                }
            }
            MediaKind::Video => {
                if ui.button("外部プレイヤーで再生 (Enter)").clicked() {
                    actions.push(PreviewAction::OpenExternal);
                }
            }
            MediaKind::Archive => {
                if ui.button("書庫を開く (Enter)").clicked() {
                    actions.push(PreviewAction::OpenInWindow);
                }
            }
        }

        if entry.source.as_file_path().is_some() && ui.button("Explorer で表示").clicked() {
            actions.push(PreviewAction::RevealInExplorer);
        }
    });

    if entry.source.as_file_path().is_some() {
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            if ui
                .button("コピー")
                .on_hover_text("コピー (Ctrl+C)")
                .clicked()
            {
                actions.push(PreviewAction::CopyClipboard);
            }
            if ui
                .button("移動(切取)")
                .on_hover_text("移動準備 / 切り取り (Ctrl+X)")
                .clicked()
            {
                actions.push(PreviewAction::CutClipboard);
            }
            if ui
                .add_enabled(can_paste, egui::Button::new("貼り付け"))
                .on_hover_text("ここへ貼り付け (Ctrl+V)")
                .clicked()
            {
                actions.push(PreviewAction::Paste);
            }
            if ui
                .button(
                    egui::RichText::new("削除")
                        .color(egui::Color32::from_rgb(255, 130, 130)),
                )
                .on_hover_text("ゴミ箱へ移動 (Del) / Shift+クリックで完全削除")
                .clicked()
            {
                if ui.input(|i| i.modifiers.shift) {
                    actions.push(PreviewAction::PermanentDelete);
                } else {
                    actions.push(PreviewAction::Delete);
                }
            }
        });

        ui.add_space(3.0);
        ui.horizontal_wrapped(|ui| {
            if ui.button("名前変更 (F2)").clicked() {
                actions.push(PreviewAction::Rename);
            }
            if ui.button("フォルダへ移動 (M)").clicked() {
                actions.push(PreviewAction::Move);
            }
            if ui.button("フォルダへコピー (C)").clicked() {
                actions.push(PreviewAction::Copy);
            }
        });
    }
}

fn render_metadata(ui: &mut egui::Ui, entry: &MediaEntry, metadata: Option<&ImageMetadata>) {
    egui::Grid::new("preview_meta_grid")
        .num_columns(2)
        .striped(true)
        .show(ui, |ui| {
            meta_row(ui, "名前", &entry.name);
            meta_row(ui, "種別", kind_label(entry.kind));
            if let Some((w, h)) = metadata.and_then(|m| m.dimensions) {
                meta_row(ui, "解像度", &format!("{} × {} px", w, h));
            }
            meta_row(
                ui,
                "拡張子",
                if entry.extension.is_empty() {
                    "-"
                } else {
                    &entry.extension
                },
            );
            meta_row(ui, "サイズ", &format_file_size(entry.size));
            meta_row(ui, "更新日時", &format_modified(entry.modified_unix));
            meta_row(ui, "パス", &entry.source.display_path());
        });

    if entry.kind == MediaKind::Image {
        ui.add_space(8.0);
        ui.separator();
        ui.heading("EXIF 情報");
        ui.add_space(4.0);

        match metadata {
            None => {
                ui.colored_label(MUTED_TEXT, "読み込み中...");
            }
            Some(meta) if meta.exif_fields.is_empty() => {
                ui.colored_label(MUTED_TEXT, "EXIF 情報なし");
            }
            Some(meta) => {
                egui::Grid::new("preview_exif_grid")
                    .num_columns(2)
                    .striped(true)
                    .show(ui, |ui| {
                        for (label, value) in &meta.exif_fields {
                            meta_row(ui, label, value);
                        }
                    });
            }
        }
    }
}

fn meta_row(ui: &mut egui::Ui, label: &str, value: &str) {
    ui.label(label);
    ui.add(egui::Label::new(value).wrap());
    ui.end_row();
}

fn kind_badge(kind: MediaKind) -> &'static str {
    match kind {
        MediaKind::Image => "IMG",
        MediaKind::Video => "VIDEO",
        MediaKind::Archive => "ZIP",
    }
}

fn kind_label(kind: MediaKind) -> &'static str {
    match kind {
        MediaKind::Image => "画像",
        MediaKind::Video => "動画",
        MediaKind::Archive => "書庫",
    }
}

/// Formats a Unix timestamp as `YYYY-MM-DD HH:MM:SS` (UTC), or `"-"` when
/// `unix_secs` is `0` (unknown) or negative.
fn format_modified(unix_secs: i64) -> String {
    if unix_secs <= 0 {
        return "-".to_string();
    }

    let days = unix_secs.div_euclid(86_400);
    let secs_of_day = unix_secs.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);

    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        year,
        month,
        day,
        secs_of_day / 3600,
        (secs_of_day % 3600) / 60,
        secs_of_day % 60,
    )
}

/// Converts days since the Unix epoch to a `(year, month, day)` civil date.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 {
        z.div_euclid(146_097)
    } else {
        (z - 146_096).div_euclid(146_097)
    };

    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;

    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;

    let year = if month <= 2 { y + 1 } else { y };
    (year, month, day)
}

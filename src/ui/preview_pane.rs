//! Right-hand preview and metadata pane for `XiVaView`.

use crate::exif_info::ImageMetadata;
use crate::model::{format_file_size, MediaEntry, MediaKind};
use crate::ui::icons::{icon_button, icon_button_state, icon_text_button, Icon};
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
        egui::Stroke::new(1.0_f32, CARD_BORDER),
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
        ui.spacing_mut().item_spacing.x = 4.0;

        match entry.kind {
            MediaKind::Image => {
                if icon_text_button(ui, Icon::Maximize, "拡大表示")
                    .on_hover_text("拡大表示 (Enter)")
                    .clicked()
                {
                    actions.push(PreviewAction::OpenInWindow);
                }
                if icon_text_button(ui, Icon::ExternalLink, "別ウィンドウ")
                    .on_hover_text("別ウィンドウで開く")
                    .clicked()
                {
                    actions.push(PreviewAction::OpenDetached);
                }
            }
            MediaKind::Video => {
                if icon_text_button(ui, Icon::Play, "外部再生")
                    .on_hover_text("外部プレイヤーで再生 (Enter)")
                    .clicked()
                {
                    actions.push(PreviewAction::OpenExternal);
                }
            }
            MediaKind::Archive => {
                if icon_text_button(ui, Icon::Archive, "書庫を開く")
                    .on_hover_text("書庫を開く (Enter)")
                    .clicked()
                {
                    actions.push(PreviewAction::OpenInWindow);
                }
            }
        }

        if entry.source.as_file_path().is_some()
            && icon_text_button(ui, Icon::FolderOpen, "Explorer")
                .on_hover_text("Explorer で表示")
                .clicked()
        {
            actions.push(PreviewAction::RevealInExplorer);
        }
    });

    if entry.source.as_file_path().is_some() {
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;

            if icon_button(ui, Icon::Copy, "コピー (Ctrl+C)").clicked() {
                actions.push(PreviewAction::CopyClipboard);
            }
            if icon_button(ui, Icon::Scissors, "移動準備 / 切り取り (Ctrl+X)").clicked() {
                actions.push(PreviewAction::CutClipboard);
            }
            if icon_button_state(
                ui,
                can_paste,
                can_paste,
                Icon::ClipboardPaste,
                "ここへ貼り付け (Ctrl+V)",
            )
            .clicked()
            {
                actions.push(PreviewAction::Paste);
            }
            if icon_button(
                ui,
                Icon::Trash,
                "ゴミ箱へ移動 (Del)\n※ Shift+クリック で完全削除",
            )
            .clicked()
            {
                if ui.input(|i| i.modifiers.shift) {
                    actions.push(PreviewAction::PermanentDelete);
                } else {
                    actions.push(PreviewAction::Delete);
                }
            }

            ui.separator();

            if icon_button(ui, Icon::Rename, "名前変更 (F2)").clicked() {
                actions.push(PreviewAction::Rename);
            }
            if icon_button(ui, Icon::FolderMove, "フォルダへ移動 (M)").clicked() {
                actions.push(PreviewAction::Move);
            }
            if icon_button(ui, Icon::FolderCopy, "フォルダへコピー (C)").clicked() {
                actions.push(PreviewAction::Copy);
            }
        });
    }
}

fn render_metadata(ui: &mut egui::Ui, entry: &MediaEntry, metadata: Option<&ImageMetadata>) {
    render_metadata_with_id(ui, "preview", entry, metadata);
}

/// Renders file information and EXIF details with a caller-supplied `id_salt`
/// so multiple panes (e.g. a Dual-Pane filer) can render simultaneously
/// without `egui::Grid` ID collisions.
pub fn render_metadata_with_id(
    ui: &mut egui::Ui,
    id_salt: &str,
    entry: &MediaEntry,
    metadata: Option<&ImageMetadata>,
) {
    egui::Grid::new(format!("{id_salt}_meta_grid"))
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
            meta_row(
                ui,
                "更新日時",
                &crate::fs_win::format_modified_local(entry.modified_unix, true),
            );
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
                egui::Grid::new(format!("{id_salt}_exif_grid"))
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

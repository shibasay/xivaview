//! Top toolbar for `ViXmodoki`.

use std::path::Path;

use crate::model::{SortKey, SortOrder};

/// Actions produced by the toolbar UI.
#[derive(Debug, Clone)]
pub enum ToolbarAction {
    /// Move back one step in the navigation history.
    GoBack,
    /// Move forward one step in the navigation history.
    GoForward,
    /// Move to the parent of the current location.
    GoUp,
    /// Reload the current location from disk.
    Refresh,
    /// Navigate to the user-supplied path (pressed with Enter).
    NavigateToPath(String),
    /// Toggle the favorite flag of the current location.
    ToggleFavorite,
    /// The user changed the sort key or direction.
    SortChanged,
    /// The user changed the filter query.
    FilterChanged,
    /// The user toggled the visibility of the file list pane.
    ToggleFileListPane,
    /// The user toggled the visibility of the right pane.
    ToggleRightPane,
    /// Open the keyboard shortcut & help overlay (`F1` / `?`).
    ShowHelp,
    /// Copy selected file to internal clipboard (`Ctrl+C`).
    CopySelected,
    /// Cut (prepare move) selected file to internal clipboard (`Ctrl+X`).
    CutSelected,
    /// Paste clipboard file into current folder (`Ctrl+V`).
    Paste,
    /// Delete selected file (`Del` = Recycle Bin, `Shift+click` = Permanent).
    DeleteSelected { permanent: bool },
    /// Pick/change the destination folder for the `Insert` quick-copy key.
    ConfigureQuickCopyDir,
}

/// File operation button enablement & clipboard summary for the toolbar.
pub struct ToolbarFileOpsState<'a> {
    pub can_operate_file: bool,
    pub can_paste: bool,
    pub clipboard_summary: Option<&'a str>,
    pub quick_copy_dir: Option<&'a Path>,
}

/// Renders the toolbar and returns every action triggered by the user.
#[allow(clippy::too_many_arguments)]
pub fn render_toolbar(
    ui: &mut egui::Ui,
    path_input: &mut String,
    can_back: bool,
    can_forward: bool,
    can_up: bool,
    is_favorite: bool,
    sort_key: &mut SortKey,
    sort_order: &mut SortOrder,
    filter_query: &mut String,
    focus_filter: &mut bool,
    thumb_size: &mut f32,
    show_file_list_pane: &mut bool,
    show_right_pane: &mut bool,
    file_ops: &ToolbarFileOpsState<'_>,
) -> Vec<ToolbarAction> {
    let mut actions: Vec<ToolbarAction> = Vec::new();

    ui.horizontal_wrapped(|ui| {
        // ---- Navigation ---------------------------------------------------
        if ui
            .add_enabled(can_back, egui::Button::new("◀"))
            .on_hover_text("戻る (Alt+Left)")
            .clicked()
        {
            actions.push(ToolbarAction::GoBack);
        }
        if ui
            .add_enabled(can_forward, egui::Button::new("▶"))
            .on_hover_text("進む (Alt+Right)")
            .clicked()
        {
            actions.push(ToolbarAction::GoForward);
        }
        if ui
            .add_enabled(can_up, egui::Button::new("▲"))
            .on_hover_text("親フォルダへ (Backspace)")
            .clicked()
        {
            actions.push(ToolbarAction::GoUp);
        }
        if ui
            .button("⟳")
            .on_hover_text("現在のフォルダを再読み込み (F5)")
            .clicked()
        {
            actions.push(ToolbarAction::Refresh);
        }

        ui.separator();

        // ---- Path input ---------------------------------------------------
        let path_resp = ui.add(
            egui::TextEdit::singleline(path_input)
                .desired_width(280.0)
                .hint_text("パスを入力して Enter..."),
        );
        if path_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            actions.push(ToolbarAction::NavigateToPath(path_input.clone()));
        }

        // ---- Favorites ----------------------------------------------------
        let favorite_label = if is_favorite { "★" } else { "☆" };
        if ui
            .button(favorite_label)
            .on_hover_text(if is_favorite {
                "お気に入りから外す"
            } else {
                "お気に入りに追加"
            })
            .clicked()
        {
            actions.push(ToolbarAction::ToggleFavorite);
        }

        ui.separator();

        // ---- Sorting ------------------------------------------------------
        egui::ComboBox::from_id_salt("sort_key")
            .selected_text(sort_key_label(*sort_key))
            .show_ui(ui, |ui| {
                for (label, key) in [
                    ("名前", SortKey::Name),
                    ("更新日時", SortKey::Modified),
                    ("サイズ", SortKey::Size),
                    ("拡張子", SortKey::Extension),
                ] {
                    if ui.selectable_value(sort_key, key, label).changed() {
                        actions.push(ToolbarAction::SortChanged);
                    }
                }
            });

        let order_label = if *sort_order == SortOrder::Asc {
            "↑"
        } else {
            "↓"
        };
        if ui
            .button(order_label)
            .on_hover_text(if *sort_order == SortOrder::Asc {
                "昇順 → 降順"
            } else {
                "降順 → 昇順"
            })
            .clicked()
        {
            *sort_order = if *sort_order == SortOrder::Asc {
                SortOrder::Desc
            } else {
                SortOrder::Asc
            };
            actions.push(ToolbarAction::SortChanged);
        }

        ui.separator();

        // ---- Filter -------------------------------------------------------
        let filter_resp = ui.add(
            egui::TextEdit::singleline(filter_query)
                .hint_text("フィルタ... (Ctrl+F)")
                .desired_width(130.0),
        );
        if *focus_filter {
            filter_resp.request_focus();
            *focus_filter = false;
        }
        if filter_resp.changed() {
            actions.push(ToolbarAction::FilterChanged);
        }
        if ui
            .button("×")
            .on_hover_text("フィルタをクリア")
            .clicked()
            && !filter_query.is_empty()
        {
            filter_query.clear();
            actions.push(ToolbarAction::FilterChanged);
        }

        ui.separator();

        // ---- Explorer-style File Operations --------------------------------
        if ui
            .add_enabled(file_ops.can_operate_file, egui::Button::new("コピー"))
            .on_hover_text("選択ファイルをコピー (Ctrl+C)")
            .clicked()
        {
            actions.push(ToolbarAction::CopySelected);
        }
        if ui
            .add_enabled(file_ops.can_operate_file, egui::Button::new("移動(切取)"))
            .on_hover_text("選択ファイルを切り取り/移動準備 (Ctrl+X)")
            .clicked()
        {
            actions.push(ToolbarAction::CutSelected);
        }

        let paste_btn = if file_ops.can_paste {
            egui::Button::new(egui::RichText::new("貼り付け").color(egui::Color32::WHITE))
                .fill(egui::Color32::from_rgb(0, 100, 180))
        } else {
            egui::Button::new("貼り付け")
        };
        let paste_hint = match file_ops.clipboard_summary {
            Some(summary) => format!("ここへ貼り付け (Ctrl+V)\n対象: {}", summary),
            None => "ここへ貼り付け (Ctrl+V)".to_string(),
        };
        if ui
            .add_enabled(file_ops.can_paste, paste_btn)
            .on_hover_text(paste_hint)
            .clicked()
        {
            actions.push(ToolbarAction::Paste);
        }

        let delete_btn = egui::Button::new(
            egui::RichText::new("削除").color(egui::Color32::from_rgb(255, 130, 130)),
        );
        if ui
            .add_enabled(file_ops.can_operate_file, delete_btn)
            .on_hover_text(
                "ゴミ箱へ移動 (Del)\n※ Shift+クリック または Shift+Del で完全削除",
            )
            .clicked()
        {
            let permanent = ui.input(|i| i.modifiers.shift);
            actions.push(ToolbarAction::DeleteSelected { permanent });
        }

        let (ins_label, ins_hint) = match file_ops.quick_copy_dir {
            Some(dir) => {
                let short = dir
                    .file_name()
                    .and_then(|n| n.to_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| dir.to_str().unwrap_or(""));
                let clipped: String = if short.chars().count() > 14 {
                    let mut s: String = short.chars().take(13).collect();
                    s.push('…');
                    s
                } else {
                    short.to_string()
                };
                (
                    format!("Ins先: {}", clipped),
                    format!(
                        "Insert キーのコピー先フォルダ\n現在: {}\nクリックで変更",
                        dir.display()
                    ),
                )
            }
            None => (
                "Ins先: 未設定".to_string(),
                "Insert キーのコピー先フォルダ（未設定）\nクリックで設定".to_string(),
            ),
        };
        if ui.button(ins_label).on_hover_text(ins_hint).clicked() {
            actions.push(ToolbarAction::ConfigureQuickCopyDir);
        }

        ui.separator();

        // ---- View ---------------------------------------------------------
        ui.add(egui::Slider::new(thumb_size, 80.0..=280.0).show_value(false))
            .on_hover_text("サムネイルサイズ");

        let list_label = if *show_file_list_pane {
            "リスト: ON"
        } else {
            "リスト: OFF"
        };
        if ui
            .button(list_label)
            .on_hover_text("ファイルリストペインの表示を切り替える")
            .clicked()
        {
            *show_file_list_pane = !*show_file_list_pane;
            actions.push(ToolbarAction::ToggleFileListPane);
        }

        let pane_label = if *show_right_pane {
            "詳細パネル: ON"
        } else {
            "詳細パネル: OFF"
        };
        if ui
            .button(pane_label)
            .on_hover_text("詳細パネルの表示を切り替える")
            .clicked()
        {
            *show_right_pane = !*show_right_pane;
            actions.push(ToolbarAction::ToggleRightPane);
        }

        if ui
            .button("?")
            .on_hover_text("キーボードショートカット・操作ガイド (F1)")
            .clicked()
        {
            actions.push(ToolbarAction::ShowHelp);
        }
    });

    actions
}

fn sort_key_label(key: SortKey) -> &'static str {
    match key {
        SortKey::Name => "名前",
        SortKey::Modified => "更新日時",
        SortKey::Size => "サイズ",
        SortKey::Extension => "拡張子",
    }
}

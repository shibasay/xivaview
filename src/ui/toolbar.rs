//! Top toolbar for `XiVaView`.

use crate::model::{SortKey, SortOrder};
use crate::ui::icons::{
    icon_button, icon_button_enabled, icon_button_state, icon_toggle_button, icon_text_button,
    paint_small_icon, Icon,
};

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
    /// Open the About dialog (app icon & version info).
    ShowAbout,
    /// Copy selected file to internal clipboard (`Ctrl+C`).
    CopySelected,
    /// Cut (prepare move) selected file to internal clipboard (`Ctrl+X`).
    CutSelected,
    /// Paste clipboard file into current folder (`Ctrl+V`).
    Paste,
    /// Delete selected file (`Del` = Recycle Bin, `Shift+click` = Permanent).
    DeleteSelected { permanent: bool },
    /// Open the unified settings dialog (`設定` / `Ctrl+,`).
    OpenSettings,
    /// Toggle between Viewer Mode and Dual-Pane Filer Mode (`Ctrl+2`).
    ToggleDualFiler,
}

/// File operation button enablement & clipboard summary for the toolbar.
pub struct ToolbarFileOpsState<'a> {
    pub can_operate_file: bool,
    pub can_paste: bool,
    pub clipboard_summary: Option<&'a str>,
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
        ui.spacing_mut().item_spacing.x = 5.0;

        // ---- Navigation ---------------------------------------------------
        if icon_button_enabled(ui, can_back, Icon::ArrowLeft, "戻る (Alt+Left)").clicked() {
            actions.push(ToolbarAction::GoBack);
        }
        if icon_button_enabled(ui, can_forward, Icon::ArrowRight, "進む (Alt+Right)").clicked() {
            actions.push(ToolbarAction::GoForward);
        }
        if icon_button_enabled(ui, can_up, Icon::ArrowUp, "親フォルダへ (Backspace)").clicked() {
            actions.push(ToolbarAction::GoUp);
        }
        if icon_button(ui, Icon::Refresh, "現在のフォルダを再読み込み (F5)").clicked() {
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
        let fav_icon = if is_favorite {
            Icon::StarFilled
        } else {
            Icon::Star
        };
        let fav_tip = if is_favorite {
            "お気に入りから外す"
        } else {
            "お気に入りに追加"
        };
        if icon_toggle_button(ui, is_favorite, fav_icon, fav_tip).clicked() {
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

        let (order_icon, order_tip) = if *sort_order == SortOrder::Asc {
            (Icon::SortAsc, "昇順 → 降順")
        } else {
            (Icon::SortDesc, "降順 → 昇順")
        };
        if icon_button(ui, order_icon, order_tip).clicked() {
            *sort_order = if *sort_order == SortOrder::Asc {
                SortOrder::Desc
            } else {
                SortOrder::Asc
            };
            actions.push(ToolbarAction::SortChanged);
        }

        ui.separator();

        // ---- Filter -------------------------------------------------------
        paint_small_icon(ui, Icon::Search, 20.0, egui::Color32::from_gray(150))
            .on_hover_text("ファイル名で絞り込み (Ctrl+F)");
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
        if icon_button_enabled(ui, !filter_query.is_empty(), Icon::X, "フィルタをクリア").clicked()
        {
            filter_query.clear();
            actions.push(ToolbarAction::FilterChanged);
        }

        ui.separator();

        // ---- Explorer-style File Operations --------------------------------
        if icon_button_enabled(
            ui,
            file_ops.can_operate_file,
            Icon::Copy,
            "選択ファイルをコピー (Ctrl+C)",
        )
        .clicked()
        {
            actions.push(ToolbarAction::CopySelected);
        }
        if icon_button_enabled(
            ui,
            file_ops.can_operate_file,
            Icon::Scissors,
            "選択ファイルを切り取り / 移動準備 (Ctrl+X)",
        )
        .clicked()
        {
            actions.push(ToolbarAction::CutSelected);
        }

        let paste_hint = match file_ops.clipboard_summary {
            Some(summary) => format!("ここへ貼り付け (Ctrl+V)\n対象: {}", summary),
            None => "ここへ貼り付け (Ctrl+V)".to_string(),
        };
        if icon_button_state(
            ui,
            file_ops.can_paste,
            file_ops.can_paste,
            Icon::ClipboardPaste,
            &paste_hint,
        )
        .clicked()
        {
            actions.push(ToolbarAction::Paste);
        }

        if icon_button_enabled(
            ui,
            file_ops.can_operate_file,
            Icon::Trash,
            "ゴミ箱へ移動 (Del)\n※ Shift+クリック または Shift+Del で完全削除",
        )
        .clicked()
        {
            let permanent = ui.input(|i| i.modifiers.shift);
            actions.push(ToolbarAction::DeleteSelected { permanent });
        }

        ui.separator();

        // ---- View ---------------------------------------------------------
        paint_small_icon(ui, Icon::Grid, 20.0, egui::Color32::from_gray(165))
            .on_hover_text("サムネイルサイズ");
        ui.add(egui::Slider::new(thumb_size, 80.0..=280.0).show_value(false))
            .on_hover_text("サムネイルサイズ");

        let list_tip = if *show_file_list_pane {
            "ファイルリストペインを非表示"
        } else {
            "ファイルリストペインを表示"
        };
        if icon_toggle_button(ui, *show_file_list_pane, Icon::PanelList, list_tip).clicked() {
            *show_file_list_pane = !*show_file_list_pane;
            actions.push(ToolbarAction::ToggleFileListPane);
        }

        let pane_tip = if *show_right_pane {
            "詳細パネルを非表示"
        } else {
            "詳細パネルを表示"
        };
        if icon_toggle_button(ui, *show_right_pane, Icon::PanelRight, pane_tip).clicked() {
            *show_right_pane = !*show_right_pane;
            actions.push(ToolbarAction::ToggleRightPane);
        }

        ui.separator();

        // ---- Mode switch -------------------------------------------------
        if icon_text_button(ui, Icon::PanelList, "2ペイン")
            .on_hover_text("2ペインファイラーモードへ切替 (Ctrl+2)")
            .clicked()
        {
            actions.push(ToolbarAction::ToggleDualFiler);
        }

        ui.separator();

        if icon_button(ui, Icon::Settings, "設定を開く (Ctrl+,)").clicked() {
            actions.push(ToolbarAction::OpenSettings);
        }

        if icon_button(
            ui,
            Icon::HelpCircle,
            "キーボードショートカット・操作ガイド (F1)",
        )
        .clicked()
        {
            actions.push(ToolbarAction::ShowHelp);
        }

        if icon_button(ui, Icon::Info, "XiVaView について (About)").clicked() {
            actions.push(ToolbarAction::ShowAbout);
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

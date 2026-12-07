//! Modal settings dialog (`設定` button / `Ctrl + ,`) for `XiVaView`.

use std::path::{Path, PathBuf};

use egui::{Color32, Context, Id, Order, RichText, ScrollArea};

use crate::config::{
    AppConfig, FILE_LIST_FONT_SIZE_MAX, FILE_LIST_FONT_SIZE_MIN, RECENT_FOLDERS_LIMIT_MAX,
};
use crate::model::{SortKey, SortOrder};

const SETTINGS_BACKDROP_ID: &str = "settings_dialog_backdrop";
const SETTINGS_WINDOW_ID: &str = "settings_dialog_window";
const SETTINGS_SCROLL_MAX_HEIGHT: f32 = 460.0;
const SECTION_TITLE_COLOR: Color32 = Color32::from_rgb(145, 200, 255);
const NOTICE_TEXT_COLOR: Color32 = Color32::from_rgb(130, 220, 175);

/// Editable copy of user settings staged inside the settings dialog.
#[derive(Debug, Clone, PartialEq)]
pub struct SettingsDraft {
    pub recent_folders_limit: usize,
    pub quick_copy_dir: Option<PathBuf>,
    pub thumb_size: f32,
    pub file_list_font_size: f32,
    pub show_file_list_pane: bool,
    pub show_right_pane: bool,
    pub viewer_in_thumb_pane_only: bool,
    pub sort_key: SortKey,
    pub sort_order: SortOrder,
}

impl SettingsDraft {
    /// Creates a draft populated from the active [`AppConfig`].
    pub fn from_config(config: &AppConfig) -> Self {
        Self {
            recent_folders_limit: config.recent_folders_limit.min(RECENT_FOLDERS_LIMIT_MAX),
            quick_copy_dir: config.quick_copy_dir.clone(),
            thumb_size: config.thumb_size.clamp(80.0, 280.0),
            file_list_font_size: config
                .file_list_font_size
                .clamp(FILE_LIST_FONT_SIZE_MIN, FILE_LIST_FONT_SIZE_MAX),
            show_file_list_pane: config.show_file_list_pane,
            show_right_pane: config.show_right_pane,
            viewer_in_thumb_pane_only: config.viewer_in_thumb_pane_only,
            sort_key: config.sort_key,
            sort_order: config.sort_order,
        }
    }
}

/// UI state for the modal settings dialog.
#[derive(Debug, Default)]
pub struct SettingsDialogState {
    open: bool,
    draft: Option<SettingsDraft>,
    notice: Option<String>,
}

impl SettingsDialogState {
    /// Whether the settings dialog is currently visible.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Opens the dialog with a fresh draft copied from `config`.
    pub fn open(&mut self, config: &AppConfig) {
        self.open = true;
        self.draft = Some(SettingsDraft::from_config(config));
        self.notice = None;
    }

    /// Closes the dialog and discards any unsaved draft.
    pub fn close(&mut self) {
        self.open = false;
        self.draft = None;
        self.notice = None;
    }

    /// Updates the staged quick-copy directory inside the open draft.
    pub fn set_quick_copy_dir(&mut self, dir: PathBuf) {
        if let Some(draft) = self.draft.as_mut() {
            draft.quick_copy_dir = Some(dir);
        }
    }

    /// Sets an informational notice displayed inside the dialog.
    pub fn set_notice(&mut self, msg: impl Into<String>) {
        self.notice = Some(msg.into());
    }

    /// Returns the currently staged draft, if the dialog is open.
    pub fn draft(&self) -> Option<&SettingsDraft> {
        self.draft.as_ref()
    }
}

/// Read-only runtime context displayed inside the settings dialog.
pub struct SettingsDialogContext<'a> {
    pub recent_count: usize,
    pub disk_cache_count: usize,
    pub config_path: Option<&'a Path>,
}

/// User actions emitted by [`render_settings_dialog`].
#[derive(Debug, Clone, PartialEq)]
pub enum SettingsDialogAction {
    /// Commit the edited draft to `AppConfig` and save it.
    Save(SettingsDraft),
    /// Open a folder picker to choose `quick_copy_dir`.
    BrowseQuickCopyDir,
    /// Immediately clear all recorded recent folders.
    ClearRecentFolders,
    /// Immediately clear the thumbnail memory/disk cache.
    ClearThumbCache,
    /// Open Explorer highlighting the config file location.
    RevealConfigFile,
}

fn render_backdrop(ctx: &Context) -> bool {
    let screen_rect = ctx.screen_rect();
    let area = egui::Area::new(Id::new(SETTINGS_BACKDROP_ID))
        .interactable(true)
        .order(Order::Middle)
        .fixed_pos(screen_rect.min)
        .show(ctx, |ui| {
            let (rect, response) =
                ui.allocate_exact_size(screen_rect.size(), egui::Sense::click());
            ui.painter().rect_filled(
                rect,
                egui::CornerRadius::ZERO,
                Color32::from_rgba_unmultiplied(0, 0, 0, 145),
            );
            response.clicked()
        });
    area.inner
}

fn render_section_header(ui: &mut egui::Ui, title: &str) {
    ui.label(
        RichText::new(format!("■ {}", title))
            .strong()
            .color(SECTION_TITLE_COLOR),
    );
    ui.add_space(4.0);
}

fn sort_key_label(key: SortKey) -> &'static str {
    match key {
        SortKey::Name => "名前",
        SortKey::Modified => "更新日時",
        SortKey::Size => "サイズ",
        SortKey::Extension => "拡張子",
    }
}

/// Renders the modal settings dialog while `state.is_open()` is `true`.
pub fn render_settings_dialog(
    ctx: &Context,
    state: &mut SettingsDialogState,
    info: &SettingsDialogContext<'_>,
) -> Option<SettingsDialogAction> {
    if !state.open {
        return None;
    }

    let esc_pressed =
        !ctx.wants_keyboard_input() && ctx.input(|i| i.key_pressed(egui::Key::Escape));

    if render_backdrop(ctx) || esc_pressed {
        state.close();
        return None;
    }

    let mut action: Option<SettingsDialogAction> = None;
    let mut should_close = false;
    let mut reset_notice: Option<String> = None;

    {
        let draft = state
            .draft
            .get_or_insert_with(|| SettingsDraft::from_config(&AppConfig::default()));
        let current_notice = state.notice.clone();

        egui::Window::new("設定")
            .id(Id::new(SETTINGS_WINDOW_ID))
            .order(Order::Foreground)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .default_width(540.0)
            .max_width(560.0)
            .show(ctx, |ui| {
                ui.set_min_width(500.0);

                ScrollArea::vertical()
                    .id_salt("settings_dialog_scroll")
                    .max_height(SETTINGS_SCROLL_MAX_HEIGHT)
                    .show(ui, |ui| {
                        // ---- 1. History -------------------------------------
                        render_section_header(ui, "履歴（最近のフォルダ）");
                        ui.horizontal(|ui| {
                            ui.label("保存上限:");
                            ui.add(
                                egui::Slider::new(
                                    &mut draft.recent_folders_limit,
                                    0..=RECENT_FOLDERS_LIMIT_MAX,
                                )
                                .suffix(" 件"),
                            );
                        });
                        ui.label(
                            RichText::new(
                                "0 件にすると最近のフォルダを記録しません（保存時に現在の履歴にも反映）",
                            )
                            .small()
                            .color(Color32::GRAY),
                        );
                        ui.add_space(2.0);
                        ui.horizontal(|ui| {
                            ui.label(format!("現在の履歴: {} 件", info.recent_count));
                            if ui
                                .add_enabled(
                                    info.recent_count > 0,
                                    egui::Button::new("履歴をクリア"),
                                )
                                .clicked()
                            {
                                action = Some(SettingsDialogAction::ClearRecentFolders);
                            }
                        });

                        ui.add_space(10.0);

                        // ---- 2. Quick Copy ----------------------------------
                        render_section_header(ui, "ファイル操作（Insert クイックコピー）");
                        ui.horizontal(|ui| {
                            ui.label("コピー先フォルダ:");
                            match &draft.quick_copy_dir {
                                Some(dir) => {
                                    ui.monospace(dir.display().to_string());
                                }
                                None => {
                                    ui.colored_label(Color32::GRAY, "（未設定）");
                                }
                            }
                        });
                        ui.horizontal(|ui| {
                            if ui.button("参照...").clicked() {
                                action = Some(SettingsDialogAction::BrowseQuickCopyDir);
                            }
                            if ui
                                .add_enabled(
                                    draft.quick_copy_dir.is_some(),
                                    egui::Button::new("解除"),
                                )
                                .clicked()
                            {
                                draft.quick_copy_dir = None;
                            }
                        });
                        ui.label(
                            RichText::new("※ フォルダツリーの右クリックメニューからも設定できます")
                                .small()
                                .color(Color32::GRAY),
                        );

                        ui.add_space(10.0);

                        // ---- 3. View & Sort ---------------------------------
                        render_section_header(ui, "表示・並び順");
                        ui.horizontal(|ui| {
                            ui.label("サムネイルサイズ:");
                            ui.add(
                                egui::Slider::new(&mut draft.thumb_size, 80.0..=280.0)
                                    .suffix(" px")
                                    .fixed_decimals(0),
                            );
                        });
                        ui.horizontal(|ui| {
                            ui.label("ファイルリスト文字サイズ:");
                            ui.add(
                                egui::Slider::new(
                                    &mut draft.file_list_font_size,
                                    FILE_LIST_FONT_SIZE_MIN..=FILE_LIST_FONT_SIZE_MAX,
                                )
                                .step_by(0.5)
                                .suffix(" px")
                                .fixed_decimals(1),
                            );
                        });
                        ui.checkbox(&mut draft.show_file_list_pane, "ファイルリストペインを表示");
                        ui.checkbox(&mut draft.show_right_pane, "詳細パネル（右ペイン）を表示");
                        ui.checkbox(
                            &mut draft.viewer_in_thumb_pane_only,
                            "拡大表示をサムネイルペイン内のみで行う（他ペインを残す）",
                        );
                        ui.label(
                            RichText::new(
                                "OFF にすると拡大表示時に左右ペインを隠して全体表示します（F11 全画面時は常に全体表示）",
                            )
                            .small()
                            .color(Color32::GRAY),
                        );
                        ui.horizontal(|ui| {
                            ui.label("並び順:");
                            egui::ComboBox::from_id_salt("settings_sort_key")
                                .selected_text(sort_key_label(draft.sort_key))
                                .show_ui(ui, |ui| {
                                    for (label, key) in [
                                        ("名前", SortKey::Name),
                                        ("更新日時", SortKey::Modified),
                                        ("サイズ", SortKey::Size),
                                        ("拡張子", SortKey::Extension),
                                    ] {
                                        ui.selectable_value(&mut draft.sort_key, key, label);
                                    }
                                });
                            let order_text = if draft.sort_order == SortOrder::Asc {
                                "昇順 ↑"
                            } else {
                                "降順 ↓"
                            };
                            if ui.button(order_text).clicked() {
                                draft.sort_order = if draft.sort_order == SortOrder::Asc {
                                    SortOrder::Desc
                                } else {
                                    SortOrder::Asc
                                };
                            }
                        });

                        ui.add_space(10.0);

                        // ---- 4. Cache & Config ------------------------------
                        render_section_header(ui, "キャッシュ・設定ファイル");
                        ui.horizontal(|ui| {
                            ui.label(format!(
                                "サムネイルキャッシュ: {} 件",
                                info.disk_cache_count
                            ));
                            if ui.button("キャッシュをクリア").clicked() {
                                action = Some(SettingsDialogAction::ClearThumbCache);
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.label("設定ファイル:");
                            match info.config_path {
                                Some(path) => {
                                    ui.monospace(path.display().to_string());
                                }
                                None => {
                                    ui.colored_label(Color32::GRAY, "（取得できません）");
                                }
                            }
                        });
                        if ui
                            .add_enabled(
                                info.config_path.is_some(),
                                egui::Button::new("フォルダを開く"),
                            )
                            .clicked()
                        {
                            action = Some(SettingsDialogAction::RevealConfigFile);
                        }

                        ui.add_space(4.0);
                    });

                if let Some(notice) = current_notice {
                    ui.add_space(4.0);
                    ui.colored_label(NOTICE_TEXT_COLOR, notice);
                }

                ui.add_space(4.0);
                ui.separator();
                ui.add_space(4.0);

                ui.horizontal(|ui| {
                    let save_btn = egui::Button::new(
                        RichText::new("保存").color(Color32::WHITE),
                    )
                    .fill(Color32::from_rgb(0, 100, 180));
                    if ui.add(save_btn).clicked() {
                        action = Some(SettingsDialogAction::Save(draft.clone()));
                    }
                    if ui.button("キャンセル (Esc)").clicked() {
                        should_close = true;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("デフォルトに戻す").clicked() {
                            *draft = SettingsDraft::from_config(&AppConfig::default());
                            reset_notice = Some(
                                "初期値に戻しました（「保存」で確定します）".to_string(),
                            );
                        }
                    });
                });
            });
    }

    if let Some(msg) = reset_notice {
        state.set_notice(msg);
    }

    if should_close {
        state.close();
    }

    action
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_populates_draft_from_config_and_close_resets() {
        let mut cfg = AppConfig::default();
        cfg.recent_folders_limit = 12;
        cfg.quick_copy_dir = Some(PathBuf::from(r"D:\Picked"));
        cfg.thumb_size = 200.0;
        cfg.show_file_list_pane = false;
        cfg.show_right_pane = false;
        cfg.viewer_in_thumb_pane_only = false;
        cfg.sort_key = SortKey::Modified;
        cfg.sort_order = SortOrder::Desc;

        let mut state = SettingsDialogState::default();
        assert!(!state.is_open());
        assert!(state.draft().is_none());

        state.open(&cfg);
        assert!(state.is_open());
        let draft = state.draft().expect("draft populated");
        assert_eq!(draft.recent_folders_limit, 12);
        assert_eq!(draft.quick_copy_dir, Some(PathBuf::from(r"D:\Picked")));
        assert_eq!(draft.thumb_size, 200.0);
        assert!(!draft.show_file_list_pane);
        assert!(!draft.show_right_pane);
        assert!(!draft.viewer_in_thumb_pane_only);
        assert_eq!(draft.sort_key, SortKey::Modified);
        assert_eq!(draft.sort_order, SortOrder::Desc);

        state.close();
        assert!(!state.is_open());
        assert!(state.draft().is_none());
    }

    #[test]
    fn set_quick_copy_dir_updates_draft_without_closing() {
        let cfg = AppConfig::default();
        let mut state = SettingsDialogState::default();
        state.open(&cfg);
        state.set_quick_copy_dir(PathBuf::from(r"E:\Dest"));

        assert!(state.is_open());
        assert_eq!(
            state.draft().and_then(|d| d.quick_copy_dir.as_ref()),
            Some(&PathBuf::from(r"E:\Dest"))
        );
    }

    #[test]
    fn render_settings_dialog_headless_smoke_test() {
        let ctx = egui::Context::default();
        let cfg = AppConfig::default();
        let mut state = SettingsDialogState::default();
        state.open(&cfg);

        let info = SettingsDialogContext {
            recent_count: 3,
            disk_cache_count: 42,
            config_path: Some(Path::new(r"C:\Users\Test\AppData\Roaming\XiVaView\config\config.toml")),
        };

        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::pos2(0.0, 0.0),
                egui::vec2(1024.0, 768.0),
            )),
            ..Default::default()
        };

        let _ = ctx.run(raw_input, |ctx| {
            let action = render_settings_dialog(ctx, &mut state, &info);
            assert!(action.is_none());
        });

        assert!(state.is_open());
    }
}

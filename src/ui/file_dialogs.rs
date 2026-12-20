//! Modal dialogs used by `XiVaView` for file operations: recycle-bin delete
//! confirmation, inline rename, and destination folder selection for move/copy.

use std::path::PathBuf;

use egui::{Color32, RichText};

use crate::file_ops::{ConflictResolution, DeleteMode, is_same_path_ci, suggest_unique_filename};

/// Colour used for inline error messages inside dialogs.
const ERROR_COLOR: Color32 = Color32::from_rgb(255, 110, 110);

/// Direction of a pending file transfer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferMode {
    /// Move the selected file into another folder.
    Move,
    /// Copy the selected file into another folder.
    Copy,
}

impl TransferMode {
    /// Human-readable Japanese label for UI headings.
    pub fn label(self) -> &'static str {
        match self {
            Self::Move => "移動",
            Self::Copy => "コピー",
        }
    }
}

/// Active modal dialog state.
#[derive(Debug, Default)]
pub enum FileDialogState {
    /// No dialog is visible.
    #[default]
    None,
    /// Confirmation prompt before moving a file to the Recycle Bin or
    /// permanently deleting it from disk.
    ConfirmDelete {
        source_path: PathBuf,
        display_name: String,
        mode: DeleteMode,
        permanent_confirmed: bool,
        error: Option<String>,
    },
    /// Inline rename modal.
    Rename {
        source_path: PathBuf,
        original_name: String,
        input: String,
        error: Option<String>,
        focus_requested: bool,
    },
    /// Destination picker modal for move / copy.
    ChooseTransferDest {
        mode: TransferMode,
        source_path: PathBuf,
        display_name: String,
        error: Option<String>,
    },
    /// Confirmation modal when copy/move target already has a same-named entry.
    ConfirmConflict {
        mode: TransferMode,
        source_path: PathBuf,
        dest_dir: PathBuf,
        existing_path: PathBuf,
        rename_input: String,
        from_clipboard: bool,
        error: Option<String>,
    },
}

impl FileDialogState {
    /// Returns `true` when any modal file dialog is open.
    pub fn is_open(&self) -> bool {
        !matches!(self, Self::None)
    }

    /// Closes any active dialog.
    pub fn close(&mut self) {
        *self = Self::None;
    }

    /// Opens the deletion confirmation dialog for `path`.
    pub fn open_delete(&mut self, path: PathBuf, display_name: String, mode: DeleteMode) {
        *self = Self::ConfirmDelete {
            source_path: path,
            display_name,
            mode,
            permanent_confirmed: false,
            error: None,
        };
    }

    /// Opens the rename modal pre-filled with `original_name`.
    pub fn open_rename(&mut self, path: PathBuf, original_name: String) {
        *self = Self::Rename {
            source_path: path,
            input: original_name.clone(),
            original_name,
            error: None,
            focus_requested: true,
        };
    }

    /// Opens the move/copy destination selector modal for `path`.
    pub fn open_transfer(&mut self, mode: TransferMode, path: PathBuf, display_name: String) {
        *self = Self::ChooseTransferDest {
            mode,
            source_path: path,
            display_name,
            error: None,
        };
    }

    /// Opens the filename-conflict confirmation dialog for a copy/move operation.
    pub fn open_conflict(
        &mut self,
        mode: TransferMode,
        source_path: PathBuf,
        dest_dir: PathBuf,
        existing_path: PathBuf,
        from_clipboard: bool,
    ) {
        let rename_input = suggest_unique_filename(&source_path, &dest_dir);
        *self = Self::ConfirmConflict {
            mode,
            source_path,
            dest_dir,
            existing_path,
            rename_input,
            from_clipboard,
            error: None,
        };
    }

    /// Attaches an error message to whichever dialog is currently open.
    pub fn set_error(&mut self, msg: String) {
        match self {
            Self::ConfirmDelete { error, .. }
            | Self::Rename { error, .. }
            | Self::ChooseTransferDest { error, .. }
            | Self::ConfirmConflict { error, .. } => *error = Some(msg),
            Self::None => {}
        }
    }
}

/// Action returned by [`render_file_dialog`] to the host application.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileDialogAction {
    ExecuteDelete { path: PathBuf, mode: DeleteMode },
    ExecuteRename { path: PathBuf, new_name: String },
    ExecuteTransfer { mode: TransferMode, src: PathBuf, dest_dir: PathBuf },
    PickFolderForTransfer { mode: TransferMode, src: PathBuf },
    ResolveConflict {
        mode: TransferMode,
        src: PathBuf,
        dest_dir: PathBuf,
        resolution: ConflictResolution,
        from_clipboard: bool,
    },
}

/// Renders the currently open modal file dialog and returns any user action.
pub fn render_file_dialog(
    ctx: &egui::Context,
    state: &mut FileDialogState,
    favorites: &[PathBuf],
    recent: &[PathBuf],
) -> Option<FileDialogAction> {
    if !state.is_open() {
        return None;
    }

    let mut action: Option<FileDialogAction> = None;
    let mut should_close = false;

    let (enter_pressed, esc_pressed) = ctx.input(|i| {
        (
            i.key_pressed(egui::Key::Enter),
            i.key_pressed(egui::Key::Escape),
        )
    });

    let screen_rect = ctx.screen_rect();

    // Dimmed backdrop absorbing clicks behind the modal dialog.
    egui::Area::new(egui::Id::new("file_dialog_backdrop"))
        .interactable(true)
        .order(egui::Order::Middle)
        .fixed_pos(screen_rect.min)
        .show(ctx, |ui| {
            let (rect, _) = ui.allocate_exact_size(screen_rect.size(), egui::Sense::click());
            ui.painter().rect_filled(
                rect,
                egui::CornerRadius::ZERO,
                Color32::from_rgba_unmultiplied(0, 0, 0, 145),
            );
        });

    let title = match state {
        FileDialogState::ConfirmDelete {
            mode: DeleteMode::RecycleBin,
            ..
        } => "ゴミ箱へ移動".to_owned(),
        FileDialogState::ConfirmDelete {
            mode: DeleteMode::Permanent,
            ..
        } => "【注意】完全削除（復元できません）".to_owned(),
        FileDialogState::Rename { .. } => "名前の変更".to_owned(),
        FileDialogState::ChooseTransferDest { mode, .. } => {
            format!("フォルダへ{}", mode.label())
        }
        FileDialogState::ConfirmConflict { mode, .. } => {
            format!("同名ファイルの確認 ({})", mode.label())
        }
        FileDialogState::None => String::new(),
    };

    egui::Window::new(title)
        .id(egui::Id::new("file_dialog_window"))
        .order(egui::Order::Foreground)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .default_width(420.0)
        .max_width(420.0)
        .show(ctx, |ui| {
            ui.set_min_width(380.0);
            match state {
            FileDialogState::ConfirmDelete {
                source_path,
                display_name,
                mode,
                permanent_confirmed,
                error,
            } => {
                ui.vertical(|ui| {
                    ui.label(RichText::new(display_name.as_str()).strong());
                    match mode {
                        DeleteMode::RecycleBin => {
                            ui.label("このファイルをゴミ箱へ移動しますか？");
                        }
                        DeleteMode::Permanent => {
                            ui.add_space(2.0);
                            ui.label(
                                RichText::new(
                                    "ゴミ箱を経由せず、ディスクから完全に削除します。この操作は取り消せません。",
                                )
                                .color(ERROR_COLOR),
                            );
                        }
                    }
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(source_path.display().to_string())
                            .size(12.0)
                            .color(Color32::GRAY),
                    );

                    if *mode == DeleteMode::Permanent {
                        ui.add_space(8.0);
                        ui.checkbox(
                            permanent_confirmed,
                            "復元できない完全削除を実行することを理解しました",
                        );
                    }

                    if let Some(err) = error {
                        ui.add_space(6.0);
                        ui.label(RichText::new(err.as_str()).color(ERROR_COLOR));
                    }

                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        match mode {
                            DeleteMode::RecycleBin => {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("ゴミ箱へ移動 (Enter)")
                                                .color(Color32::WHITE),
                                        )
                                        .fill(Color32::from_rgb(180, 45, 45)),
                                    )
                                    .clicked()
                                    || enter_pressed
                                {
                                    action = Some(FileDialogAction::ExecuteDelete {
                                        path: source_path.clone(),
                                        mode: DeleteMode::RecycleBin,
                                    });
                                }
                            }
                            DeleteMode::Permanent => {
                                let btn = egui::Button::new(
                                    RichText::new("完全に削除する").color(Color32::WHITE),
                                )
                                .fill(Color32::from_rgb(190, 28, 28));
                                if ui.add_enabled(*permanent_confirmed, btn).clicked() {
                                    action = Some(FileDialogAction::ExecuteDelete {
                                        path: source_path.clone(),
                                        mode: DeleteMode::Permanent,
                                    });
                                }
                            }
                        }
                        if ui.button("キャンセル (Esc)").clicked() || esc_pressed {
                            should_close = true;
                        }
                    });
                });
            }

            FileDialogState::Rename {
                source_path,
                original_name,
                input,
                error,
                focus_requested,
            } => {
                ui.vertical(|ui| {
                    ui.add_space(2.0);
                    ui.label(
                        RichText::new(format!("元の名前: {}", original_name)).color(Color32::GRAY),
                    );
                    ui.add_space(6.0);

                    let mut output = egui::TextEdit::singleline(input)
                        .desired_width(f32::INFINITY)
                        .show(ui);
                    if *focus_requested {
                        output.response.request_focus();
                        let stem_len = rename_stem_char_len(input, source_path.is_dir());
                        output.state.cursor.set_char_range(Some(
                            egui::text::CCursorRange::two(
                                egui::text::CCursor::new(0),
                                egui::text::CCursor::new(stem_len),
                            ),
                        ));
                        output.state.store(ui.ctx(), output.response.id);
                        *focus_requested = false;
                    }

                    if let Some(err) = error {
                        ui.add_space(6.0);
                        ui.label(RichText::new(err.as_str()).color(ERROR_COLOR));
                    }

                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.button("変更する (Enter)").clicked() || enter_pressed {
                            action = Some(FileDialogAction::ExecuteRename {
                                path: source_path.clone(),
                                new_name: input.clone(),
                            });
                        }
                        if ui.button("キャンセル (Esc)").clicked() || esc_pressed {
                            should_close = true;
                        }
                    });
                });
            }

            FileDialogState::ChooseTransferDest {
                mode,
                source_path,
                display_name,
                error,
            } => {
                ui.vertical(|ui| {
                    ui.label(RichText::new(format!("対象: {}", display_name)).strong());
                    ui.add_space(4.0);

                    if ui.button("フォルダを選択…").clicked() {
                        action = Some(FileDialogAction::PickFolderForTransfer {
                            mode: *mode,
                            src: source_path.clone(),
                        });
                    }

                    if let Some(err) = error {
                        ui.add_space(6.0);
                        ui.label(RichText::new(err.as_str()).color(ERROR_COLOR));
                    }

                    let mut seen: Vec<String> = Vec::new();
                    let mut fav_rows: Vec<PathBuf> = Vec::new();
                    let mut rec_rows: Vec<PathBuf> = Vec::new();

                    let is_self_parent = |candidate: &PathBuf| -> bool {
                        match source_path.parent() {
                            Some(parent) => {
                                *mode == TransferMode::Move
                                    && candidate
                                        .to_string_lossy()
                                        .eq_ignore_ascii_case(&parent.to_string_lossy())
                            }
                            None => false,
                        }
                    };

                    for fav in favorites {
                        let key = fav.to_string_lossy().to_lowercase();
                        if seen.contains(&key) || is_self_parent(fav) {
                            continue;
                        }
                        seen.push(key);
                        fav_rows.push(fav.clone());
                    }

                    for rec in recent.iter().take(6) {
                        let key = rec.to_string_lossy().to_lowercase();
                        if seen.contains(&key) || is_self_parent(rec) {
                            continue;
                        }
                        seen.push(key);
                        rec_rows.push(rec.clone());
                    }

                    if !fav_rows.is_empty() || !rec_rows.is_empty() {
                        ui.add_space(8.0);
                        ui.separator();
                        ui.add_space(4.0);

                        egui::ScrollArea::vertical()
                            .max_height(190.0)
                            .show(ui, |ui| {
                                ui.with_layout(
                                    egui::Layout::top_down_justified(egui::Align::LEFT),
                                    |ui| {
                                        if !fav_rows.is_empty() {
                                            ui.label(RichText::new("お気に入りフォルダ").strong());
                                            for fav in fav_rows {
                                                if ui
                                                    .button(format!("★ {}", fav.display()))
                                                    .clicked()
                                                {
                                                    action =
                                                        Some(FileDialogAction::ExecuteTransfer {
                                                            mode: *mode,
                                                            src: source_path.clone(),
                                                            dest_dir: fav,
                                                        });
                                                }
                                            }
                                        }

                                        if !rec_rows.is_empty() {
                                            ui.add_space(6.0);
                                            ui.label(RichText::new("最近使ったフォルダ").strong());
                                            for rec in rec_rows {
                                                if ui.button(format!("{}", rec.display())).clicked()
                                                {
                                                    action =
                                                        Some(FileDialogAction::ExecuteTransfer {
                                                            mode: *mode,
                                                            src: source_path.clone(),
                                                            dest_dir: rec,
                                                        });
                                                }
                                            }
                                        }
                                    },
                                );
                            });
                    }

                    ui.add_space(8.0);
                    if ui.button("キャンセル (Esc)").clicked() || esc_pressed {
                        should_close = true;
                    }
                });
            }

            FileDialogState::ConfirmConflict {
                mode,
                source_path,
                dest_dir,
                existing_path,
                rename_input,
                from_clipboard,
                error,
            } => {
                let file_name = source_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_owned();
                let same_path = is_same_path_ci(source_path, existing_path);
                let is_dir_merge = source_path.is_dir() && existing_path.is_dir();

                ui.vertical(|ui| {
                    ui.label(format!(
                        "{}先に同名の項目が既に存在します:",
                        mode.label()
                    ));
                    ui.label(RichText::new(&file_name).strong());
                    ui.label(
                        RichText::new(dest_dir.display().to_string())
                            .size(12.0)
                            .color(Color32::GRAY),
                    );

                    if is_dir_merge {
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(
                                "※「統合して上書き」を選ぶと、既存フォルダ内の別ファイルは保持され、同名のファイルのみ上書きされます。",
                            )
                            .size(12.0)
                            .color(Color32::from_rgb(235, 210, 140)),
                        );
                    }

                    ui.add_space(8.0);
                    ui.label("リネーム後の名前:");
                    let resp = ui.add(
                        egui::TextEdit::singleline(rename_input).desired_width(f32::INFINITY),
                    );
                    if resp.changed() {
                        *error = None;
                    }

                    if let Some(err) = error {
                        ui.add_space(6.0);
                        ui.label(RichText::new(err.as_str()).color(ERROR_COLOR));
                    }

                    ui.add_space(10.0);
                    let overwrite_label = if is_dir_merge {
                        "統合して上書き"
                    } else {
                        "上書き"
                    };
                    ui.horizontal(|ui| {
                        let overwrite_btn = ui
                            .add_enabled(!same_path, egui::Button::new(overwrite_label))
                            .on_disabled_hover_text("同一ファイルには上書きできません");
                        if overwrite_btn.clicked() {
                            action = Some(FileDialogAction::ResolveConflict {
                                mode: *mode,
                                src: source_path.clone(),
                                dest_dir: dest_dir.clone(),
                                resolution: ConflictResolution::Overwrite,
                                from_clipboard: *from_clipboard,
                            });
                        }
                        if ui.button("リネーム").clicked() {
                            action = Some(FileDialogAction::ResolveConflict {
                                mode: *mode,
                                src: source_path.clone(),
                                dest_dir: dest_dir.clone(),
                                resolution: ConflictResolution::RenameTo(rename_input.clone()),
                                from_clipboard: *from_clipboard,
                            });
                        }
                        if ui.button("スキップ (Esc)").clicked() || esc_pressed {
                            action = Some(FileDialogAction::ResolveConflict {
                                mode: *mode,
                                src: source_path.clone(),
                                dest_dir: dest_dir.clone(),
                                resolution: ConflictResolution::Skip,
                                from_clipboard: *from_clipboard,
                            });
                        }
                    });
                });
            }

            FileDialogState::None => {}
            }
        });

    if should_close {
        state.close();
    }

    action
}

/// Returns the character length of the editable stem portion of `name` to
/// preselect when a rename dialog opens (Explorer-style).
///
/// Directories and dotfiles (e.g. `.gitignore`) select the entire name; regular
/// files select everything before the final `.` separator.
pub fn rename_stem_char_len(name: &str, is_dir: bool) -> usize {
    if is_dir {
        return name.chars().count();
    }
    match name.rfind('.') {
        Some(dot_byte) if dot_byte > 0 => name[..dot_byte].chars().count(),
        _ => name.chars().count(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn default_state_is_closed() {
        let state = FileDialogState::default();
        assert!(!state.is_open());
        assert!(matches!(state, FileDialogState::None));
    }

    #[test]
    fn open_delete_populates_fields_for_both_modes() {
        let mut state = FileDialogState::default();
        state.open_delete(
            PathBuf::from(r"C:\Users\a.txt"),
            "a.txt".to_owned(),
            DeleteMode::RecycleBin,
        );

        assert!(state.is_open());
        match &state {
            FileDialogState::ConfirmDelete {
                source_path,
                display_name,
                mode,
                permanent_confirmed,
                error,
            } => {
                assert_eq!(source_path, Path::new(r"C:\Users\a.txt"));
                assert_eq!(display_name, "a.txt");
                assert_eq!(*mode, DeleteMode::RecycleBin);
                assert!(!*permanent_confirmed);
                assert!(error.is_none());
            }
            other => panic!("unexpected state: {:?}", other),
        }

        state.open_delete(
            PathBuf::from(r"C:\Users\b.txt"),
            "b.txt".to_owned(),
            DeleteMode::Permanent,
        );
        match &state {
            FileDialogState::ConfirmDelete {
                mode,
                permanent_confirmed,
                ..
            } => {
                assert_eq!(*mode, DeleteMode::Permanent);
                assert!(!*permanent_confirmed);
            }
            other => panic!("unexpected state: {:?}", other),
        }
    }

    #[test]
    fn open_rename_prefills_input_and_requests_focus() {
        let mut state = FileDialogState::default();
        state.open_rename(PathBuf::from("photo.png"), "photo.png".to_owned());

        assert!(state.is_open());
        match &state {
            FileDialogState::Rename {
                source_path,
                original_name,
                input,
                error,
                focus_requested,
            } => {
                assert_eq!(source_path, Path::new("photo.png"));
                assert_eq!(original_name, "photo.png");
                assert_eq!(input, "photo.png");
                assert!(error.is_none());
                assert!(*focus_requested);
            }
            other => panic!("unexpected state: {:?}", other),
        }
    }

    #[test]
    fn open_transfer_stores_mode_and_path() {
        let mut state = FileDialogState::default();
        state.open_transfer(
            TransferMode::Copy,
            PathBuf::from(r"C:\Work\notes.txt"),
            "notes.txt".to_owned(),
        );

        assert!(state.is_open());
        assert_eq!(TransferMode::Move.label(), "移動");
        assert_eq!(TransferMode::Copy.label(), "コピー");
        match &state {
            FileDialogState::ChooseTransferDest {
                mode,
                source_path,
                display_name,
                error,
            } => {
                assert_eq!(*mode, TransferMode::Copy);
                assert_eq!(source_path, Path::new(r"C:\Work\notes.txt"));
                assert_eq!(display_name, "notes.txt");
                assert!(error.is_none());
            }
            other => panic!("unexpected state: {:?}", other),
        }
    }

    #[test]
    fn set_error_targets_active_variant_and_close_resets() {
        let mut state = FileDialogState::default();

        state.set_error("ignored".to_owned());
        assert!(matches!(state, FileDialogState::None));

        state.open_delete(
            PathBuf::from("x"),
            "x".to_owned(),
            DeleteMode::RecycleBin,
        );
        state.set_error("E1".to_owned());
        assert!(matches!(
            &state,
            FileDialogState::ConfirmDelete { error: Some(e), .. } if e == "E1"
        ));

        state.open_rename(PathBuf::from("y"), "y".to_owned());
        state.set_error("E2".to_owned());
        assert!(matches!(
            &state,
            FileDialogState::Rename { error: Some(e), .. } if e == "E2"
        ));

        state.open_transfer(TransferMode::Move, PathBuf::from("z"), "z".to_owned());
        state.set_error("E3".to_owned());
        assert!(matches!(
            &state,
            FileDialogState::ChooseTransferDest { error: Some(e), .. } if e == "E3"
        ));

        state.close();
        assert!(!state.is_open());
        assert!(matches!(state, FileDialogState::None));
    }

    #[test]
    fn rename_stem_char_len_handles_files_japanese_dotfiles_and_dirs() {
        assert_eq!(rename_stem_char_len("photo.png", false), 5);
        assert_eq!(rename_stem_char_len("archive.tar.gz", false), 11);
        assert_eq!(rename_stem_char_len("写真.jpeg", false), 2);
        assert_eq!(rename_stem_char_len(".gitignore", false), 10);
        assert_eq!(rename_stem_char_len("README", false), 6);
        assert_eq!(rename_stem_char_len("v1.0_backup", true), 11);
    }

    #[test]
    fn open_conflict_populates_suggested_rename() {
        let dir = std::env::temp_dir().join(format!("xivaview_dlg_conf_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let existing = dir.join("dup.png");
        std::fs::write(&existing, b"old").unwrap();

        let mut state = FileDialogState::default();
        state.open_conflict(
            TransferMode::Copy,
            PathBuf::from("C:\\other\\dup.png"),
            dir.clone(),
            existing.clone(),
            true,
        );
        assert!(state.is_open());
        match &state {
            FileDialogState::ConfirmConflict {
                mode,
                rename_input,
                from_clipboard,
                ..
            } => {
                assert_eq!(*mode, TransferMode::Copy);
                assert_eq!(rename_input, "dup (1).png");
                assert!(*from_clipboard);
            }
            other => panic!("expected ConfirmConflict, got {:?}", other),
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}

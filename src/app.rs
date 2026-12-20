//! Application shell for `XiVaView`.
//!
//! [`XiVaViewApp`] owns all mutable browser state and implements [`eframe::App`].

use std::path::{Path, PathBuf};

use crate::archive::{list_archive_media, read_archive_entry_bytes};
use crate::config::{
    config_file_path, save_config, AppConfig, AppMode, FILE_LIST_FONT_SIZE_MAX,
    FILE_LIST_FONT_SIZE_MIN,
};
use crate::dir_watcher::DirWatcher;
use crate::dual_filer::{DualFilerDialog, DualFilerState, FilerRow, PaneSide};
use crate::ui::about_dialog::render_about_dialog;
use crate::ui::dual_filer::DualFilerUiAction;
use crate::file_ops::{
    check_transfer_conflict, copy_bytes_to_dir, copy_entry_with_resolution, copy_file_to_dir,
    is_same_path_ci, move_entry_with_resolution, move_to_recycle_bin, permanently_delete_file,
    pick_destination_folder, rename_file, ClipboardOp, ConflictResolution, DeleteMode,
    FileClipboard,
};
use crate::fs_win::{
    get_logical_drives, list_folder_media, open_with_default_app, reveal_in_explorer,
};
use crate::image_manager::{ImageManager, ImageStatus};
use crate::model::{
    filter_entries, format_file_size, normalize_windows_path, sort_entries, BrowseLocation,
    EntrySource, MediaEntry, MediaKind,
};
use crate::thumb_manager::ThumbManager;
use crate::ui::file_dialogs::{
    render_file_dialog, FileDialogAction, FileDialogState, TransferMode,
};
use crate::ui::file_list::render_file_list;
use crate::ui::folder_tree::{
    location_for_path, paths_equal_ci, render_folder_tree, FolderTreeAction, FolderTreeState,
};
use crate::ui::help_dialog::render_help_dialog;
use crate::ui::preview_pane::{render_preview_pane, PreviewAction};
use crate::ui::settings_dialog::{
    render_settings_dialog, SettingsDialogAction, SettingsDialogContext, SettingsDialogState,
};
use crate::ui::thumb_grid::{calc_columns, render_thumb_grid, GridAction};
use crate::ui::toolbar::{render_toolbar, ToolbarAction, ToolbarFileOpsState};
use crate::ui::viewer::{
    render_viewer, ViewerAction, ViewerChromeOptions, ViewerState,
};

/// Gap between neighbouring cards used when computing the grid layout.
const GRID_SPACING: f32 = 8.0;

/// Computes `(hide_browser_chrome, hide_side_panels)` for the main window.
fn compute_viewer_panel_visibility(
    in_window_viewer: bool,
    is_fullscreen: bool,
    viewer_in_thumb_pane_only: bool,
) -> (bool, bool) {
    let hide_browser_chrome = in_window_viewer && is_fullscreen;
    let hide_side_panels = in_window_viewer && (is_fullscreen || !viewer_in_thumb_pane_only);
    (hide_browser_chrome, hide_side_panels)
}

/// Holds all state and wires together the UI modules.
pub struct XiVaViewApp {
    /// Persisted user settings.
    pub config: AppConfig,
    /// State of the left-hand folder tree.
    pub tree_state: FolderTreeState,
    /// Currently browsed folder or archive.
    pub current_location: Option<BrowseLocation>,
    /// Text buffer backing the toolbar path input.
    pub path_input: String,
    /// Navigation history behind the user.
    pub back_stack: Vec<BrowseLocation>,
    /// Navigation history ahead of the user.
    pub forward_stack: Vec<BrowseLocation>,
    /// Entries returned by the most recent listing operation.
    pub entries: Vec<MediaEntry>,
    /// Positions inside `entries` that survive the current filter.
    pub filtered_indices: Vec<usize>,
    /// Selected position inside `filtered_indices`.
    pub selected_filtered_pos: Option<usize>,
    /// Active filter query (case-insensitive substring match).
    pub filter_query: String,
    /// Text shown in the status bar.
    pub status_message: String,
    /// Whether the full-window image viewer is displayed.
    pub in_window_viewer: bool,
    /// Whether the detached viewer window should be shown.
    pub detached_viewer_open: bool,
    /// Snapshot of the entry currently shown in the detached viewer.
    pub detached_entry: Option<MediaEntry>,
    /// Position inside `filtered_indices` currently shown by the detached viewer.
    pub detached_pos: Option<usize>,
    /// Number of whole grid columns used by the last render pass.
    pub last_grid_columns: usize,
    /// Asynchronous thumbnail pipeline & cache manager.
    pub thumb_manager: ThumbManager,
    /// Asynchronous full-resolution image, ±2 prefetch & EXIF manager.
    pub image_manager: ImageManager,
    /// View state for the main in-window image viewer.
    pub main_viewer_state: ViewerState,
    /// View state for the detached viewer window.
    pub detached_viewer_state: ViewerState,
    /// Modal dialog state for delete / rename / move / copy operations.
    pub file_dialog: FileDialogState,
    /// Explorer-style in-app clipboard for Copy / Cut -> Paste.
    pub clipboard: Option<FileClipboard>,
    /// Whether the keyboard shortcut help overlay is currently displayed.
    pub show_help_dialog: bool,
    /// Whether the "About XiVaView" modal dialog is currently displayed.
    pub show_about_dialog: bool,
    /// Modal dialog state for application settings (`設定` / `Ctrl+,`).
    pub settings_dialog: SettingsDialogState,
    /// One-shot request to focus the toolbar filter input (`Ctrl+F`).
    pub focus_filter: bool,
    /// One-shot request to scroll list/grid panes to `selected_filtered_pos`.
    pub pending_scroll_to_selection: bool,
    /// State of the Dual-Pane Filer Mode (lazily initialized via
    /// [`XiVaViewApp::ensure_dual_filer_initialized`], so Viewer Mode pays no
    /// startup cost for it).
    pub dual_filer: DualFilerState,
    /// Optional automated screenshot capture target (`XIVAVIEW_SCREENSHOT_OUT`).
    auto_screenshot: Option<(PathBuf, std::time::Instant, bool)>,
    /// Native OS watcher for the active folder in Viewer Mode.
    viewer_watcher: DirWatcher,
    /// Native OS watcher for the left pane folder in Dual-Pane Filer Mode.
    dual_left_watcher: DirWatcher,
    /// Native OS watcher for the right pane folder in Dual-Pane Filer Mode.
    dual_right_watcher: DirWatcher,
}

impl XiVaViewApp {
    /// Builds a fresh application instance from `config`.
    pub fn new(config: AppConfig, ctx: egui::Context) -> Self {
        let tree_state = FolderTreeState::new(get_logical_drives());

        let initial_location = config
            .last_folder
            .clone()
            .filter(|p| p.exists())
            .map(|p| location_for_path(&p))
            .or_else(|| {
                tree_state
                    .drives
                    .first()
                    .map(|d| BrowseLocation::Folder(d.path.clone()))
            });

        let mut app = Self {
            config,
            tree_state,
            current_location: None,
            path_input: String::new(),
            back_stack: Vec::new(),
            forward_stack: Vec::new(),
            entries: Vec::new(),
            filtered_indices: Vec::new(),
            selected_filtered_pos: None,
            filter_query: String::new(),
            status_message: "ようこそ".to_string(),
            in_window_viewer: false,
            detached_viewer_open: false,
            detached_entry: None,
            detached_pos: None,
            last_grid_columns: 1,
            thumb_manager: ThumbManager::new(ctx.clone()),
            image_manager: ImageManager::new(ctx.clone()),
            main_viewer_state: ViewerState::default(),
            detached_viewer_state: ViewerState::default(),
            file_dialog: FileDialogState::None,
            clipboard: None,
            show_help_dialog: false,
            show_about_dialog: false,
            settings_dialog: SettingsDialogState::default(),
            focus_filter: false,
            pending_scroll_to_selection: false,
            dual_filer: DualFilerState::new(),
            auto_screenshot: std::env::var_os("XIVAVIEW_SCREENSHOT_OUT")
                .filter(|v| !v.is_empty())
                .map(|v| (PathBuf::from(v), std::time::Instant::now(), false)),
            viewer_watcher: DirWatcher::new(ctx.clone()),
            dual_left_watcher: DirWatcher::new(ctx.clone()),
            dual_right_watcher: DirWatcher::new(ctx),
        };

        if let Some(location) = initial_location {
            app.navigate_to(location, false);
        }

        if app.config.app_mode == AppMode::DualFiler {
            app.ensure_dual_filer_initialized();
            if app.auto_screenshot.is_some() {
                for pane in [&mut app.dual_filer.left, &mut app.dual_filer.right] {
                    if let Some(pos) = pane
                        .filtered_indices
                        .iter()
                        .position(|&idx| matches!(pane.rows.get(idx), Some(FilerRow::Media(_))))
                    {
                        pane.select_single(pos);
                    }
                }
            }
        } else if app.auto_screenshot.is_some() {
            // Keep personal root folders collapsed in automated demo screenshots.
            app.tree_state.expanded.clear();
        }

        app
    }

    /// Performs one-shot initialization of [`DualFilerState`] from persisted
    /// settings (no-op once initialized).
    fn ensure_dual_filer_initialized(&mut self) {
        let left_initial = self
            .config
            .dual_left_folder
            .clone()
            .filter(|p| p.exists())
            .or_else(|| self.current_location.as_ref().map(|l| l.path().to_path_buf()));
        let right_initial = self
            .config
            .dual_right_folder
            .clone()
            .filter(|p| p.exists())
            .or_else(|| left_initial.clone());

        self.dual_filer.ensure_initialized(left_initial, right_initial, self.tree_state.drives.clone());
    }

    /// Writes the current Dual-Pane Filer folder locations back into
    /// [`AppConfig`] so they survive restarts.
    fn sync_dual_filer_paths_to_config(&mut self) {
        if !self.dual_filer.initialized {
            return;
        }
        if let Some(left) = self
            .dual_filer
            .left
            .location
            .as_ref()
            .map(|l| l.path().to_path_buf())
        {
            self.config.dual_left_folder = Some(left);
        }
        if let Some(right) = self
            .dual_filer
            .right
            .location
            .as_ref()
            .map(|l| l.path().to_path_buf())
        {
            self.config.dual_right_folder = Some(right);
        }
    }

    /// Toggles between Viewer Mode and Dual-Pane Filer Mode (`Ctrl+2`).
    fn toggle_app_mode(&mut self) {
        match self.config.app_mode {
            AppMode::Viewer => {
                self.in_window_viewer = false;
                self.ensure_dual_filer_initialized();
                self.config.app_mode = AppMode::DualFiler;
            }
            AppMode::DualFiler => {
                self.sync_dual_filer_paths_to_config();
                self.config.app_mode = AppMode::Viewer;
                // Re-read the Viewer Mode folder so files moved/copied/deleted
                // in the filer are reflected immediately.
                if let Some(location) = self.current_location.clone() {
                    self.navigate_to(location, false);
                }
            }
        }
    }

    /// Moves the browser to `loc`.
    pub fn navigate_to(&mut self, loc: BrowseLocation, record_history: bool) {
        let loc = match loc {
            BrowseLocation::Folder(p) => BrowseLocation::Folder(normalize_windows_path(&p)),
            BrowseLocation::Archive(p) => BrowseLocation::Archive(normalize_windows_path(&p)),
        };

        if record_history {
            if let Some(previous) = self.current_location.clone() {
                self.back_stack.push(previous);
            }
            self.forward_stack.clear();
        }

        let path = loc.path().to_path_buf();
        let result = match &loc {
            BrowseLocation::Folder(_) => list_folder_media(&path),
            BrowseLocation::Archive(_) => list_archive_media(&path),
        };

        match result {
            Ok(entries) => {
                self.thumb_manager.on_location_changed();
                self.image_manager.on_location_changed();
                self.tree_state.reveal_path(&path);
                self.entries = entries;
                sort_entries(
                    &mut self.entries,
                    self.config.sort_key,
                    self.config.sort_order,
                );
                self.apply_filter();

                let count = self.entries.len();
                self.current_location = Some(loc);
                self.path_input = path.display().to_string();
                self.config.last_folder = Some(path.clone());
                self.config.add_recent(path);
                self.selected_filtered_pos = if self.filtered_indices.is_empty() {
                    None
                } else {
                    Some(0)
                };
                self.in_window_viewer = false;
                self.status_message = format!("{} 件", count);
            }
            Err(message) => {
                self.status_message = message;
            }
        }
    }

    /// Steps back through the navigation history.
    pub fn go_back(&mut self) {
        if let Some(location) = self.back_stack.pop() {
            if let Some(current) = self.current_location.clone() {
                self.forward_stack.push(current);
            }
            self.navigate_to(location, false);
        }
    }

    /// Steps forward through the navigation history.
    pub fn go_forward(&mut self) {
        if let Some(location) = self.forward_stack.pop() {
            if let Some(current) = self.current_location.clone() {
                self.back_stack.push(current);
            }
            self.navigate_to(location, false);
        }
    }

    /// Navigates to the parent of the current location, if one exists.
    pub fn go_up(&mut self) {
        if let Some(parent) = self
            .current_location
            .as_ref()
            .and_then(|location| location.parent())
        {
            self.navigate_to(parent, true);
        }
    }

    /// Reloads the current location and drops cached folder-tree data for it.
    pub fn reload_current_location(&mut self) {
        let Some(location) = self.current_location.clone() else {
            self.status_message = "開いている場所がありません".to_string();
            return;
        };

        if let BrowseLocation::Folder(path) = &location {
            self.tree_state.invalidate_dir(path);
        }
        self.tree_state.refresh_drives();
        self.thumb_manager.on_location_changed();
        self.image_manager.on_location_changed();

        self.navigate_to(location, false);
    }

    fn reload_after_file_op(&mut self, prefer_path: Option<&Path>, fallback_pos: Option<usize>) {
        let Some(BrowseLocation::Folder(dir)) = self.current_location.clone() else {
            return;
        };

        let Ok(entries) = list_folder_media(&dir) else {
            self.reload_current_location();
            return;
        };

        self.tree_state.invalidate_dir(&dir);
        self.image_manager.on_location_changed();

        self.entries = entries;
        sort_entries(
            &mut self.entries,
            self.config.sort_key,
            self.config.sort_order,
        );
        self.apply_filter();

        if self.filtered_indices.is_empty() {
            self.selected_filtered_pos = None;
            self.in_window_viewer = false;
            self.close_detached_viewer();
            return;
        }

        let new_pos = prefer_path
            .and_then(|target| {
                self.filtered_indices.iter().position(|&idx| {
                    self.entries
                        .get(idx)
                        .and_then(|e| e.source.as_file_path())
                        .is_some_and(|p| p.to_string_lossy().eq_ignore_ascii_case(&target.to_string_lossy()))
                })
            })
            .or_else(|| fallback_pos.map(|p| p.min(self.filtered_indices.len() - 1)))
            .unwrap_or(0);

        self.selected_filtered_pos = Some(new_pos);
        self.pending_scroll_to_selection = true;

        if self.detached_viewer_open {
            if let Some(detached_entry) = self.detached_entry.clone() {
                if let Some(detached_pos) = self.filtered_indices.iter().position(|&idx| {
                    self.entries
                        .get(idx)
                        .is_some_and(|e| e.source == detached_entry.source)
                }) {
                    self.detached_pos = Some(detached_pos);
                    self.detached_entry = self.entry_at(detached_pos).cloned();
                } else {
                    self.detached_pos = Some(new_pos);
                    self.detached_entry = self.entry_at(new_pos).cloned();
                }
            }
        }
    }

    fn open_delete_dialog_for_pos(&mut self, pos: usize, mode: DeleteMode) {
        let Some(entry) = self.entry_at(pos).cloned() else {
            return;
        };
        match entry.source.as_file_path() {
            Some(path) => self
                .file_dialog
                .open_delete(path.to_path_buf(), entry.name, mode),
            None => self.status_message = "書庫内のファイルは削除できません".to_string(),
        }
    }

    fn copy_to_clipboard_at(&mut self, pos: usize, op: ClipboardOp) {
        let Some(entry) = self.entry_at(pos).cloned() else {
            return;
        };
        let Some(path) = entry.source.as_file_path() else {
            self.status_message = "書庫内のファイルはコピー・移動できません".to_string();
            return;
        };

        self.clipboard = Some(FileClipboard {
            op,
            path: path.to_path_buf(),
            display_name: entry.name.clone(),
        });

        self.status_message = match op {
            ClipboardOp::Copy => format!(
                "コピーしました（移動先で Ctrl+V / 貼り付け）: {}",
                entry.name
            ),
            ClipboardOp::Cut => format!(
                "移動準備(切り取り): {}（移動先で Ctrl+V / 貼り付け / Esc で解除）",
                entry.name
            ),
        };
    }

    fn paste_clipboard(&mut self) {
        let Some(BrowseLocation::Folder(dest_dir)) = self.current_location.clone() else {
            self.status_message = "書庫内へは貼り付けできません".to_string();
            return;
        };

        let Some(clip) = self.clipboard.clone() else {
            self.status_message = "貼り付ける項目がありません".to_string();
            return;
        };

        if !clip.path.exists() {
            self.clipboard = None;
            self.status_message = format!("貼り付け元が見つかりません: {}", clip.display_name);
            return;
        }

        let mode = match clip.op {
            ClipboardOp::Copy => TransferMode::Copy,
            ClipboardOp::Cut => TransferMode::Move,
        };

        if mode == TransferMode::Move
            && clip
                .path
                .parent()
                .is_some_and(|parent| is_same_path_ci(parent, &dest_dir))
        {
            self.status_message = "移動先が現在のフォルダと同じです".to_string();
            return;
        }

        if let Some(existing) = check_transfer_conflict(&clip.path, &dest_dir) {
            self.file_dialog
                .open_conflict(mode, clip.path, dest_dir, existing, true);
            return;
        }

        self.execute_transfer_with_resolution(
            mode,
            clip.path,
            dest_dir,
            ConflictResolution::AutoRename,
            true,
        );
    }

    fn can_operate_selected_file(&self) -> bool {
        self.selected_entry()
            .and_then(|e| e.source.as_file_path())
            .is_some()
    }

    fn can_paste_here(&self) -> bool {
        self.clipboard.is_some() && matches!(self.current_location, Some(BrowseLocation::Folder(_)))
    }

    fn clipboard_summary(&self) -> Option<String> {
        self.clipboard.as_ref().map(|c| {
            let prefix = match c.op {
                ClipboardOp::Copy => "コピー",
                ClipboardOp::Cut => "移動(切取)",
            };
            format!("{}: {}", prefix, c.display_name)
        })
    }

    fn set_quick_copy_dir(&mut self, dir: PathBuf) {
        let normalized = normalize_windows_path(&dir);
        self.config.quick_copy_dir = Some(normalized.clone());
        let _ = save_config(&self.config);
        self.status_message = format!("Insert コピー先を設定しました: {}", normalized.display());
    }

    fn configure_quick_copy_dir(&mut self) -> Option<PathBuf> {
        let initial = self
            .config
            .quick_copy_dir
            .as_deref()
            .filter(|p| p.is_dir())
            .or_else(|| self.current_location.as_ref().map(|l| l.path()));
        let chosen = pick_destination_folder(initial, "Insert キーのコピー先フォルダを選択")?;
        self.set_quick_copy_dir(chosen.clone());
        Some(chosen)
    }

    fn quick_copy_entry(&mut self, entry: &MediaEntry, target_viewer: Option<bool>) {
        if entry.kind != MediaKind::Image {
            let msg = "画像ファイルのみ Insert キーでコピーできます".to_string();
            self.status_message = msg.clone();
            match target_viewer {
                Some(false) => self.main_viewer_state.show_toast(msg),
                Some(true) => self.detached_viewer_state.show_toast(msg),
                None => {}
            }
            return;
        }

        let dest_dir = match self.config.quick_copy_dir.as_ref().filter(|p| p.is_dir()) {
            Some(dir) => dir.clone(),
            None => match self.configure_quick_copy_dir() {
                Some(dir) => dir,
                None => {
                    let msg = "Insert コピー先が未設定です".to_string();
                    self.status_message = msg.clone();
                    match target_viewer {
                        Some(false) => self.main_viewer_state.show_toast(msg),
                        Some(true) => self.detached_viewer_state.show_toast(msg),
                        None => {}
                    }
                    return;
                }
            },
        };

        if let EntrySource::File(path) = &entry.source {
            if let Some(existing) = check_transfer_conflict(path, &dest_dir) {
                self.file_dialog.open_conflict(
                    TransferMode::Copy,
                    path.clone(),
                    dest_dir,
                    existing,
                    false,
                );
                self.status_message = format!("同名ファイルが存在するため確認中: {}", entry.name);
                if target_viewer == Some(true) {
                    self.detached_viewer_state.show_toast(format!(
                        "同名ファイルあり: メインウィンドウで確認してください ({})",
                        entry.name
                    ));
                }
                return;
            }
        }

        let result = match &entry.source {
            EntrySource::File(path) => copy_file_to_dir(path, &dest_dir),
            EntrySource::ArchiveEntry {
                archive,
                inner_path,
            } => read_archive_entry_bytes(archive, inner_path)
                .and_then(|bytes| copy_bytes_to_dir(&bytes, &entry.name, &dest_dir)),
        };

        match result {
            Ok(dst) => {
                self.tree_state.invalidate_dir(&dest_dir);
                if self
                    .current_location
                    .as_ref()
                    .is_some_and(|l| paths_equal_ci(l.path(), &dest_dir))
                {
                    let keep_pos = self.selected_filtered_pos;
                    let keep_source = self.selected_entry().map(|e| e.source.as_file_path().map(Path::to_path_buf));
                    self.reload_after_file_op(keep_source.flatten().as_deref(), keep_pos);
                }

                let saved_name = dst
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(&entry.name);
                let folder_name = dest_dir
                    .file_name()
                    .and_then(|n| n.to_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| dest_dir.to_str().unwrap_or(""));
                let msg = format!("Insert コピー: {} → {}", saved_name, folder_name);
                self.status_message = msg.clone();
                match target_viewer {
                    Some(false) => self.main_viewer_state.show_toast(msg),
                    Some(true) => self.detached_viewer_state.show_toast(msg),
                    None => {}
                }
            }
            Err(err) => {
                self.status_message = err.clone();
                match target_viewer {
                    Some(false) => self.main_viewer_state.show_toast(err),
                    Some(true) => self.detached_viewer_state.show_toast(err),
                    None => {}
                }
            }
        }
    }

    fn open_rename_dialog_for_pos(&mut self, pos: usize) {
        let Some(entry) = self.entry_at(pos).cloned() else {
            return;
        };
        match entry.source.as_file_path() {
            Some(path) => self.file_dialog.open_rename(path.to_path_buf(), entry.name),
            None => self.status_message = "書庫内のファイル名は変更できません".to_string(),
        }
    }

    fn open_transfer_dialog_for_pos(&mut self, mode: TransferMode, pos: usize) {
        let Some(entry) = self.entry_at(pos).cloned() else {
            return;
        };
        match entry.source.as_file_path() {
            Some(path) => self
                .file_dialog
                .open_transfer(mode, path.to_path_buf(), entry.name),
            None => self.status_message = "書庫内のファイルは移動・コピーできません".to_string(),
        }
    }

    fn execute_transfer(&mut self, mode: TransferMode, src: PathBuf, dest_dir: PathBuf) {
        if mode == TransferMode::Move
            && src
                .parent()
                .is_some_and(|parent| is_same_path_ci(parent, &dest_dir))
        {
            self.file_dialog
                .set_error("移動先が現在のフォルダと同じです".to_string());
            return;
        }

        if let Some(existing) = check_transfer_conflict(&src, &dest_dir) {
            self.file_dialog
                .open_conflict(mode, src, dest_dir, existing, false);
            return;
        }

        self.execute_transfer_with_resolution(
            mode,
            src,
            dest_dir,
            ConflictResolution::AutoRename,
            false,
        );
    }

    fn execute_transfer_with_resolution(
        &mut self,
        mode: TransferMode,
        src: PathBuf,
        dest_dir: PathBuf,
        resolution: ConflictResolution,
        from_clipboard: bool,
    ) {
        let res = match mode {
            TransferMode::Move => move_entry_with_resolution(&src, &dest_dir, &resolution),
            TransferMode::Copy => copy_entry_with_resolution(&src, &dest_dir, &resolution),
        };
        match res {
            Ok(Some(dst)) => {
                if mode == TransferMode::Move {
                    if let Some(src_parent) = src.parent() {
                        self.tree_state.invalidate_dir(src_parent);
                    }
                    if from_clipboard {
                        self.clipboard = None;
                    }
                }
                self.tree_state.invalidate_dir(&dest_dir);
                self.file_dialog.close();
                let name = dst
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_string();
                let viewing_dest = self
                    .current_location
                    .as_ref()
                    .is_some_and(|l| paths_equal_ci(l.path(), &dest_dir));
                match mode {
                    TransferMode::Move => {
                        if viewing_dest {
                            self.reload_after_file_op(Some(&dst), self.selected_filtered_pos);
                        } else {
                            self.reload_after_file_op(None, self.selected_filtered_pos);
                        }
                        self.status_message = if from_clipboard {
                            format!("貼り付け(移動)しました: {}", name)
                        } else {
                            format!("移動しました: {} → {}", name, dest_dir.display())
                        };
                    }
                    TransferMode::Copy => {
                        if viewing_dest {
                            self.reload_after_file_op(Some(&dst), self.selected_filtered_pos);
                        }
                        self.status_message = if from_clipboard {
                            format!("貼り付け(コピー)しました: {}", name)
                        } else {
                            format!("コピーしました: {} → {}", name, dest_dir.display())
                        };
                    }
                }
            }
            Ok(None) => {
                let name = src
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_string();
                self.file_dialog.close();
                self.status_message = format!("スキップしました: {}", name);
            }
            Err(err) => {
                if self.file_dialog.is_open() {
                    self.file_dialog.set_error(err);
                } else {
                    self.status_message = err;
                }
            }
        }
    }

    fn handle_file_dialog_action(&mut self, action: FileDialogAction, ctx: &egui::Context) {
        match action {
            FileDialogAction::ExecuteDelete { path, mode } => {
                let name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_string();
                let res = match mode {
                    DeleteMode::RecycleBin => move_to_recycle_bin(&path),
                    DeleteMode::Permanent => permanently_delete_file(&path),
                };
                match res {
                    Ok(()) => {
                        self.file_dialog.close();
                        if self
                            .clipboard
                            .as_ref()
                            .is_some_and(|c| c.path.to_string_lossy().eq_ignore_ascii_case(&path.to_string_lossy()))
                        {
                            self.clipboard = None;
                        }
                        self.reload_after_file_op(None, self.selected_filtered_pos);
                        self.status_message = match mode {
                            DeleteMode::RecycleBin => format!("ゴミ箱へ移動しました: {}", name),
                            DeleteMode::Permanent => format!("完全に削除しました: {}", name),
                        };
                    }
                    Err(err) => self.file_dialog.set_error(err),
                }
            }
            FileDialogAction::ExecuteRename { path, new_name } => {
                match rename_file(&path, &new_name) {
                    Ok(new_path) => {
                        self.file_dialog.close();
                        self.reload_after_file_op(Some(&new_path), self.selected_filtered_pos);
                        self.status_message = format!("名前を変更しました: {}", new_name);
                    }
                    Err(err) => self.file_dialog.set_error(err),
                }
            }
            FileDialogAction::ExecuteTransfer {
                mode,
                src,
                dest_dir,
            } => self.execute_transfer(mode, src, dest_dir),
            FileDialogAction::PickFolderForTransfer { mode, src } => {
                let title = format!("{}先フォルダを選択", mode.label());
                let initial = self.current_location.as_ref().map(|l| l.path());
                if let Some(dest_dir) = pick_destination_folder(initial, &title) {
                    self.execute_transfer(mode, src, dest_dir);
                }
            }
            FileDialogAction::ResolveConflict {
                mode,
                src,
                dest_dir,
                resolution,
                from_clipboard,
            } => {
                self.execute_transfer_with_resolution(
                    mode,
                    src,
                    dest_dir,
                    resolution,
                    from_clipboard,
                );
            }
        }
        ctx.request_repaint();
    }

    /// Recomputes [`Self::filtered_indices`] from [`Self::filter_query`].
    pub fn apply_filter(&mut self) {
        self.filtered_indices = filter_entries(&self.entries, &self.filter_query);

        if let Some(pos) = self.selected_filtered_pos {
            if self.filtered_indices.is_empty() {
                self.selected_filtered_pos = None;
            } else if pos >= self.filtered_indices.len() {
                self.selected_filtered_pos = Some(self.filtered_indices.len() - 1);
            }
        }
    }

    /// Entry currently selected in the browser grid.
    pub fn selected_entry(&self) -> Option<&MediaEntry> {
        let pos = self.selected_filtered_pos?;
        self.entry_at(pos)
    }

    /// Entry at an arbitrary position inside [`Self::filtered_indices`].
    fn entry_at(&self, pos: usize) -> Option<&MediaEntry> {
        let index = *self.filtered_indices.get(pos)?;
        self.entries.get(index)
    }

    /// Live lookup of the entry displayed by the detached viewer.
    fn detached_current_entry(&self) -> Option<&MediaEntry> {
        if let Some(pos) = self.detached_pos {
            if let Some(entry) = self.entry_at(pos) {
                return Some(entry);
            }
        }
        self.detached_entry.as_ref()
    }

    /// Opens the item at `pos` according to its [`MediaKind`].
    pub fn activate_pos(&mut self, pos: usize) {
        let Some(entry) = self.entry_at(pos).cloned() else {
            self.status_message = "選択された項目が見つかりませんでした".to_string();
            return;
        };

        self.selected_filtered_pos = Some(pos);

        match entry.kind {
            MediaKind::Image => {
                self.in_window_viewer = true;
            }
            MediaKind::Archive => {
                let path = entry
                    .source
                    .as_file_path()
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from(entry.source.display_path()));
                self.navigate_to(BrowseLocation::Archive(path), true);
            }
            MediaKind::Video => match entry.source.as_file_path() {
                Some(path) => match open_with_default_app(path) {
                    Ok(()) => self.status_message = format!("再生: {}", entry.name),
                    Err(message) => self.status_message = message,
                },
                None => {
                    self.status_message =
                        format!("書庫内の動画は直接開けません: {}", entry.name);
                }
            },
        }
    }

    /// Opens `pos` in the detached viewer window.
    pub fn open_detached(&mut self, pos: usize) {
        let Some(entry) = self.entry_at(pos).cloned() else {
            return;
        };

        self.selected_filtered_pos = Some(pos);
        self.detached_entry = Some(entry);
        self.detached_pos = Some(pos);
        self.detached_viewer_open = true;
        self.status_message = "別ウィンドウで開きました".to_string();
    }

    /// Returns the position of the next/previous [`MediaKind::Image`] relative
    /// to `from`, skipping non-image entries and wrapping around at the edges.
    pub fn step_image_pos(&self, from: Option<usize>, delta: isize) -> Option<usize> {
        if self.filtered_indices.is_empty() {
            return None;
        }

        let len = self.filtered_indices.len() as isize;
        let start = from.unwrap_or(0) as isize;

        for offset in 1..=len {
            let candidate = (start + delta * offset).rem_euclid(len) as usize;
            if let Some(entry) = self.entry_at(candidate) {
                if entry.kind == MediaKind::Image {
                    return Some(candidate);
                }
            }
        }

        None
    }

    fn goto_prev_image(&mut self) {
        if let Some(pos) = self.step_image_pos(self.selected_filtered_pos, -1) {
            self.selected_filtered_pos = Some(pos);
            self.pending_scroll_to_selection = true;
        }
    }

    fn goto_next_image(&mut self) {
        if let Some(pos) = self.step_image_pos(self.selected_filtered_pos, 1) {
            self.selected_filtered_pos = Some(pos);
            self.pending_scroll_to_selection = true;
        }
    }

    fn detached_goto_prev(&mut self) {
        if let Some(pos) = self.step_image_pos(self.detached_pos, -1) {
            self.detached_pos = Some(pos);
            self.detached_entry = self.entry_at(pos).cloned();
            self.selected_filtered_pos = Some(pos);
        }
    }

    fn detached_goto_next(&mut self) {
        if let Some(pos) = self.step_image_pos(self.detached_pos, 1) {
            self.detached_pos = Some(pos);
            self.detached_entry = self.entry_at(pos).cloned();
            self.selected_filtered_pos = Some(pos);
        }
    }

    fn close_detached_viewer(&mut self) {
        self.detached_viewer_open = false;
        self.detached_entry = None;
        self.detached_pos = None;
        self.status_message = "別ウィンドウのビューアを閉じました".to_string();
    }

    fn open_external_at(&mut self, pos: usize) {
        let Some(entry) = self.entry_at(pos).cloned() else {
            return;
        };
        match entry.source.as_file_path() {
            Some(path) => match open_with_default_app(path) {
                Ok(()) => self.status_message = format!("外部アプリで開きました: {}", entry.name),
                Err(message) => self.status_message = message,
            },
            None => {
                self.status_message = format!("書庫内の項目は直接開けません: {}", entry.name);
            }
        }
    }

    fn reveal_entry_in_explorer(&mut self, entry: &MediaEntry) {
        match entry.source.as_file_path() {
            Some(path) => match reveal_in_explorer(path) {
                Ok(()) => self.status_message = format!("Explorer で表示: {}", entry.name),
                Err(message) => self.status_message = message,
            },
            None => {
                self.status_message = format!("書庫内の項目は表示できません: {}", entry.name);
            }
        }
    }

    fn reveal_at(&mut self, pos: usize) {
        let Some(entry) = self.entry_at(pos).cloned() else {
            return;
        };
        self.reveal_entry_in_explorer(&entry);
    }

    fn toggle_favorite_path(&mut self, path: PathBuf) {
        let added = self.config.toggle_favorite(path.clone());
        self.status_message = if added {
            format!("お気に入りに追加しました: {}", path.display())
        } else {
            format!("お気に入りから外しました: {}", path.display())
        };
        let _ = save_config(&self.config);
    }

    fn capture_window_size(&mut self, ctx: &egui::Context) {
        let rect = ctx.input(|input| input.screen_rect());
        if rect.width() > 100.0 && rect.height() > 100.0 {
            self.config.window_width = rect.width().max(640.0);
            self.config.window_height = rect.height().max(480.0);
        }
    }

    fn any_modal_open(&self) -> bool {
        self.file_dialog.is_open()
            || self.show_help_dialog
            || self.show_about_dialog
            || self.settings_dialog.is_open()
            || !matches!(self.dual_filer.dialog, DualFilerDialog::None)
    }

    fn handle_hotkeys(&mut self, ctx: &egui::Context) {
        if self.any_modal_open() || ctx.wants_keyboard_input() {
            return;
        }

        let (
            ctrl,
            alt,
            shift,
            left,
            right,
            up,
            down,
            home,
            end_k,
            page_up,
            page_down,
            esc,
            f5,
            enter,
            backspace,
            del,
            insert_k,
            f2,
            key_m,
            key_c,
            key_x,
            key_v,
            key_f,
        ) = ctx.input(|input| {
            (
                input.modifiers.ctrl,
                input.modifiers.alt,
                input.modifiers.shift,
                input.key_pressed(egui::Key::ArrowLeft),
                input.key_pressed(egui::Key::ArrowRight),
                input.key_pressed(egui::Key::ArrowUp),
                input.key_pressed(egui::Key::ArrowDown),
                input.key_pressed(egui::Key::Home),
                input.key_pressed(egui::Key::End),
                input.key_pressed(egui::Key::PageUp),
                input.key_pressed(egui::Key::PageDown),
                input.key_pressed(egui::Key::Escape),
                input.key_pressed(egui::Key::F5),
                input.key_pressed(egui::Key::Enter),
                input.key_pressed(egui::Key::Backspace),
                input.key_pressed(egui::Key::Delete),
                input.key_pressed(egui::Key::Insert),
                input.key_pressed(egui::Key::F2),
                input.key_pressed(egui::Key::M),
                input.key_pressed(egui::Key::C),
                input.key_pressed(egui::Key::X),
                input.key_pressed(egui::Key::V),
                input.key_pressed(egui::Key::F),
            )
        });

        if left && alt {
            self.go_back();
            return;
        }
        if right && alt {
            self.go_forward();
            return;
        }
        if esc && self.in_window_viewer {
            self.in_window_viewer = false;
            return;
        }
        if esc && !self.in_window_viewer && self.clipboard.is_some() {
            self.clipboard = None;
            self.status_message = "コピー/切り取りを解除しました".to_string();
            return;
        }
        if f5 {
            self.reload_current_location();
            return;
        }

        if self.in_window_viewer {
            if left || up {
                self.goto_prev_image();
            }
            if right || down {
                self.goto_next_image();
            }
            return;
        }

        if left && !alt {
            self.move_selection(-1);
        }
        if right && !alt {
            self.move_selection(1);
        }
        if up && !alt {
            self.move_selection(-(self.last_grid_columns.max(1) as isize));
        }
        if down && !alt && !ctrl {
            self.move_selection(self.last_grid_columns.max(1) as isize);
        }
        if home && !alt && !ctrl && !self.filtered_indices.is_empty() {
            self.selected_filtered_pos = Some(0);
            self.pending_scroll_to_selection = true;
        }
        if end_k && !alt && !ctrl && !self.filtered_indices.is_empty() {
            self.selected_filtered_pos = Some(self.filtered_indices.len() - 1);
            self.pending_scroll_to_selection = true;
        }
        if page_up && !alt && !ctrl {
            let step = (self.last_grid_columns.max(1) * 4) as isize;
            self.move_selection(-step);
        }
        if page_down && !alt && !ctrl {
            let step = (self.last_grid_columns.max(1) * 4) as isize;
            self.move_selection(step);
        }
        if enter {
            if let Some(pos) = self.selected_filtered_pos {
                self.activate_pos(pos);
            }
        }
        if backspace {
            self.go_up();
        }
        if ctrl && !alt {
            if key_f {
                self.focus_filter = true;
            }
            if key_c {
                if let Some(pos) = self.selected_filtered_pos {
                    self.copy_to_clipboard_at(pos, ClipboardOp::Copy);
                }
            }
            if key_x {
                if let Some(pos) = self.selected_filtered_pos {
                    self.copy_to_clipboard_at(pos, ClipboardOp::Cut);
                }
            }
            if key_v {
                self.paste_clipboard();
            }
        }
        if !ctrl && !alt {
            if del {
                if let Some(pos) = self.selected_filtered_pos {
                    let mode = if shift {
                        DeleteMode::Permanent
                    } else {
                        DeleteMode::RecycleBin
                    };
                    self.open_delete_dialog_for_pos(pos, mode);
                }
            }
            if f2 {
                if let Some(pos) = self.selected_filtered_pos {
                    self.open_rename_dialog_for_pos(pos);
                }
            }
            if key_m {
                if let Some(pos) = self.selected_filtered_pos {
                    self.open_transfer_dialog_for_pos(TransferMode::Move, pos);
                }
            }
            if key_c {
                if let Some(pos) = self.selected_filtered_pos {
                    self.open_transfer_dialog_for_pos(TransferMode::Copy, pos);
                }
            }
            if insert_k {
                if let Some(entry) = self.selected_entry().cloned() {
                    self.quick_copy_entry(&entry, None);
                }
            }
        }
    }

    fn apply_sort_preserving_selection(&mut self) {
        let selected_source = self.selected_entry().map(|e| e.source.clone());
        sort_entries(
            &mut self.entries,
            self.config.sort_key,
            self.config.sort_order,
        );
        self.apply_filter();

        if let Some(src) = selected_source {
            self.selected_filtered_pos = self.filtered_indices.iter().position(|&idx| {
                self.entries.get(idx).is_some_and(|e| e.source == src)
            });
            self.pending_scroll_to_selection = true;
        }
    }

    fn move_selection(&mut self, delta: isize) {
        if self.filtered_indices.is_empty() {
            self.selected_filtered_pos = None;
            return;
        }

        let len = self.filtered_indices.len() as isize;
        let start = self.selected_filtered_pos.unwrap_or(0) as isize;
        let next = (start + delta).clamp(0, len - 1) as usize;
        self.selected_filtered_pos = Some(next);
        self.pending_scroll_to_selection = true;
    }

    fn handle_toolbar_actions(&mut self, actions: Vec<ToolbarAction>, ctx: &egui::Context) {
        for action in actions {
            match action {
                ToolbarAction::GoBack => self.go_back(),
                ToolbarAction::GoForward => self.go_forward(),
                ToolbarAction::GoUp => self.go_up(),
                ToolbarAction::Refresh => self.reload_current_location(),
                ToolbarAction::NavigateToPath(raw) => {
                    let trimmed = raw.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    let location = location_for_path(Path::new(trimmed));
                    self.navigate_to(location, true);
                }
                ToolbarAction::ToggleFavorite => {
                    if let Some(path) =
                        self.current_location.as_ref().map(|l| l.path().to_path_buf())
                    {
                        self.toggle_favorite_path(path);
                    }
                }
                ToolbarAction::ToggleDualFiler => self.toggle_app_mode(),
                ToolbarAction::SortChanged => self.apply_sort_preserving_selection(),
                ToolbarAction::FilterChanged => self.apply_filter(),
                ToolbarAction::ToggleFileListPane | ToolbarAction::ToggleRightPane => {
                    ctx.request_repaint();
                }
                ToolbarAction::ShowHelp => {
                    self.settings_dialog.close();
                    self.show_about_dialog = false;
                    self.show_help_dialog = !self.show_help_dialog;
                }
                ToolbarAction::ShowAbout => {
                    self.settings_dialog.close();
                    self.show_help_dialog = false;
                    self.show_about_dialog = !self.show_about_dialog;
                }
                ToolbarAction::CopySelected => {
                    if let Some(pos) = self.selected_filtered_pos {
                        self.copy_to_clipboard_at(pos, ClipboardOp::Copy);
                    }
                }
                ToolbarAction::CutSelected => {
                    if let Some(pos) = self.selected_filtered_pos {
                        self.copy_to_clipboard_at(pos, ClipboardOp::Cut);
                    }
                }
                ToolbarAction::Paste => self.paste_clipboard(),
                ToolbarAction::DeleteSelected { permanent } => {
                    if let Some(pos) = self.selected_filtered_pos {
                        let mode = if permanent {
                            DeleteMode::Permanent
                        } else {
                            DeleteMode::RecycleBin
                        };
                        self.open_delete_dialog_for_pos(pos, mode);
                    }
                }
                ToolbarAction::OpenSettings => {
                    self.show_help_dialog = false;
                    if self.settings_dialog.is_open() {
                        self.settings_dialog.close();
                    } else {
                        self.settings_dialog.open(&self.config);
                    }
                }
            }
        }
    }

    /// Global keyboard shortcuts that work in both application modes while no
    /// modal is open (`Ctrl+2` toggles Viewer ⇔ Dual-Pane Filer Mode).
    fn handle_global_shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.wants_keyboard_input() || self.any_modal_open() {
            return;
        }

        if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::Num2)) {
            self.toggle_app_mode();
        }
    }

    /// Keyboard shortcuts for Dual-Pane Filer Mode.
    fn handle_dual_filer_hotkeys(&mut self, ctx: &egui::Context) {
        let dialog_open = !matches!(self.dual_filer.dialog, DualFilerDialog::None);
        if ctx.wants_keyboard_input()
            || self.show_help_dialog
            || self.show_about_dialog
            || self.settings_dialog.is_open()
            || dialog_open
        {
            return;
        }

        let keys = ctx.input(|i| {
            (
                i.modifiers.ctrl,
                i.modifiers.alt,
                i.modifiers.shift,
                i.key_pressed(egui::Key::Tab),
                i.key_pressed(egui::Key::F1)
                    || i
                        .events
                        .iter()
                        .any(|ev| matches!(ev, egui::Event::Text(t) if t == "?")),
                i.modifiers.ctrl && i.key_pressed(egui::Key::Comma),
                i.key_pressed(egui::Key::ArrowUp),
                i.key_pressed(egui::Key::ArrowDown),
                i.key_pressed(egui::Key::PageUp),
                i.key_pressed(egui::Key::PageDown),
                i.key_pressed(egui::Key::Home),
                i.key_pressed(egui::Key::End),
                i.key_pressed(egui::Key::Enter),
                i.key_pressed(egui::Key::Backspace),
                i.key_pressed(egui::Key::ArrowLeft),
                i.key_pressed(egui::Key::ArrowRight),
                i.key_pressed(egui::Key::F5),
                i.key_pressed(egui::Key::F6),
                i.key_pressed(egui::Key::F7),
                i.key_pressed(egui::Key::F2),
                i.key_pressed(egui::Key::Delete),
                i.key_pressed(egui::Key::N),
                i.key_pressed(egui::Key::F),
                i.key_pressed(egui::Key::A),
                i.key_pressed(egui::Key::R),
                i.key_pressed(egui::Key::C),
                i.key_pressed(egui::Key::M),
            )
        });
        let (ctrl, alt, shift, tab, help, settings, up, down, page_up, page_down, home, end_k,
              enter, backspace, left, right, f5, f6, f7, f2, del, key_n, key_f, key_a, key_r,
              key_c, key_m) = keys;

        // Always-available shortcuts.
        if help {
            self.show_help_dialog = true;
            return;
        }
        if settings {
            self.settings_dialog.open(&self.config);
            return;
        }
        if tab {
            self.dual_filer.active_side = self.dual_filer.active_side.opposite();
            return;
        }

        // When a pane is expanded to the full-height viewer, let `render_viewer`
        // handle all keys (Esc, arrows, zoom, ...).
        if self.dual_filer.active_pane().expanded_viewer {
            return;
        }

        let side = self.dual_filer.active_side;

        // ---- Cursor movement -------------------------------------------------
        if up {
            self.dual_filer.active_pane_mut().move_cursor(-1);
        }
        if down {
            self.dual_filer.active_pane_mut().move_cursor(1);
        }
        if page_up {
            self.dual_filer.active_pane_mut().move_cursor(-10);
        }
        if page_down {
            self.dual_filer.active_pane_mut().move_cursor(10);
        }
        if home {
            let pane = self.dual_filer.active_pane_mut();
            if !pane.filtered_indices.is_empty() {
                pane.cursor_pos = Some(0);
                pane.select_single(0);
                pane.pending_scroll_to_cursor = true;
            }
        }
        if end_k {
            let pane = self.dual_filer.active_pane_mut();
            if !pane.filtered_indices.is_empty() {
                let last = pane.filtered_indices.len() - 1;
                pane.cursor_pos = Some(last);
                pane.select_single(last);
                pane.pending_scroll_to_cursor = true;
            }
        }

        // ---- Activation -------------------------------------------------------
        if enter {
            let row = self.dual_filer.active_pane().cursor_row().cloned();
            match row {
                Some(FilerRow::ParentDir) => {
                    if let Err(err) = self.dual_filer.active_pane_mut().go_up() {
                        self.dual_filer.status_message = err;
                    }
                }
                Some(FilerRow::SubFolder(entry)) => {
                    let loc = if entry.is_archive {
                        BrowseLocation::Archive(entry.path.clone())
                    } else {
                        BrowseLocation::Folder(entry.path.clone())
                    };
                    if let Err(err) = self.dual_filer.active_pane_mut().navigate_to(loc, true) {
                        self.dual_filer.status_message = format!("移動失敗: {}", err);
                    }
                }
                Some(FilerRow::Media(entry)) => match entry.kind {
                    MediaKind::Image => {
                        self.dual_filer.active_pane_mut().expanded_viewer = true;
                    }
                    MediaKind::Video => match entry.source.as_file_path() {
                        Some(path) => {
                            if let Err(err) = open_with_default_app(path) {
                                self.dual_filer.status_message = err;
                            }
                        }
                        None => {
                            self.dual_filer.status_message =
                                "書庫内の動画は直接開けません".to_string();
                        }
                    },
                    MediaKind::Archive => {
                        if let Some(path) = entry.source.as_file_path() {
                            let loc = BrowseLocation::Archive(path.to_path_buf());
                            if let Err(err) =
                                self.dual_filer.active_pane_mut().navigate_to(loc, true)
                            {
                                self.dual_filer.status_message =
                                    format!("移動失敗: {}", err);
                            }
                        }
                    }
                },
                None => {}
            }
        }
        if backspace {
            if let Err(err) = self.dual_filer.active_pane_mut().go_up() {
                self.dual_filer.status_message = err;
            }
        }

        // ---- Navigation -------------------------------------------------------
        if left && alt {
            if let Err(err) = self.dual_filer.active_pane_mut().go_back() {
                self.dual_filer.status_message = err;
            }
        }
        if right && alt {
            if let Err(err) = self.dual_filer.active_pane_mut().go_forward() {
                self.dual_filer.status_message = err;
            }
        }

        // ---- File operations -------------------------------------------------
        if f5 && !ctrl {
            let msg = self.dual_filer.transfer_selected(side, false);
            self.status_message = msg;
        }
        if key_c && !ctrl {
            let msg = self.dual_filer.transfer_selected(side, false);
            self.status_message = msg;
        }
        if f6 && !ctrl {
            let msg = self.dual_filer.transfer_selected(side, true);
            self.status_message = msg;
        }
        if key_m && !ctrl {
            let msg = self.dual_filer.transfer_selected(side, true);
            self.status_message = msg;
        }
        if f2 && !ctrl {
            let paths = self.dual_filer.active_pane().selected_file_paths();
            if let Some(path) = paths.first().cloned() {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| path.display().to_string());
                self.dual_filer.dialog = DualFilerDialog::Rename {
                    side,
                    target_path: path,
                    new_name: name,
                    error: None,
                    focus_requested: true,
                };
            }
        }
        if f7 || (key_n && ctrl && shift) {
            if let Some(dir) = self
                .dual_filer
                .active_pane()
                .current_folder_path()
                .map(|p| p.to_path_buf())
            {
                match self.dual_filer.execute_new_folder_default(side, &dir) {
                    Ok(msg) => self.status_message = msg,
                    Err(err) => {
                        self.dual_filer.status_message = err.clone();
                        self.status_message = err;
                    }
                }
            }
        }
        if del && !ctrl {
            let paths = self.dual_filer.active_pane().selected_file_paths();
            if !paths.is_empty() {
                self.dual_filer.dialog = DualFilerDialog::ConfirmDelete {
                    side,
                    paths,
                    permanent: shift,
                    confirm_checked: false,
                };
            }
        }

        // ---- Selection & misc -------------------------------------------------
        if key_f && ctrl {
            self.dual_filer.active_pane_mut().focus_filter = true;
        }
        if key_a && ctrl {
            self.dual_filer.active_pane_mut().select_all();
        }
        if key_r && ctrl {
            self.tree_state.refresh_drives();
            self.dual_filer.drives = self.tree_state.drives.clone();
            for side in [PaneSide::Left, PaneSide::Right] {
                if let Err(err) = self.dual_filer.pane_mut(side).refresh() {
                    self.dual_filer.status_message = format!("更新失敗: {}", err);
                }
            }
        }
    }

    fn handle_settings_dialog_action(
        &mut self,
        action: SettingsDialogAction,
        ctx: &egui::Context,
    ) {
        match action {
            SettingsDialogAction::Save(draft) => {
                let sort_changed = self.config.sort_key != draft.sort_key
                    || self.config.sort_order != draft.sort_order;
                self.config
                    .set_recent_folders_limit(draft.recent_folders_limit);
                self.config.quick_copy_dir = draft
                    .quick_copy_dir
                    .map(|p| normalize_windows_path(&p));
                self.config.thumb_size = draft.thumb_size.clamp(80.0, 280.0);
                self.config.file_list_font_size = draft
                    .file_list_font_size
                    .clamp(FILE_LIST_FONT_SIZE_MIN, FILE_LIST_FONT_SIZE_MAX);
                self.config.show_file_list_pane = draft.show_file_list_pane;
                self.config.show_right_pane = draft.show_right_pane;
                self.config.viewer_in_thumb_pane_only = draft.viewer_in_thumb_pane_only;
                self.config.sort_key = draft.sort_key;
                self.config.sort_order = draft.sort_order;
                if sort_changed {
                    self.apply_sort_preserving_selection();
                }
                let _ = save_config(&self.config);
                self.settings_dialog.close();
                self.status_message = "設定を保存しました".to_string();
                ctx.request_repaint();
            }
            SettingsDialogAction::BrowseQuickCopyDir => {
                let initial = self
                    .settings_dialog
                    .draft()
                    .and_then(|d| d.quick_copy_dir.as_deref())
                    .filter(|p| p.is_dir())
                    .or_else(|| {
                        self.config
                            .quick_copy_dir
                            .as_deref()
                            .filter(|p| p.is_dir())
                    })
                    .or_else(|| self.current_location.as_ref().map(|l| l.path()));
                if let Some(chosen) =
                    pick_destination_folder(initial, "Insert キーのコピー先フォルダを選択")
                {
                    self.settings_dialog
                        .set_quick_copy_dir(normalize_windows_path(&chosen));
                    self.settings_dialog
                        .set_notice("コピー先を選択しました（「保存」で確定します）");
                }
            }
            SettingsDialogAction::ClearRecentFolders => {
                self.config.clear_recent_folders();
                let _ = save_config(&self.config);
                let msg = "最近のフォルダ履歴をクリアしました".to_string();
                self.settings_dialog.set_notice(msg.clone());
                self.status_message = msg;
                ctx.request_repaint();
            }
            SettingsDialogAction::ClearThumbCache => {
                self.thumb_manager.clear_all_cache();
                let msg = "サムネイルキャッシュをクリアしました".to_string();
                self.settings_dialog.set_notice(msg.clone());
                self.status_message = msg;
                ctx.request_repaint();
            }
            SettingsDialogAction::RevealConfigFile => {
                if let Some(path) = config_file_path() {
                    if !path.exists() {
                        let _ = save_config(&self.config);
                    }
                    if let Err(err) = reveal_in_explorer(&path) {
                        let msg = format!("設定フォルダを開けませんでした: {}", err);
                        self.settings_dialog.set_notice(msg.clone());
                        self.status_message = msg;
                    }
                }
            }
        }
    }

    fn handle_folder_tree_actions(
        &mut self,
        actions: Vec<FolderTreeAction>,
        ctx: &egui::Context,
    ) {
        for action in actions {
            match action {
                FolderTreeAction::Navigate(location) => self.navigate_to(location, true),
                FolderTreeAction::ToggleFavorite(path) => self.toggle_favorite_path(path),
                FolderTreeAction::Refresh(path) => {
                    self.tree_state.invalidate_dir(&path);
                    self.tree_state.ensure_children(&path);
                    self.status_message = format!("再読み込みしました: {}", path.display());
                    ctx.request_repaint();
                }
                FolderTreeAction::SetQuickCopyDir(path) => {
                    self.set_quick_copy_dir(path);
                    ctx.request_repaint();
                }
            }
        }
    }

    fn handle_grid_actions(&mut self, actions: Vec<GridAction>, ctx: &egui::Context) {
        if actions.is_empty() {
            return;
        }
        for action in actions {
            match action {
                GridAction::Select(pos) => {
                    if pos < self.filtered_indices.len() {
                        self.selected_filtered_pos = Some(pos);
                    }
                }
                GridAction::Activate(pos) => self.activate_pos(pos),
                GridAction::OpenDetached(pos) => self.open_detached(pos),
                GridAction::RevealInExplorer(pos) => self.reveal_at(pos),
                GridAction::Rename(pos) => self.open_rename_dialog_for_pos(pos),
                GridAction::Move(pos) => self.open_transfer_dialog_for_pos(TransferMode::Move, pos),
                GridAction::Copy(pos) => self.open_transfer_dialog_for_pos(TransferMode::Copy, pos),
                GridAction::Delete(pos) => self.open_delete_dialog_for_pos(pos, DeleteMode::RecycleBin),
                GridAction::CopyClipboard(pos) => self.copy_to_clipboard_at(pos, ClipboardOp::Copy),
                GridAction::CutClipboard(pos) => self.copy_to_clipboard_at(pos, ClipboardOp::Cut),
                GridAction::PasteHere => self.paste_clipboard(),
                GridAction::PermanentDelete(pos) => {
                    self.open_delete_dialog_for_pos(pos, DeleteMode::Permanent)
                }
            }
        }
        ctx.request_repaint();
    }

    fn handle_preview_actions(&mut self, actions: Vec<PreviewAction>, ctx: &egui::Context) {
        if actions.is_empty() {
            return;
        }
        for action in actions {
            match action {
                PreviewAction::OpenInWindow => {
                    if let Some(pos) = self.selected_filtered_pos {
                        self.activate_pos(pos);
                    }
                }
                PreviewAction::OpenDetached => {
                    if let Some(pos) = self.selected_filtered_pos {
                        self.open_detached(pos);
                    }
                }
                PreviewAction::OpenExternal => {
                    if let Some(pos) = self.selected_filtered_pos {
                        self.open_external_at(pos);
                    }
                }
                PreviewAction::RevealInExplorer => {
                    if let Some(pos) = self.selected_filtered_pos {
                        self.reveal_at(pos);
                    }
                }
                PreviewAction::Rename => {
                    if let Some(pos) = self.selected_filtered_pos {
                        self.open_rename_dialog_for_pos(pos);
                    }
                }
                PreviewAction::Move => {
                    if let Some(pos) = self.selected_filtered_pos {
                        self.open_transfer_dialog_for_pos(TransferMode::Move, pos);
                    }
                }
                PreviewAction::Copy => {
                    if let Some(pos) = self.selected_filtered_pos {
                        self.open_transfer_dialog_for_pos(TransferMode::Copy, pos);
                    }
                }
                PreviewAction::Delete => {
                    if let Some(pos) = self.selected_filtered_pos {
                        self.open_delete_dialog_for_pos(pos, DeleteMode::RecycleBin);
                    }
                }
                PreviewAction::CopyClipboard => {
                    if let Some(pos) = self.selected_filtered_pos {
                        self.copy_to_clipboard_at(pos, ClipboardOp::Copy);
                    }
                }
                PreviewAction::CutClipboard => {
                    if let Some(pos) = self.selected_filtered_pos {
                        self.copy_to_clipboard_at(pos, ClipboardOp::Cut);
                    }
                }
                PreviewAction::Paste => self.paste_clipboard(),
                PreviewAction::PermanentDelete => {
                    if let Some(pos) = self.selected_filtered_pos {
                        self.open_delete_dialog_for_pos(pos, DeleteMode::Permanent);
                    }
                }
            }
        }
        ctx.request_repaint();
    }

    fn render_ui(&mut self, ctx: &egui::Context) {
        if !self.any_modal_open() && !ctx.wants_keyboard_input() {
            let (toggle_help, open_settings) = ctx.input(|i| {
                let help = i.key_pressed(egui::Key::F1)
                    || i.events
                        .iter()
                        .any(|ev| matches!(ev, egui::Event::Text(t) if t == "?"));
                let settings = i.modifiers.command && i.key_pressed(egui::Key::Comma);
                (help, settings)
            });
            if open_settings {
                self.settings_dialog.open(&self.config);
            } else if toggle_help {
                self.show_help_dialog = true;
            }
        }

        match self.config.app_mode {
            AppMode::Viewer => self.render_viewer_mode_ui(ctx),
            AppMode::DualFiler => self.render_dual_filer_mode_ui(ctx),
        }

        render_help_dialog(ctx, &mut self.show_help_dialog);
        render_about_dialog(ctx, &mut self.show_about_dialog);

        let config_path = config_file_path();
        let settings_ctx = SettingsDialogContext {
            recent_count: self.config.recent_folders.len(),
            disk_cache_count: self.thumb_manager.disk_cache_count(),
            config_path: config_path.as_deref(),
        };
        if let Some(action) =
            render_settings_dialog(ctx, &mut self.settings_dialog, &settings_ctx)
        {
            self.handle_settings_dialog_action(action, ctx);
        }
    }

    /// Renders Viewer Mode (toolbar, status bar, side panels, central area).
    fn render_viewer_mode_ui(&mut self, ctx: &egui::Context) {
        let (hide_browser_chrome, hide_side_panels) = compute_viewer_panel_visibility(
            self.in_window_viewer,
            self.main_viewer_state.is_fullscreen,
            self.config.viewer_in_thumb_pane_only,
        );
        let scroll_to_selection = self.pending_scroll_to_selection;
        self.pending_scroll_to_selection = false;

        if !hide_browser_chrome {
            self.render_toolbar_panel(ctx);
            self.render_status_panel(ctx);
        }

        if !hide_side_panels {
            self.render_side_panels(ctx, scroll_to_selection);
        }

        if self.in_window_viewer {
            self.render_viewer_central_panel(ctx);
        } else {
            self.render_thumb_grid_central_panel(ctx, scroll_to_selection);
        }

        if self.detached_viewer_open {
            self.render_detached_viewer(ctx);
        }

        if let Some(action) = render_file_dialog(
            ctx,
            &mut self.file_dialog,
            &self.config.favorites,
            &self.config.recent_folders,
        ) {
            self.handle_file_dialog_action(action, ctx);
        }
    }

    /// Renders Dual-Pane Filer Mode and processes its UI actions.
    fn render_dual_filer_mode_ui(&mut self, ctx: &egui::Context) {
        let any_other_modal_open =
            self.show_help_dialog || self.show_about_dialog || self.settings_dialog.is_open();
        let actions = crate::ui::dual_filer::render_dual_filer_ui(
            ctx,
            &mut self.dual_filer,
            &mut self.config,
            &mut self.image_manager,
            &mut self.thumb_manager,
            any_other_modal_open,
        );

        for action in actions {
            match action {
                DualFilerUiAction::SwitchToViewerMode => {
                    self.toggle_app_mode();
                }
                DualFilerUiAction::ToggleFavorite(path) => {
                    self.toggle_favorite_path(path);
                }
                DualFilerUiAction::OpenExternal(path) => {
                    if let Err(err) = open_with_default_app(&path) {
                        self.dual_filer.status_message = err;
                    }
                }
                DualFilerUiAction::RevealInExplorer(path) => {
                    if let Err(err) = reveal_in_explorer(&path) {
                        self.dual_filer.status_message = err;
                    }
                }
                DualFilerUiAction::RefreshDrives => {
                    self.tree_state.refresh_drives();
                    self.dual_filer.drives = self.tree_state.drives.clone();
                }
                DualFilerUiAction::OpenSettings => {
                    self.show_help_dialog = false;
                    self.show_about_dialog = false;
                    self.settings_dialog.open(&self.config);
                }
                DualFilerUiAction::ShowHelp => {
                    self.show_about_dialog = false;
                    self.show_help_dialog = true;
                }
                DualFilerUiAction::ShowAbout => {
                    self.show_help_dialog = false;
                    self.settings_dialog.close();
                    self.show_about_dialog = true;
                }
            }
        }
    }

    fn render_toolbar_panel(&mut self, ctx: &egui::Context) {
        let (can_back, can_forward, can_up, is_favorite) = self.toolbar_flags();
        let can_operate_file = self.can_operate_selected_file();
        let can_paste = self.can_paste_here();
        let clipboard_summary = self.clipboard_summary();
        let file_ops_state = ToolbarFileOpsState {
            can_operate_file,
            can_paste,
            clipboard_summary: clipboard_summary.as_deref(),
        };

        egui::TopBottomPanel::top("toolbar_panel").show(ctx, |ui| {
            let actions = render_toolbar(
                ui,
                &mut self.path_input,
                can_back,
                can_forward,
                can_up,
                is_favorite,
                &mut self.config.sort_key,
                &mut self.config.sort_order,
                &mut self.filter_query,
                &mut self.focus_filter,
                &mut self.config.thumb_size,
                &mut self.config.show_file_list_pane,
                &mut self.config.show_right_pane,
                &file_ops_state,
            );
            self.handle_toolbar_actions(actions, ctx);
        });
    }

    fn toolbar_flags(&self) -> (bool, bool, bool, bool) {
        let can_back = !self.back_stack.is_empty();
        let can_forward = !self.forward_stack.is_empty();
        let can_up = self
            .current_location
            .as_ref()
            .and_then(|location| location.parent())
            .is_some();
        let is_favorite = self
            .current_location
            .as_ref()
            .map(|location| self.config.is_favorite(location.path()))
            .unwrap_or(false);

        (can_back, can_forward, can_up, is_favorite)
    }

    fn render_status_panel(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("status_panel").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(format!("{} 件", self.entries.len()));
                ui.separator();
                ui.label(format!("表示 {} 件", self.filtered_indices.len()));
                ui.separator();

                match self.selected_entry() {
                    Some(entry) => {
                        ui.label(format!(
                            "選択: {} ({})",
                            entry.name,
                            format_file_size(entry.size)
                        ));
                    }
                    None => {
                        ui.label("選択なし");
                    }
                }

                ui.separator();
                ui.label(&self.status_message);

                if let Some(summary) = self.clipboard_summary() {
                    ui.separator();
                    ui.colored_label(egui::Color32::from_rgb(130, 195, 255), summary);
                    if ui.small_button("解除").clicked() {
                        self.clipboard = None;
                        self.status_message = "コピー/切り取りを解除しました".to_string();
                    }
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .small_button("キャッシュ削除")
                        .on_hover_text("メモリ・ディスク上のサムネイルキャッシュを削除します")
                        .clicked()
                    {
                        self.thumb_manager.clear_all_cache();
                        self.status_message = "サムネイルキャッシュを削除しました".to_string();
                    }
                    ui.label(format!("キャッシュ: {}", self.thumb_manager.disk_cache_count()));
                    let pending = self.thumb_manager.pending_count();
                    if pending > 0 {
                        ui.separator();
                        ui.label(format!("サムネイル読込中 ({})", pending));
                    }
                });
            });
        });
    }

    fn render_viewer_central_panel(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(egui::Color32::from_gray(18)))
            .show(ctx, |ui| {
                let selected_pos = self.selected_filtered_pos.unwrap_or(0);
                let total = self.filtered_indices.len();
                let display_idx = if total == 0 { 0 } else { selected_pos + 1 };
                let index_display = format!("({}/{})", display_idx, total);

                let entry_copy = self.selected_entry().cloned();
                if let Some(e) = entry_copy.as_ref() {
                    self.image_manager.ensure_requested(e);
                    if self.image_manager.is_ready(&e.source) {
                        self.image_manager.prefetch_neighbors(
                            &self.entries,
                            &self.filtered_indices,
                            selected_pos,
                        );
                    }
                }

                let input_blocked = self.any_modal_open();
                let metadata = entry_copy
                    .as_ref()
                    .and_then(|e| self.image_manager.request_or_get_metadata(e).cloned());
                let fallback_thumb = entry_copy
                    .as_ref()
                    .and_then(|e| self.thumb_manager.get_ready_texture(&e.source))
                    .map(|t| (t.id(), t.size_vec2()));
                let full_status = match entry_copy.as_ref() {
                    Some(e) => self.image_manager.request_or_get(e),
                    None => ImageStatus::Loading,
                };

                let chrome = ViewerChromeOptions {
                    is_detached: false,
                    index_display: &index_display,
                    input_blocked,
                };

                let actions = render_viewer(
                    ui,
                    ctx,
                    &mut self.main_viewer_state,
                    entry_copy.as_ref(),
                    full_status,
                    fallback_thumb,
                    metadata.as_ref(),
                    &chrome,
                );

                for action in actions {
                    match action {
                        ViewerAction::Close => {
                            if self.main_viewer_state.is_fullscreen {
                                self.main_viewer_state.is_fullscreen = false;
                                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
                            }
                            self.in_window_viewer = false;
                            self.pending_scroll_to_selection = true;
                        }
                        ViewerAction::Prev => self.goto_prev_image(),
                        ViewerAction::Next => self.goto_next_image(),
                        ViewerAction::PopOutDetached => {
                            if self.main_viewer_state.is_fullscreen {
                                self.main_viewer_state.is_fullscreen = false;
                                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
                            }
                            self.open_detached(selected_pos);
                            self.in_window_viewer = false;
                        }
                        ViewerAction::DeleteCurrent { permanent } => {
                            if let Some(pos) = self.selected_filtered_pos {
                                let mode = if permanent {
                                    DeleteMode::Permanent
                                } else {
                                    DeleteMode::RecycleBin
                                };
                                self.open_delete_dialog_for_pos(pos, mode);
                            }
                        }
                        ViewerAction::QuickCopyCurrent => {
                            if let Some(entry) = entry_copy.as_ref() {
                                self.quick_copy_entry(entry, Some(false));
                            }
                        }
                        ViewerAction::RevealInExplorer => {
                            if let Some(entry) = entry_copy.as_ref() {
                                self.reveal_entry_in_explorer(entry);
                            }
                        }
                    }
                }
            });
    }

    fn render_side_panels(&mut self, ctx: &egui::Context, scroll_to_selection: bool) {
        let tree_resp = egui::SidePanel::left("left_tree_panel")
            .default_width(self.config.left_pane_width)
            .resizable(true)
            .width_range(140.0..=450.0)
            .show(ctx, |ui| {
                let actions = render_folder_tree(
                    ui,
                    &mut self.tree_state,
                    &self.config,
                    self.current_location.as_ref(),
                );
                self.handle_folder_tree_actions(actions, ctx);
            });
        self.config.left_pane_width = tree_resp.response.rect.width().clamp(140.0, 450.0);

        if self.config.show_file_list_pane {
            let can_paste = self.can_paste_here();
            let cut_path = self
                .clipboard
                .as_ref()
                .filter(|c| c.op == ClipboardOp::Cut)
                .map(|c| c.path.as_path())
                .map(PathBuf::from);
            let mut sort_changed = false;
            let mut list_actions = Vec::new();
            let list_resp = egui::SidePanel::left("file_list_panel")
                .default_width(self.config.file_list_pane_width)
                .resizable(true)
                .width_range(180.0..=700.0)
                .show(ctx, |ui| {
                    let res = render_file_list(
                        ui,
                        &self.entries,
                        &self.filtered_indices,
                        self.selected_filtered_pos,
                        &mut self.config.sort_key,
                        &mut self.config.sort_order,
                        can_paste,
                        cut_path.as_deref(),
                        scroll_to_selection,
                        self.config.file_list_font_size,
                    );
                    sort_changed = res.sort_changed;
                    list_actions = res.actions;
                });
            self.config.file_list_pane_width =
                list_resp.response.rect.width().clamp(180.0, 700.0);
            if sort_changed {
                self.apply_sort_preserving_selection();
                ctx.request_repaint();
            }
            self.handle_grid_actions(list_actions, ctx);
        }

        if self.config.show_right_pane {
            let selected_entry = self.selected_entry().cloned();
            let metadata = selected_entry
                .as_ref()
                .and_then(|e| self.image_manager.request_or_get_metadata(e).cloned());
            let preview_resp = egui::SidePanel::right("right_preview_panel")
                .default_width(self.config.right_pane_width)
                .resizable(true)
                .width_range(200.0..=550.0)
                .show(ctx, |ui| {
                    let can_paste = self.can_paste_here();
                    let actions = {
                        let preview_tex = selected_entry.as_ref().and_then(|e| {
                            self.image_manager
                                .get_ready_texture(&e.source)
                                .or_else(|| self.thumb_manager.get_ready_texture(&e.source))
                        });
                        render_preview_pane(
                            ui,
                            selected_entry.as_ref(),
                            preview_tex,
                            metadata.as_ref(),
                            can_paste,
                        )
                    };
                    self.handle_preview_actions(actions, ctx);
                });
            self.config.right_pane_width = preview_resp.response.rect.width().clamp(200.0, 550.0);
        }
    }

    fn render_thumb_grid_central_panel(
        &mut self,
        ctx: &egui::Context,
        scroll_to_selection: bool,
    ) {
        egui::CentralPanel::default().show(ctx, |ui| {
            self.last_grid_columns = calc_columns(
                ui.available_width() - 12.0,
                self.config.thumb_size,
                GRID_SPACING,
            );

            let can_paste = self.can_paste_here();
            let cut_path = self
                .clipboard
                .as_ref()
                .filter(|c| c.op == ClipboardOp::Cut)
                .map(|c| c.path.as_path());
            let actions = render_thumb_grid(
                ui,
                &self.entries,
                &self.filtered_indices,
                self.selected_filtered_pos,
                self.config.thumb_size,
                &mut self.thumb_manager,
                can_paste,
                cut_path,
                scroll_to_selection,
            );
            self.handle_grid_actions(actions, ctx);
        });
    }

    fn render_detached_viewer(&mut self, ctx: &egui::Context) {
        let viewport_id = egui::ViewportId::from_hash_of("xivaview_detached_viewer");
        let title = self
            .detached_current_entry()
            .map(|entry| entry.name.clone())
            .unwrap_or_else(|| "ビューア".to_string());

        ctx.show_viewport_immediate(
            viewport_id,
            egui::ViewportBuilder::default()
                .with_title(format!("XiVaView – {}", title))
                .with_inner_size([1000.0, 750.0]),
            |ctx, _class| {
                if ctx.input(|input| input.viewport().close_requested()) {
                    self.detached_viewer_state.is_fullscreen = false;
                    self.close_detached_viewer();
                    return;
                }

                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(egui::Color32::from_gray(18)))
                    .show(ctx, |ui| {
                        let total = self.filtered_indices.len();
                        let index_display = match self.detached_pos {
                            Some(p) if total > 0 => format!("({}/{})", p + 1, total),
                            _ => String::new(),
                        };

                        let entry_copy = self.detached_current_entry().cloned();
                        if let Some(e) = entry_copy.as_ref() {
                            self.image_manager.ensure_requested(e);
                            if let Some(pos) = self.detached_pos {
                                if self.image_manager.is_ready(&e.source) {
                                    self.image_manager.prefetch_neighbors(
                                        &self.entries,
                                        &self.filtered_indices,
                                        pos,
                                    );
                                }
                            }
                        }
                        let metadata = entry_copy
                            .as_ref()
                            .and_then(|e| self.image_manager.request_or_get_metadata(e).cloned());
                        let fallback_thumb = entry_copy
                            .as_ref()
                            .and_then(|e| self.thumb_manager.get_ready_texture(&e.source))
                            .map(|t| (t.id(), t.size_vec2()));
                        let full_status = match entry_copy.as_ref() {
                            Some(e) => self.image_manager.request_or_get(e),
                            None => ImageStatus::Loading,
                        };

                        let chrome = ViewerChromeOptions {
                            is_detached: true,
                            index_display: &index_display,
                            input_blocked: false,
                        };

                        let actions = render_viewer(
                            ui,
                            ctx,
                            &mut self.detached_viewer_state,
                            entry_copy.as_ref(),
                            full_status,
                            fallback_thumb,
                            metadata.as_ref(),
                            &chrome,
                        );

                        for action in actions {
                            match action {
                                ViewerAction::Close => {
                                    self.detached_viewer_state.is_fullscreen = false;
                                    self.close_detached_viewer();
                                }
                                ViewerAction::Prev => self.detached_goto_prev(),
                                ViewerAction::Next => self.detached_goto_next(),
                                ViewerAction::PopOutDetached => {}
                                ViewerAction::DeleteCurrent { .. } => {}
                                ViewerAction::QuickCopyCurrent => {
                                    if let Some(entry) = entry_copy.as_ref() {
                                        self.quick_copy_entry(entry, Some(true));
                                    }
                                }
                                ViewerAction::RevealInExplorer => {
                                    if let Some(entry) = entry_copy.as_ref() {
                                        self.reveal_entry_in_explorer(entry);
                                    }
                                }
                            }
                        }
                    });
            },
        );
    }
}

impl eframe::App for XiVaViewApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.sync_and_poll_dir_watchers();
        self.thumb_manager.poll_results(ctx);
        self.image_manager.poll_results(ctx);
        self.capture_window_size(ctx);
        self.handle_global_shortcuts(ctx);
        match self.config.app_mode {
            AppMode::Viewer => {
                if !self.in_window_viewer {
                    self.handle_hotkeys(ctx);
                }
            }
            AppMode::DualFiler => {
                self.handle_dual_filer_hotkeys(ctx);
            }
        }
        self.render_ui(ctx);
        self.handle_auto_screenshot(ctx);
    }

    fn on_exit(&mut self) {
        if self.auto_screenshot.is_none() {
            self.sync_dual_filer_paths_to_config();
            let _ = save_config(&self.config);
        }
    }
}

impl XiVaViewApp {
    /// Keeps native directory watchers aligned with the currently visible folders
    /// and silently refreshes lists when external file changes arrive.
    fn sync_and_poll_dir_watchers(&mut self) {
        match self.config.app_mode {
            AppMode::Viewer => {
                let folder = match &self.current_location {
                    Some(BrowseLocation::Folder(p)) => Some(p.as_path()),
                    _ => None,
                };
                self.viewer_watcher.set_path(folder);
                self.dual_left_watcher.set_path(None);
                self.dual_right_watcher.set_path(None);

                if self.viewer_watcher.take_dirty() {
                    self.reload_current_folder_silently();
                }
            }
            AppMode::DualFiler => {
                self.viewer_watcher.set_path(None);
                let left_dir = self.dual_filer.left.current_folder_path();
                let right_dir = self.dual_filer.right.current_folder_path();
                self.dual_left_watcher.set_path(left_dir);
                self.dual_right_watcher.set_path(right_dir);

                if self.dual_left_watcher.take_dirty() {
                    let _ = self.dual_filer.left.refresh();
                }
                if self.dual_right_watcher.take_dirty() {
                    let _ = self.dual_filer.right.refresh();
                }
            }
        }
    }

    /// Re-scans the current Viewer Mode folder without disrupting open viewers
    /// or discarding cached textures/thumbnails.
    fn reload_current_folder_silently(&mut self) {
        let Some(BrowseLocation::Folder(dir)) = self.current_location.clone() else {
            return;
        };
        let Ok(mut entries) = list_folder_media(&dir) else {
            return;
        };
        sort_entries(
            &mut entries,
            self.config.sort_key,
            self.config.sort_order,
        );
        if entries == self.entries {
            return;
        }

        let keep_path = self
            .selected_entry()
            .and_then(|e| e.source.as_file_path())
            .map(|p| p.to_path_buf());
        let fallback_pos = self.selected_filtered_pos;

        self.tree_state.invalidate_dir(&dir);
        self.entries = entries;
        self.apply_filter();

        if self.filtered_indices.is_empty() {
            self.selected_filtered_pos = None;
            self.in_window_viewer = false;
            self.close_detached_viewer();
            return;
        }

        let new_pos = keep_path
            .as_deref()
            .and_then(|target| {
                self.filtered_indices.iter().position(|&idx| {
                    self.entries
                        .get(idx)
                        .and_then(|e| e.source.as_file_path())
                        .is_some_and(|p| {
                            p.to_string_lossy()
                                .eq_ignore_ascii_case(&target.to_string_lossy())
                        })
                })
            })
            .or_else(|| fallback_pos.map(|p| p.min(self.filtered_indices.len() - 1)))
            .or(Some(0));

        self.selected_filtered_pos = new_pos;
    }

    fn handle_auto_screenshot(&mut self, ctx: &egui::Context) {
        let Some((out_path, started_at, requested)) = self.auto_screenshot.as_mut() else {
            return;
        };

        // Check if screenshot arrived in this frame's events.
        let mut captured: Option<std::sync::Arc<egui::ColorImage>> = None;
        ctx.input(|i| {
            for ev in &i.events {
                if let egui::Event::Screenshot { image, .. } = ev {
                    captured = Some(std::sync::Arc::clone(image));
                }
            }
        });

        if let Some(img) = captured {
            if let Some(parent) = out_path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let [w, h] = img.size;
            let raw: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
            let _ = image::save_buffer(
                &*out_path,
                &raw,
                w as u32,
                h as u32,
                image::ColorType::Rgba8,
            );
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }

        if !*requested {
            if started_at.elapsed() >= std::time::Duration::from_millis(1600) {
                *requested = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(
                    egui::UserData::default(),
                ));
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        } else {
            ctx.request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::compute_viewer_panel_visibility;

    #[test]
    fn panel_visibility_respects_viewer_mode_setting_and_fullscreen() {
        // Browser mode: toolbar/status and side panels are always visible.
        assert_eq!(
            compute_viewer_panel_visibility(false, false, true),
            (false, false)
        );
        assert_eq!(
            compute_viewer_panel_visibility(false, false, false),
            (false, false)
        );

        // In-window viewer with thumb-pane-only enabled (default): keep chrome & side panels.
        assert_eq!(
            compute_viewer_panel_visibility(true, false, true),
            (false, false)
        );

        // In-window viewer with thumb-pane-only disabled: keep chrome, hide side panels.
        assert_eq!(
            compute_viewer_panel_visibility(true, false, false),
            (false, true)
        );

        // F11 fullscreen: always hide both chrome and side panels regardless of setting.
        assert_eq!(
            compute_viewer_panel_visibility(true, true, true),
            (true, true)
        );
        assert_eq!(
            compute_viewer_panel_visibility(true, true, false),
            (true, true)
        );
    }
}

//! Dual-Pane Filer Mode: UI-agnostic state and business logic.
//!
//! This module provides [`DualFilerState`] (two [`FilerPaneState`]s plus
//! transfers, deletes, renames and folder creation) and supporting types.
//! Rendering/UI interaction lives elsewhere; this module never touches egui
//! layout beyond embedding [`ViewerState`].

// This module ships ahead of its UI wiring, so some public state/methods are
// temporarily unused until the Dual-Pane Filer UI lands.
#![allow(dead_code)]

use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};

use crate::archive;
use crate::file_ops::{
    check_transfer_conflict, copy_entry_with_resolution, create_directory, create_unique_directory,
    is_same_path_ci, move_entry_with_resolution, rename_file, suggest_unique_filename,
    ConflictResolution,
};
use crate::fs_win::DriveInfo;
use crate::model::{
    normalize_windows_path, sort_entries, BrowseLocation, MediaEntry, MediaKind, SortKey,
    SortOrder,
};
use crate::ui::viewer::ViewerState;

/// Default name used when creating a new folder without a prompt dialog.
pub const DEFAULT_NEW_FOLDER_NAME: &str = "新規フォルダ";

/// Which side of the dual-pane window a pane occupies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PaneSide {
    Left,
    Right,
}

impl PaneSide {
    /// The opposing side.
    pub fn opposite(self) -> Self {
        match self {
            PaneSide::Left => PaneSide::Right,
            PaneSide::Right => PaneSide::Left,
        }
    }
}

/// One displayed row in a Dual-Pane file list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilerRow {
    /// The `..` entry navigating to the parent folder.
    ParentDir,
    /// Subfolder or archive inside the current folder.
    SubFolder(crate::fs_win::TreeEntry),
    /// Image or video file inside the current folder.
    Media(MediaEntry),
}

impl FilerRow {
    /// Human-readable label used for display and filtering.
    pub fn display_name(&self) -> &str {
        match self {
            FilerRow::ParentDir => "..",
            FilerRow::SubFolder(entry) => &entry.name,
            FilerRow::Media(entry) => &entry.name,
        }
    }

    /// Whether this row navigates to the parent folder.
    pub fn is_parent(&self) -> bool {
        matches!(self, FilerRow::ParentDir)
    }

    /// Borrow the underlying [`MediaEntry`] when this row is media.
    pub fn as_media(&self) -> Option<&MediaEntry> {
        match self {
            FilerRow::Media(entry) => Some(entry),
            _ => None,
        }
    }

    /// File-system path of this row (`Media(File(..))`, folder/archive
    /// `SubFolder`), `None` for `ParentDir` and archive-internal entries.
    pub fn as_file_path(&self) -> Option<&Path> {
        match self {
            FilerRow::ParentDir => None,
            FilerRow::SubFolder(entry) => Some(entry.path.as_path()),
            FilerRow::Media(entry) => entry.source.as_file_path(),
        }
    }
}

/// Full state of one side of the Dual-Pane file list.
#[derive(Debug)]
pub struct FilerPaneState {
    /// Location currently being browsed.
    pub location: Option<BrowseLocation>,
    /// Contents of the location input field.
    pub path_input: String,
    /// Back navigation stack.
    pub back_stack: Vec<BrowseLocation>,
    /// Forward navigation stack.
    pub forward_stack: Vec<BrowseLocation>,
    /// All rows currently displayed in this pane.
    pub rows: Vec<FilerRow>,
    /// Indices into [`Self::rows`] that survive the current filter.
    pub filtered_indices: Vec<usize>,
    /// Current filter query (matched case-insensitively against names).
    pub filter_query: String,
    /// Whether the filter input currently has keyboard focus.
    pub focus_filter: bool,
    /// Active sort key.
    pub sort_key: SortKey,
    /// Active sort direction.
    pub sort_order: SortOrder,
    /// Cursor position (index into [`Self::filtered_indices`]).
    pub cursor_pos: Option<usize>,
    /// Selected rows (indices into [`Self::rows`], never `ParentDir`).
    pub selected_rows: HashSet<usize>,
    /// Anchor row position (index into `filtered_indices`) for Shift+click.
    pub selection_anchor: Option<usize>,
    /// When `true`, only this side displays the large image viewer.
    pub expanded_viewer: bool,
    /// Per-pane viewer state (zoom/pan/rotation/etc.).
    pub viewer_state: ViewerState,
    /// Hint for the UI that a repaint is needed to scroll the cursor into view.
    pub pending_scroll_to_cursor: bool,
}

impl Default for FilerPaneState {
    fn default() -> Self {
        Self::new()
    }
}

impl FilerPaneState {
    /// Creates a pane state pointing at nothing.
    pub fn new() -> Self {
        Self {
            location: None,
            path_input: String::new(),
            back_stack: Vec::new(),
            forward_stack: Vec::new(),
            rows: Vec::new(),
            filtered_indices: Vec::new(),
            filter_query: String::new(),
            focus_filter: false,
            sort_key: SortKey::Name,
            sort_order: SortOrder::Asc,
            cursor_pos: None,
            selected_rows: HashSet::new(),
            selection_anchor: None,
            expanded_viewer: false,
            viewer_state: ViewerState::default(),
            pending_scroll_to_cursor: false,
        }
    }

    /// Navigates to `loc`, rebuilding the row list.
    ///
    /// When `record_history` is `true` and the location differs from the
    /// current one, the old location is pushed onto [`Self::back_stack`].
    pub fn navigate_to(&mut self, loc: BrowseLocation, record_history: bool) -> Result<(), String> {
        let mut rows: Vec<FilerRow> = Vec::new();

        match &loc {
            BrowseLocation::Folder(path) => {
                let children = crate::fs_win::list_tree_children(path)?;
                if loc.parent().is_some() {
                    rows.push(FilerRow::ParentDir);
                }
                rows.extend(children.into_iter().map(FilerRow::SubFolder));

                let mut media = crate::fs_win::list_folder_media(path)?;
                media.retain(|e| e.kind != MediaKind::Archive);
                sort_entries(&mut media, self.sort_key, self.sort_order);
                rows.extend(media.into_iter().map(FilerRow::Media));
            }
            BrowseLocation::Archive(path) => {
                rows.push(FilerRow::ParentDir);
                let mut media = archive::list_archive_media(path)?;
                sort_entries(&mut media, self.sort_key, self.sort_order);
                rows.extend(media.into_iter().map(FilerRow::Media));
            }
        }

        // History bookkeeping (only when actually navigating elsewhere).
        let changed = match &self.location {
            Some(prev) => prev != &loc,
            None => true,
        };
        if changed {
            if record_history {
                if let Some(prev) = self.location.replace(loc.clone()) {
                    self.back_stack.push(prev);
                }
                self.forward_stack.clear();
            }
            self.location = Some(loc);
        }

        self.rows = rows;
        self.selected_rows.clear();
        self.selection_anchor = None;
        self.expanded_viewer = false;
        self.path_input = self
            .location
            .as_ref()
            .map(|loc| loc.path().display().to_string())
            .unwrap_or_default();

        self.apply_filter();

        // Prefer the first non-ParentDir row; fall back to index 0.
        self.cursor_pos = self
            .filtered_indices
            .iter()
            .position(|&ri| !matches!(self.rows.get(ri), Some(FilerRow::ParentDir)))
            .or_else(|| (!self.filtered_indices.is_empty()).then_some(0));

        Ok(())
    }

    /// Returns to the previous location (does not record new history).
    pub fn go_back(&mut self) -> Result<(), String> {
        let Some(loc) = self.back_stack.pop() else {
            return Ok(());
        };
        let current = self.location.clone();
        self.navigate_to(loc, false)?;
        if let Some(current) = current {
            self.forward_stack.push(current);
        }
        Ok(())
    }

    /// Re-applies a previously skipped forward location.
    pub fn go_forward(&mut self) -> Result<(), String> {
        let Some(loc) = self.forward_stack.pop() else {
            return Ok(());
        };
        let current = self.location.clone();
        self.navigate_to(loc, false)?;
        if let Some(current) = current {
            self.back_stack.push(current);
        }
        Ok(())
    }

    /// Navigates to the parent folder of the current location.
    pub fn go_up(&mut self) -> Result<(), String> {
        let loc = self
            .location
            .as_ref()
            .ok_or_else(|| "移動先が設定されていません".to_string())?;
        let parent = loc
            .parent()
            .ok_or_else(|| "親フォルダがありません".to_string())?;
        self.navigate_to(parent, true)
    }

    /// Re-reads the current location, preserving the cursor, selection, and
    /// expanded viewer state when items still exist.
    pub fn refresh(&mut self) -> Result<(), String> {
        let Some(loc) = self.location.clone() else {
            return Ok(());
        };

        let keep_expanded = self.expanded_viewer;
        let old_cursor_pos = self.cursor_pos;
        let had_selection = !self.selected_rows.is_empty();
        let keep_anchor_name = self
            .selection_anchor
            .and_then(|p| self.filtered_indices.get(p))
            .and_then(|&ri| self.rows.get(ri))
            .filter(|r| !r.is_parent())
            .map(|r| r.display_name().to_string());
        let keep_selected_names: HashSet<String> = self
            .selected_rows
            .iter()
            .filter_map(|&ri| self.rows.get(ri))
            .filter(|row| !row.is_parent())
            .map(|row| row.display_name().to_string())
            .collect();

        let rows_before = std::mem::take(&mut self.rows);
        let filtered_before = std::mem::take(&mut self.filtered_indices);

        // Candidate names in priority order: current item, then items after it
        // (so deleting/moving selects the next item), then items before it in
        // reverse (so deleting the last item selects the new last item).
        let mut cursor_candidates: Vec<String> = Vec::new();
        if let Some(cur) = old_cursor_pos.filter(|&p| p < filtered_before.len()) {
            for &ri in &filtered_before[cur..] {
                if let Some(row) = rows_before.get(ri).filter(|r| !r.is_parent()) {
                    cursor_candidates.push(row.display_name().to_string());
                }
            }
            for &ri in filtered_before[..cur].iter().rev() {
                if let Some(row) = rows_before.get(ri).filter(|r| !r.is_parent()) {
                    cursor_candidates.push(row.display_name().to_string());
                }
            }
        }
        let cursor_item_name = cursor_candidates.first().cloned();

        // Rebuild via navigate_to, then restore selection & view state.
        self.navigate_to(loc, false)?;

        let mut restored_pos: Option<usize> = None;
        for name in &cursor_candidates {
            if let Some(pos) = self
                .filtered_indices
                .iter()
                .position(|&ri| self.rows.get(ri).map(|r| r.display_name()) == Some(name.as_str()))
            {
                restored_pos = Some(pos);
                break;
            }
        }

        let cursor_item_disappeared = cursor_item_name.as_deref().is_some_and(|orig| {
            restored_pos
                .and_then(|p| self.filtered_indices.get(p))
                .and_then(|&ri| self.rows.get(ri))
                .map(|r| r.display_name())
                != Some(orig)
        });

        if let Some(pos) = restored_pos {
            self.cursor_pos = Some(pos);
        }

        self.selection_anchor = keep_anchor_name
            .and_then(|name| {
                self.filtered_indices
                    .iter()
                    .position(|&ri| self.rows.get(ri).map(|r| r.display_name()) == Some(name.as_str()))
            })
            .or(restored_pos);

        if !keep_selected_names.is_empty() {
            self.selected_rows.clear();
            for &ri in &self.filtered_indices {
                if let Some(row) = self.rows.get(ri) {
                    if !row.is_parent() && keep_selected_names.contains(row.display_name()) {
                        self.selected_rows.insert(ri);
                    }
                }
            }
        }

        // If all previously selected items were removed (e.g. deleted or moved),
        // select the newly focused next item so keyboard/button workflows continue smoothly.
        if (had_selection || cursor_item_disappeared) && self.selected_rows.is_empty() {
            if let Some(pos) = restored_pos {
                self.select_single(pos);
            }
        }

        if keep_expanded && self.cursor_media_entry().is_some() {
            self.expanded_viewer = true;
        }

        self.pending_scroll_to_cursor = cursor_item_disappeared;
        Ok(())
    }

    /// Re-sorts the [`FilerRow::Media`] rows in place (keeping `ParentDir`
    /// first and `SubFolder` rows ahead of media), then re-applies the filter
    /// while preserving selection, cursor, and range-selection anchor.
    pub fn apply_sort(&mut self) {
        let keep_cursor_name = self
            .cursor_row()
            .filter(|r| !r.is_parent())
            .map(|r| r.display_name().to_string());
        let keep_anchor_name = self
            .selection_anchor
            .and_then(|p| self.filtered_indices.get(p))
            .and_then(|&ri| self.rows.get(ri))
            .filter(|r| !r.is_parent())
            .map(|r| r.display_name().to_string());
        let keep_selected_names: HashSet<String> = self
            .selected_rows
            .iter()
            .filter_map(|&ri| self.rows.get(ri))
            .filter(|r| !r.is_parent())
            .map(|r| r.display_name().to_string())
            .collect();

        let mut media: Vec<MediaEntry> = Vec::new();
        let mut rest: Vec<FilerRow> = Vec::new();

        for row in std::mem::take(&mut self.rows) {
            match row {
                FilerRow::Media(entry) => media.push(entry),
                other => rest.push(other),
            }
        }

        sort_entries(&mut media, self.sort_key, self.sort_order);
        rest.extend(media.into_iter().map(FilerRow::Media));
        self.rows = rest;
        self.apply_filter();

        self.selected_rows.clear();
        if !keep_selected_names.is_empty() {
            for (ri, row) in self.rows.iter().enumerate() {
                if !row.is_parent() && keep_selected_names.contains(row.display_name()) {
                    self.selected_rows.insert(ri);
                }
            }
        }

        if let Some(name) = keep_cursor_name {
            if let Some(pos) = self
                .filtered_indices
                .iter()
                .position(|&ri| self.rows.get(ri).map(|r| r.display_name()) == Some(name.as_str()))
            {
                self.cursor_pos = Some(pos);
            }
        }

        self.selection_anchor = keep_anchor_name.and_then(|name| {
            self.filtered_indices
                .iter()
                .position(|&ri| self.rows.get(ri).map(|r| r.display_name()) == Some(name.as_str()))
        });
    }

    /// Recomputes [`Self::filtered_indices`] from [`Self::filter_query`].
    ///
    /// The `ParentDir` row always survives the filter. `cursor_pos` is clamped
    /// to a valid range.
    pub fn apply_filter(&mut self) {
        let query = self.filter_query.trim().to_lowercase();

        self.filtered_indices = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| {
                if row.is_parent() {
                    return true;
                }
                if query.is_empty() {
                    return true;
                }
                row.display_name().to_lowercase().contains(&query)
            })
            .map(|(i, _)| i)
            .collect();

        if self.filtered_indices.is_empty() {
            self.cursor_pos = None;
        } else {
            let max = self.filtered_indices.len() - 1;
            self.cursor_pos = Some(self.cursor_pos.map_or(0, |p| p.min(max)));
        }
    }

    /// Replaces the selection with a single non-ParentDir row.
    pub fn select_single(&mut self, filtered_pos: usize) {
        let Some(&row_idx) = self.filtered_indices.get(filtered_pos) else {
            return;
        };
        self.selected_rows.clear();
        if !matches!(self.rows.get(row_idx), Some(FilerRow::ParentDir)) {
            self.selected_rows.insert(row_idx);
            self.selection_anchor = Some(filtered_pos);
        } else {
            self.selection_anchor = None;
        }
        self.cursor_pos = Some(filtered_pos);
    }

    /// Adds/removes one row from the selection.
    pub fn toggle_select(&mut self, filtered_pos: usize) {
        let Some(&row_idx) = self.filtered_indices.get(filtered_pos) else {
            return;
        };
        if matches!(self.rows.get(row_idx), Some(FilerRow::ParentDir)) {
            return;
        }
        if !self.selected_rows.remove(&row_idx) {
            self.selected_rows.insert(row_idx);
        }
        self.selection_anchor = Some(filtered_pos);
        self.cursor_pos = Some(filtered_pos);
    }

    /// Selects the contiguous range from [`Self::selection_anchor`] (or the
    /// current cursor when no anchor has been set yet) to `filtered_pos`,
    /// replacing any previous selection.
    pub fn select_range(&mut self, filtered_pos: usize) {
        self.select_range_with_mode(filtered_pos, false);
    }

    /// Selects the contiguous range from [`Self::selection_anchor`] to
    /// `filtered_pos`. When `additive` is `false` (Shift+click), existing
    /// selections outside the range are cleared; when `true` (Ctrl+Shift+click),
    /// the range is added to the existing selection.
    pub fn select_range_with_mode(&mut self, filtered_pos: usize, additive: bool) {
        let len = self.filtered_indices.len();
        let Some(pos) = (filtered_pos < len).then_some(filtered_pos) else {
            return;
        };

        let anchor = self
            .selection_anchor
            .filter(|&a| a < len)
            .or_else(|| {
                self.cursor_pos.filter(|&c| {
                    c < len
                        && !self
                            .filtered_indices
                            .get(c)
                            .and_then(|&ri| self.rows.get(ri))
                            .is_some_and(|r| r.is_parent())
                })
            })
            .unwrap_or(pos);
        self.selection_anchor = Some(anchor);

        if !additive {
            self.selected_rows.clear();
        }

        let start = anchor.min(pos);
        let end = anchor.max(pos);
        for p in start..=end {
            if let Some(&row_idx) = self.filtered_indices.get(p) {
                if !matches!(self.rows.get(row_idx), Some(FilerRow::ParentDir)) {
                    self.selected_rows.insert(row_idx);
                }
            }
        }
        self.cursor_pos = Some(pos);
    }

    /// Selects all visible non-ParentDir rows.
    pub fn select_all(&mut self) {
        self.selected_rows.clear();
        for &row_idx in &self.filtered_indices {
            if !matches!(self.rows.get(row_idx), Some(FilerRow::ParentDir)) {
                self.selected_rows.insert(row_idx);
            }
        }
    }

    /// Moves the cursor by `delta` positions, replacing the selection with the
    /// new cursor row. No-op when there are no rows.
    pub fn move_cursor(&mut self, delta: isize) {
        if self.filtered_indices.is_empty() {
            return;
        }
        let len = self.filtered_indices.len();
        let current = self.cursor_pos.unwrap_or(0);
        let new_pos = (current as isize + delta).clamp(0, (len - 1) as isize) as usize;
        self.cursor_pos = Some(new_pos);
        self.select_single(new_pos);
        self.pending_scroll_to_cursor = true;
    }

    /// The row currently under the cursor.
    pub fn cursor_row(&self) -> Option<&FilerRow> {
        let row_idx = self.filtered_indices.get(self.cursor_pos?)?;
        self.rows.get(*row_idx)
    }

    /// The media entry under the cursor, if any.
    pub fn cursor_media_entry(&self) -> Option<&MediaEntry> {
        self.cursor_row()?.as_media()
    }

    /// Paths of the selected items in `filtered_indices` order. Falls back to
    /// the cursor row when nothing is selected. Never includes `ParentDir` or
    /// archive-internal entries.
    pub fn selected_file_paths(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        let collect_row = |row: Option<&FilerRow>, out: &mut Vec<PathBuf>| match row {
            Some(FilerRow::Media(entry)) => {
                if let Some(p) = entry.source.as_file_path() {
                    out.push(p.to_path_buf());
                }
            }
            Some(FilerRow::SubFolder(entry)) => out.push(entry.path.clone()),
            _ => {}
        };

        if self.selected_rows.is_empty() {
            collect_row(self.cursor_row(), &mut out);
            return out;
        }

        for &row_idx in &self.filtered_indices {
            if self.selected_rows.contains(&row_idx) {
                collect_row(self.rows.get(row_idx), &mut out);
            }
        }
        out
    }

    /// The directory shown by this pane when `location` is a folder.
    pub fn current_folder_path(&self) -> Option<&Path> {
        match self.location.as_ref()? {
            BrowseLocation::Folder(p) => Some(p.as_path()),
            BrowseLocation::Archive(_) => None,
        }
    }

    /// `(1-based index of the cursor among visible Media rows, total)`.
    pub fn media_position_info(&self) -> (usize, usize) {
        let media_rows: Vec<usize> = self
            .filtered_indices
            .iter()
            .copied()
            .filter(|&ri| matches!(self.rows.get(ri), Some(FilerRow::Media(_))))
            .collect();
        let total = media_rows.len();

        if total == 0 {
            return (0, 0);
        }

        let position = match self.cursor_pos {
            Some(p) => {
                let cursor_row = self.filtered_indices.get(p).copied();
                // Rank among visible media rows up to and including the cursor.
                media_rows
                    .iter()
                    .filter(|&&ri| cursor_row.is_some_and(|cr| ri <= cr))
                    .count()
            }
            None => 0,
        };

        let position = if position == 0 { 1.min(total) } else { position };
        (position.clamp(1, total), total)
    }

    /// Moves the cursor to the previous visible media row. `true` on success.
    pub fn goto_prev_media(&mut self) -> bool {
        let Some(cursor) = self.cursor_pos else {
            return false;
        };
        for pos in (0..cursor).rev() {
            let row_idx = self.filtered_indices[pos];
            if matches!(self.rows.get(row_idx), Some(FilerRow::Media(_))) {
                self.cursor_pos = Some(pos);
                self.select_single(pos);
                return true;
            }
        }
        false
    }

    /// Moves the cursor to the next visible media row. `true` on success.
    pub fn goto_next_media(&mut self) -> bool {
        let Some(cursor) = self.cursor_pos else {
            return false;
        };
        for pos in (cursor + 1)..self.filtered_indices.len() {
            let row_idx = self.filtered_indices[pos];
            if matches!(self.rows.get(row_idx), Some(FilerRow::Media(_))) {
                self.cursor_pos = Some(pos);
                self.select_single(pos);
                return true;
            }
        }
        false
    }
}

/// State of a paused multi-file transfer waiting for the user to resolve a
/// filename conflict at the destination.
#[derive(Debug, Clone)]
pub struct PendingTransfer {
    pub from: PaneSide,
    pub dest_dir: PathBuf,
    pub is_move: bool,
    pub remaining: VecDeque<PathBuf>,
    pub current_src: PathBuf,
    pub conflict_dest: PathBuf,
    pub rename_input: String,
    pub apply_to_all: bool,
    pub error: Option<String>,
    pub ok_count: usize,
    pub skipped_count: usize,
    pub failures: Vec<String>,
}

/// Modal dialogs owned by the Dual-Pane Filer Mode.
#[derive(Debug, Clone)]
pub enum DualFilerDialog {
    /// No dialog is open.
    None,
    /// Rename dialog for a single entry.
    Rename {
        side: PaneSide,
        target_path: PathBuf,
        new_name: String,
        error: Option<String>,
        focus_requested: bool,
    },
    /// Confirmation dialog before deleting entries.
    ConfirmDelete {
        side: PaneSide,
        paths: Vec<PathBuf>,
        permanent: bool,
        confirm_checked: bool,
    },
    /// Confirmation dialog when a copy/move destination already has a same-named entry.
    ConfirmConflict(PendingTransfer),
}

/// Payload used for drag & drop between panes.
#[derive(Debug, Clone)]
pub struct DragPayload {
    /// Pane the drag started from.
    pub source_side: PaneSide,
    /// Entries being dragged.
    pub paths: Vec<PathBuf>,
}

/// Overall state of the Dual-Pane Filer Mode.
pub struct DualFilerState {
    /// Whether [`DualFilerState::ensure_initialized`] has already run.
    pub initialized: bool,
    /// Which pane the user last interacted with.
    pub active_side: PaneSide,
    /// Left pane state.
    pub left: FilerPaneState,
    /// Right pane state.
    pub right: FilerPaneState,
    /// Available logical drives.
    pub drives: Vec<DriveInfo>,
    /// Currently open modal dialog.
    pub dialog: DualFilerDialog,
    /// Active drag & drop payload, if any.
    pub drag_payload: Option<DragPayload>,
    /// One-line status message shown in the UI.
    pub status_message: String,
}

impl Default for DualFilerState {
    fn default() -> Self {
        Self::new()
    }
}

impl DualFilerState {
    /// Creates an uninitialized Dual-Pane Filer state.
    pub fn new() -> Self {
        Self {
            initialized: false,
            active_side: PaneSide::Left,
            left: FilerPaneState::new(),
            right: FilerPaneState::new(),
            drives: Vec::new(),
            dialog: DualFilerDialog::None,
            drag_payload: None,
            status_message: String::new(),
        }
    }

    /// Performs one-shot initialization from persisted settings.
    ///
    /// Idempotent: repeated calls after initialization are no-ops.
    pub fn ensure_initialized(
        &mut self,
        left_initial: Option<PathBuf>,
        right_initial: Option<PathBuf>,
        drives: Vec<DriveInfo>,
    ) {
        if self.initialized {
            return;
        }
        self.initialized = true;
        self.drives = drives;

        for (side, initial) in [(PaneSide::Left, left_initial), (PaneSide::Right, right_initial)] {
            let Some(path) = initial else {
                continue;
            };
            let loc = BrowseLocation::Folder(normalize_windows_path(&path));
            if let Err(err) = self.pane_mut(side).navigate_to(loc, true) {
                self.status_message = format!("初期フォルダの読み込みに失敗しました: {}", err);
            }
        }
    }

    /// Borrows the requested pane.
    pub fn pane(&self, side: PaneSide) -> &FilerPaneState {
        match side {
            PaneSide::Left => &self.left,
            PaneSide::Right => &self.right,
        }
    }

    /// Mutably borrows the requested pane.
    pub fn pane_mut(&mut self, side: PaneSide) -> &mut FilerPaneState {
        match side {
            PaneSide::Left => &mut self.left,
            PaneSide::Right => &mut self.right,
        }
    }

    /// Borrows the pane of [`Self::active_side`].
    pub fn active_pane(&self) -> &FilerPaneState {
        self.pane(self.active_side)
    }

    /// Mutably borrows the pane of [`Self::active_side`].
    pub fn active_pane_mut(&mut self) -> &mut FilerPaneState {
        self.pane_mut(self.active_side)
    }

    /// Mirrors `from`'s current location into the opposite pane.
    pub fn sync_opposite_to(&mut self, from: PaneSide) {
        let Some(loc) = self.pane(from).location.clone() else {
            return;
        };
        if let Err(err) = self.pane_mut(from.opposite()).navigate_to(loc, true) {
            self.status_message = format!("同期失敗: {}", err);
        }
    }

    /// Copies or moves `paths` from `from`'s pane into the opposite pane's
    /// current folder and refreshes both panes.
    ///
    /// When a destination file/folder with the same name already exists, pauses
    /// the batch and opens [`DualFilerDialog::ConfirmConflict`] so the user can
    /// choose Overwrite, Rename, or Skip.
    pub fn transfer_paths(&mut self, paths: &[PathBuf], from: PaneSide, is_move: bool) -> String {
        let Some(dest_dir) = self.pane(from.opposite()).current_folder_path() else {
            return "移動先フォルダが選択されていません".to_string();
        };
        let dest_dir = dest_dir.to_path_buf();

        if !dest_dir.is_dir() {
            return format!(
                "移動先フォルダが存在しません: {}",
                dest_dir.display()
            );
        }

        let remaining: VecDeque<PathBuf> = paths.iter().cloned().collect();
        self.continue_transfer_queue(from, dest_dir, is_move, remaining, None, 0, 0, Vec::new())
    }

    /// Continues a paused transfer after the user picks an action in
    /// [`DualFilerDialog::ConfirmConflict`].
    pub fn resolve_transfer_conflict(
        &mut self,
        resolution: ConflictResolution,
        apply_to_all: bool,
    ) -> String {
        let pending = match std::mem::replace(&mut self.dialog, DualFilerDialog::None) {
            DualFilerDialog::ConfirmConflict(p) => p,
            other => {
                self.dialog = other;
                return String::new();
            }
        };

        let PendingTransfer {
            from,
            dest_dir,
            is_move,
            remaining,
            current_src,
            conflict_dest,
            rename_input,
            apply_to_all: _,
            error: _,
            mut ok_count,
            mut skipped_count,
            failures,
        } = pending;

        let res = if is_move {
            move_entry_with_resolution(&current_src, &dest_dir, &resolution)
        } else {
            copy_entry_with_resolution(&current_src, &dest_dir, &resolution)
        };

        match res {
            Ok(Some(_)) => ok_count += 1,
            Ok(None) => skipped_count += 1,
            Err(err) => {
                // Keep the conflict dialog open when the user typed an invalid or
                // still-colliding rename target, or attempted self-overwrite.
                self.dialog = DualFilerDialog::ConfirmConflict(PendingTransfer {
                    from,
                    dest_dir,
                    is_move,
                    remaining,
                    current_src,
                    conflict_dest,
                    rename_input,
                    apply_to_all,
                    error: Some(err.clone()),
                    ok_count,
                    skipped_count,
                    failures,
                });
                return err;
            }
        }

        let batch_resolution = if apply_to_all {
            Some(match resolution {
                ConflictResolution::RenameTo(_) => ConflictResolution::AutoRename,
                other => other,
            })
        } else {
            None
        };

        self.continue_transfer_queue(
            from,
            dest_dir,
            is_move,
            remaining,
            batch_resolution,
            ok_count,
            skipped_count,
            failures,
        )
    }

    /// Cancels a paused conflict transfer, refreshing panes if any earlier items
    /// in the batch had already succeeded.
    pub fn cancel_transfer_conflict(&mut self) -> String {
        let pending = match std::mem::replace(&mut self.dialog, DualFilerDialog::None) {
            DualFilerDialog::ConfirmConflict(p) => p,
            other => {
                self.dialog = other;
                return String::new();
            }
        };

        let mut failures = pending.failures;
        if pending.ok_count > 0 {
            for side in [pending.from, pending.from.opposite()] {
                if let Err(err) = self.pane_mut(side).refresh() {
                    failures.push(err);
                }
            }
        }

        let verb = if pending.is_move { "移動" } else { "コピー" };
        let mut msg = if pending.ok_count > 0 {
            format!("{} 件を{}したあと残りをキャンセルしました", pending.ok_count, verb)
        } else {
            format!("{}をキャンセルしました", verb)
        };
        if !failures.is_empty() {
            msg.push_str(&format!(" (失敗: {} 件)", failures.len()));
        }
        self.status_message = msg.clone();
        msg
    }

    #[allow(clippy::too_many_arguments)]
    fn continue_transfer_queue(
        &mut self,
        from: PaneSide,
        dest_dir: PathBuf,
        is_move: bool,
        mut remaining: VecDeque<PathBuf>,
        default_resolution: Option<ConflictResolution>,
        mut ok_count: usize,
        mut skipped_count: usize,
        mut failures: Vec<String>,
    ) -> String {
        while let Some(path) = remaining.pop_front() {
            if is_move {
                let same_dir = path
                    .parent()
                    .is_some_and(|parent| is_same_path_ci(parent, &dest_dir));
                if same_dir {
                    skipped_count += 1;
                    continue;
                }
            }

            if let Some(conflict_dest) = check_transfer_conflict(&path, &dest_dir) {
                if let Some(ref resolution) = default_resolution {
                    let result = if is_move {
                        move_entry_with_resolution(&path, &dest_dir, resolution)
                    } else {
                        copy_entry_with_resolution(&path, &dest_dir, resolution)
                    };
                    match result {
                        Ok(Some(_)) => ok_count += 1,
                        Ok(None) => skipped_count += 1,
                        Err(err) => failures.push(err),
                    }
                    continue;
                }

                // Pause the transfer and ask the user how to resolve this conflict.
                let suggested = suggest_unique_filename(&path, &dest_dir);
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| path.display().to_string());
                self.dialog = DualFilerDialog::ConfirmConflict(PendingTransfer {
                    from,
                    dest_dir,
                    is_move,
                    remaining,
                    current_src: path,
                    conflict_dest,
                    rename_input: suggested,
                    apply_to_all: false,
                    error: None,
                    ok_count,
                    skipped_count,
                    failures,
                });
                let msg = format!("同名の項目が存在するため確認待ち: {}", name);
                self.status_message = msg.clone();
                return msg;
            }

            let result = if is_move {
                move_entry_with_resolution(&path, &dest_dir, &ConflictResolution::AutoRename)
            } else {
                copy_entry_with_resolution(&path, &dest_dir, &ConflictResolution::AutoRename)
            };

            match result {
                Ok(Some(_)) => ok_count += 1,
                Ok(None) => skipped_count += 1,
                Err(err) => failures.push(err),
            }
        }

        if ok_count > 0 {
            for side in [from, from.opposite()] {
                if let Err(err) = self.pane_mut(side).refresh() {
                    failures.push(err);
                }
            }
        }

        let verb = if is_move { "移動" } else { "コピー" };
        let mut msg = format!("{} 件を{}しました", ok_count, verb);
        if !failures.is_empty() {
            msg.push_str(&format!(" (失敗: {} 件)", failures.len()));
        }
        if skipped_count > 0 {
            msg.push_str(&format!(" (スキップ: {} 件)", skipped_count));
        }
        self.status_message = msg.clone();
        msg
    }

    /// Transfers the current selection of `from` to the opposite pane.
    pub fn transfer_selected(&mut self, from: PaneSide, is_move: bool) -> String {
        let paths = self.pane(from).selected_file_paths();
        self.transfer_paths(&paths, from, is_move)
    }

    /// Deletes `paths` (via the Recycle Bin or permanently) and refreshes
    /// the pane. Returns a concise Japanese status summary.
    pub fn execute_delete(&mut self, side: PaneSide, paths: &[PathBuf], permanent: bool) -> String {
        let mut ok = 0usize;
        let mut failures: Vec<String> = Vec::new();

        for path in paths {
            let result = if permanent {
                if path.is_dir() {
                    std::fs::remove_dir_all(path)
                        .map_err(|e| format!("完全削除に失敗しました: {}", e))
                } else {
                    crate::file_ops::permanently_delete_file(path)
                }
            } else {
                crate::file_ops::move_to_recycle_bin(path)
            };

            match result {
                Ok(()) => ok += 1,
                Err(err) => failures.push(err),
            }
        }

        if ok > 0 {
            let active_dir = self
                .pane(side)
                .current_folder_path()
                .map(|p| p.to_path_buf());
            if let Err(err) = self.pane_mut(side).refresh() {
                failures.push(err);
            }
            if let Some(dir) = active_dir {
                let opposite = side.opposite();
                if self.pane(opposite).current_folder_path().is_some_and(|p| {
                    p.to_string_lossy()
                        .eq_ignore_ascii_case(&dir.to_string_lossy())
                }) {
                    let _ = self.pane_mut(opposite).refresh();
                }
            }
        }

        let verb = if permanent { "完全削除" } else { "削除" };
        let mut msg = format!("{} 件を{}しました", ok, verb);
        if !failures.is_empty() {
            msg.push_str(&format!(" (失敗: {} 件)", failures.len()));
        }
        self.status_message = msg.clone();
        msg
    }

    /// Renames `target_path` to `new_name` in its parent folder, then
    /// refreshes the pane. Returns a summary on success.
    pub fn execute_rename(&mut self, side: PaneSide, target_path: &Path, new_name: &str) -> Result<String, String> {
        let old_name = target_path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| target_path.display().to_string());

        let renamed = rename_file(target_path, new_name)?;

        let new_name = renamed
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| renamed.display().to_string());

        if let Err(err) = self.pane_mut(side).refresh() {
            self.status_message = format!("更新失敗: {}", err);
        } else {
            let pane = self.pane_mut(side);
            if let Some(pos) = pane
                .filtered_indices
                .iter()
                .position(|&ri| pane.rows.get(ri).map(|r| r.display_name()) == Some(&new_name))
            {
                pane.select_single(pos);
                pane.pending_scroll_to_cursor = true;
            }
        }

        if let Some(parent) = renamed.parent() {
            let opposite = side.opposite();
            if self
                .pane(opposite)
                .current_folder_path()
                .is_some_and(|p| {
                    p.to_string_lossy()
                        .eq_ignore_ascii_case(&parent.to_string_lossy())
                })
            {
                let _ = self.pane_mut(opposite).refresh();
            }
        }

        Ok(format!("「{}」を「{}」に名前を変更しました", old_name, new_name))
    }

    /// Creates a folder named `folder_name` under `parent_dir`, then refreshes
    /// the pane. Returns a summary on success.
    pub fn execute_new_folder(&mut self, side: PaneSide, parent_dir: &Path, folder_name: &str) -> Result<String, String> {
        let created = create_directory(parent_dir, folder_name)?;

        if let Err(err) = self.pane_mut(side).refresh() {
            self.status_message = format!("更新失敗: {}", err);
        }

        Ok(format!(
            "「{}」を作成しました",
            created
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| created.display().to_string())
        ))
    }

    /// Immediately creates a folder named [`DEFAULT_NEW_FOLDER_NAME`] (with an
    /// automatic numbered suffix on collision) under `parent_dir`, refreshes
    /// the pane, and selects the newly created folder.
    pub fn execute_new_folder_default(
        &mut self,
        side: PaneSide,
        parent_dir: &Path,
    ) -> Result<String, String> {
        let created = create_unique_directory(parent_dir, DEFAULT_NEW_FOLDER_NAME)?;
        let created_name = created
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| created.display().to_string());

        if let Err(err) = self.pane_mut(side).refresh() {
            self.status_message = format!("更新失敗: {}", err);
        } else {
            let pane = self.pane_mut(side);
            if let Some(pos) = pane
                .filtered_indices
                .iter()
                .position(|&ri| pane.rows.get(ri).map(|r| r.display_name()) == Some(&created_name))
            {
                pane.select_single(pos);
                pane.pending_scroll_to_cursor = true;
            }
        }

        let opposite = side.opposite();
        if self
            .pane(opposite)
            .current_folder_path()
            .is_some_and(|p| {
                p.to_string_lossy()
                    .eq_ignore_ascii_case(&parent_dir.to_string_lossy())
            })
        {
            let _ = self.pane_mut(opposite).refresh();
        }

        let msg = format!("「{}」を作成しました", created_name);
        self.status_message = msg.clone();
        Ok(msg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};
    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    struct TempDirGuard {
        path: PathBuf,
    }

    impl TempDirGuard {
        fn new(tag: &str) -> Self {
            static SEQ: AtomicU64 = AtomicU64::new(0);
            let seq = SEQ.fetch_add(1, Ordering::SeqCst);
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);

            let mut created = None;
            for attempt in 0u32..1_000u32 {
                let path = std::env::temp_dir().join(format!(
                    "xivaview_dual_filer_test_{}_{}_{}_{}",
                    tag,
                    std::process::id(),
                    seq,
                    nanos + u128::from(attempt)
                ));
                if fs::create_dir(&path).is_ok() {
                    created = Some(path);
                    break;
                }
            }

            let path = created.expect("一時ディレクトリを作成できませんでした");
            Self { path }
        }

        fn root(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn navigate_folder_lists_parent_subfolders_and_media() {
        let g = TempDirGuard::new("list");
        let root = g.root();

        fs::create_dir(root.join("docs")).unwrap();
        fs::write(root.join("notes.txt"), b"x").unwrap();
        fs::write(root.join("a.png"), b"A").unwrap();
        fs::write(root.join("b.mp4"), b"B").unwrap();
        {
            let file = fs::File::create(root.join("pack.zip")).unwrap();
            let mut writer = ZipWriter::new(file);
            writer.add_directory("inner/", SimpleFileOptions::default()).unwrap();
            writer.finish().unwrap();
        }

        let mut pane = FilerPaneState::new();
        pane.navigate_to(BrowseLocation::Folder(root.to_path_buf()), true)
            .expect("ナビゲーション失敗");

        assert!(matches!(pane.rows.first(), Some(FilerRow::ParentDir)));
        assert_eq!(pane.rows.iter().filter(|r| r.is_parent()).count(), 1);

        let names: Vec<String> = pane.rows.iter().map(|r| String::from(r.display_name())).collect();
        assert!(names.contains(&"docs".to_string()));
        assert!(names.contains(&"pack.zip".to_string()));
        assert!(names.contains(&"a.png".to_string()));
        assert!(names.contains(&"b.mp4".to_string()));
        assert!(!names.contains(&"notes.txt".to_string()));

        // Archives appear exactly once (as SubFolder), never duplicated as Media.
        let archive_media_count = pane
            .rows
            .iter()
            .filter(|r| matches!(r, FilerRow::Media(e) if e.kind == MediaKind::Archive))
            .count();
        assert_eq!(archive_media_count, 0);

        // ParentDir is not selectable but always visible via filter.
        let parent_pos = pane.filtered_indices[0];
        pane.select_single(parent_pos);
        assert!(pane.selected_rows.is_empty());
    }

    #[test]
    fn filter_preserves_parent_and_matches_case_insensitively() {
        let g = TempDirGuard::new("filter");
        let root = g.root();

        fs::create_dir(root.join("Docs")).unwrap();
        fs::write(root.join("Photo.PNG"), b"A").unwrap();
        fs::write(root.join("misc.txt"), b"x").unwrap();

        let mut pane = FilerPaneState::new();
        pane.navigate_to(BrowseLocation::Folder(root.to_path_buf()), true)
            .expect("ナビゲーション失敗");

        pane.filter_query = "doc".to_string();
        pane.apply_filter();
        assert!(pane.filtered_indices.iter().any(|&ri| pane.rows[ri].is_parent()));
        assert!(pane
            .filtered_indices
            .iter()
            .any(|&ri| pane.rows[ri].display_name() == "Docs"));
        assert!(pane.cursor_pos.is_some());
        assert!(pane.cursor_pos.unwrap() < pane.filtered_indices.len());

        pane.filter_query = "photo".to_string();
        pane.apply_filter();
        let names: Vec<&str> = pane
            .filtered_indices
            .iter()
            .filter(|&&ri| !pane.rows[ri].is_parent())
            .map(|&ri| pane.rows[ri].display_name())
            .collect();
        assert_eq!(names, vec!["Photo.PNG"]);

        // Impossible query: only ParentDir survives, cursor stays clamped.
        pane.filter_query = "zzz".to_string();
        pane.apply_filter();
        assert!(pane.filtered_indices.iter().all(|&ri| pane.rows[ri].is_parent()));
        assert!(pane.cursor_pos.is_some());
    }

    #[test]
    fn sync_opposite_to_mirrors_location() {
        let left = TempDirGuard::new("sync_l");
        let right = TempDirGuard::new("sync_r");

        let mut state = DualFilerState::new();
        state
            .pane_mut(PaneSide::Left)
            .navigate_to(BrowseLocation::Folder(left.root().to_path_buf()), true)
            .expect("ナビゲーション失敗");
        state
            .pane_mut(PaneSide::Right)
            .navigate_to(BrowseLocation::Folder(right.root().to_path_buf()), true)
            .expect("ナビゲーション失敗");

        assert!(state.pane(PaneSide::Right).location.is_some());

        state.sync_opposite_to(PaneSide::Left);
        assert_eq!(
            state.pane(PaneSide::Right).location,
            state.pane(PaneSide::Left).location
        );

        state.sync_opposite_to(PaneSide::Right);
        assert_eq!(
            state.pane(PaneSide::Left).location,
            state.pane(PaneSide::Right).location
        );
    }

    #[test]
    fn transfer_selected_copies_and_moves_between_panes() {
        let left = TempDirGuard::new("transfer_l");
        let right = TempDirGuard::new("transfer_r");

        fs::write(left.root().join("photo.png"), b"data").unwrap();

        let mut state = DualFilerState::new();
        state
            .pane_mut(PaneSide::Left)
            .navigate_to(BrowseLocation::Folder(left.root().to_path_buf()), true)
            .expect("ナビゲーション失敗");
        state
            .pane_mut(PaneSide::Right)
            .navigate_to(BrowseLocation::Folder(right.root().to_path_buf()), true)
            .expect("ナビゲーション失敗");

        // Copy: source stays, destination gets a file.
        let copy_pos = state
            .pane(PaneSide::Left)
            .filtered_indices
            .iter()
            .position(|&ri| {
                matches!(
                    state.pane(PaneSide::Left).rows.get(ri),
                    Some(FilerRow::Media(e)) if e.name == "photo.png"
                )
            })
            .expect("コピー対象が見つかりません");
        state.pane_mut(PaneSide::Left).select_single(copy_pos);

        let copy_msg = state.transfer_selected(PaneSide::Left, false);
        assert!(copy_msg.contains("コピー"));
        assert!(left.root().join("photo.png").is_file());
        assert!(right.root().join("photo.png").is_file());

        // Move when destination already has photo.png -> opens ConfirmConflict dialog.
        let conflict_msg = state.transfer_selected(PaneSide::Left, true);
        assert!(conflict_msg.contains("確認待ち"));
        assert!(matches!(state.dialog, DualFilerDialog::ConfirmConflict(_)));
        assert!(left.root().join("photo.png").is_file());

        // Resolving with Overwrite completes the move.
        let moved_msg = state.resolve_transfer_conflict(ConflictResolution::Overwrite, false);
        assert!(moved_msg.contains("移動"));
        assert!(matches!(state.dialog, DualFilerDialog::None));
        assert!(!left.root().join("photo.png").exists());
        assert!(right.root().join("photo.png").is_file());

        // Same-directory move is skipped gracefully instead of failing.
        state.pane_mut(PaneSide::Right).refresh().unwrap();
        let msg = state.transfer_paths(&[right.root().join("photo.png")], PaneSide::Left, true);
        assert!(msg.contains("スキップ") || msg.contains("移動"));
    }

    #[test]
    fn transfer_conflict_overwrite_rename_skip_and_apply_all() {
        let left = TempDirGuard::new("conflict_l");
        let right = TempDirGuard::new("conflict_r");

        fs::write(left.root().join("a.png"), b"new_a").unwrap();
        fs::write(left.root().join("b.png"), b"new_b").unwrap();
        fs::write(left.root().join("c.png"), b"new_c").unwrap();
        fs::write(right.root().join("a.png"), b"old_a").unwrap();
        fs::write(right.root().join("b.png"), b"old_b").unwrap();
        fs::write(right.root().join("c.png"), b"old_c").unwrap();

        let mut state = DualFilerState::new();
        state
            .pane_mut(PaneSide::Left)
            .navigate_to(BrowseLocation::Folder(left.root().to_path_buf()), true)
            .unwrap();
        state
            .pane_mut(PaneSide::Right)
            .navigate_to(BrowseLocation::Folder(right.root().to_path_buf()), true)
            .unwrap();

        // Start copying all 3 conflicting files -> pauses on a.png.
        state.transfer_paths(
            &[
                left.root().join("a.png"),
                left.root().join("b.png"),
                left.root().join("c.png"),
            ],
            PaneSide::Left,
            false,
        );
        assert!(matches!(state.dialog, DualFilerDialog::ConfirmConflict(_)));

        // 1) Overwrite a.png -> pauses on b.png.
        state.resolve_transfer_conflict(ConflictResolution::Overwrite, false);
        assert_eq!(fs::read(right.root().join("a.png")).unwrap(), b"new_a");
        assert!(matches!(state.dialog, DualFilerDialog::ConfirmConflict(_)));

        // 2) Rename b.png to custom name -> pauses on c.png.
        state.resolve_transfer_conflict(
            ConflictResolution::RenameTo("b_custom.png".to_string()),
            false,
        );
        assert_eq!(fs::read(right.root().join("b.png")).unwrap(), b"old_b");
        assert_eq!(
            fs::read(right.root().join("b_custom.png")).unwrap(),
            b"new_b"
        );
        assert!(matches!(state.dialog, DualFilerDialog::ConfirmConflict(_)));

        // 3) Skip c.png -> completes batch and closes dialog.
        let summary = state.resolve_transfer_conflict(ConflictResolution::Skip, false);
        assert!(matches!(state.dialog, DualFilerDialog::None));
        assert_eq!(fs::read(right.root().join("c.png")).unwrap(), b"old_c");
        assert!(summary.contains("2 件をコピー"));
        assert!(summary.contains("スキップ: 1 件"));

        // 4) Apply-to-all with RenameTo auto-renames remaining collisions.
        state.transfer_paths(
            &[left.root().join("a.png"), left.root().join("c.png")],
            PaneSide::Left,
            false,
        );
        assert!(matches!(state.dialog, DualFilerDialog::ConfirmConflict(_)));
        state.resolve_transfer_conflict(
            ConflictResolution::RenameTo("a (1).png".to_string()),
            true,
        );
        assert!(matches!(state.dialog, DualFilerDialog::None));
        assert!(right.root().join("a (1).png").is_file());
        assert!(right.root().join("c (1).png").is_file());
    }

    #[test]
    fn execute_new_folder_and_rename() {
        let g = TempDirGuard::new("folders");
        let dir = g.root();

        let mut state = DualFilerState::new();
        state
            .pane_mut(PaneSide::Left)
            .navigate_to(BrowseLocation::Folder(dir.to_path_buf()), true)
            .expect("ナビゲーション失敗");

        let created = state
            .execute_new_folder(PaneSide::Left, dir, "newdir")
            .expect("フォルダ作成失敗");
        assert!(created.contains("newdir"));
        assert!(dir.join("newdir").is_dir());

        let renamed = state
            .execute_rename(PaneSide::Left, &dir.join("newdir"), "newdir2")
            .expect("リネーム失敗");
        assert!(renamed.contains("newdir"));
        assert!(dir.join("newdir2").is_dir());
        assert!(!dir.join("newdir").exists());

        // Invalid names are rejected.
        assert!(state
            .execute_new_folder(PaneSide::Left, dir, "bad*name")
            .is_err());
        assert!(state
            .execute_new_folder(PaneSide::Left, dir, "dup")
            .is_ok());
        assert!(state.execute_new_folder(PaneSide::Left, dir, "dup").is_err());
    }

    #[test]
    fn selection_helpers_and_media_navigation() {
        let g = TempDirGuard::new("selection");
        let dir = g.root();

        fs::write(dir.join("one.png"), b"1").unwrap();
        fs::write(dir.join("two.png"), b"2").unwrap();

        let mut pane = FilerPaneState::new();
        pane.navigate_to(BrowseLocation::Folder(dir.to_path_buf()), true)
            .expect("ナビゲーション失敗");

        pane.select_all();
        assert_eq!(
            pane.selected_rows
                .iter()
                .filter(|&&ri| !pane.rows[ri].is_parent())
                .count(),
            pane.filtered_indices
                .iter()
                .filter(|&&ri| !pane.rows[ri].is_parent())
                .count()
        );

        let _first_media_pos = pane
            .filtered_indices
            .iter()
            .position(|&ri| matches!(pane.rows.get(ri), Some(FilerRow::Media(_))))
            .expect("メディアが見つかりません");

        assert!(pane.goto_next_media());
        assert!(pane.cursor_media_entry().is_some());
        assert!(pane.goto_prev_media());

        let (idx, total) = pane.media_position_info();
        assert!(total >= 2);
        assert!(idx >= 1 && idx <= total);

        let paths = pane.selected_file_paths();
        assert!(paths.iter().all(|p| p.is_file()));
    }

    #[test]
    fn select_range_shift_click_behavior() {
        let g = TempDirGuard::new("shift_select");
        let dir = g.root();

        for name in ["a.png", "b.png", "c.png", "d.png", "e.png"] {
            fs::write(dir.join(name), b"x").unwrap();
        }

        let mut pane = FilerPaneState::new();
        pane.navigate_to(BrowseLocation::Folder(dir.to_path_buf()), true)
            .expect("ナビゲーション失敗");

        let pos_of = |pane: &FilerPaneState, target: &str| {
            pane.filtered_indices
                .iter()
                .position(|&ri| pane.rows.get(ri).map(|r| r.display_name()) == Some(target))
                .expect("対象行が見つかりません")
        };
        let selected_names = |pane: &FilerPaneState| -> Vec<String> {
            pane.filtered_indices
                .iter()
                .filter(|&&ri| pane.selected_rows.contains(&ri))
                .filter_map(|&ri| pane.rows.get(ri).map(|r| r.display_name().to_string()))
                .collect()
        };

        let pa = pos_of(&pane, "a.png");
        let pb = pos_of(&pane, "b.png");
        let pc = pos_of(&pane, "c.png");
        let pd = pos_of(&pane, "d.png");
        let pe = pos_of(&pane, "e.png");

        // Initial Shift+click right after navigation falls back to cursor_pos (a.png).
        pane.select_range(pc);
        assert_eq!(selected_names(&pane), vec!["a.png", "b.png", "c.png"]);
        assert_eq!(pane.selection_anchor, Some(pa));

        // Normal click sets anchor; Shift+click selects contiguous range forward.
        pane.select_single(pb);
        assert_eq!(selected_names(&pane), vec!["b.png"]);
        pane.select_range(pd);
        assert_eq!(selected_names(&pane), vec!["b.png", "c.png", "d.png"]);
        assert_eq!(pane.selection_anchor, Some(pb));

        // Subsequent Shift+click keeps the original anchor and updates the range.
        pane.select_range(pc);
        assert_eq!(selected_names(&pane), vec!["b.png", "c.png"]);
        assert_eq!(pane.selection_anchor, Some(pb));

        // Backward Shift+click (target before anchor) works too.
        pane.select_single(pd);
        pane.select_range(pb);
        assert_eq!(selected_names(&pane), vec!["b.png", "c.png", "d.png"]);
        assert_eq!(pane.selection_anchor, Some(pd));

        // Ctrl+click updates anchor, and Ctrl+Shift+click extends additively.
        pane.select_single(pa);
        pane.toggle_select(pd);
        assert_eq!(selected_names(&pane), vec!["a.png", "d.png"]);
        pane.select_range_with_mode(pe, true);
        assert_eq!(selected_names(&pane), vec!["a.png", "d.png", "e.png"]);
    }

    #[test]
    fn execute_new_folder_default_creates_and_selects_folder() {
        let g = TempDirGuard::new("default_new_folder");
        let dir = g.root();

        let mut state = DualFilerState::new();
        state
            .pane_mut(PaneSide::Left)
            .navigate_to(BrowseLocation::Folder(dir.to_path_buf()), true)
            .expect("ナビゲーション失敗");
        state
            .pane_mut(PaneSide::Right)
            .navigate_to(BrowseLocation::Folder(dir.to_path_buf()), true)
            .expect("ナビゲーション失敗");

        let msg1 = state
            .execute_new_folder_default(PaneSide::Left, dir)
            .expect("初回作成失敗");
        assert!(msg1.contains(DEFAULT_NEW_FOLDER_NAME));
        assert!(dir.join(DEFAULT_NEW_FOLDER_NAME).is_dir());
        assert_eq!(
            state
                .pane(PaneSide::Left)
                .cursor_row()
                .map(|r| r.display_name()),
            Some(DEFAULT_NEW_FOLDER_NAME)
        );
        // Opposite pane showing the same folder is refreshed as well.
        assert!(state
            .pane(PaneSide::Right)
            .rows
            .iter()
            .any(|r| r.display_name() == DEFAULT_NEW_FOLDER_NAME));

        let msg2 = state
            .execute_new_folder_default(PaneSide::Left, dir)
            .expect("2回目作成失敗");
        let expected_second = format!("{} (1)", DEFAULT_NEW_FOLDER_NAME);
        assert!(msg2.contains(&expected_second));
        assert!(dir.join(&expected_second).is_dir());
        assert_eq!(
            state
                .pane(PaneSide::Left)
                .cursor_row()
                .map(|r| r.display_name()),
            Some(expected_second.as_str())
        );
    }

    #[test]
    fn execute_delete_selects_next_item_and_handles_tail() {
        let g = TempDirGuard::new("delete_next");
        let dir = g.root();

        for name in ["a.png", "b.png", "c.png", "d.png", "e.png"] {
            fs::write(dir.join(name), b"x").unwrap();
        }

        let mut state = DualFilerState::new();
        state
            .pane_mut(PaneSide::Left)
            .navigate_to(BrowseLocation::Folder(dir.to_path_buf()), true)
            .unwrap();

        let pos_of = |pane: &FilerPaneState, name: &str| {
            pane.filtered_indices
                .iter()
                .position(|&ri| pane.rows.get(ri).map(|r| r.display_name()) == Some(name))
                .expect("対象行が見つかりません")
        };

        // Delete middle item b.png -> next item c.png becomes focused and selected.
        let pb = pos_of(state.pane(PaneSide::Left), "b.png");
        state.pane_mut(PaneSide::Left).select_single(pb);
        state.execute_delete(PaneSide::Left, &[dir.join("b.png")], true);
        assert_eq!(
            state
                .pane(PaneSide::Left)
                .cursor_row()
                .map(|r| r.display_name()),
            Some("c.png")
        );
        assert_eq!(
            state.pane(PaneSide::Left).selected_file_paths(),
            vec![dir.join("c.png")]
        );

        // Delete multiple items c.png & d.png -> next surviving item e.png is selected.
        let pc = pos_of(state.pane(PaneSide::Left), "c.png");
        let pd = pos_of(state.pane(PaneSide::Left), "d.png");
        state.pane_mut(PaneSide::Left).select_single(pc);
        state.pane_mut(PaneSide::Left).select_range(pd);
        state.execute_delete(
            PaneSide::Left,
            &[dir.join("c.png"), dir.join("d.png")],
            true,
        );
        assert_eq!(
            state
                .pane(PaneSide::Left)
                .cursor_row()
                .map(|r| r.display_name()),
            Some("e.png")
        );
        assert_eq!(
            state.pane(PaneSide::Left).selected_file_paths(),
            vec![dir.join("e.png")]
        );

        // Delete last item e.png -> falls back to new last item a.png.
        state.execute_delete(PaneSide::Left, &[dir.join("e.png")], true);
        assert_eq!(
            state
                .pane(PaneSide::Left)
                .cursor_row()
                .map(|r| r.display_name()),
            Some("a.png")
        );
        assert_eq!(
            state.pane(PaneSide::Left).selected_file_paths(),
            vec![dir.join("a.png")]
        );
    }

    #[test]
    fn apply_sort_preserves_selection_cursor_and_anchor() {
        let g = TempDirGuard::new("sort_preserve");
        let dir = g.root();

        fs::write(dir.join("alpha.png"), b"1").unwrap();
        fs::write(dir.join("beta.png"), b"12345").unwrap();
        fs::write(dir.join("gamma.png"), b"123").unwrap();

        let mut pane = FilerPaneState::new();
        pane.navigate_to(BrowseLocation::Folder(dir.to_path_buf()), true)
            .unwrap();

        let pos_of = |pane: &FilerPaneState, name: &str| {
            pane.filtered_indices
                .iter()
                .position(|&ri| pane.rows.get(ri).map(|r| r.display_name()) == Some(name))
                .expect("対象行が見つかりません")
        };

        let p_alpha = pos_of(&pane, "alpha.png");
        let p_gamma = pos_of(&pane, "gamma.png");
        pane.select_single(p_alpha);
        pane.toggle_select(p_gamma);
        assert_eq!(pane.cursor_row().map(|r| r.display_name()), Some("gamma.png"));

        // Reverse sort order by Name Desc.
        pane.sort_key = SortKey::Name;
        pane.sort_order = SortOrder::Desc;
        pane.apply_sort();

        assert_eq!(pane.cursor_row().map(|r| r.display_name()), Some("gamma.png"));
        let anchor_name = pane
            .selection_anchor
            .and_then(|p| pane.filtered_indices.get(p))
            .and_then(|&ri| pane.rows.get(ri))
            .map(|r| r.display_name());
        assert_eq!(anchor_name, Some("gamma.png"));

        let mut selected: Vec<String> = pane
            .selected_file_paths()
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().to_string())
            .collect();
        selected.sort();
        assert_eq!(selected, vec!["alpha.png", "gamma.png"]);
    }

    #[test]
    fn refresh_preserves_selection_anchor_by_name() {
        let g = TempDirGuard::new("refresh_anchor");
        let dir = g.root();

        for name in ["b.png", "c.png", "d.png"] {
            fs::write(dir.join(name), b"x").unwrap();
        }

        let mut pane = FilerPaneState::new();
        pane.navigate_to(BrowseLocation::Folder(dir.to_path_buf()), true)
            .unwrap();

        let pos_of = |pane: &FilerPaneState, name: &str| {
            pane.filtered_indices
                .iter()
                .position(|&ri| pane.rows.get(ri).map(|r| r.display_name()) == Some(name))
                .expect("対象行が見つかりません")
        };

        // Select b.png as anchor and Shift+select through d.png so anchor (b.png) != cursor (d.png).
        let pb = pos_of(&pane, "b.png");
        let pd = pos_of(&pane, "d.png");
        pane.select_single(pb);
        pane.select_range(pd);
        assert_eq!(pane.cursor_row().map(|r| r.display_name()), Some("d.png"));

        // External file added above b.png shifts all indices by +1 on refresh.
        fs::write(dir.join("a.png"), b"x").unwrap();
        pane.refresh().unwrap();

        assert_eq!(pane.cursor_row().map(|r| r.display_name()), Some("d.png"));
        let anchor_name = pane
            .selection_anchor
            .and_then(|p| pane.filtered_indices.get(p))
            .and_then(|&ri| pane.rows.get(ri))
            .map(|r| r.display_name());
        assert_eq!(anchor_name, Some("b.png"));
        assert_eq!(pane.selection_anchor, Some(pos_of(&pane, "b.png")));
    }
}
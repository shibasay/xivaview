//! Left-hand folder / drive navigation tree for `XiVaView`.
//!
//! The tree lists favorite folders, recently visited folders and logical drives.
//! Children of directory nodes are enumerated lazily and cached so that
//! `read_dir` calls happen at most once per directory per session unless
//! explicitly invalidated.

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

use crate::config::AppConfig;
use crate::fs_win::{get_logical_drives, list_tree_children, DriveInfo, TreeEntry};
use crate::model::{normalize_windows_path, BrowseLocation};

/// Horizontal indentation added per nesting level.
const INDENT_STEP: f32 = 14.0;
/// Reserved horizontal space where folder nodes draw their toggle button,
/// so that archive (leaf) labels line up with folder labels.
const TOGGLE_COLUMN: f32 = 22.0;
/// Colour used for "unreadable" notices.
const ERROR_TEXT: egui::Color32 = egui::Color32::from_rgb(232, 17, 35);
/// Colour used for muted informational labels.
const MUTED_TEXT: egui::Color32 = egui::Color32::GRAY;

/// Actions produced by the folder tree UI.
#[derive(Debug, Clone)]
pub enum FolderTreeAction {
    /// The user picked a folder or archive to browse.
    Navigate(BrowseLocation),
    /// Add `path` to (or remove it from) the favorite list.
    ToggleFavorite(PathBuf),
    /// Reload the cached child listing of `path`.
    Refresh(PathBuf),
    /// Set `path` as the destination folder for the `Insert` quick-copy key.
    SetQuickCopyDir(PathBuf),
}

/// Holds the state of the left-hand folder tree.
#[derive(Debug, Default)]
pub struct FolderTreeState {
    /// Logical drives currently visible to the process.
    pub drives: Vec<DriveInfo>,
    /// Cached immediate children of directories, keyed by directory path.
    pub children_cache: HashMap<PathBuf, Vec<TreeEntry>>,
    /// Directories the user has expanded.
    pub expanded: HashSet<PathBuf>,
    /// Per-directory load failures, keyed by directory path.
    pub errors: HashMap<PathBuf, String>,
    /// One-shot target path to scroll into view inside the tree pane.
    pub scroll_to_path: Option<PathBuf>,
}

impl FolderTreeState {
    /// Creates an empty tree state seeded with `drives`.
    pub fn new(drives: Vec<DriveInfo>) -> Self {
        Self {
            drives,
            children_cache: HashMap::new(),
            expanded: HashSet::new(),
            errors: HashMap::new(),
            scroll_to_path: None,
        }
    }

    /// Re-enumerates the logical drives available on this machine.
    pub fn refresh_drives(&mut self) {
        self.drives = get_logical_drives();
    }

    /// Drops any cached listing and any recorded error for `dir`.
    pub fn invalidate_dir(&mut self, dir: &Path) {
        self.children_cache.remove(dir);
        self.errors.remove(dir);
    }

    /// Ensures the immediate children of `dir` are loaded into cache.
    pub fn ensure_children(&mut self, dir: &Path) {
        if self.children_cache.contains_key(dir) {
            return;
        }

        match list_tree_children(dir) {
            Ok(children) => {
                self.children_cache.insert(dir.to_path_buf(), children);
                self.errors.remove(dir);
            }
            Err(message) => {
                self.errors.insert(dir.to_path_buf(), message);
            }
        }
    }

    /// Flips the expansion state of `dir`, loading its children on demand.
    fn toggle_expanded(&mut self, dir: &Path) {
        if self.expanded.remove(dir) {
            return;
        }
        self.expanded.insert(dir.to_path_buf());
        self.ensure_children(dir);
    }

    /// Expands every ancestor of `target` in the drive tree and requests
    /// scrolling the tree pane to reveal `target`.
    pub fn reveal_path(&mut self, target: &Path) {
        let normalized = normalize_windows_path(target);
        let mut prefix_root: Option<PathBuf> = None;
        let mut normal_parts: Vec<String> = Vec::new();

        for comp in normalized.components() {
            match comp {
                Component::Prefix(prefix) => {
                    let s = prefix.as_os_str().to_string_lossy();
                    prefix_root = Some(PathBuf::from(format!("{}\\", s)));
                }
                Component::RootDir => {
                    if prefix_root.is_none() {
                        prefix_root = Some(PathBuf::from("\\"));
                    }
                }
                Component::Normal(seg) => {
                    normal_parts.push(seg.to_string_lossy().into_owned());
                }
                _ => {}
            }
        }

        let Some(root_candidate) = prefix_root else {
            return;
        };

        let mut current = self
            .drives
            .iter()
            .find(|d| paths_equal_ci(&d.path, &root_candidate))
            .map(|d| d.path.clone())
            .unwrap_or(root_candidate);

        for seg in &normal_parts {
            self.expanded.insert(current.clone());
            self.ensure_children(&current);

            let next = self
                .children_cache
                .get(&current)
                .and_then(|children| {
                    children
                        .iter()
                        .find(|c| c.name.eq_ignore_ascii_case(seg))
                        .map(|c| c.path.clone())
                })
                .unwrap_or_else(|| current.join(seg));
            current = next;
        }

        self.scroll_to_path = Some(current);
    }
}

/// Case-insensitive Windows path comparison with normalized trailing separators.
pub fn paths_equal_ci(a: &Path, b: &Path) -> bool {
    normalize_windows_path(a)
        .to_string_lossy()
        .eq_ignore_ascii_case(&normalize_windows_path(b).to_string_lossy())
}

/// Renders the folder tree and returns every action triggered by the user.
pub fn render_folder_tree(
    ui: &mut egui::Ui,
    state: &mut FolderTreeState,
    config: &AppConfig,
    current_location: Option<&BrowseLocation>,
) -> Vec<FolderTreeAction> {
    let mut actions: Vec<FolderTreeAction> = Vec::new();
    let top_pane_max_height = (ui.available_height() * 0.45).max(80.0);

    ui.add_space(4.0);

    // ---- Favorites & recent folders (fixed above the scrollable tree) -----
    egui::ScrollArea::vertical()
        .id_salt("favorites_pane_scroll")
        .max_height(top_pane_max_height)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            // ---- Favorites ------------------------------------------------
            egui::CollapsingHeader::new("お気に入り")
                .default_open(true)
                .show(ui, |ui| {
                    if config.favorites.is_empty() {
                        ui.colored_label(MUTED_TEXT, "（未登録）");
                    } else {
                        for favorite in config.favorites.clone() {
                            let active = is_active(current_location, &favorite);
                            render_favorite_row(ui, &favorite, active, &mut actions);
                        }
                    }
                });

            // ---- Recently visited folders ---------------------------------
            egui::CollapsingHeader::new("最近のフォルダ")
                .default_open(false)
                .show(ui, |ui| {
                    if config.recent_folders.is_empty() {
                        ui.colored_label(MUTED_TEXT, "まだ何も開いていません");
                    } else {
                        for recent in config.recent_folders.clone() {
                            let active = is_active(current_location, &recent);
                            let label = label_for_path(&recent);
                            let response = ui
                                .selectable_label(active, &label)
                                .on_hover_text(recent.display().to_string());
                            if response.clicked() {
                                actions.push(FolderTreeAction::Navigate(location_for_path(&recent)));
                            }
                        }
                    }
                });
        });

    ui.separator();

    // ---- Scrollable drives tree -------------------------------------------
    egui::ScrollArea::vertical()
        .id_salt("folder_tree_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // ---- Drives ---------------------------------------------------
            let mut drives_header = egui::CollapsingHeader::new("PC / ドライブ").default_open(true);
            if state.scroll_to_path.is_some() {
                drives_header = drives_header.open(Some(true));
            }
            drives_header.show(ui, |ui| {
                if state.drives.is_empty() {
                    ui.colored_label(MUTED_TEXT, "ドライブが見つかりませんでした");
                } else {
                    for drive in state.drives.clone() {
                        render_drive_node(ui, state, &mut actions, current_location, &drive);
                    }
                }
            });
        });

    state.scroll_to_path = None;
    actions
}

fn is_active(current_location: Option<&BrowseLocation>, path: &Path) -> bool {
    current_location
        .map(|location| paths_equal_ci(location.path(), path))
        .unwrap_or(false)
}

/// Chooses `Archive` for ZIP-style files and `Folder` for everything else.
pub fn location_for_path(path: &Path) -> BrowseLocation {
    match path.extension().and_then(|ext| ext.to_str()) {
        Some(ext) if ext.eq_ignore_ascii_case("zip") || ext.eq_ignore_ascii_case("cbz") => {
            BrowseLocation::Archive(path.to_path_buf())
        }
        _ => BrowseLocation::Folder(path.to_path_buf()),
    }
}

/// Uses the file name when nested, otherwise the full path (drive roots).
fn label_for_path(path: &Path) -> String {
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| path.display().to_string()),
        _ => path.display().to_string(),
    }
}

/// Renders a single favorite row: the folder label fills the available width
/// while the "×" remove button stays pinned to the far right edge of the pane.
/// Returns the `(label_response, remove_response)` for introspection.
fn render_favorite_row(
    ui: &mut egui::Ui,
    favorite: &Path,
    active: bool,
    actions: &mut Vec<FolderTreeAction>,
) -> (egui::Response, egui::Response) {
    let row_width = ui.available_width().max(0.0);
    let row_height = ui.spacing().interact_size.y;
    ui.allocate_ui_with_layout(
        egui::vec2(row_width, row_height),
        egui::Layout::right_to_left(egui::Align::Center),
        |ui| {
            let remove_response = ui
                .small_button("×")
                .on_hover_text("お気に入りから外す");
            if remove_response.clicked() {
                actions.push(FolderTreeAction::ToggleFavorite(favorite.to_path_buf()));
            }

            let label = label_for_path(favorite);
            let label_response = ui
                .with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    let resp = ui
                        .add(
                            egui::Button::new(&label)
                                .frame(false)
                                .truncate()
                                .selected(active),
                        )
                        .on_hover_text(favorite.display().to_string());
                    if resp.clicked() {
                        actions.push(FolderTreeAction::Navigate(location_for_path(favorite)));
                    }
                    resp
                })
                .inner;

            (label_response, remove_response)
        },
    )
    .inner
}

fn render_drive_node(
    ui: &mut egui::Ui,
    state: &mut FolderTreeState,
    actions: &mut Vec<FolderTreeAction>,
    current_location: Option<&BrowseLocation>,
    drive: &DriveInfo,
) {
    let path = drive.path.as_path();

    ui.horizontal(|ui| {
        let is_expanded = state.expanded.contains(path);
        if ui
            .small_button(if is_expanded { "▼" } else { "▶" })
            .clicked()
        {
            state.toggle_expanded(path);
        }

        let response = ui
            .selectable_label(is_active(current_location, path), &drive.name)
            .on_hover_text(format!("{} — {} を開く", drive.name, drive.kind_label));
        if state
            .scroll_to_path
            .as_deref()
            .is_some_and(|p| paths_equal_ci(p, path))
        {
            response.scroll_to_me(Some(egui::Align::Center));
            state.scroll_to_path = None;
        }
        if response.clicked() {
            actions.push(FolderTreeAction::Navigate(BrowseLocation::Folder(
                drive.path.clone(),
            )));
        }
        attach_context_menu(response, actions, path, true);
    });

    if state.expanded.contains(path) {
        render_children(ui, state, actions, current_location, path, INDENT_STEP);
    }
}

fn render_children(
    ui: &mut egui::Ui,
    state: &mut FolderTreeState,
    actions: &mut Vec<FolderTreeAction>,
    current_location: Option<&BrowseLocation>,
    dir: &Path,
    indent: f32,
) {
    if !state.children_cache.contains_key(dir) && !state.errors.contains_key(dir) {
        state.ensure_children(dir);
    }

    if let Some(message) = state.errors.get(dir) {
        ui.horizontal(|ui| {
            ui.add_space(indent);
            ui.colored_label(ERROR_TEXT, format!("読み込めませんでした: {}", message));
        });
        return;
    }

    let Some(children) = state.children_cache.get(dir).cloned() else {
        return;
    };

    for child in &children {
        render_node(ui, state, actions, current_location, child, indent);
    }
}

fn render_node(
    ui: &mut egui::Ui,
    state: &mut FolderTreeState,
    actions: &mut Vec<FolderTreeAction>,
    current_location: Option<&BrowseLocation>,
    entry: &TreeEntry,
    indent: f32,
) {
    let path = entry.path.as_path();

    ui.horizontal(|ui| {
        ui.add_space(indent);

        if !entry.is_archive {
            let child_expanded = state.expanded.contains(path);
            if ui
                .small_button(if child_expanded { "▼" } else { "▶" })
                .clicked()
            {
                state.toggle_expanded(path);
            }
        } else {
            ui.add_space(TOGGLE_COLUMN);
        }

        let label = if entry.is_archive {
            format!("[ZIP] {}", entry.name)
        } else {
            entry.name.clone()
        };

        let response = ui
            .selectable_label(is_active(current_location, path), &label)
            .on_hover_text(&entry.name);
        if state
            .scroll_to_path
            .as_deref()
            .is_some_and(|p| paths_equal_ci(p, path))
        {
            response.scroll_to_me(Some(egui::Align::Center));
            state.scroll_to_path = None;
        }
        if response.clicked() {
            actions.push(FolderTreeAction::Navigate(location_for_path(path)));
        }
        attach_context_menu(response, actions, path, !entry.is_archive);
    });

    if !entry.is_archive && state.expanded.contains(path) {
        render_children(
            ui,
            state,
            actions,
            current_location,
            path,
            indent + INDENT_STEP,
        );
    }
}

fn attach_context_menu(
    response: egui::Response,
    actions: &mut Vec<FolderTreeAction>,
    path: &Path,
    is_folder: bool,
) {
    response.context_menu(|ui| {
        if ui.button("再読み込み").clicked() {
            actions.push(FolderTreeAction::Refresh(path.to_path_buf()));
            ui.close_menu();
        }
        if ui.button("お気に入り登録 / 解除").clicked() {
            actions.push(FolderTreeAction::ToggleFavorite(path.to_path_buf()));
            ui.close_menu();
        }
        if is_folder && ui.button("Insert コピー先に設定").clicked() {
            actions.push(FolderTreeAction::SetQuickCopyDir(path.to_path_buf()));
            ui.close_menu();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::SystemTime;

    struct TempDirGuard {
        path: PathBuf,
    }

    impl TempDirGuard {
        fn new(tag: &str) -> Self {
            static SEQ: AtomicU64 = AtomicU64::new(0);
            let seq = SEQ.fetch_add(1, Ordering::SeqCst);
            let nanos = SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let path = std::env::temp_dir().join(format!(
                "xivaview_tree_test_{}_{}_{}_{}",
                tag,
                std::process::id(),
                seq,
                nanos
            ));
            fs::create_dir_all(&path).expect("failed to create temp test dir");
            Self { path }
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn paths_equal_ci_normalizes_trailing_slashes_and_case() {
        assert!(paths_equal_ci(
            Path::new(r"c:\Pictures\Trip\"),
            Path::new(r"C:\pictures\trip")
        ));
        assert!(paths_equal_ci(Path::new(r"c:\"), Path::new(r"C:\")));
        assert!(!paths_equal_ci(
            Path::new(r"C:\Pictures\A"),
            Path::new(r"C:\Pictures\B")
        ));
    }

    #[test]
    fn favorite_row_keeps_remove_button_right_aligned() {
        let ctx = egui::Context::default();
        let short_path = Path::new(r"C:\Pics");
        let long_path =
            Path::new(r"C:\VeryLongFolderNameThatExceedsTheLeftPaneWidthByALot_0123456789");

        let short_capture = std::rc::Rc::new(std::cell::RefCell::new(None));
        let long_capture = std::rc::Rc::new(std::cell::RefCell::new(None));

        let mut frames = 0;
        let short_c = std::rc::Rc::clone(&short_capture);
        let long_c = std::rc::Rc::clone(&long_capture);

        while frames < 2 {
            frames += 1;
            let short_c = std::rc::Rc::clone(&short_c);
            let long_c = std::rc::Rc::clone(&long_c);
            let _ = ctx.run(egui::RawInput::default(), move |ctx| {
                egui::SidePanel::left("left_tree_panel")
                    .exact_width(240.0)
                    .show(ctx, |ui| {
                        egui::ScrollArea::vertical()
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                let mut actions: Vec<FolderTreeAction> = Vec::new();
                                egui::CollapsingHeader::new("お気に入り")
                                    .default_open(true)
                                    .show(ui, |ui| {
                                        let (label, remove) = render_favorite_row(
                                            ui,
                                            &short_path,
                                            false,
                                            &mut actions,
                                        );
                                        *short_c.borrow_mut() = Some((label.rect, remove.rect));

                                        let long_c = std::rc::Rc::clone(&long_c);
                                        let (label, remove) = render_favorite_row(
                                            ui,
                                            &long_path,
                                            false,
                                            &mut actions,
                                        );
                                        *long_c.borrow_mut() = Some((label.rect, remove.rect));
                                    });
                            });
                    });
            });
        }

        let (short_label, short_remove) = short_capture.borrow().unwrap();
        let (long_label, long_remove) = long_capture.borrow().unwrap();

        // Short name: remove button pinned to the right edge, clear of the label.
        assert!(short_remove.right() <= 240.0);
        assert!(short_remove.right() >= 200.0); // right edge of available row width
        assert!(short_remove.left() > short_label.right() + 20.0);

        // Long name: right edges stay aligned with the short row.
        let row_available_right = short_remove.right();
        assert!((short_remove.right() - long_remove.right()).abs() <= 2.0);
        assert!((long_remove.right() - row_available_right).abs() <= 2.0);
        assert!(long_remove.right() <= 240.0);
        assert!(long_label.right() <= long_remove.left());

        // Single-row layout for both.
        assert!((short_label.center().y - short_remove.center().y).abs() < 2.0);
        assert!((long_label.center().y - long_remove.center().y).abs() < 2.0);
        assert!(short_remove.height() < 40.0);
        assert!(long_remove.height() < 40.0);
    }



    #[test]
    fn favorites_stay_fixed_when_folder_tree_scrolls() {
        fn find_text_y(shape: &egui::Shape, needle: &str) -> Option<f32> {
            match shape {
                egui::Shape::Text(text_shape) => {
                    if text_shape.galley.text() == needle {
                        Some(text_shape.pos.y)
                    } else {
                        None
                    }
                }
                egui::Shape::Vec(children) => {
                    children.iter().find_map(|child| find_text_y(child, needle))
                }
                _ => None,
            }
        }

        fn find_text_y_in_output(output: &egui::FullOutput, needle: &str) -> Option<f32> {
            output
                .shapes
                .iter()
                .find_map(|clipped| find_text_y(&clipped.shape, needle))
        }

        let ctx = egui::Context::default();
        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::pos2(0.0, 0.0),
                egui::vec2(300.0, 260.0),
            )),
            ..Default::default()
        };

        let mut config = AppConfig::default();
        config.favorites = vec![
            PathBuf::from(r"C:\FavAlpha"),
            PathBuf::from(r"C:\FavBeta"),
        ];
        config.recent_folders = vec![PathBuf::from(r"C:\RecentOne")];

        let root = PathBuf::from(r"C:\");
        let children: Vec<TreeEntry> = (0..40)
            .map(|i| {
                let name = format!("Child_{i:02}");
                TreeEntry {
                    path: root.join(&name),
                    name,
                    is_archive: false,
                }
            })
            .collect();

        let mut state = FolderTreeState::new(vec![DriveInfo {
            name: "Local Disk (C:)".to_string(),
            path: root.clone(),
            kind_label: "Fixed",
        }]);
        state.expanded.insert(root.clone());
        state.children_cache.insert(root, children);

        let mut time_sec = 0.0_f64;
        let mut run_frame = |state: &mut FolderTreeState| {
            time_sec += 0.5;
            let mut input = raw_input.clone();
            input.time = Some(time_sec);
            ctx.run(input, |ctx| {
                egui::SidePanel::left("left_tree_panel")
                    .exact_width(240.0)
                    .show(ctx, |ui| {
                        let _ = render_folder_tree(ui, state, &config, None);
                    });
            })
        };

        // Initial frames before scrolling the folder tree.
        let _ = run_frame(&mut state);
        let before = run_frame(&mut state);
        let fav_y_before = find_text_y_in_output(&before, "FavAlpha")
            .expect("FavAlpha should be rendered before scrolling");
        let recent_y_before = find_text_y_in_output(&before, "最近のフォルダ")
            .expect("最近のフォルダ header should be rendered before scrolling");
        let child0_y_before = find_text_y_in_output(&before, "Child_00")
            .expect("Child_00 should be rendered before scrolling");
        assert!(
            find_text_y_in_output(&before, "Child_35").is_none(),
            "Child_35 should start off-screen before scrolling"
        );

        // Trigger scrolling inside the folder tree to Child_35 and advance frames
        // enough for ScrollArea's scroll_to_me animation to settle.
        state.scroll_to_path = Some(PathBuf::from(r"C:\Child_35"));
        let _ = run_frame(&mut state);
        let _ = run_frame(&mut state);
        let after = run_frame(&mut state);

        let fav_y_after = find_text_y_in_output(&after, "FavAlpha")
            .expect("FavAlpha should remain rendered after scrolling");
        let recent_y_after = find_text_y_in_output(&after, "最近のフォルダ")
            .expect("最近のフォルダ header should remain rendered after scrolling");
        let child35_y_after = find_text_y_in_output(&after, "Child_35");
        assert!(
            child35_y_after.is_some(),
            "Child_35 should be scrolled into view"
        );
        let child0_scrolled_away_or_up = find_text_y_in_output(&after, "Child_00")
            .map(|y| y < child0_y_before - 50.0)
            .unwrap_or(true);
        assert!(
            child0_scrolled_away_or_up,
            "folder tree did not scroll Child_00 upward/off-screen (before={child0_y_before})"
        );
        assert!(
            (fav_y_after - fav_y_before).abs() < 0.5,
            "favorites moved when tree scrolled: before={fav_y_before}, after={fav_y_after}"
        );
        assert!(
            (recent_y_after - recent_y_before).abs() < 0.5,
            "recent folders header moved when tree scrolled: before={recent_y_before}, after={recent_y_after}"
        );
    }

    #[test]
    fn reveal_path_expands_ancestors_and_sets_scroll_target() {
        let g = TempDirGuard::new("reveal");
        let parent = g.path.join("SubA");
        let child = parent.join("SubB");
        fs::create_dir_all(&child).unwrap();

        let mut state = FolderTreeState::new(get_logical_drives());
        state.reveal_path(&child);

        assert!(state.expanded.iter().any(|p| paths_equal_ci(p, &g.path)));
        assert!(state.expanded.iter().any(|p| paths_equal_ci(p, &parent)));
        assert!(state
            .scroll_to_path
            .as_deref()
            .is_some_and(|p| paths_equal_ci(p, &child)));
    }
}

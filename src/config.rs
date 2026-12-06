//! Configuration persistence and helpers for `XiVaView`.
//!
//! The configuration lives in the user's config directory (via the
//! `directories` crate) as `XiVaView\config\config.toml`. Loading never fails:
//! anything unreadable or malformed simply falls back to defaults.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::model::{SortKey, SortOrder};

/// Maximum number of folder paths kept in `AppConfig::recent_folders`.
pub const RECENT_FOLDERS_LIMIT: usize = 20;

/// Persistent user settings for `XiVaView`.
///
/// All fields are optional in TOML: any missing key falls back to the value
/// produced by [`AppConfig::default`].
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    /// Initial width of the main window.
    pub window_width: f32,
    /// Initial height of the main window.
    pub window_height: f32,
    /// Width of the left (tree) pane.
    pub left_pane_width: f32,
    /// Width of the file list pane placed beside the folder tree.
    pub file_list_pane_width: f32,
    /// Whether the file list pane is visible.
    pub show_file_list_pane: bool,
    /// Width of the right (details) pane.
    pub right_pane_width: f32,
    /// Whether the right pane is visible.
    pub show_right_pane: bool,
    /// Thumbnail box size in logical pixels.
    pub thumb_size: f32,
    /// Default sort key.
    pub sort_key: SortKey,
    /// Default sort direction.
    pub sort_order: SortOrder,
    /// Folder or archive to open on startup.
    pub last_folder: Option<PathBuf>,
    /// User-marked favorites.
    pub favorites: Vec<PathBuf>,
    /// Most recently visited folders (newest first).
    pub recent_folders: Vec<PathBuf>,
    /// Pre-configured destination folder for the `Insert` quick-copy key.
    pub quick_copy_dir: Option<PathBuf>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            window_width: 1280.0,
            window_height: 820.0,
            left_pane_width: 240.0,
            file_list_pane_width: 340.0,
            show_file_list_pane: true,
            right_pane_width: 320.0,
            show_right_pane: true,
            thumb_size: 160.0,
            sort_key: SortKey::Name,
            sort_order: SortOrder::Asc,
            last_folder: None,
            favorites: Vec::new(),
            recent_folders: Vec::new(),
            quick_copy_dir: None,
        }
    }
}

/// Absolute path of the user configuration file, if it can be determined.
///
/// Returns `None` when the platform user configuration directory is unavailable.
pub fn config_file_path() -> Option<PathBuf> {
    directories::ProjectDirs::from("", "", "XiVaView")
        .map(|dirs| dirs.config_dir().join("config.toml"))
}

/// Loads the configuration from disk.
///
/// Missing files, unreadable files and malformed TOML all result in
/// [`AppConfig::default`]; no error is ever surfaced to the caller.
pub fn load_config() -> AppConfig {
    let Some(path) = config_file_path() else {
        return AppConfig::default();
    };

    let Ok(raw) = fs::read_to_string(&path) else {
        return AppConfig::default();
    };

    match toml::from_str::<AppConfig>(&raw) {
        Ok(cfg) => cfg,
        Err(err) => {
            eprintln!("XiVaView: failed to parse {:?}: {err}; using defaults", path);
            AppConfig::default()
        }
    }
}

/// Serializes `cfg` and writes it to [`config_file_path`].
///
/// Parent directories are created as needed. Returns an `Err` describing the
/// failure instead of panicking.
pub fn save_config(cfg: &AppConfig) -> Result<(), String> {
    let path = config_file_path().ok_or_else(|| "no config directory available".to_string())?;

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("could not create {:?}: {e}", parent))?;
    }

    let serialized =
        toml::to_string_pretty(cfg).map_err(|e| format!("could not serialize config: {e}"))?;

    fs::write(&path, serialized).map_err(|e| format!("could not write {:?}: {e}", path))?;

    Ok(())
}

impl AppConfig {
    /// Records `path` as the most recently used folder.
    ///
    /// Existing occurrences are removed first so the list never contains
    /// duplicates, then the path is inserted at index 0 and the list is capped
    /// at [`RECENT_FOLDERS_LIMIT`] items.
    pub fn add_recent(&mut self, path: PathBuf) {
        self.recent_folders.retain(|p| p != &path);
        self.recent_folders.insert(0, path);
        self.recent_folders.truncate(RECENT_FOLDERS_LIMIT);
    }

    /// Adds `path` to `favorites` or removes it if already present.
    ///
    /// Returns `true` when the path was added, `false` when it was removed.
    pub fn toggle_favorite(&mut self, path: PathBuf) -> bool {
        match self.favorites.iter().position(|p| p == &path) {
            Some(idx) => {
                self.favorites.remove(idx);
                false
            }
            None => {
                self.favorites.push(path);
                true
            }
        }
    }

    /// Whether `path` has been marked as a favorite.
    pub fn is_favorite(&self, path: &Path) -> bool {
        self.favorites.iter().any(|p| p == path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_config_toml_round_trip() {
        let cfg = AppConfig {
            window_width: 1920.0,
            window_height: 1080.0,
            left_pane_width: 300.0,
            file_list_pane_width: 380.0,
            show_file_list_pane: false,
            right_pane_width: 400.0,
            show_right_pane: false,
            thumb_size: 256.0,
            sort_key: SortKey::Size,
            sort_order: SortOrder::Desc,
            last_folder: Some(PathBuf::from("C:\\Pictures")),
            favorites: vec![PathBuf::from("C:\\Pictures"), PathBuf::from("D:\\Work")],
            recent_folders: vec![PathBuf::from("C:\\Pictures")],
            quick_copy_dir: Some(PathBuf::from("D:\\Selected")),
        };

        let serialized = toml::to_string_pretty(&cfg).expect("serialize");
        let parsed: AppConfig = toml::from_str(&serialized).expect("deserialize");

        assert_eq!(parsed.window_width, cfg.window_width);
        assert_eq!(parsed.window_height, cfg.window_height);
        assert_eq!(parsed.left_pane_width, cfg.left_pane_width);
        assert_eq!(parsed.file_list_pane_width, cfg.file_list_pane_width);
        assert_eq!(parsed.show_file_list_pane, cfg.show_file_list_pane);
        assert_eq!(parsed.right_pane_width, cfg.right_pane_width);
        assert_eq!(parsed.show_right_pane, cfg.show_right_pane);
        assert_eq!(parsed.thumb_size, cfg.thumb_size);
        assert_eq!(parsed.sort_key, cfg.sort_key);
        assert_eq!(parsed.sort_order, cfg.sort_order);
        assert_eq!(parsed.last_folder, cfg.last_folder);
        assert_eq!(parsed.favorites, cfg.favorites);
        assert_eq!(parsed.recent_folders, cfg.recent_folders);
        assert_eq!(parsed.quick_copy_dir, cfg.quick_copy_dir);
    }

    #[test]
    fn add_recent_deduplicates_and_caps() {
        let mut cfg = AppConfig::default();
        assert!(cfg.recent_folders.is_empty());

        for i in 0..25u32 {
            cfg.add_recent(PathBuf::from(format!("folder_{i}")));
        }
        assert_eq!(cfg.recent_folders.len(), RECENT_FOLDERS_LIMIT);
        // The most recently added folders are at the front, oldest are dropped.
        assert_eq!(
            cfg.recent_folders,
            (5..25u32).rev().map(|i| PathBuf::from(format!("folder_{i}"))).collect::<Vec<_>>()
        );

        // Re-adding an existing entry moves it to the front without growing.
        cfg.add_recent(PathBuf::from("folder_10"));
        assert_eq!(cfg.recent_folders.len(), RECENT_FOLDERS_LIMIT);
        assert_eq!(cfg.recent_folders[0], PathBuf::from("folder_10"));
        assert_eq!(
            cfg.recent_folders
                .iter()
                .filter(|p| *p == &PathBuf::from("folder_10"))
                .count(),
            1
        );
    }

    #[test]
    fn toggle_favorite_tracks_state() {
        let mut cfg = AppConfig::default();
        let path = Path::new("C:\\Pictures\\Trip");

        assert!(!cfg.is_favorite(path));
        assert!(cfg.toggle_favorite(path.to_path_buf()));
        assert!(cfg.is_favorite(path));

        assert!(!cfg.toggle_favorite(path.to_path_buf()));
        assert!(!cfg.is_favorite(path));
        assert!(cfg.favorites.is_empty());

        // Multiple distinct favorites coexist.
        let other = PathBuf::from("D:\\Projects");
        assert!(cfg.toggle_favorite(path.to_path_buf()));
        assert!(cfg.toggle_favorite(other.clone()));
        assert!(cfg.is_favorite(path));
        assert!(cfg.is_favorite(&other));
        assert_eq!(cfg.favorites.len(), 2);
    }
}

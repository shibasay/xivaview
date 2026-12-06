//! Filesystem helpers for `ViXmodoki` (Windows-oriented).
//!
//! Provides drive enumeration, tree/media listing, and default-app launchers.
//! Non-Windows platforms degrade gracefully.

use std::fs;
use std::path::{Path, PathBuf};

use crate::model::{classify_extension, natural_cmp, EntrySource, MediaEntry, MediaKind};

/// A logical drive visible to the system, with a human-readable label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriveInfo {
    /// Display name, e.g. `"Local Disk (C:)"`.
    pub name: String,
    /// Root path, e.g. `"C:\\"`.
    pub path: PathBuf,
    /// Category label used to build `name`.
    pub kind_label: &'static str,
}

/// A child entry of a directory: a subfolder, or an archive file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeEntry {
    /// Display name (file or folder name).
    pub name: String,
    /// Full path of the entry.
    pub path: PathBuf,
    /// `true` when the entry is an archive (ZIP / CBZ).
    pub is_archive: bool,
}

/// Enumerates logical drives available on the system.
///
/// On Windows this returns one [`DriveInfo`] per detected drive type,
/// skipping `DRIVE_UNKNOWN` and `DRIVE_NO_ROOT_DIR`. It never touches the
/// filesystem (`exists`/`read_dir`) so disconnected network drives cannot stall.
pub fn get_logical_drives() -> Vec<DriveInfo> {
    #[cfg(windows)]
    {
        use windows::core::{HSTRING, PCWSTR};
        use windows::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};

        // Standard Win32 GetDriveTypeW return codes (WinBase.h).
        const DRIVE_REMOVABLE: u32 = 2;
        const DRIVE_FIXED: u32 = 3;
        const DRIVE_REMOTE: u32 = 4;
        const DRIVE_CDROM: u32 = 5;
        const DRIVE_RAMDISK: u32 = 6;

        let mut drives = Vec::new();
        let bits = unsafe { GetLogicalDrives() };
        if bits == 0 {
            return drives;
        }

        for i in 0..26u32 {
            if bits & (1u32 << i) == 0 {
                continue;
            }
            let letter = (b'A' as u32 + i) as u8 as char;
            let root_str = format!("{}:\\", letter);

            let drive_type = unsafe {
                let h = HSTRING::from(&root_str);
                GetDriveTypeW(PCWSTR(h.as_ptr()))
            };

            let kind_label: &'static str = match drive_type {
                DRIVE_FIXED => "Local Disk",
                DRIVE_REMOVABLE => "Removable",
                DRIVE_REMOTE => "Network",
                DRIVE_CDROM => "CD/DVD",
                DRIVE_RAMDISK => "RAM Disk",
                // DRIVE_UNKNOWN (0) and DRIVE_NO_ROOT_DIR (1): skip.
                _ => continue,
            };

            drives.push(DriveInfo {
                name: format!("{} ({}:)", kind_label, letter),
                path: PathBuf::from(root_str),
                kind_label,
            });
        }

        drives
    }

    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

/// Lists the immediate children of `dir`: subfolders plus archive files (ZIP/CBZ).
///
/// Folders come first, sorted by name; archives follow, sorted by name.
pub fn list_tree_children(dir: &Path) -> Result<Vec<TreeEntry>, String> {
    let entries = fs::read_dir(dir)
        .map_err(|e| format!("Failed to read directory '{}': {}", dir.display(), e))?;

    let mut out: Vec<TreeEntry> = Vec::new();

    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };

        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let path = entry.path();

        if file_type.is_dir() {
            out.push(TreeEntry {
                name,
                path,
                is_archive: false,
            });
        } else if file_type.is_file() {
            if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
                if classify_extension(ext) == Some(MediaKind::Archive) {
                    out.push(TreeEntry {
                        name,
                        path,
                        is_archive: true,
                    });
                }
            }
        }
    }

    out.sort_by(|a, b| {
        a.is_archive
            .cmp(&b.is_archive)
            .then_with(|| natural_cmp(&a.name, &b.name))
    });
    Ok(out)
}

/// Lists media entries (images, videos, archives) directly inside `dir`.
///
/// Sorted by natural (human) name ordering.
pub fn list_folder_media(dir: &Path) -> Result<Vec<MediaEntry>, String> {
    let entries = fs::read_dir(dir)
        .map_err(|e| format!("Failed to read directory '{}': {}", dir.display(), e))?;

    let mut out: Vec<MediaEntry> = Vec::new();

    for entry in entries.flatten() {
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }

        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let path = entry.path();

        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
            continue;
        };

        let Some(kind) = classify_extension(ext) else {
            continue;
        };

        let size = meta.len();
        let modified_unix = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);

        let extension = ext.to_ascii_lowercase();

        out.push(MediaEntry {
            source: EntrySource::File(path),
            name,
            kind,
            size,
            modified_unix,
            extension,
        });
    }

    out.sort_by(|a, b| natural_cmp(&a.name, &b.name));
    Ok(out)
}

/// Opens `path` with its registered default application.
pub fn open_with_default_app(path: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use windows::core::{w, HSTRING, PCWSTR};
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

        let handle = unsafe {
            let h = HSTRING::from(path);
            ShellExecuteW(
                None,
                w!("open"),
                PCWSTR(h.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };

        if handle.0 as isize > 32 {
            Ok(())
        } else {
            Err(format!("Failed to open '{}' (code {}).", path.display(), handle.0 as isize))
        }
    }

    #[cfg(not(windows))]
    {
        let _ = path;
        Err("Unsupported platform".to_string())
    }
}

/// Reveals `path` in Windows Explorer (selects it, does not open it).
pub fn reveal_in_explorer(path: &Path) -> Result<(), String> {
    std::process::Command::new("explorer.exe")
        .arg(format!("/select,{}", path.display()))
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Failed to launch explorer: {}", e))
}

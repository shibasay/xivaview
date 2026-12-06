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
        use windows::Win32::Storage::FileSystem::{
            GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
        };
        use windows::Win32::System::Diagnostics::Debug::{
            SetThreadErrorMode, SEM_FAILCRITICALERRORS, THREAD_ERROR_MODE,
        };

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

        // Suppress OS "Insert disk" popups while querying removable media labels.
        let mut prev_error_mode = THREAD_ERROR_MODE(0);
        let error_mode_changed = unsafe {
            SetThreadErrorMode(SEM_FAILCRITICALERRORS, Some(&mut prev_error_mode)).is_ok()
        };

        for i in 0..26u32 {
            if bits & (1u32 << i) == 0 {
                continue;
            }
            let letter = (b'A' as u32 + i) as u8 as char;
            let root_str = format!("{}:\\", letter);
            let h = HSTRING::from(&root_str);

            let drive_type = unsafe { GetDriveTypeW(PCWSTR(h.as_ptr())) };

            let kind_label: &'static str = match drive_type {
                DRIVE_FIXED => "ローカル ディスク",
                DRIVE_REMOVABLE => "リムーバブル ディスク",
                DRIVE_REMOTE => "ネットワーク ドライブ",
                DRIVE_CDROM => "CD/DVD ドライブ",
                DRIVE_RAMDISK => "RAM ディスク",
                // DRIVE_UNKNOWN (0) and DRIVE_NO_ROOT_DIR (1): skip.
                _ => continue,
            };

            // Query volume label only for fast local/removable/RAM drives so
            // disconnected network drives or empty optical drives never stall.
            let volume_label = if matches!(drive_type, DRIVE_FIXED | DRIVE_REMOVABLE | DRIVE_RAMDISK)
            {
                let mut vol_buf = [0u16; 261];
                let ok = unsafe {
                    GetVolumeInformationW(
                        PCWSTR(h.as_ptr()),
                        Some(&mut vol_buf),
                        None,
                        None,
                        None,
                        None,
                    )
                    .is_ok()
                };
                if ok {
                    let len = vol_buf.iter().position(|&c| c == 0).unwrap_or(vol_buf.len());
                    let label = String::from_utf16_lossy(&vol_buf[..len]).trim().to_string();
                    if label.is_empty() {
                        None
                    } else {
                        Some(label)
                    }
                } else {
                    None
                }
            } else {
                None
            };

            drives.push(DriveInfo {
                name: format_drive_display_name(volume_label.as_deref(), kind_label, letter),
                path: PathBuf::from(root_str),
                kind_label,
            });
        }

        if error_mode_changed {
            unsafe {
                let _ = SetThreadErrorMode(prev_error_mode, None);
            }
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

/// Formats a drive display name using its Windows volume label when present,
/// falling back to `kind_label` (e.g. `"Windows (C:)"` or `"ローカル ディスク (D:)"`).
pub fn format_drive_display_name(
    volume_label: Option<&str>,
    kind_label: &str,
    letter: char,
) -> String {
    match volume_label.map(str::trim).filter(|s| !s.is_empty()) {
        Some(label) => format!("{} ({}:)", label, letter),
        None => format!("{} ({}:)", kind_label, letter),
    }
}

/// Formats a Unix timestamp (`seconds since 1970-01-01 UTC`) in the host
/// Windows local timezone as `YYYY/MM/DD HH:MM` (or `YYYY/MM/DD HH:MM:SS`
/// when `include_seconds` is `true`). Returns `"-"` for `<= 0`.
pub fn format_modified_local(unix_secs: i64, include_seconds: bool) -> String {
    if unix_secs <= 0 {
        return "-".to_string();
    }

    #[cfg(windows)]
    {
        use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
        use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};

        let ticks = (unix_secs as u64)
            .saturating_add(11_644_473_600)
            .saturating_mul(10_000_000);
        let ft = FILETIME {
            dwLowDateTime: (ticks & 0xFFFF_FFFF) as u32,
            dwHighDateTime: (ticks >> 32) as u32,
        };

        let mut utc_st = SYSTEMTIME::default();
        let mut local_st = SYSTEMTIME::default();
        let ok = unsafe {
            FileTimeToSystemTime(&ft, &mut utc_st).is_ok()
                && SystemTimeToTzSpecificLocalTime(None, &utc_st, &mut local_st).is_ok()
        };
        if ok {
            return if include_seconds {
                format!(
                    "{:04}/{:02}/{:02} {:02}:{:02}:{:02}",
                    local_st.wYear,
                    local_st.wMonth,
                    local_st.wDay,
                    local_st.wHour,
                    local_st.wMinute,
                    local_st.wSecond
                )
            } else {
                format!(
                    "{:04}/{:02}/{:02} {:02}:{:02}",
                    local_st.wYear,
                    local_st.wMonth,
                    local_st.wDay,
                    local_st.wHour,
                    local_st.wMinute
                )
            };
        }
    }

    format_modified_utc_fallback(unix_secs, include_seconds)
}

fn format_modified_utc_fallback(unix_secs: i64, include_seconds: bool) -> String {
    let days = unix_secs.div_euclid(86_400);
    let secs_of_day = unix_secs.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    let hour = secs_of_day / 3600;
    let minute = (secs_of_day % 3600) / 60;
    let second = secs_of_day % 60;

    if include_seconds {
        format!(
            "{:04}/{:02}/{:02} {:02}:{:02}:{:02}",
            year, month, day, hour, minute, second
        )
    } else {
        format!(
            "{:04}/{:02}/{:02} {:02}:{:02}",
            year, month, day, hour, minute
        )
    }
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 {
        z.div_euclid(146_097)
    } else {
        (z - 146_096).div_euclid(146_097)
    };
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = if month <= 2 { y + 1 } else { y };
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_modified_local_handles_zero_and_valid_timestamps() {
        assert_eq!(format_modified_local(0, false), "-");
        assert_eq!(format_modified_local(-5, true), "-");

        let short = format_modified_local(1_700_000_000, false);
        assert_eq!(short.len(), 16);
        assert_eq!(short.as_bytes()[4], b'/');
        assert_eq!(short.as_bytes()[7], b'/');
        assert_eq!(short.as_bytes()[10], b' ');
        assert_eq!(short.as_bytes()[13], b':');

        let long = format_modified_local(1_700_000_000, true);
        assert_eq!(long.len(), 19);
        assert_eq!(long.as_bytes()[16], b':');
    }

    #[test]
    fn format_drive_display_name_prefers_volume_label() {
        assert_eq!(
            format_drive_display_name(Some("Windows"), "ローカル ディスク", 'C'),
            "Windows (C:)"
        );
        assert_eq!(
            format_drive_display_name(Some("  DataSSD  "), "ローカル ディスク", 'F'),
            "DataSSD (F:)"
        );
        assert_eq!(
            format_drive_display_name(Some("   "), "ローカル ディスク", 'D'),
            "ローカル ディスク (D:)"
        );
        assert_eq!(
            format_drive_display_name(None, "ネットワーク ドライブ", 'Z'),
            "ネットワーク ドライブ (Z:)"
        );
    }
}

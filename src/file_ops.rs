//! File operations for `XiVaView` (recycle-bin deletion, rename, copy, move,
//! and native folder picking).

use std::path::{Path, PathBuf};

/// Deletion strategy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeleteMode {
    /// Default safe delete: moves to the Windows Recycle Bin.
    RecycleBin,
    /// Special irreversible delete: removes directly from disk.
    Permanent,
}

/// Explorer-style clipboard operation kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardOp {
    Copy,
    Cut,
}

/// In-app file clipboard entry for Copy / Cut -> Paste workflows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileClipboard {
    pub op: ClipboardOp,
    pub path: PathBuf,
    pub display_name: String,
}

/// Characters forbidden in Windows file names.
const FORBIDDEN_CHARS: &[char] = &['<', '>', ':', '"', '|', '?', '*'];

/// Windows reserved DOS device names.
const RESERVED_WORDS: &[&str] = &["CON", "PRN", "AUX", "NUL"];

/// Indexed Windows reserved device prefixes (`COM1`..=`COM9`, `LPT1`..=`LPT9`).
const RESERVED_INDEXED_PREFIXES: &[&str] = &["COM", "LPT"];

/// Fallback suffix index when `1..=10_000` are all taken.
const FALLBACK_INDEX: usize = 10_001;

/// Returns `true` if `stem` matches a Windows reserved device name.
fn is_windows_reserved_name(stem: &str) -> bool {
    let upper = stem.to_ascii_uppercase();

    if RESERVED_WORDS.iter().any(|word| *word == upper) {
        return true;
    }

    RESERVED_INDEXED_PREFIXES.iter().any(|prefix| {
        let Some(rest) = upper.strip_prefix(prefix) else {
            return false;
        };
        let mut chars = rest.chars();
        matches!((chars.next(), chars.next()), (Some('1'..='9'), None))
    })
}

/// Validates a new file name against Windows naming rules.
pub fn validate_new_filename(name: &str) -> Result<String, String> {
    if name.trim().is_empty() {
        return Err("ファイル名を入力してください".to_string());
    }

    if name == "." || name == ".." {
        return Err("'.' や '..' はファイル名に使用できません".to_string());
    }

    if name.contains('/') || name.contains('\\') {
        return Err("ファイル名に '/' や '\\' は使用できません".to_string());
    }

    if name.chars().any(|c| FORBIDDEN_CHARS.contains(&c)) {
        return Err(
            "ファイル名に使用できない文字 (< > : \" / \\ | ? *) が含まれています".to_string(),
        );
    }

    if name.chars().any(|c| c < '\u{20}') {
        return Err("ファイル名に制御文字は使用できません".to_string());
    }

    if name.ends_with('.') || name.ends_with(' ') {
        return Err("ファイル名の末尾にピリオドや空白は使用できません".to_string());
    }

    let stem = name.split('.').next().unwrap_or("");
    if is_windows_reserved_name(stem) {
        return Err(format!(
            "'{}' は Windows の予約語のため使用できません",
            stem
        ));
    }

    Ok(name.to_string())
}

/// Computes a non-colliding destination path under `dest_dir` by appending
/// `" (1)"`, `" (2)"`, ... before the extension (for files) or at the end of
/// the full name (for directories, so names like `v1.0` become `v1.0 (1)`).
pub fn unique_dest_path_for(dest_dir: &Path, filename: &str, is_dir: bool) -> PathBuf {
    let candidate = dest_dir.join(filename);
    if !candidate.exists() {
        return candidate;
    }

    let (stem, ext) = if is_dir {
        (filename.to_string(), None)
    } else {
        let path = Path::new(filename);
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| s.to_string());
        (stem, ext)
    };

    for i in 1..=10_000usize {
        let generated = match &ext {
            Some(e) => format!("{} ({}).{}", stem, i, e),
            None => format!("{} ({})", stem, i),
        };
        let trial = dest_dir.join(generated);
        if !trial.exists() {
            return trial;
        }
    }

    let fallback = match &ext {
        Some(e) => format!("{}_{}.{}", stem, FALLBACK_INDEX, e),
        None => format!("{}_{}", stem, FALLBACK_INDEX),
    };
    dest_dir.join(fallback)
}

/// Computes a non-colliding destination path under `dest_dir` by appending
/// `" (1)"`, `" (2)"`, ... before the extension when necessary.
pub fn unique_dest_path(dest_dir: &Path, filename: &str) -> PathBuf {
    unique_dest_path_for(dest_dir, filename, false)
}

/// Sends `path` to the Windows Recycle Bin.
pub fn move_to_recycle_bin(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Err(format!("ファイルが見つかりません: {}", path.display()));
    }

    trash::delete(path).map_err(|e| format!("ゴミ箱への移動に失敗しました: {}", e))
}

/// Permanently deletes a single file from disk without sending it to the
/// Recycle Bin. Directories are rejected as a safety guard.
pub fn permanently_delete_file(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Err(format!("ファイルが見つかりません: {}", path.display()));
    }
    if !path.is_file() {
        return Err(format!("完全削除はファイルのみ対象です: {}", path.display()));
    }

    std::fs::remove_file(path).map_err(|e| format!("完全削除に失敗しました: {}", e))
}

/// Renames `path` in-place to `new_name` within the same parent folder.
pub fn rename_file(path: &Path, new_name: &str) -> Result<PathBuf, String> {
    let validated = validate_new_filename(new_name)?;

    if !path.exists() {
        return Err(format!("ファイルが見つかりません: {}", path.display()));
    }

    let parent = path
        .parent()
        .ok_or_else(|| "親フォルダを取得できませんでした".to_string())?;

    let target = parent.join(&validated);

    if target == path {
        return Ok(target);
    }

    let is_case_only = path
        .to_string_lossy()
        .eq_ignore_ascii_case(&target.to_string_lossy());

    if target.exists() && !is_case_only {
        return Err(format!("同名のファイルが既に存在します: {}", validated));
    }

    std::fs::rename(path, &target)
        .map_err(|e| format!("名前の変更に失敗しました: {}", e))?;

    Ok(target)
}

/// Creates a new folder named `name` inside `parent_dir`.
///
/// Validates the name via [`validate_new_filename`] and rejects creation when
/// an entry with the same name already exists under `parent_dir`.
pub fn create_directory(parent_dir: &Path, name: &str) -> Result<PathBuf, String> {
    let validated = validate_new_filename(name)?;

    if !parent_dir.is_dir() {
        return Err(format!(
            "親フォルダが存在しません: {}",
            parent_dir.display()
        ));
    }

    let target = parent_dir.join(&validated);

    if target.exists() {
        return Err(format!(
            "同名のファイルまたはフォルダが既に存在します: {}",
            validated
        ));
    }

    std::fs::create_dir(&target)
        .map(|_| target)
        .map_err(|e| format!("フォルダの作成に失敗しました: {}", e))
}

/// Creates a new folder named `base_name` inside `parent_dir`, appending
/// `" (1)"`, `" (2)"`, ... when an entry with that name already exists.
pub fn create_unique_directory(parent_dir: &Path, base_name: &str) -> Result<PathBuf, String> {
    let validated = validate_new_filename(base_name)?;

    if !parent_dir.is_dir() {
        return Err(format!(
            "親フォルダが存在しません: {}",
            parent_dir.display()
        ));
    }

    let target = unique_dest_path_for(parent_dir, &validated, true);

    std::fs::create_dir(&target)
        .map(|_| target)
        .map_err(|e| format!("フォルダの作成に失敗しました: {}", e))
}

/// Copies `src` into `dest_dir`, avoiding overwrites with numbered suffixes.
pub fn copy_file_to_dir(src: &Path, dest_dir: &Path) -> Result<PathBuf, String> {
    if !src.is_file() {
        return Err(format!("コピー元がファイルではありません: {}", src.display()));
    }
    if !dest_dir.is_dir() {
        return Err(format!("コピー先フォルダが存在しません: {}", dest_dir.display()));
    }

    let file_name = src
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "ファイル名の取得に失敗しました".to_string())?;

    let dst = unique_dest_path(dest_dir, file_name);

    std::fs::copy(src, &dst).map_err(|e| format!("コピーに失敗しました: {}", e))?;

    Ok(dst)
}

/// Writes `bytes` into `dest_dir` under a non-colliding filename derived from
/// `filename` (stripping any archive inner folder prefixes).
pub fn copy_bytes_to_dir(bytes: &[u8], filename: &str, dest_dir: &Path) -> Result<PathBuf, String> {
    if !dest_dir.is_dir() {
        return Err(format!("コピー先フォルダが存在しません: {}", dest_dir.display()));
    }

    let leaf = Path::new(filename)
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("image");

    let dst = unique_dest_path(dest_dir, leaf);
    std::fs::write(&dst, bytes).map_err(|e| format!("コピーに失敗しました: {}", e))?;
    Ok(dst)
}

/// Moves `src` into `dest_dir`, falling back to copy + remove across volumes.
pub fn move_file_to_dir(src: &Path, dest_dir: &Path) -> Result<PathBuf, String> {
    if !src.is_file() {
        return Err(format!("移動元がファイルではありません: {}", src.display()));
    }
    if !dest_dir.is_dir() {
        return Err(format!("移動先フォルダが存在しません: {}", dest_dir.display()));
    }

    if let Some(parent) = src.parent() {
        if is_same_path_ci(parent, dest_dir) {
            return Err("移動先が現在のフォルダと同じです".to_string());
        }
    }

    let file_name = src
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "ファイル名の取得に失敗しました".to_string())?;

    let dst = unique_dest_path(dest_dir, file_name);

    if std::fs::rename(src, &dst).is_ok() {
        return Ok(dst);
    }

    if let Err(e) = std::fs::copy(src, &dst) {
        let _ = std::fs::remove_file(&dst);
        return Err(format!("移動(コピー)に失敗しました: {}", e));
    }

    if let Err(e) = std::fs::remove_file(src) {
        let _ = std::fs::remove_file(&dst);
        return Err(format!("移動元の削除に失敗しました: {}", e));
    }

    Ok(dst)
}

/// Returns `true` when `dest_dir` is the same directory as `src_dir` or lies
/// inside `src_dir` (preventing infinite recursion on folder copy/move).
fn is_same_or_descendant_dir(src_dir: &Path, dest_dir: &Path) -> bool {
    if let (Ok(src_c), Ok(dst_c)) = (std::fs::canonicalize(src_dir), std::fs::canonicalize(dest_dir))
    {
        return dst_c == src_c || dst_c.starts_with(&src_c);
    }

    let src_s = src_dir
        .to_string_lossy()
        .trim_end_matches(['\\', '/'])
        .to_ascii_lowercase();
    let dst_s = dest_dir
        .to_string_lossy()
        .trim_end_matches(['\\', '/'])
        .to_ascii_lowercase();
    if dst_s == src_s {
        return true;
    }
    dst_s
        .strip_prefix(&src_s)
        .is_some_and(|rest| rest.starts_with('\\') || rest.starts_with('/'))
}

static TEMP_OP_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Generates a non-colliding sibling temporary path inside `target`'s parent
/// directory for atomic staging or rollback backups.
fn unique_sibling_temp_path(target: &Path, tag: &str) -> Result<PathBuf, String> {
    let parent = target
        .parent()
        .ok_or_else(|| "親フォルダを取得できませんでした".to_string())?;
    let pid = std::process::id();
    for _ in 0..1_000 {
        let seq = TEMP_OP_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let candidate = parent.join(format!(".xivaview_{}_{}_{}.tmp", tag, pid, seq));
        if !candidate.exists() {
            return Ok(candidate);
        }
    }
    Err("一時退避パスの生成に失敗しました".to_string())
}

/// Rejects symlinks / Windows junctions anywhere inside `path` to prevent
/// unintended recursion or destructive operations across link targets.
fn ensure_no_symlinks(path: &Path) -> Result<(), String> {
    let meta = std::fs::symlink_metadata(path)
        .map_err(|e| format!("項目情報の取得に失敗しました ({}): {}", path.display(), e))?;
    if meta.file_type().is_symlink() {
        return Err(format!(
            "シンボリックリンクまたはジャンクションは安全のため対象外です: {}",
            path.display()
        ));
    }
    if meta.file_type().is_dir() {
        let entries = std::fs::read_dir(path)
            .map_err(|e| format!("フォルダの読み取りに失敗しました ({}): {}", path.display(), e))?;
        for entry in entries {
            let entry =
                entry.map_err(|e| format!("フォルダ項目の取得に失敗しました: {}", e))?;
            ensure_no_symlinks(&entry.path())?;
        }
    }
    Ok(())
}

/// Pre-validates a folder merge from `src` into `dst` so symlink or file-vs-dir
/// type collisions fail cleanly before modifying any files.
fn validate_dir_merge(src: &Path, dst: &Path) -> Result<(), String> {
    let src_meta = std::fs::symlink_metadata(src)
        .map_err(|e| format!("項目情報の取得に失敗しました ({}): {}", src.display(), e))?;
    if src_meta.file_type().is_symlink() {
        return Err(format!(
            "シンボリックリンクまたはジャンクションは安全のため対象外です: {}",
            src.display()
        ));
    }
    if !src_meta.file_type().is_dir() {
        return Err(format!("フォルダではありません: {}", src.display()));
    }
    if dst.exists() {
        let dst_meta = std::fs::symlink_metadata(dst)
            .map_err(|e| format!("宛先情報の取得に失敗しました ({}): {}", dst.display(), e))?;
        if dst_meta.file_type().is_symlink() {
            return Err(format!(
                "宛先にシンボリックリンクがあるため上書きできません: {}",
                dst.display()
            ));
        }
        if !dst_meta.file_type().is_dir() {
            return Err(format!(
                "同名のファイルが存在するためフォルダと統合できません: {}",
                dst.display()
            ));
        }
    }

    let entries = std::fs::read_dir(src)
        .map_err(|e| format!("フォルダの読み取りに失敗しました ({}): {}", src.display(), e))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("フォルダ項目の取得に失敗しました: {}", e))?;
        let child_src = entry.path();
        let child_dst = dst.join(entry.file_name());
        let ft = entry
            .file_type()
            .map_err(|e| format!("ファイル種別の取得に失敗しました: {}", e))?;

        if ft.is_symlink() {
            return Err(format!(
                "シンボリックリンクまたはジャンクションは安全のため対象外です: {}",
                child_src.display()
            ));
        }
        if ft.is_dir() {
            validate_dir_merge(&child_src, &child_dst)?;
        } else if child_dst.exists() {
            let dst_meta = std::fs::symlink_metadata(&child_dst).map_err(|e| {
                format!("宛先情報の取得に失敗しました ({}): {}", child_dst.display(), e)
            })?;
            if dst_meta.file_type().is_symlink() || dst_meta.file_type().is_dir() {
                return Err(format!(
                    "同名のフォルダまたはリンクが存在するためファイルで上書きできません: {}",
                    child_dst.display()
                ));
            }
        }
    }
    Ok(())
}

/// Copies a single file `src` to `target` using staging + backup rename so that
/// any failure leaves an existing `target` completely intact.
fn copy_file_overwrite_safe(src: &Path, target: &Path) -> Result<(), String> {
    if target.is_dir() {
        return Err(format!(
            "同名のフォルダが存在するためファイルで上書きできません: {}",
            target.display()
        ));
    }

    let tmp = unique_sibling_temp_path(target, "copy")?;
    if let Err(e) = std::fs::copy(src, &tmp) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("コピーに失敗しました ({}): {}", src.display(), e));
    }

    if !target.exists() {
        if let Err(e) = std::fs::rename(&tmp, target) {
            let _ = std::fs::remove_file(&tmp);
            return Err(format!("ファイルの配置に失敗しました: {}", e));
        }
        return Ok(());
    }

    let backup = unique_sibling_temp_path(target, "bak")?;
    if let Err(e) = std::fs::rename(target, &backup) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("既存ファイルの退避に失敗しました: {}", e));
    }

    if let Err(e) = std::fs::rename(&tmp, target) {
        let _ = std::fs::rename(&backup, target);
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("上書きコピーに失敗しました: {}", e));
    }

    let _ = std::fs::remove_file(&backup);
    Ok(())
}

/// Moves a single file `src` to `target` using backup rename + rollback so that
/// neither `src` nor an existing `target` is ever lost on failure.
fn move_file_overwrite_safe(src: &Path, target: &Path) -> Result<(), String> {
    if target.is_dir() {
        return Err(format!(
            "同名のフォルダが存在するためファイルで上書きできません: {}",
            target.display()
        ));
    }

    if !target.exists() {
        if std::fs::rename(src, target).is_ok() {
            return Ok(());
        }
        let tmp = unique_sibling_temp_path(target, "move")?;
        if let Err(e) = std::fs::copy(src, &tmp) {
            let _ = std::fs::remove_file(&tmp);
            return Err(format!("移動(コピー)に失敗しました: {}", e));
        }
        if let Err(e) = std::fs::rename(&tmp, target) {
            let _ = std::fs::remove_file(&tmp);
            return Err(format!("移動先の配置に失敗しました: {}", e));
        }
        if let Err(e) = std::fs::remove_file(src) {
            let _ = std::fs::remove_file(target);
            return Err(format!("移動元の削除に失敗しました: {}", e));
        }
        return Ok(());
    }

    let backup = unique_sibling_temp_path(target, "bak")?;
    std::fs::rename(target, &backup)
        .map_err(|e| format!("既存ファイルの退避に失敗しました: {}", e))?;

    if std::fs::rename(src, target).is_ok() {
        let _ = std::fs::remove_file(&backup);
        return Ok(());
    }

    let tmp = match unique_sibling_temp_path(target, "move") {
        Ok(p) => p,
        Err(err) => {
            let _ = std::fs::rename(&backup, target);
            return Err(err);
        }
    };

    if let Err(e) = std::fs::copy(src, &tmp) {
        let _ = std::fs::remove_file(&tmp);
        let _ = std::fs::rename(&backup, target);
        return Err(format!("上書き移動に失敗しました: {}", e));
    }
    if let Err(e) = std::fs::rename(&tmp, target) {
        let _ = std::fs::remove_file(&tmp);
        let _ = std::fs::rename(&backup, target);
        return Err(format!("上書き移動の配置に失敗しました: {}", e));
    }
    if let Err(e) = std::fs::remove_file(src) {
        let _ = std::fs::remove_file(target);
        let _ = std::fs::rename(&backup, target);
        return Err(format!("移動元の削除に失敗しました: {}", e));
    }

    let _ = std::fs::remove_file(&backup);
    Ok(())
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    ensure_no_symlinks(src)?;
    merge_copy_dir_inner(src, dst)
}

/// Recursively copies `src` into `dst`, keeping any non-colliding entries in
/// `dst` untouched and safely overwriting only colliding files.
fn merge_copy_dir_inner(src: &Path, dst: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dst)
        .map_err(|e| format!("フォルダの作成に失敗しました ({}): {}", dst.display(), e))?;

    let entries = std::fs::read_dir(src)
        .map_err(|e| format!("フォルダの読み取りに失敗しました ({}): {}", src.display(), e))?;

    for entry in entries {
        let entry = entry.map_err(|e| format!("フォルダ項目の取得に失敗しました: {}", e))?;
        let child_src = entry.path();
        let child_dst = dst.join(entry.file_name());
        let file_type = entry
            .file_type()
            .map_err(|e| format!("ファイル種別の取得に失敗しました: {}", e))?;

        if file_type.is_symlink() {
            return Err(format!(
                "シンボリックリンクまたはジャンクションは安全のため対象外です: {}",
                child_src.display()
            ));
        }

        if file_type.is_dir() {
            merge_copy_dir_inner(&child_src, &child_dst)?;
        } else {
            copy_file_overwrite_safe(&child_src, &child_dst)?;
        }
    }

    Ok(())
}

/// Recursively merges `src` into `dst` by moving files safely and removing
/// source directories only once they are empty (`remove_dir`).
fn merge_move_dir_inner(src: &Path, dst: &Path) -> Result<(), String> {
    if !dst.exists() && std::fs::rename(src, dst).is_ok() {
        return Ok(());
    }

    std::fs::create_dir_all(dst)
        .map_err(|e| format!("フォルダの作成に失敗しました ({}): {}", dst.display(), e))?;

    let entries = std::fs::read_dir(src)
        .map_err(|e| format!("フォルダの読み取りに失敗しました ({}): {}", src.display(), e))?;

    for entry in entries {
        let entry = entry.map_err(|e| format!("フォルダ項目の取得に失敗しました: {}", e))?;
        let child_src = entry.path();
        let child_dst = dst.join(entry.file_name());
        let file_type = entry
            .file_type()
            .map_err(|e| format!("ファイル種別の取得に失敗しました: {}", e))?;

        if file_type.is_symlink() {
            return Err(format!(
                "シンボリックリンクまたはジャンクションは安全のため対象外です: {}",
                child_src.display()
            ));
        }

        if file_type.is_dir() {
            merge_move_dir_inner(&child_src, &child_dst)?;
        } else {
            move_file_overwrite_safe(&child_src, &child_dst)?;
        }
    }

    std::fs::remove_dir(src)
        .map_err(|e| format!("移動元フォルダの削除に失敗しました ({}): {}", src.display(), e))?;
    Ok(())
}

/// Copies a file or directory `src` into `dest_dir`, avoiding overwrites with
/// numbered suffixes.
pub fn copy_entry_to_dir(src: &Path, dest_dir: &Path) -> Result<PathBuf, String> {
    if src.is_file() {
        return copy_file_to_dir(src, dest_dir);
    }
    if !src.is_dir() {
        return Err(format!("コピー元が見つかりません: {}", src.display()));
    }
    if !dest_dir.is_dir() {
        return Err(format!(
            "コピー先フォルダが存在しません: {}",
            dest_dir.display()
        ));
    }
    if is_same_or_descendant_dir(src, dest_dir) {
        return Err("フォルダを自分自身の配下へコピーすることはできません".to_string());
    }

    let dir_name = src
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "フォルダ名の取得に失敗しました".to_string())?;

    let dst = unique_dest_path_for(dest_dir, dir_name, true);
    if let Err(err) = copy_dir_recursive(src, &dst) {
        let _ = std::fs::remove_dir_all(&dst);
        return Err(err);
    }

    Ok(dst)
}

/// Moves a file or directory `src` into `dest_dir`, falling back to recursive
/// copy + remove across volumes.
pub fn move_entry_to_dir(src: &Path, dest_dir: &Path) -> Result<PathBuf, String> {
    if src.is_file() {
        return move_file_to_dir(src, dest_dir);
    }
    if !src.is_dir() {
        return Err(format!("移動元が見つかりません: {}", src.display()));
    }
    if !dest_dir.is_dir() {
        return Err(format!(
            "移動先フォルダが存在しません: {}",
            dest_dir.display()
        ));
    }

    if let Some(parent) = src.parent() {
        if is_same_path_ci(parent, dest_dir) {
            return Err("移動先が現在のフォルダと同じです".to_string());
        }
    }

    if is_same_or_descendant_dir(src, dest_dir) {
        return Err("フォルダを自分自身の配下へ移動することはできません".to_string());
    }

    let dir_name = src
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "フォルダ名の取得に失敗しました".to_string())?;

    let dst = unique_dest_path_for(dest_dir, dir_name, true);

    if std::fs::rename(src, &dst).is_ok() {
        return Ok(dst);
    }

    if let Err(err) = copy_dir_recursive(src, &dst) {
        let _ = std::fs::remove_dir_all(&dst);
        return Err(format!("移動(コピー)に失敗しました: {}", err));
    }

    if let Err(e) = std::fs::remove_dir_all(src) {
        let _ = std::fs::remove_dir_all(&dst);
        return Err(format!("移動元の削除に失敗しました: {}", e));
    }

    Ok(dst)
}

/// Strategy for handling a name collision during copy or move operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConflictResolution {
    /// Replace colliding destination files safely (merging directory contents so
    /// non-colliding entries inside an existing destination folder are preserved).
    Overwrite,
    /// Save under an automatic non-colliding numbered name (e.g. `name (1).ext`).
    AutoRename,
    /// Save under a specific user-supplied filename inside the destination folder.
    RenameTo(String),
    /// Do not copy or move this entry.
    Skip,
}

/// Returns `Some(existing_dest_path)` when transferring `src` into `dest_dir`
/// would collide with an already-existing entry of the same name.
pub fn check_transfer_conflict(src: &Path, dest_dir: &Path) -> Option<PathBuf> {
    let file_name = src.file_name()?;
    let candidate = dest_dir.join(file_name);
    candidate.exists().then_some(candidate)
}

/// Suggests a non-colliding filename (e.g. `"photo (1).png"`) for `src` inside
/// `dest_dir`.
pub fn suggest_unique_filename(src: &Path, dest_dir: &Path) -> String {
    let base = src
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");
    unique_dest_path_for(dest_dir, base, src.is_dir())
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(base)
        .to_string()
}

/// Returns `true` when `a` and `b` refer to the same path (case-insensitively).
pub fn is_same_path_ci(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    if let (Ok(ca), Ok(cb)) = (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        return ca == cb;
    }
    a.to_string_lossy()
        .trim_end_matches(['\\', '/'])
        .eq_ignore_ascii_case(b.to_string_lossy().trim_end_matches(['\\', '/']))
}

/// Copies a file or directory `src` into `dest_dir` using `resolution` when a
/// same-named entry already exists. Returns `Ok(None)` when skipped.
pub fn copy_entry_with_resolution(
    src: &Path,
    dest_dir: &Path,
    resolution: &ConflictResolution,
) -> Result<Option<PathBuf>, String> {
    match resolution {
        ConflictResolution::Skip => Ok(None),
        ConflictResolution::AutoRename => copy_entry_to_dir(src, dest_dir).map(Some),
        ConflictResolution::RenameTo(new_name) => {
            let validated = validate_new_filename(new_name)?;
            if !src.exists() {
                return Err(format!("コピー元が見つかりません: {}", src.display()));
            }
            if !dest_dir.is_dir() {
                return Err(format!(
                    "コピー先フォルダが存在しません: {}",
                    dest_dir.display()
                ));
            }
            let target = dest_dir.join(&validated);
            if target.exists() {
                return Err(format!(
                    "同名のファイルまたはフォルダが既に存在します: {}",
                    validated
                ));
            }
            if src.is_file() {
                copy_file_overwrite_safe(src, &target)?;
                Ok(Some(target))
            } else if src.is_dir() {
                if is_same_or_descendant_dir(src, dest_dir) {
                    return Err("フォルダを自分自身の配下へコピーすることはできません".to_string());
                }
                if let Err(err) = copy_dir_recursive(src, &target) {
                    let _ = std::fs::remove_dir_all(&target);
                    return Err(err);
                }
                Ok(Some(target))
            } else {
                Err(format!("コピー元が見つかりません: {}", src.display()))
            }
        }
        ConflictResolution::Overwrite => {
            if !src.exists() {
                return Err(format!("コピー元が見つかりません: {}", src.display()));
            }
            if !dest_dir.is_dir() {
                return Err(format!(
                    "コピー先フォルダが存在しません: {}",
                    dest_dir.display()
                ));
            }
            let name = src
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or_else(|| "ファイル名の取得に失敗しました".to_string())?;
            let target = dest_dir.join(name);
            if is_same_path_ci(src, &target) {
                return Err("同一ファイルへ上書きコピーすることはできません".to_string());
            }

            if src.is_file() {
                copy_file_overwrite_safe(src, &target)?;
                Ok(Some(target))
            } else if src.is_dir() {
                if is_same_or_descendant_dir(src, dest_dir) {
                    return Err("フォルダを自分自身の配下へコピーすることはできません".to_string());
                }
                validate_dir_merge(src, &target)?;
                merge_copy_dir_inner(src, &target)?;
                Ok(Some(target))
            } else {
                Err(format!("コピー元が見つかりません: {}", src.display()))
            }
        }
    }
}

/// Moves a file or directory `src` into `dest_dir` using `resolution` when a
/// same-named entry already exists. Returns `Ok(None)` when skipped.
pub fn move_entry_with_resolution(
    src: &Path,
    dest_dir: &Path,
    resolution: &ConflictResolution,
) -> Result<Option<PathBuf>, String> {
    match resolution {
        ConflictResolution::Skip => Ok(None),
        ConflictResolution::AutoRename => move_entry_to_dir(src, dest_dir).map(Some),
        ConflictResolution::RenameTo(new_name) => {
            let validated = validate_new_filename(new_name)?;
            if !src.exists() {
                return Err(format!("移動元が見つかりません: {}", src.display()));
            }
            if !dest_dir.is_dir() {
                return Err(format!(
                    "移動先フォルダが存在しません: {}",
                    dest_dir.display()
                ));
            }
            if src.is_dir() && is_same_or_descendant_dir(src, dest_dir) {
                return Err("フォルダを自分自身の配下へ移動することはできません".to_string());
            }
            let target = dest_dir.join(&validated);
            if target.exists() {
                return Err(format!(
                    "同名のファイルまたはフォルダが既に存在します: {}",
                    validated
                ));
            }

            if src.is_file() {
                move_file_overwrite_safe(src, &target)?;
                Ok(Some(target))
            } else {
                ensure_no_symlinks(src)?;
                if std::fs::rename(src, &target).is_ok() {
                    return Ok(Some(target));
                }
                if let Err(err) = merge_copy_dir_inner(src, &target) {
                    let _ = std::fs::remove_dir_all(&target);
                    return Err(format!("移動(コピー)に失敗しました: {}", err));
                }
                if let Err(e) = std::fs::remove_dir_all(src) {
                    let _ = std::fs::remove_dir_all(&target);
                    return Err(format!("移動元の削除に失敗しました: {}", e));
                }
                Ok(Some(target))
            }
        }
        ConflictResolution::Overwrite => {
            if !src.exists() {
                return Err(format!("移動元が見つかりません: {}", src.display()));
            }
            if !dest_dir.is_dir() {
                return Err(format!(
                    "移動先フォルダが存在しません: {}",
                    dest_dir.display()
                ));
            }
            if let Some(parent) = src.parent() {
                if is_same_path_ci(parent, dest_dir) {
                    return Err("移動先が現在のフォルダと同じです".to_string());
                }
            }
            let name = src
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or_else(|| "ファイル名の取得に失敗しました".to_string())?;
            let target = dest_dir.join(name);
            if is_same_path_ci(src, &target) {
                return Err("移動先が現在のフォルダと同じです".to_string());
            }

            if src.is_file() {
                move_file_overwrite_safe(src, &target)?;
                Ok(Some(target))
            } else if src.is_dir() {
                if is_same_or_descendant_dir(src, dest_dir) {
                    return Err("フォルダを自分自身の配下へ移動することはできません".to_string());
                }
                validate_dir_merge(src, &target)?;
                merge_move_dir_inner(src, &target)?;
                Ok(Some(target))
            } else {
                Err(format!("移動元が見つかりません: {}", src.display()))
            }
        }
    }
}

/// Opens a native Windows folder picker dialog.
pub fn pick_destination_folder(initial_dir: Option<&Path>, title: &str) -> Option<PathBuf> {
    let mut dialog = rfd::FileDialog::new().set_title(title);

    if let Some(dir) = initial_dir.filter(|d| d.is_dir()) {
        dialog = dialog.set_directory(dir);
    }

    dialog.pick_folder()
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

            let mut created = None;
            for attempt in 0u32..1_000u32 {
                let path = std::env::temp_dir().join(format!(
                    "xivaview_file_ops_test_{}_{}_{}_{}",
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
    fn validate_accepts_normal_names() {
        assert!(validate_new_filename("report.pdf").is_ok());
        assert!(validate_new_filename("image_v2.png").is_ok());
        assert!(validate_new_filename("my file.txt").is_ok());
        assert!(validate_new_filename("archive.tar.gz").is_ok());
    }

    #[test]
    fn validate_accepts_japanese_names() {
        assert!(validate_new_filename("報告書.pdf").is_ok());
        assert!(validate_new_filename("資料（案）.xlsx").is_ok());
        assert!(validate_new_filename("スクリーンショット2024.png").is_ok());
    }

    #[test]
    fn validate_rejects_empty_and_dot_entries() {
        assert!(validate_new_filename("").is_err());
        assert!(validate_new_filename("   ").is_err());
        assert!(validate_new_filename(".").is_err());
        assert!(validate_new_filename("..").is_err());
    }

    #[test]
    fn validate_rejects_separators_forbidden_and_control_chars() {
        assert!(validate_new_filename("folder/file.txt").is_err());
        assert!(validate_new_filename("folder\\file.txt").is_err());
        assert!(validate_new_filename("a:b.txt").is_err());
        assert!(validate_new_filename("a*b.txt").is_err());
        assert!(validate_new_filename("a?b.txt").is_err());
        assert!(validate_new_filename("a<b.txt").is_err());
        assert!(validate_new_filename("a>b.txt").is_err());
        assert!(validate_new_filename("a\"b.txt").is_err());
        assert!(validate_new_filename("a|b.txt").is_err());
        assert!(validate_new_filename("report.").is_err());
        assert!(validate_new_filename("report ").is_err());
        assert!(validate_new_filename("a\tb.txt").is_err());
    }

    #[test]
    fn validate_rejects_reserved_names() {
        assert!(validate_new_filename("CON").is_err());
        assert!(validate_new_filename("PRN.txt").is_err());
        assert!(validate_new_filename("aux.log").is_err());
        assert!(validate_new_filename("nul.jpg").is_err());
        assert!(validate_new_filename("COM1.png").is_err());
        assert!(validate_new_filename("com9.txt").is_err());
        assert!(validate_new_filename("LPT1.txt").is_err());
        assert!(validate_new_filename("lpt9.png").is_err());

        assert!(validate_new_filename("CONSOLE.log").is_ok());
        assert!(validate_new_filename("COMA.txt").is_ok());
        assert!(validate_new_filename("COM.txt").is_ok());
    }

    #[test]
    fn unique_dest_path_numbers_existing_files() {
        let g = TempDirGuard::new("unique_dup");
        let dir = g.root();

        let first = unique_dest_path(dir, "data.txt");
        assert_eq!(first.file_name().unwrap(), "data.txt");
        fs::write(&first, b"x").unwrap();

        let second = unique_dest_path(dir, "data.txt");
        assert_eq!(second.file_name().unwrap(), "data (1).txt");
        fs::write(&second, b"x").unwrap();

        let third = unique_dest_path(dir, "data.txt");
        assert_eq!(third.file_name().unwrap(), "data (2).txt");

        let no_ext1 = unique_dest_path(dir, "Makefile");
        fs::write(&no_ext1, b"x").unwrap();
        let no_ext2 = unique_dest_path(dir, "Makefile");
        assert_eq!(no_ext2.file_name().unwrap(), "Makefile (1)");
    }

    #[test]
    fn rename_file_works_and_handles_duplicates_and_case() {
        let g = TempDirGuard::new("rename");
        let dir = g.root();

        let src = dir.join("old.txt");
        let other = dir.join("other.txt");
        fs::write(&src, b"content").unwrap();
        fs::write(&other, b"other").unwrap();

        let err = rename_file(&src, "other.txt").unwrap_err();
        assert!(err.contains("同名のファイル"));

        let dst = rename_file(&src, "new.txt").expect("リネームに失敗しました");
        assert_eq!(dst.file_name().unwrap(), "new.txt");
        assert!(dst.exists());
        assert!(!src.exists());
        assert_eq!(fs::read_to_string(&dst).unwrap(), "content");

        let upper = rename_file(&dst, "NEW.txt").expect("大文字小文字変更に失敗しました");
        assert!(upper.exists());
    }

    #[test]
    fn create_directory_creates_folder() {
        let g = TempDirGuard::new("mkdir");
        let dir = g.root();

        let created = create_directory(dir, "new folder").expect("フォルダ作成に失敗しました");
        assert_eq!(created.file_name().unwrap(), "new folder");
        assert!(created.is_dir());

        let created_jp = create_directory(dir, "報告書")
            .expect("日本語フォルダ作成に失敗しました");
        assert!(created_jp.is_dir());
    }

    #[test]
    fn create_directory_rejects_duplicates() {
        let g = TempDirGuard::new("mkdir_dup");
        let dir = g.root();

        create_directory(dir, "dup").expect("初回フォルダ作成失敗");

        let err = create_directory(dir, "dup").unwrap_err();
        assert!(err.contains("同名のファイルまたはフォルダが既に存在します"));

        // Same name as an existing file also counts as a duplicate.
        fs::write(dir.join("dup_file.txt"), b"x").unwrap();
        let err2 = create_directory(dir, "dup_file.txt").unwrap_err();
        assert!(err2.contains("同名のファイルまたはフォルダが既に存在します"));
    }

    #[test]
    fn create_directory_rejects_invalid_names_and_missing_parent() {
        let g = TempDirGuard::new("mkdir_invalid");
        let dir = g.root();

        assert!(create_directory(dir, "").is_err());
        assert!(create_directory(dir, "..").is_err());
        assert!(create_directory(dir, "a<b").is_err());
        assert!(create_directory(dir, "CON").is_err());

        let missing = dir.join("nope");
        assert!(create_directory(&missing, "x").is_err());
    }

    #[test]
    fn create_unique_directory_appends_numbers_on_collision() {
        let g = TempDirGuard::new("mkdir_unique");
        let dir = g.root();

        let first = create_unique_directory(dir, "新規フォルダ").expect("1回目の作成に失敗");
        assert_eq!(first.file_name().unwrap(), "新規フォルダ");
        assert!(first.is_dir());

        let second = create_unique_directory(dir, "新規フォルダ").expect("2回目の作成に失敗");
        assert_eq!(second.file_name().unwrap(), "新規フォルダ (1)");
        assert!(second.is_dir());

        let third = create_unique_directory(dir, "新規フォルダ").expect("3回目の作成に失敗");
        assert_eq!(third.file_name().unwrap(), "新規フォルダ (2)");
        assert!(third.is_dir());

        let missing = dir.join("missing_parent");
        assert!(create_unique_directory(&missing, "新規フォルダ").is_err());
    }

    #[test]
    fn copy_file_to_dir_keeps_source_and_avoids_overwriting() {
        let g = TempDirGuard::new("copy");
        let dir = g.root();

        let src = dir.join("photo.png");
        fs::write(&src, b"fake").unwrap();

        let dst = copy_file_to_dir(&src, dir).expect("コピーに失敗しました");
        assert_eq!(dst.file_name().unwrap(), "photo (1).png");
        assert!(src.exists());
        assert!(dst.exists());
        assert_eq!(fs::read(&dst).unwrap(), b"fake");
    }

    #[test]
    fn move_file_to_dir_moves_and_rejects_same_directory() {
        let g = TempDirGuard::new("move");
        let dir = g.root();
        let dest_dir = dir.join("dest");
        fs::create_dir(&dest_dir).unwrap();

        let src = dir.join("source.txt");
        fs::write(&src, b"body").unwrap();

        let err = move_file_to_dir(&src, dir).unwrap_err();
        assert!(err.contains("現在のフォルダと同じ"));

        let dst = move_file_to_dir(&src, &dest_dir).expect("移動に失敗しました");
        assert_eq!(dst.file_name().unwrap(), "source.txt");
        assert!(dst.exists());
        assert!(!src.exists());
        assert_eq!(fs::read_to_string(&dst).unwrap(), "body");

        // 衝突時の採番確認
        let src2 = dir.join("source.txt");
        fs::write(&src2, b"second").unwrap();
        let dst2 = move_file_to_dir(&src2, &dest_dir).expect("衝突回避移動に失敗しました");
        assert_eq!(dst2.file_name().unwrap(), "source (1).txt");
        assert!(dst2.exists());
        assert!(!src2.exists());
    }

    #[test]
    fn permanently_delete_file_removes_file_and_guards_dirs_and_missing() {
        let g = TempDirGuard::new("perm_delete");
        let dir = g.root();

        let file = dir.join("bye.txt");
        fs::write(&file, b"bye").unwrap();
        permanently_delete_file(&file).expect("完全削除に失敗しました");
        assert!(!file.exists());

        let subdir = dir.join("sub");
        fs::create_dir(&subdir).unwrap();
        assert!(permanently_delete_file(&subdir).is_err());
        assert!(subdir.exists());

        let missing = dir.join("none.txt");
        assert!(permanently_delete_file(&missing).is_err());
    }

    #[test]
    fn copy_bytes_to_dir_strips_nested_prefix_and_avoids_overwrites() {
        let g = TempDirGuard::new("copy_bytes");
        let dir = g.root();

        let dst1 =
            copy_bytes_to_dir(b"hello", "nested/folder/shot.png", dir).expect("書き出し失敗");
        assert_eq!(dst1.file_name().unwrap(), "shot.png");
        assert_eq!(fs::read(&dst1).unwrap(), b"hello");

        let dst2 =
            copy_bytes_to_dir(b"world", "nested/folder/shot.png", dir).expect("重複回避失敗");
        assert_eq!(dst2.file_name().unwrap(), "shot (1).png");
        assert_eq!(fs::read(&dst2).unwrap(), b"world");
    }

    #[test]
    fn copy_and_move_entry_supports_directories_and_guards_descendants() {
        let g = TempDirGuard::new("dir_transfer");
        let root = g.root();
        let src_dir = root.join("album");
        let nested = src_dir.join("inner");
        let dest_parent = root.join("dest");
        fs::create_dir_all(&nested).unwrap();
        fs::create_dir_all(&dest_parent).unwrap();
        fs::write(src_dir.join("a.png"), b"a").unwrap();
        fs::write(nested.join("b.png"), b"b").unwrap();

        // Guard against copying/moving into self or descendant.
        assert!(copy_entry_to_dir(&src_dir, &src_dir).is_err());
        assert!(copy_entry_to_dir(&src_dir, &nested).is_err());
        assert!(move_entry_to_dir(&src_dir, &nested).is_err());

        // Recursive copy preserves source and copies nested contents.
        let copied = copy_entry_to_dir(&src_dir, &dest_parent).expect("フォルダコピー失敗");
        assert_eq!(copied.file_name().unwrap(), "album");
        assert!(src_dir.join("a.png").is_file());
        assert_eq!(fs::read(copied.join("a.png")).unwrap(), b"a");
        assert_eq!(fs::read(copied.join("inner").join("b.png")).unwrap(), b"b");

        // Move removes source and places directory under destination.
        let dest_parent2 = root.join("dest2");
        fs::create_dir_all(&dest_parent2).unwrap();
        let moved = move_entry_to_dir(&src_dir, &dest_parent2).expect("フォルダ移動失敗");
        assert!(!src_dir.exists());
        assert_eq!(fs::read(moved.join("inner").join("b.png")).unwrap(), b"b");
    }

    #[test]
    fn copy_and_move_with_resolution_supports_overwrite_rename_skip() {
        let g = TempDirGuard::new("conflict_res");
        let root = g.root();
        let src_dir = root.join("src");
        let dst_dir = root.join("dst");
        fs::create_dir_all(&src_dir).unwrap();
        fs::create_dir_all(&dst_dir).unwrap();

        let src = src_dir.join("pic.png");
        let existing = dst_dir.join("pic.png");
        fs::write(&src, b"NEW").unwrap();
        fs::write(&existing, b"OLD").unwrap();

        assert_eq!(check_transfer_conflict(&src, &dst_dir), Some(existing.clone()));
        assert_eq!(suggest_unique_filename(&src, &dst_dir), "pic (1).png");

        // Skip leaves destination untouched.
        assert_eq!(
            copy_entry_with_resolution(&src, &dst_dir, &ConflictResolution::Skip).unwrap(),
            None
        );
        assert_eq!(fs::read(&existing).unwrap(), b"OLD");

        // RenameTo rejects an already-existing name and succeeds for a fresh name.
        assert!(copy_entry_with_resolution(
            &src,
            &dst_dir,
            &ConflictResolution::RenameTo("pic.png".to_string())
        )
        .is_err());
        let renamed = copy_entry_with_resolution(
            &src,
            &dst_dir,
            &ConflictResolution::RenameTo("pic_alt.png".to_string()),
        )
        .unwrap()
        .unwrap();
        assert_eq!(fs::read(&renamed).unwrap(), b"NEW");
        assert_eq!(fs::read(&existing).unwrap(), b"OLD");

        // Overwrite replaces destination content.
        copy_entry_with_resolution(&src, &dst_dir, &ConflictResolution::Overwrite)
            .unwrap()
            .unwrap();
        assert_eq!(fs::read(&existing).unwrap(), b"NEW");

        // Move with Overwrite replaces destination and removes source.
        fs::write(&src, b"MOVED").unwrap();
        move_entry_with_resolution(&src, &dst_dir, &ConflictResolution::Overwrite)
            .unwrap()
            .unwrap();
        assert!(!src.exists());
        assert_eq!(fs::read(&existing).unwrap(), b"MOVED");
    }

    #[test]
    fn folder_overwrite_merges_without_deleting_non_colliding_files() {
        let g = TempDirGuard::new("folder_merge");
        let root = g.root();
        let src_root = root.join("src");
        let dst_root = root.join("dst");

        let src_album = src_root.join("album");
        let dst_album = dst_root.join("album");
        fs::create_dir_all(src_album.join("sub")).unwrap();
        fs::create_dir_all(dst_album.join("sub")).unwrap();
        fs::create_dir_all(dst_album.join("keep_sub")).unwrap();

        fs::write(src_album.join("dup.png"), b"NEW_DUP").unwrap();
        fs::write(src_album.join("added.png"), b"ADDED").unwrap();
        fs::write(src_album.join("sub").join("inner_dup.png"), b"NEW_INNER").unwrap();

        fs::write(dst_album.join("dup.png"), b"OLD_DUP").unwrap();
        fs::write(dst_album.join("keep.png"), b"KEEP_ME").unwrap();
        fs::write(dst_album.join("sub").join("inner_dup.png"), b"OLD_INNER").unwrap();
        fs::write(dst_album.join("sub").join("inner_keep.png"), b"KEEP_INNER").unwrap();
        fs::write(dst_album.join("keep_sub").join("extra.png"), b"EXTRA").unwrap();

        // Merge copy: preserves keep.png, inner_keep.png, keep_sub/extra.png and overwrites duplicates.
        copy_entry_with_resolution(&src_album, &dst_root, &ConflictResolution::Overwrite)
            .expect("フォルダ統合コピー失敗");
        assert_eq!(fs::read(dst_album.join("dup.png")).unwrap(), b"NEW_DUP");
        assert_eq!(fs::read(dst_album.join("added.png")).unwrap(), b"ADDED");
        assert_eq!(fs::read(dst_album.join("keep.png")).unwrap(), b"KEEP_ME");
        assert_eq!(
            fs::read(dst_album.join("sub").join("inner_dup.png")).unwrap(),
            b"NEW_INNER"
        );
        assert_eq!(
            fs::read(dst_album.join("sub").join("inner_keep.png")).unwrap(),
            b"KEEP_INNER"
        );
        assert_eq!(
            fs::read(dst_album.join("keep_sub").join("extra.png")).unwrap(),
            b"EXTRA"
        );
        assert!(src_album.join("dup.png").is_file());

        // Merge move: preserves destination-only files, overwrites duplicates, removes emptied src.
        fs::write(src_album.join("dup.png"), b"MOVED_DUP").unwrap();
        move_entry_with_resolution(&src_album, &dst_root, &ConflictResolution::Overwrite)
            .expect("フォルダ統合移動失敗");
        assert!(!src_album.exists());
        assert_eq!(fs::read(dst_album.join("dup.png")).unwrap(), b"MOVED_DUP");
        assert_eq!(fs::read(dst_album.join("keep.png")).unwrap(), b"KEEP_ME");
        assert_eq!(
            fs::read(dst_album.join("keep_sub").join("extra.png")).unwrap(),
            b"EXTRA"
        );

        // Type collision (file in src vs dir in dst) is rejected before mutating dst.
        let bad_src = src_root.join("album");
        fs::create_dir_all(&bad_src).unwrap();
        fs::write(bad_src.join("keep_sub"), b"not a dir").unwrap();
        assert!(
            copy_entry_with_resolution(&bad_src, &dst_root, &ConflictResolution::Overwrite)
                .is_err()
        );
        assert_eq!(
            fs::read(dst_album.join("keep_sub").join("extra.png")).unwrap(),
            b"EXTRA"
        );
    }

    #[test]
    fn dotted_directory_names_preserve_full_name_on_numbering() {
        let g = TempDirGuard::new("dotted_dir_numbering");
        let root = g.root();
        let src_dir = root.join("src");
        let dst_dir = root.join("dst");
        fs::create_dir_all(&src_dir).unwrap();
        fs::create_dir_all(&dst_dir).unwrap();

        let created1 = create_unique_directory(&dst_dir, "v1.0").expect("初回作成失敗");
        assert_eq!(created1.file_name().unwrap(), "v1.0");
        let created2 = create_unique_directory(&dst_dir, "v1.0").expect("2回目作成失敗");
        assert_eq!(created2.file_name().unwrap(), "v1.0 (1)");

        let src_folder = src_dir.join("v1.0");
        fs::create_dir_all(&src_folder).unwrap();
        fs::write(src_folder.join("readme.txt"), b"hi").unwrap();

        assert_eq!(suggest_unique_filename(&src_folder, &dst_dir), "v1.0 (2)");
        let copied = copy_entry_to_dir(&src_folder, &dst_dir).expect("コピー失敗");
        assert_eq!(copied.file_name().unwrap(), "v1.0 (2)");
        assert_eq!(fs::read(copied.join("readme.txt")).unwrap(), b"hi");
    }
}

use tauri::{Manager, State};
use window_vibrancy::apply_mica;
use std::fs;
use std::path::{Path, PathBuf};
use base64::{Engine as _, engine::general_purpose};
use std::io::{Cursor, BufReader, Read, Seek, SeekFrom};
use std::sync::Mutex;
use std::num::NonZeroUsize;
use lru::LruCache;

pub struct AppState {
    pub thumbnail_cache: Mutex<LruCache<String, String>>,
}

#[derive(serde::Serialize)]
pub struct DirEntry {
    name: String,
    path: String,
    is_dir: bool,
}

#[tauri::command]
fn read_dir(path: String) -> Result<Vec<DirEntry>, String> {
    let mut entries = Vec::new();
    
    let target_path = if path.is_empty() {
        Path::new("C:\\")
    } else {
        Path::new(&path)
    };

    let read_dir = fs::read_dir(target_path).map_err(|e| e.to_string())?;

    for entry in read_dir {
        if let Ok(entry) = entry {
            if let Ok(metadata) = entry.metadata() {
                entries.push(DirEntry {
                    name: entry.file_name().to_string_lossy().into_owned(),
                    path: entry.path().to_string_lossy().into_owned(),
                    is_dir: metadata.is_dir(),
                });
            }
        }
    }

    // Sort folders first, then files alphabetically
    entries.sort_by(|a, b| {
        b.is_dir.cmp(&a.is_dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    Ok(entries)
}

#[tauri::command]
fn get_drives() -> Result<Vec<DirEntry>, String> {
    let mut drives = Vec::new();
    let letters = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    
    for &l in letters {
        let drive_str = format!("{}:\\", l as char);
        let path = Path::new(&drive_str);
        if path.exists() {
            drives.push(DirEntry {
                name: format!("Local Disk ({}:)", l as char),
                path: drive_str,
                is_dir: true,
            });
        }
    }
    
    Ok(drives)
}

#[derive(serde::Serialize)]
pub struct ImageEntry {
    name: String,
    path: String,
    thumbnail_base64: Option<String>,
}

#[tauri::command]
fn get_images(path: String) -> Result<Vec<ImageEntry>, String> {
    let mut entries = Vec::new();
    let target_path = Path::new(&path);

    if !target_path.exists() || !target_path.is_dir() {
        return Err("Invalid directory path".to_string());
    }

    let read_dir = fs::read_dir(target_path).map_err(|e| e.to_string())?;

    for entry in read_dir {
        if let Ok(entry) = entry {
            if let Ok(metadata) = entry.metadata() {
                if !metadata.is_dir() {
                    let path_buf = entry.path();
                    if let Some(ext) = path_buf.extension().and_then(|e| e.to_str()) {
                        let ext_lower = ext.to_lowercase();
                        if matches!(ext_lower.as_str(), "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "ico" | "tiff") {
                            entries.push(ImageEntry {
                                name: entry.file_name().to_string_lossy().into_owned(),
                                path: path_buf.to_string_lossy().into_owned(),
                                thumbnail_base64: None,
                            });
                        }
                    }
                }
            }
        }
    }

    entries.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));

    Ok(entries)
}

/// Helper function to try extracting embedded EXIF thumbnail from JPEG/TIFF
fn try_extract_exif_thumbnail(path: &Path) -> Option<String> {
    let file = fs::File::open(path).ok()?;
    let mut bufreader = BufReader::new(file);
    let exifreader = exif::Reader::new();
    let exif_data = exifreader.read_from_container(&mut bufreader).ok()?;

    // Check for JPEGInterchangeFormat (0x0201) and JPEGInterchangeFormatLength (0x0202)
    let offset_field = exif_data.get_field(exif::Tag::JPEGInterchangeFormat, exif::In::PRIMARY)
        .or_else(|| exif_data.get_field(exif::Tag::JPEGInterchangeFormat, exif::In::THUMBNAIL));
    let length_field = exif_data.get_field(exif::Tag::JPEGInterchangeFormatLength, exif::In::PRIMARY)
        .or_else(|| exif_data.get_field(exif::Tag::JPEGInterchangeFormatLength, exif::In::THUMBNAIL));

    if let (Some(offset_f), Some(length_f)) = (offset_field, length_field) {
        if let (Some(offset), Some(length)) = (offset_f.value.get_uint(0), length_f.value.get_uint(0)) {
            // Note: In JPEG files, EXIF offset is often relative to the TIFF header (which is after APP1 marker)
            // Re-open or seek to read thumbnail bytes
            let mut file = fs::File::open(path).ok()?;
            // Search for APP1 (0xFF 0xE1) marker or TIFF header
            // Read first 64KB where EXIF normally resides
            let mut prefix = vec![0u8; 65536];
            let read_bytes = file.read(&mut prefix).ok()?;
            prefix.truncate(read_bytes);

            // Find "Exif\0\0"
            if let Some(pos) = prefix.windows(6).position(|w| w == b"Exif\0\0") {
                let tiff_header_pos = (pos + 6) as u64;
                let thumb_pos = tiff_header_pos + offset as u64;
                if file.seek(SeekFrom::Start(thumb_pos)).is_ok() {
                    let mut thumb_buf = vec![0u8; length as usize];
                    if file.read_exact(&mut thumb_buf).is_ok() {
                        // Validate JPEG magic bytes (0xFF, 0xD8)
                        if thumb_buf.starts_with(&[0xFF, 0xD8]) {
                            let b64 = general_purpose::STANDARD.encode(&thumb_buf);
                            return Some(format!("data:image/jpeg;base64,{}", b64));
                        }
                    }
                }
            }
        }
    }
    None
}

/// Generate thumbnail: try EXIF thumbnail first, fall back to fast image resize
fn generate_thumbnail(path_str: &str) -> Result<String, String> {
    let path = PathBuf::from(path_str);
    if !path.exists() || path.is_dir() {
        return Err("Invalid image path".to_string());
    }

    // 1. Fast path: try embedded EXIF thumbnail
    if let Some(thumb_b64) = try_extract_exif_thumbnail(&path) {
        return Ok(thumb_b64);
    }

    // 2. Fallback: decode and resize
    let img = image::ImageReader::open(&path)
        .map_err(|e| e.to_string())?
        .with_guessed_format()
        .map_err(|e| e.to_string())?
        .decode()
        .map_err(|e| e.to_string())?;

    let thumbnail = img.thumbnail(150, 150);
    let mut buf = Cursor::new(Vec::new());
    thumbnail.write_to(&mut buf, image::ImageFormat::Jpeg).map_err(|e| e.to_string())?;
    
    let b64 = general_purpose::STANDARD.encode(buf.into_inner());
    Ok(format!("data:image/jpeg;base64,{}", b64))
}

#[tauri::command]
async fn get_thumbnail_base64(state: State<'_, AppState>, path: String) -> Result<String, String> {
    // 1. Check LRU Cache
    {
        let mut cache = state.thumbnail_cache.lock().map_err(|e| e.to_string())?;
        if let Some(cached) = cache.get(&path) {
            return Ok(cached.clone());
        }
    }

    // 2. Offload heavy decoding to background worker thread
    let path_clone = path.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        generate_thumbnail(&path_clone)
    }).await.map_err(|e| e.to_string())??;

    // 3. Store in LRU Cache
    if let Ok(mut cache) = state.thumbnail_cache.lock() {
        cache.put(path, result.clone());
    }

    Ok(result)
}

#[derive(serde::Serialize)]
pub struct ImageInfo {
    path: String,
    exif_data: std::collections::HashMap<String, String>,
}

#[tauri::command]
async fn get_image_info(path: String) -> Result<ImageInfo, String> {
    let path_buf = PathBuf::from(&path);
    if !path_buf.exists() || path_buf.is_dir() {
        return Err("Invalid image path".to_string());
    }

    tauri::async_runtime::spawn_blocking(move || {
        let mut exif_map = std::collections::HashMap::new();

        // 1. Attempt to read EXIF (reads only header, extremely fast)
        if let Ok(file) = std::fs::File::open(&path_buf) {
            let mut bufreader = std::io::BufReader::new(&file);
            let exifreader = exif::Reader::new();
            if let Ok(exif) = exifreader.read_from_container(&mut bufreader) {
                for f in exif.fields() {
                    let tag_name = format!("{}", f.tag);
                    let value = f.display_value().with_unit(&exif).to_string();
                    exif_map.insert(tag_name, value);
                }
            }
        }

        // 2. Read dimensions directly from header without decoding full image (instant)
        if let Ok(reader) = image::ImageReader::open(&path_buf) {
            if let Ok(reader) = reader.with_guessed_format() {
                if let Ok((width, height)) = reader.into_dimensions() {
                    exif_map.insert("ImageWidth".to_string(), width.to_string());
                    exif_map.insert("ImageHeight".to_string(), height.to_string());
                }
            }
        }

        // File size
        if let Ok(meta) = fs::metadata(&path_buf) {
            let size_kb = meta.len() as f64 / 1024.0;
            if size_kb > 1024.0 {
                exif_map.insert("FileSize".to_string(), format!("{:.2} MB", size_kb / 1024.0));
            } else {
                exif_map.insert("FileSize".to_string(), format!("{:.2} KB", size_kb));
            }
        }

        Ok(ImageInfo {
            path,
            exif_data: exif_map,
        })
    }).await.map_err(|e| e.to_string())?
}

#[tauri::command]
async fn get_raw_image_base64(path: String) -> Result<String, String> {
    let path_buf = PathBuf::from(&path);
    if !path_buf.exists() || path_buf.is_dir() {
        return Err("Invalid image path".to_string());
    }

    tauri::async_runtime::spawn_blocking(move || {
        let bytes = fs::read(&path_buf).map_err(|e| e.to_string())?;
        let ext = path_buf.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
        let mime = match ext.as_str() {
            "jpg" | "jpeg" => "image/jpeg",
            "png" => "image/png",
            "gif" => "image/gif",
            "webp" => "image/webp",
            "bmp" => "image/bmp",
            "ico" => "image/x-icon",
            "svg" => "image/svg+xml",
            _ => "application/octet-stream",
        };
        let b64 = general_purpose::STANDARD.encode(&bytes);
        Ok(format!("data:{};base64,{}", mime, b64))
    }).await.map_err(|e| e.to_string())?
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
  tauri::Builder::default()
    .manage(AppState {
      thumbnail_cache: Mutex::new(LruCache::new(NonZeroUsize::new(3000).unwrap())),
    })
    .setup(|app| {
      if cfg!(debug_assertions) {
        app.handle().plugin(
          tauri_plugin_log::Builder::default()
            .level(log::LevelFilter::Info)
            .build(),
        )?;
      }

      if let Some(window) = app.get_webview_window("main") {
        #[cfg(target_os = "windows")]
        let _ = apply_mica(&window, None);
      }

      Ok(())
    })
    .plugin(tauri_plugin_fs::init())
    .invoke_handler(tauri::generate_handler![read_dir, get_drives, get_images, get_thumbnail_base64, get_image_info, get_raw_image_base64])
    .run(tauri::generate_context!())
    .expect("error while running tauri application");
}


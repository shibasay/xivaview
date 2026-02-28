use tauri::Manager;
use window_vibrancy::{apply_mica, clear_mica};
use std::fs;
use std::path::{Path, PathBuf};
use image::GenericImageView;
use base64::{Engine as _, engine::general_purpose};
use std::io::Cursor;

#[derive(serde::Serialize)]
pub struct DirEntry {
    name: String,
    path: String,
    is_dir: bool,
}

#[tauri::command]
fn read_dir(path: String) -> Result<Vec<DirEntry>, String> {
    let mut entries = Vec::new();
    
    // If empty path is provided, we could return root drives on Windows,
    // but for simplicity let's handle a specific path first.
    let target_path = if path.is_empty() {
        // Fallback to C:\ for now if empty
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
    // Windows specific drive letter fetching
    // For a real app we'd use windows API, but this is a simple approximation
    // checking common drive letters.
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
                        if matches!(ext_lower.as_str(), "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp") {
                            
                            let mut base64_str = None;
                            
                            // Attempt to generate a thumbnail
                            if let Ok(img) = image::open(&path_buf) {
                                // Resize to a max 150x150 thumbnail, preserving aspect ratio
                                let thumbnail = img.thumbnail(150, 150);
                                
                                // Write to a memory buffer as JPEG
                                let mut buf = Cursor::new(Vec::new());
                                if thumbnail.write_to(&mut buf, image::ImageFormat::Jpeg).is_ok() {
                                    // Encode the buffer to base64
                                    let b64 = general_purpose::STANDARD.encode(buf.into_inner());
                                    base64_str = Some(format!("data:image/jpeg;base64,{}", b64));
                                }
                            }

                            entries.push(ImageEntry {
                                name: entry.file_name().to_string_lossy().into_owned(),
                                path: path_buf.to_string_lossy().into_owned(),
                                thumbnail_base64: base64_str,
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

#[derive(serde::Serialize)]
pub struct ImageInfo {
    path: String,
    full_image_base64: Option<String>,
    exif_data: std::collections::HashMap<String, String>,
}

#[tauri::command]
fn get_image_info(path: String) -> Result<ImageInfo, String> {
    let mut exif_map = std::collections::HashMap::new();
    let mut base64_str = None;
    let path_buf = PathBuf::from(&path);

    if !path_buf.exists() || path_buf.is_dir() {
        return Err("Invalid image path".to_string());
    }

    // Attempt to read EXIF fully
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

    // Get basic dimensions and format full base64
    if let Ok(img) = image::open(&path_buf) {
        let (width, height) = img.dimensions();
        exif_map.insert("ImageWidth".to_string(), width.to_string());
        exif_map.insert("ImageHeight".to_string(), height.to_string());

        // For the preview pane, we also want to send the actual image to display, 
        // avoiding Tauri protocol issues. For performance in a real app,
        // we might not send the FULL 4K image as base64 but for this prototype,
        // let's send a reasonably sized preview (e.g. max 1920x1080)
        let preview = img.thumbnail(1920, 1080);
        let mut buf = Cursor::new(Vec::new());
        if preview.write_to(&mut buf, image::ImageFormat::Jpeg).is_ok() {
            let b64 = general_purpose::STANDARD.encode(buf.into_inner());
            base64_str = Some(format!("data:image/jpeg;base64,{}", b64));
        }
    }

    Ok(ImageInfo {
        path,
        full_image_base64: base64_str,
        exif_data: exif_map,
    })
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
  tauri::Builder::default()
    .setup(|app| {
      if cfg!(debug_assertions) {
        app.handle().plugin(
          tauri_plugin_log::Builder::default()
            .level(log::LevelFilter::Info)
            .build(),
        )?;
      }

      let window = app.get_webview_window("main").unwrap();
      
      #[cfg(target_os = "windows")]
      let _ = apply_mica(&window, None);

      Ok(())
    })
    .plugin(tauri_plugin_fs::init())
    .invoke_handler(tauri::generate_handler![read_dir, get_drives, get_images, get_image_info])
    .run(tauri::generate_context!())
    .expect("error while running tauri application");
}

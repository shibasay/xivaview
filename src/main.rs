#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod archive;
mod config;
mod decoder;
mod dir_watcher;
mod dual_filer;
mod exif_info;
mod file_ops;
mod fonts;
mod fs_win;
mod image_manager;
mod model;
mod thumb_cache;
mod thumb_manager;
mod ui;
mod win_shell;

fn main() -> eframe::Result<()> {
    env_logger::init();

    let cfg = config::load_config();

    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([cfg.window_width, cfg.window_height])
        .with_min_inner_size([640.0, 480.0])
        .with_title("XiVaView");
    if let Some(icon) = ui::icons::load_window_icon() {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "XiVaView",
        options,
        Box::new(move |cc| {
            fonts::configure_japanese_fonts(&cc.egui_ctx);
            cc.egui_ctx.set_visuals(egui::Visuals::dark());
            Ok(Box::new(app::XiVaViewApp::new(cfg, cc.egui_ctx.clone())))
        }),
    )
}

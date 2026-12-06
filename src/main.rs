#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod archive;
mod config;
mod fonts;
mod fs_win;
mod model;
mod ui;

fn main() -> eframe::Result<()> {
    env_logger::init();

    let cfg = config::load_config();

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([cfg.window_width, cfg.window_height])
            .with_min_inner_size([640.0, 480.0])
            .with_title("ViXmodoki"),
        ..Default::default()
    };

    eframe::run_native(
        "ViXmodoki",
        options,
        Box::new(move |cc| {
            fonts::configure_japanese_fonts(&cc.egui_ctx);
            cc.egui_ctx.set_visuals(egui::Visuals::dark());
            Ok(Box::new(app::ViXApp::new(cfg)))
        }),
    )
}

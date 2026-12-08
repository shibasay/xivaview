//! Modal "About XiVaView" dialog displaying the large app icon and version info.

use egui::{Align2, Color32, Context, Id, Image, Order, RichText, Vec2};

use crate::ui::icons::app_icon_texture;

const ABOUT_BACKDROP_ID: &str = "about_dialog_backdrop";
const ABOUT_WINDOW_ID: &str = "about_dialog_window";
const ABOUT_ICON_DISPLAY_SIZE: f32 = 128.0;

/// Application version compiled from `Cargo.toml`.
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Renders the modal About dialog when `*open` is `true`.
pub fn render_about_dialog(ctx: &Context, open: &mut bool) {
    if !*open {
        return;
    }

    let esc_pressed = ctx.input(|i| i.key_pressed(egui::Key::Escape));
    if esc_pressed {
        *open = false;
        return;
    }

    let screen_rect = ctx.screen_rect();
    let backdrop_clicked = egui::Area::new(Id::new(ABOUT_BACKDROP_ID))
        .interactable(true)
        .order(Order::Middle)
        .fixed_pos(screen_rect.min)
        .show(ctx, |ui| {
            let (rect, response) =
                ui.allocate_exact_size(screen_rect.size(), egui::Sense::click());
            ui.painter().rect_filled(
                rect,
                egui::CornerRadius::ZERO,
                Color32::from_rgba_unmultiplied(0, 0, 0, 145),
            );
            response.clicked()
        })
        .inner;

    if backdrop_clicked {
        *open = false;
        return;
    }

    let mut close_requested = false;
    let mut keep_open = *open;

    egui::Window::new("XiVaView について")
        .id(Id::new(ABOUT_WINDOW_ID))
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .fixed_size(Vec2::new(380.0, 0.0))
        .order(Order::Foreground)
        .open(&mut keep_open)
        .show(ctx, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(10.0);

                let icon_tex = app_icon_texture(ctx);
                ui.add(
                    Image::new(&icon_tex)
                        .fit_to_exact_size(Vec2::splat(ABOUT_ICON_DISPLAY_SIZE)),
                );

                ui.add_space(12.0);
                ui.label(
                    RichText::new("XiVaView")
                        .size(22.0)
                        .strong()
                        .color(Color32::WHITE),
                );
                ui.add_space(2.0);
                ui.label(
                    RichText::new(format!("Version {}", APP_VERSION))
                        .size(13.5)
                        .color(Color32::from_rgb(130, 190, 250)),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new("eXtreme image Viewer, accelerated.")
                        .size(12.0)
                        .color(Color32::from_gray(175)),
                );

                ui.add_space(12.0);
                ui.separator();
                ui.add_space(8.0);

                ui.label(
                    RichText::new(
                        "純 Rust 製ネイティブ Windows 画像ブラウザ＆ビューアー\n4 ペイン ビューアーモード ／ 2 ペイン ファイラーモード対応",
                    )
                    .size(12.0)
                    .color(Color32::from_gray(205)),
                );

                ui.add_space(8.0);
                ui.label(
                    RichText::new("Inspired by ViX & classic dual-pane filers")
                        .size(11.0)
                        .color(Color32::GRAY),
                );

                ui.add_space(14.0);
                if ui
                    .add_sized([110.0, 28.0], egui::Button::new("閉じる"))
                    .clicked()
                {
                    close_requested = true;
                }
                ui.add_space(4.0);
            });
        });

    if !keep_open || close_requested {
        *open = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn about_dialog_renders_headless_and_exposes_version() {
        assert!(!APP_VERSION.is_empty());
        let ctx = Context::default();
        let mut open = true;
        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::pos2(0.0, 0.0),
                egui::vec2(1280.0, 800.0),
            )),
            ..Default::default()
        };
        let _ = ctx.run(raw_input, |ctx| {
            render_about_dialog(ctx, &mut open);
        });
        assert!(open);
    }
}

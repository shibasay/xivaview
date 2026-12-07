//! Modal keyboard shortcut & usage guide overlay (`F1` / `?`).

use egui::{Color32, Context, Id, Order, RichText, ScrollArea};

const HELP_BACKDROP_ID: &str = "help_dialog_backdrop";
const HELP_WINDOW_ID: &str = "help_dialog_window";
const HELP_SCROLL_MAX_HEIGHT: f32 = 460.0;

/// Returns `(section_title, &[(shortcut_label, description)])` pairs for the help dialog.
pub fn shortcut_sections() -> &'static [(&'static str, &'static [(&'static str, &'static str)])] {
    &[
        (
            "ブラウザ・一覧移動",
            &[
                ("↑ / ↓ / ← / →", "選択項目の移動"),
                ("Home / End", "先頭 / 末尾へ移動"),
                ("PageUp / PageDown", "複数行スクロール移動"),
                (
                    "Enter / ダブルクリック",
                    "画像を拡大表示 / 書庫を開く / 動画を外部再生",
                ),
                ("Backspace / ▲", "親フォルダへ移動"),
                ("Alt + ← / Alt + →", "履歴を戻る / 進む"),
                ("F5 / ⟳", "フォルダ・ドライブを再読み込み"),
                ("Ctrl + F", "フィルタ入力欄へフォーカス"),
            ],
        ),
        (
            "ファイル操作（Explorer 互換）",
            &[
                ("Ctrl + C / コピー", "選択ファイルをコピー"),
                ("Ctrl + X / 移動(切取)", "選択ファイルを切り取り（移動準備）"),
                ("Ctrl + V / 貼り付け", "現在のフォルダへ貼り付け"),
                ("F2", "名前の変更"),
                ("M / C", "お気に入り・履歴フォルダ指定で移動 / コピー"),
                ("Insert", "事前設定したフォルダ（設定画面 / フォルダ右クリック）へ画像を即時コピー"),
                ("Del", "ゴミ箱へ移動（確認あり）"),
                (
                    "Shift + Del / Shift + 削除クリック",
                    "完全削除（復元不可・二重確認）",
                ),
            ],
        ),
        (
            "2ペインファイラーモード",
            &[
                ("Ctrl + 2", "通常ビューアー ⇔ Dual-Paneファイラー切替"),
                ("Tab", "アクティブペイン切替 (左 ⇔ 右)"),
                (
                    "Enter / ダブルクリック",
                    "親フォルダへ / フォルダを開く / 画像を拡大表示 / 動画を外部再生",
                ),
                ("Backspace", "親フォルダへ移動"),
                ("F5 / C", "反対ペインへコピー"),
                ("F6 / M", "反対ペインへ移動"),
                ("F2", "名前の変更"),
                ("F7 / Ctrl + Shift + N", "新規フォルダ作成"),
                ("Del / Shift + Del", "ゴミ箱へ移動 / 完全削除"),
                ("Ctrl + A", "全選択"),
                ("Ctrl + F", "フィルタ入力欄へフォーカス"),
                (
                    "ドラッグ＆ドロップ",
                    "反対ペインへ移動 (Ctrlでコピー)",
                ),
            ],
        ),
        (
            "1枚拡大ビューアー",
            &[
                ("Esc", "一覧へ戻る（全画面時は全画面解除）"),
                ("← / → / Space / ホイール", "前後の画像へ切り替え"),
                ("Ctrl + ホイール / + / -", "カーソル基準で拡大・縮小"),
                ("0", "画面にフィット"),
                ("1 / ダブルクリック", "100% 実ピクセル等倍 / フィット切替"),
                ("ドラッグ", "画像のパン移動"),
                ("R", "時計回りに 90°回転"),
                ("I", "EXIF 情報オーバーレイ表示切替"),
                ("Insert", "事前設定したフォルダへ現在の画像をコピー"),
                ("F11", "ボーダーレス全画面切替"),
                ("別ウィンドウで開く", "独立した OS ウィンドウで表示"),
            ],
        ),
        (
            "その他",
            &[
                ("Ctrl + , / 設定", "設定画面を開く"),
                ("F1 / ?", "この操作ガイドを表示 / 閉じる"),
            ],
        ),
    ]
}

fn render_backdrop(ctx: &Context) -> bool {
    let screen_rect = ctx.screen_rect();
    let area = egui::Area::new(Id::new(HELP_BACKDROP_ID))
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
        });
    area.inner
}

fn render_shortcut_body(ui: &mut egui::Ui) {
    ScrollArea::vertical()
        .id_salt("help_dialog_scroll")
        .max_height(HELP_SCROLL_MAX_HEIGHT)
        .show(ui, |ui| {
            for (idx, (section, rows)) in shortcut_sections().iter().enumerate() {
                if idx > 0 {
                    ui.add_space(10.0);
                }
                ui.label(
                    RichText::new(format!("■ {}", section))
                        .strong()
                        .color(Color32::from_rgb(145, 200, 255)),
                );
                ui.add_space(4.0);

                egui::Grid::new(Id::new(*section))
                    .num_columns(2)
                    .striped(true)
                    .spacing([14.0, 5.0])
                    .show(ui, |ui| {
                        for (key, description) in rows.iter() {
                            ui.label(
                                RichText::new(*key)
                                    .monospace()
                                    .color(Color32::from_rgb(235, 235, 235)),
                            );
                            ui.label(*description);
                            ui.end_row();
                        }
                    });
            }
            ui.add_space(6.0);
        });
}

/// Renders the modal keyboard-shortcut help overlay while `*open` is `true`.
pub fn render_help_dialog(ctx: &Context, open: &mut bool) {
    if !*open {
        return;
    }

    let (esc_pressed, f1_pressed) = ctx.input(|i| {
        (
            i.key_pressed(egui::Key::Escape),
            i.key_pressed(egui::Key::F1),
        )
    });

    if render_backdrop(ctx) || esc_pressed || f1_pressed {
        *open = false;
        return;
    }

    egui::Window::new("キーボードショートカット・操作ガイド")
        .id(Id::new(HELP_WINDOW_ID))
        .order(Order::Foreground)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .default_width(560.0)
        .max_width(580.0)
        .show(ctx, |ui| {
            ui.set_min_width(520.0);
            ui.label(
                RichText::new("Esc・F1 または背景クリックで閉じます。")
                    .small()
                    .color(Color32::GRAY),
            );
            ui.add_space(4.0);
            ui.separator();
            ui.add_space(4.0);

            render_shortcut_body(ui);

            ui.add_space(4.0);
            ui.separator();
            ui.add_space(4.0);

            if ui.button("閉じる (Esc)").clicked() {
                *open = false;
            }
        });
}

#[cfg(test)]
mod tests {
    use super::shortcut_sections;

    #[test]
    fn sections_and_rows_are_non_empty() {
        let sections = shortcut_sections();
        assert!(!sections.is_empty());

        for (title, rows) in sections {
            assert!(!title.trim().is_empty());
            assert!(!rows.is_empty());
            for (key, description) in *rows {
                assert!(!key.trim().is_empty());
                assert!(!description.trim().is_empty());
            }
        }
    }

    #[test]
    fn contains_essential_shortcuts() {
        let flat: Vec<&str> = shortcut_sections()
            .iter()
            .flat_map(|(_, rows)| rows.iter().map(|(k, _)| *k))
            .collect();
        for required in [
            "F1 / ?",
            "Ctrl + ,",
            "Enter / ダブルクリック",
            "Ctrl + V / 貼り付け",
            "Shift + Del",
        ] {
            assert!(
                flat.iter().any(|k| k.contains(required)),
                "missing shortcut entry: {}",
                required
            );
        }
    }
}

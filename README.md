# ViXmodoki

Windows 向けの軽量・高速な純 Rust 製ネイティブ画像ブラウザ＆ビューアー（ViX 風 3 ペイン構成）です。
旧 Tauri v2 + Svelte プロトタイプ（Git タグ `legacy-tauri-v1`）を刷新し、WebView2 を廃した `eframe` / `egui` + Win32 API 構成で再設計しました。

## 特徴（Phase 0–3 実装済み）

- **純 Rust ネイティブ GPU UI**: 単一バイナリで高速起動・省メモリ動作
- **爆速ハイブリッド・サムネイル（Phase 2）**:
  - Windows Shell (`IShellItemImageFactory`) による Explorer キャッシュ＆動画サムネイルの高速抽出
  - `image` (`zune-jpeg`) + `kamadak-exif`（EXIF 向き自動回転）+ `resvg`（SVG）+ `fast_image_resize`（SIMD 縮小）+ WIC（HEIC / AVIF 対応）
  - `redb` 永続ディスクキャッシュ（`%LOCALAPPDATA%\ViXmodoki\thumbnails.redb`）＆可視範囲優先バックグラウンドワーカー＋GPU テクスチャ LRU
- **高機能インタラクティブビューアー（Phase 3）**:
  - 同一ウィンドウ拡大表示 ＋ 「別ウィンドウで開く」独立ビューポート
  - フル解像度デコード＆前後 ±2 枚バックグラウンド先読み
  - カーソル基準ズーム（`Ctrl+ホイール` / `+` / `-` / `0` フィット / `1` 100% / ダブルクリック）、ドラッグパン、ホイール前後送り、90°回転（`R`）、GIF アニメーション再生
  - EXIF メタデータ表示（右ペイン＆ビューアー内 `I` オーバーレイ）、ボーダーレス全画面（`F11`）
- **3 ペイン構成**:
  - 左ペイン: お気に入り / 最近のフォルダ / Windows ドライブ＆フォルダ＋ZIP/CBZ ツリー（切断済みネットワークドライブで固まらない Win32 論理ドライブ列挙）
  - 中央ペイン: 仮想スクロール対応サムネイルグリッド（自然順・更新日時・サイズ・拡張子ソート、インクリメンタルフィルタ）
  - 右ペイン: 選択項目のクイックプレビュー＆メタデータ表示（表示 ON/OFF 切替可能）
- **1 枚拡大ビューアー**:
  - 同一ウィンドウ内切替（`Enter` / ダブルクリックで表示、`Esc` で一覧へ復帰）
  - 「別ウィンドウで開く」ボタンによる独立 OS ビューポート表示対応
- **動画・書庫対応**:
  - `.zip` / `.cbz` 書庫内の画像を展開せずに直接一覧・閲覧
  - 動画ファイルは既定の外部プレイヤーで再生
- **設定永続化**: `%APPDATA%\ViXmodoki\config.toml` にウィンドウ・ペイン・ソート・お気に入り・履歴を保存

## ビルド・実行方法

### 前提環境

- **Windows 10 / 11**
- **Rust** (`cargo` / `rustc` 1.85+ / Edition 2024)
- **Visual Studio Build Tools** (MSVC C++ ツールチェーン)

### 開発実行

```powershell
cargo run
```

### 単体テスト

```powershell
cargo test
```

### リリースビルド

```powershell
cargo build --release
```

生成先: `target\release\vixmodoki.exe`

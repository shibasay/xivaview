# ViXmodoki

Tauri v2 + Svelte 5 + TypeScript + Vite で作成された画像ビューアー（ViX風デスクトップアプリ）です。

## 起動方法

### 開発モード（推奨）

本アプリはローカルファイルやドライブ情報の取得、サムネイル生成などを **Tauri (Rust) のネイティブ API (`invoke`)** に依存しています。そのため、**デスクトップアプリとして起動する必要があります。**

```powershell
npm run tauri dev
```

> **注意 (ブラウザでの起動について):**
> `npm run dev` のみでブラウザからアクセス（`http://localhost:5173`）した場合、Tauri の IPC 環境が存在しないため `TypeError: Cannot read properties of undefined (reading 'invoke')` となり、ドライブや画像一覧の取得ができません。必ず `npm run tauri dev` で起動してください。

---

### リリースビルド

配布用実行ファイル（`.exe` やインストーラー）を生成する場合：

```powershell
npm run tauri build
```

---

## 開発環境要件

- **Node.js** (v18+)
- **Rust** (`cargo` / `rustc` 1.77.2+)
- **WebView2 Runtime** (Windows 10/11 標準搭載)


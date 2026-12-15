# 開発ガイド

## 手動でビルド・起動する

必要なもの: Rust 1.85+、Node.js 20+

```powershell
cd frontend; npm install; npm run build; cd ..
```

```powershell
cd backend; cargo run --release
```

画面（frontend/dist）はビルド時に exe へ埋め込まれます。

### 開発モード（ホットリロード）

```powershell
cd backend; $env:GENBA_OPEN_BROWSER="0"; cargo run
```

```powershell
cd frontend; npm run dev
```

http://localhost:5173 を開きます（`/api` は 8080 にプロキシされます）。

## ディレクトリ構成

```
backend/src/
  main.rs        設定・ルーター・セキュリティヘッダー
  db.rs          コントロールDB / テナントDB の管理とマイグレーション
  auth.rs        セッション・APIトークン・CSRF・テナントコンテキスト
  perm.rs        RBAC（アプリ権限・レコード閲覧範囲）
  model.rs       フォーム定義・ワークフロー定義と検証
  calc.rs        計算フィールドの式パーサー
  search.rs      自動インデックス・全文検索・複数値索引
  outbox.rs      Webhook・メールの非同期配信（アウトボックス、署名、SSRF対策、再送）
  routes/        account / org / apps / records / views / files / csv_io
frontend/src/
  pages/         画面（ホーム・ウィザード・フォームデザイナー・一覧・詳細・組織・通知・アカウント）
  components/    フィールド入力/表示、フィルタ、レコードフォーム、共通UI
  templates.ts   アプリテンプレート（templates/ に分類別の定義と部品 kit.ts）
docs/            アーキテクチャと移行計画、ベンチマーク、operations.md（本番運用チェックリスト）
tools/           bench.mjs（性能計測）/ smoke.sh（API 結合テスト）/ smoke-automation.sh（自動化・MCP・外部連携・AI）/ check-templates.mjs（全アプリテンプレートと自動化テンプレートを実サーバーで作成して検証）/ mcp-client-check.mjs（公式 MCP SDK での確認）/ mcp-stdio-echo.mjs（テスト用 stdio MCP サーバー）/ webhook-receiver.mjs
```

## REST API（抜粋）

認証: Cookie セッション（状態変更時は `X-CSRF-Token` ヘッダー必須）または `Authorization: Bearer gos_...`

```
GET    /api/t/{tid}/apps
GET    /api/t/{tid}/apps/{aid}/records?q=&filters=[...]&sort=&order=&limit=&offset=&view=
POST   /api/t/{tid}/apps/{aid}/records            {"values": {...}}
PUT    /api/t/{tid}/apps/{aid}/records/{rid}      {"values": {...}, "revision": n}
POST   /api/t/{tid}/apps/{aid}/records/{rid}/actions   {"action_id": "..."}
GET    /api/t/{tid}/apps/{aid}/export.csv
POST   /api/t/{tid}/apps/{aid}/import             (text/csv)
GET    /api/t/{tid}/apps/{aid}/aggregate?group_by=&sum=&unit=month
```

Webhook は `X-Genba-Event` / `X-Genba-Timestamp` / `X-Genba-Signature: sha256=<HMAC-SHA256(secret, timestamp + "." + body)>` を付けて JSON を POST します。

`filters` は `[{"field":"amount","op":"gte","value":10000}]` 形式。演算子: `eq ne contains not_contains gt gte lt lte in not_in empty not_empty`。
システム項目 `$id $status $assignee $created_by $created_at $updated_by $updated_at`、値 `"$me"` はログインユーザー。

## テスト

```powershell
cd backend; cargo test
```

```powershell
cd frontend; npm run typecheck
```

初回設定・ログインの結合テスト（サーバーは自動で起動）:

```powershell
bash tools/smoke-setup.sh ./backend/target/release/genba-os
```

API 結合テスト（Git Bash 等で実行。サーバーは `GENBA_ALLOW_SIGNUP=true GENBA_MAIL=log GENBA_WEBHOOK_ALLOW_PRIVATE=true` で起動しておく）:

```powershell
bash tools/smoke.sh
```

性能計測:

```powershell
node tools/bench.mjs --records 100000
```

インストーラーと配布物（`installer/`）は CI が毎回作り、新規インストール → 起動中の更新 → アンインストールまで実際に試します（`installer/test-windows.ps1`、`installer/test-unix.sh`）。

## リリース手順

1. `backend/Cargo.toml` の `version` を上げ、`backend` で `cargo build` して `Cargo.lock` も更新し、main に反映する。
2. 同じ番号のタグを push する。

   ```powershell
   git tag v0.1.0; git push origin v0.1.0
   ```

3. CI が全テストの後に配布物と `SHA256SUMS` 付きの**下書きリリース**を作る。説明文を整えて公開する。

# アーキテクチャと移行計画

## 全体像（Phase 0）

```
Browser (React SPA, ハッシュルーター)
   │  HTTPS / JSON
   ▼
Rust: Axum + Tokio  ── 認証・CSRF・RBAC・検証・計算・ワークフロー
   │
   ├─ data/control.sqlite3          users / tenants / memberships / sessions / invites / api_tokens
   ├─ data/tenants/{tenant}.sqlite3 groups / apps / records / views / comments / history / files / notifications / audit_logs
   └─ data/files/{tenant}/{file}    添付ファイル実体
```

- **コントロールプレーン**（誰がどの組織に属するか）と**データプレーン**（組織の業務データ）を分離。
- 組織ごとに SQLite ファイルを分ける＝物理的なテナント分離。誤ったクエリでも他組織のデータには届かない。
- それでも **全テーブルに `tenant_id` を持ち、全クエリで `tenant_id = ?` を条件にしている**。共有DBへ統合したときにそのまま RLS のキーになる。
- レコード値は `records.data`（JSON）に保存し、SQLite の `json_extract` / `json_each` で検索・集計する。
  フィールド追加・変更でスキーマ変更（ALTER TABLE）が不要。概念モデルの RecordValue は JSON 内のキーに相当。
- フィールドコードは `[A-Za-z_][A-Za-z0-9_]*` に制限し、JSON パスへの埋め込みを安全にしている。値はすべてバインド変数。

## 移行パス

### Phase 1〜2: Cloudflare へ（〜1万ユーザー）

| 現在 | Cloudflare | 備考 |
|---|---|---|
| `tenants/{id}.sqlite3` | **D1（テナント単位DB）** | D1 は SQLite 互換。スキーマ・SQL（json関数含む）をほぼそのまま流用できる |
| `control.sqlite3` | D1（共有1DB） | 行数はユーザー数に比例するだけで小さい |
| `data/files/` | **R2** | キー `{tenant}/{file_id}` をそのまま使う |
| セッション | D1 or KV | |
| フロントエンド | **Pages** | ハッシュルーターなのでリライト設定不要 |
| Axum サーバー | Workers（Rust → WASM, `workers-rs`）| ハンドラーのロジック（model/perm/calc/records の純粋関数部分）は再利用。`Db::call` を D1 バインディングの非同期呼び出しに差し替える |

Store 層（`db.rs` の `Store::tenant()`）が「テナントID → DB接続」の唯一の入口なので、ここを差し替えればハンドラー側の変更は最小。

### Phase 3: 10万ユーザー

選択肢は2つで、どちらにも移れるようにしてある。

1. **D1 per tenant を継続**（推奨候補）: 小規模テナントが大多数という前提に最も合う。テナント数増加で性能劣化しない。
2. **共有 PostgreSQL + RLS**: `records.data` → `jsonb`、`json_extract(data,'$.x')` → `data->>'x'`、`json_each` → `jsonb_array_elements_text`。
   `tenant_id` 列は既にあるので `CREATE POLICY ... USING (tenant_id = current_setting('app.tenant'))` を付けるだけ。
   GIN インデックス（`jsonb_path_ops`）とよく使うフィールドの式インデックスで一覧2秒以内の目標に対応する。

### 性能に関するメモ

- 一覧は `(tenant_id, app_id, id)` インデックスで100件取得は数ms（数万件規模まで）。
- ソート・フィルタは JSON 式によるフルスキャンになる。テナント・アプリ単位でデータが小さいうちは問題ない。
  大きなアプリが出てきたら、よく使うフィールドに式インデックス（SQLite も `CREATE INDEX ... ON records(json_extract(data,'$.x'))` 可）を自動作成する。
- キーワード検索は `search_text` の LIKE。日本語の部分一致に強いが、大規模化したら FTS5 trigram トークナイザーへ。

## セキュリティ

- パスワード: Argon2id（ブロッキングスレッドで計算）
- セッション: 32バイト乱数トークン、DB には SHA-256 のみ保存。Cookie は `HttpOnly; SameSite=Lax`（本番は `Secure`）
- CSRF: 状態変更リクエストは `X-CSRF-Token` ヘッダー必須（セッションごとのトークン、定数時間比較）
- API トークン: `gos_` + 乱数、ハッシュのみ保存、テナント限定
- XSS: React のエスケープ + CSP（`script-src 'self'`）。添付ファイルは画像以外 `attachment` 強制・`nosniff`
- 認可: すべてのハンドラーでテナント所属 → アプリ権限 → レコード閲覧範囲の順に確認。見えないものは 404 を返す
- 楽観ロック: レコード・アプリ設定は `revision` で同時更新を検出
- 監査ログ: アプリ作成/更新/削除、レコード削除・一括操作・CSV入出力、メンバー・グループ変更

### 既知の制限（Phase 1 で対応）

- 添付ファイルのダウンロードはアプリ閲覧権限で判定（レコード単位の閲覧範囲までは見ていない。ファイルIDは推測不能な128bit乱数）
- ルックアップの参照先はアプリ閲覧権限で判定（参照先のレコード閲覧範囲は未適用）
- ログイン試行制限はプロセス内メモリ（複数台構成では KV 等へ）
- メール送信（招待・通知）、Webhook、パスワードリセットは未実装

## バックアップと復旧

- 日次: 各 SQLite に `.backup` を実行し、`files/` と一緒に別ストレージ（R2 等）へ保存。
- 復旧: サーバーを止め、`GENBA_DATA_DIR` をバックアップで置き換えて起動。マイグレーションは `PRAGMA user_version` で管理しており、古いバックアップでも起動時に自動で最新化される。
- 特定テナントだけの復旧は `tenants/{id}.sqlite3` と `files/{id}/` を差し替えるだけで可能（テナント別DBの利点）。

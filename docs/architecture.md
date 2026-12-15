# アーキテクチャと移行計画

## 全体像（Phase 0）

```
Browser (React SPA, ハッシュルーター)
   │  HTTPS / JSON
   ▼
Rust: Axum + Tokio  ── 認証・CSRF・RBAC・検証・計算・ワークフロー
   │
   ├─ data/control.sqlite3          users / tenants / memberships / sessions / invites / api_tokens / password_resets / email_verifications / totp_recovery_codes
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

### 性能のための仕組み（実測は [benchmark.md](benchmark.md)）

- **接続**: 1DBにつき writer 1本＋reader N本（WAL）。書き込みは直列、読み取りは並列。
  開いておくテナントDBは LRU で上限管理（`GENBA_MAX_OPEN_TENANTS`）。10万テナントでもファイルハンドルが枯渇しない。
- **フィールド索引**: アプリ保存時に、スカラー型フィールド（最大40個）ごとに部分式インデックス
  `ON records(tenant_id, <json式>, id) WHERE app_id = N` を自動作成・削除する。クエリ側は同じ式と**リテラルの app_id** を使うのでプランナーが必ず利用できる。
- **全文検索**: `records_fts`（FTS5 trigram）。3文字以上は索引、未満は索引表のみ走査。
- **複数値**: `record_multi(tenant_id, app_id, code, value, record_id)` にチェックボックス・ユーザー選択・作業者を展開（概念モデルの RecordValue）。
- **一貫性**: レコード本体・索引表・履歴・通知・アウトボックスは同一トランザクションで更新する。
- Cloudflare D1 も SQLite（FTS5 対応）なので、上記はそのまま移行できる。

## セキュリティ

- パスワード: Argon2id（ブロッキングスレッドで計算）
- セッション: 32バイト乱数トークン、DB には SHA-256 のみ保存。Cookie は `HttpOnly; SameSite=Lax`（本番は `Secure`）
- CSRF: 状態変更リクエストは `X-CSRF-Token` ヘッダー必須（セッションごとのトークン、定数時間比較）
- API トークン: `gos_` + 乱数、ハッシュのみ保存、テナント限定。発行時に30日/90日/365日または無期限の `expires_at` を付けられ、期限切れは認証時に拒否する
- XSS: React のエスケープ + CSP（`script-src 'self'`）。添付ファイルは画像以外 `attachment` 強制・`nosniff`
- 認可: すべてのハンドラーでテナント所属 → アプリ権限 → レコード閲覧範囲の順に確認。見えないものは 404 を返す
- 楽観ロック: レコード・アプリ設定は `revision` で同時更新を検出
- 監査ログ: アプリ作成/更新/削除/複製、レコード削除・一括操作・CSV入出力、ログイン/ログアウト、2段階認証の有効化/無効化、メンバー・グループ・招待・APIトークン変更、組織名の変更、自動化の保存/削除、シークレットの登録/削除、外部接続の作成/更新/削除/呼出、AI設定変更、バックアップの作成/ダウンロード、監査CSVの出力（出力自体も `audit.export` として記録）などを `audit_logs` に記録する。管理者は画面で参照でき、`GET /t/{tid}/audit-logs.csv` でCSV出力できる（数式注入対策つき）。400日を超えた監査ログは日次メンテナンスで削除する（保持期間はコード固定）

- Webhook: 送信先の名前解決結果がループバック・プライベート・リンクローカル・CGNAT・メタデータ（169.254.169.254）等なら拒否し、検査した IP に固定して接続（DNS リバインディング対策）。リダイレクトは追わない。
- AI 接続先: Webhook と同じ SSRF 対策を適用する（`https://` のみ。`GENBA_WEBHOOK_ALLOW_PRIVATE=true` のときと、このPCを1人で使う構成（[設定](configuration.md#このpcを1人で使う構成)）だけ `http://` とプライベート宛てを許可）。接続は名前解決で検査した IP に固定し、リダイレクトは追わない。
- 添付ファイル: 所属レコードの閲覧範囲で判定。未添付のファイルはアップロードした本人とアプリ管理者のみ。アップロード時に拡張子とマジックバイトで実行ファイル/スクリプト（`MZ`・ELF・`#!`・Mach-O・Java class 等）を拒否し、組織ごとの合計容量上限（`GENBA_TENANT_QUOTA_MB`、既定5GiB）を適用する。レコードにも変更履歴にも参照されなくなった添付（24時間以上前で `record_id` が無いもの）は日次メンテナンスで孤児ファイルとして削除する。
- ルックアップ: 参照先アプリのレコード閲覧範囲も適用（見えないレコードの値はコピーできない）。
- 認証の強化: TOTP 2段階認証（リカバリコードは1回限り。同一ステップの再利用は拒否）と、セッションの一覧（`user_agent` / `last_seen_at` 付き）・個別取り消し・他のセッションの一括取り消し。`GENBA_VERIFY_EMAIL` 有効時は新規登録で `email_verified=0` としてセッションを発行せず、SHA-256 ハッシュで保存する24時間・1回限りの確認トークンをメール送信する（招待経由の登録も同じ扱い。招待リンクだけではメール所有を証明しない）。確認リンク（`/#/verify/{token}`）で確認済みにしてログインと同じ応答を返し、未確認のままのログインは `403 {"error":"email_unverified"}` で拒否して確認メールを10分に1回まで再送する。
- シークレットの保存時暗号化: 自動化シークレット、外部接続の認証情報、AI APIキー、Webhook シークレット（アウトボックスに積む写しを含む）は AES-256-GCM（`enc:v1:` + base64(nonce‖暗号文+タグ)）で保存する。鍵は `GENBA_SECRET_KEY`（base64/hex の32バイト）か、未指定時に初回起動で自動生成する `data/secret.key`（Unix では `0600` で作成）。旧平文はテナントDBを開いたときにその場で暗号化する。鍵を紛失/差し替えると復号できないため、DBバックアップとは別に鍵も保全する（「バックアップと復旧」参照）。
- 招待トークン: DBには SHA-256 ハッシュ（`token_hash`）だけを保存し、平文は発行時の応答で一度だけ返す。旧平文を保存していたDBは v4 移行でハッシュ化する。
- レート制限: プロセス内の固定ウィンドウ制限（`GENBA_RATE_LIMIT=off` で無効化）。登録10回/時/IP、ログイン30回/10分/IP（あわせてメール単位で15分に10回失敗するとロック）、パスワード再設定30回/10分/IP、アップロード120回/分/テナント、AI呼出60回/分/テナント、受信Webhook 120回/分/トークン。`X-Forwarded-For` は `GENBA_TRUST_PROXY=true` のときだけ最終ホップをクライアントIPとして信頼する。
- CSV数式注入対策: レコードCSVと監査CSVの出力で、先頭が `=` `+` `-` `@` タブ CR のセルを、先頭に `'` を付けて無害化する（数値として解釈できる `-5` 等はそのまま残す）。
- HSTS: Secure Cookie 有効時（HTTPS配信時）に `Strict-Transport-Security: max-age=31536000` を付ける。
- 設定値の検証: 列挙値（`GENBA_AUTH` / `GENBA_MAIL` / `GENBA_RATE_LIMIT` / `GENBA_VERIFY_EMAIL`）・数値・`GENBA_BIND` の不正な値は、変数名と期待する形式を示して起動を止める（黙って既定値に落とさない）。`PRAGMA user_version` がプログラムの対応最新版より新しいDBは開かずにエラーを返す。
- stdio MCP: サーバー上でコマンドを起動するため、このPCを1人で使う構成（[設定](configuration.md#このpcを1人で使う構成)）か `GENBA_MCP_ALLOW_STDIO=true` のときだけ許可する。パスワード認証モードでテナントが自由なコマンドを指定する汎用MCPは、さらに `GENBA_MCP_ALLOW_CUSTOM_COMMAND=true` が無いと登録・実行できない（カタログ定義のMCPサーバーは対象外）。
- 運用・監視: `/api/health` はプロセス生存確認（常時 `ok`）専用で、`/api/ready` が制御DBへの `SELECT 1` とデータディレクトリへの書き込み可否を確認する（失敗時は503）。HTTPリクエストはメソッド・パス・ステータス・所要時間だけをアクセスログに残す（クエリ文字列と本文は記録しない）。Unix では SIGTERM でも正常終了（graceful shutdown）する。

### 既知の制限

- ログイン試行制限とレート制限はプロセス内メモリ（複数プロセス/複数台構成ではそれぞれ数えるため、共有ストアへ移す必要がある）
- OAuth / OIDC / Passkey は未対応（Phase 2）

## バックアップと復旧

バックアップ手段は次の3系統あり、用途が異なる。

- **アプリ内バックアップ（テナントDBのみ）**: 管理コンソールから組織のオーナー/管理者が手動で作成・ダウンロードできる（`POST /t/{tid}/admin/backup`、`GET /t/{tid}/admin/backups`、`GET /t/{tid}/admin/backups/{name}`）。サーバーを起動している間は毎日03時台（ローカル時間）に全テナント分を自動作成する。実体は `VACUUM INTO` による一貫性のあるスナップショットで、`data/backups/{tenant_id}/YYYYMMDD-HHMMSS.sqlite3` に新しい順に14世代を保持する。**添付ファイル（`files/`）と `control.sqlite3` は含まれない**ため、これ単独では完全な復旧はできない。
- **完全バックアップ**: `GENBA_DATA_DIR` 配下（`control.sqlite3`、`tenants/*.sqlite3`、`files/`）を同じ時点の一式として別ストレージ（R2 等）へ保存する。稼働中に取る場合は各 SQLite に `sqlite3 <db> ".backup <dest>"` を実行する。**`secret.key`（または `GENBA_SECRET_KEY` で管理する同一鍵）も必ず一緒に保全する**。鍵が無いと暗号化されたシークレット（自動化シークレット・接続の認証情報・AI APIキー・Webhook シークレット）は復号できなくなる。
- **移行前スナップショット**: マイグレーションが保留されていて現行バージョンが0より大きいときに、移行前に `data/backups/pre-migrate/{db名}-v{旧バージョン}.sqlite3` を自動作成し、DBごとに最新5世代を保持する。アップグレード時に問題が起きた場合の戻し先になる。逆に `user_version` がプログラムの対応最新版より新しいDBは、旧プログラムでは開けず起動エラーになる（プログラムを新しい版にするか、バックアップから復旧する）。

日次メンテナンス（毎日03時台、サーバー起動中）は、自動バックアップに加えて監査ログの保持期限超過分（400日超）の削除と孤児添付ファイルの掃除も行う。

### 復旧手順（特定テナント）

1. サーバーを止める。
2. 復元する `.sqlite3` を `data/tenants/{id}.sqlite3` として配置する。同じ場所に残っている `-wal` / `-shm` は取り除いてから差し替える。必要なら `data/files/{id}/` もバックアップから戻す。
3. `secret.key`（または `GENBA_SECRET_KEY`）は、暗号化された時点と同一の鍵に保つ。別の鍵だとシークレットを復号できない。
4. サーバーを起動し、`/api/ready` の応答、ログイン、対象のレコード/添付、シークレットを使った処理が復旧できているかを確認する。マイグレーションは `PRAGMA user_version` で管理しており、古いバックアップでも起動時に自動で最新化される。

- `control.sqlite3` だけを別時点のバックアップに差し替えると、`tenants` テーブルとテナントファイルの対応がずれる。そのため全体の復旧は完全バックアップ一式（`control.sqlite3` + `tenants/*.sqlite3` + `files/` + `secret.key`）を同じ時点のもので置き換えて行う。特定テナントだけの復旧は `control.sqlite3` を触らず `tenants/{id}.sqlite3` と `files/{id}/` の差し替えだけで可能（テナント別DBの利点）。
- アプリ内バックアップからの復旧も同じ手順で `.sqlite3` を差し替えるが、`files/` は含まれないため、添付を戻す場合は別途保全した `files/` を併せて戻す。
- 復旧が実際に動くかの確認（ドリル）は [operations.md](operations.md) の本番運用チェックリストを参照。

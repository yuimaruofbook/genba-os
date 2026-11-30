# 現場OS

誰でも無料で業務アプリ（フォーム・ワークフロー・データ管理）を作れる、kintone ライクなマルチテナント型プラットフォーム。
本リポジトリは要件定義書 v1.0 の **Phase 0 MVP** の実装です。

- バックエンド: Rust（Axum + Tokio + SQLite / rusqlite）
- フロントエンド: TypeScript + React + Vite（依存は React のみ）
- データ: テナントごとの SQLite ファイル（Cloudflare D1 / 共有 PostgreSQL への移行パスは [docs/architecture.md](docs/architecture.md)）

## 機能（要件定義書との対応）

| 要件 | 実装状況 |
|---|---|
| 6.1 アプリ・フォーム管理 | ✅ 作成/編集/削除/複製、ドラッグ＆ドロップのフォームデザイナー、13種のフィールド（文字列1行/複数行・数値・日付・日時・ラジオ・チェック・ドロップダウン・ユーザー選択・添付・ルックアップ・計算・グループ見出し）、必須・重複禁止・初期値・半幅、公開/非公開、テンプレート6種 |
| 6.2 レコード管理 | ✅ CRUD・複製、一覧（テーブル）、フィルタ・ソート・ページネーション、詳細画面、一括編集・一括削除、CSV入出力（UTF-8 BOM / Shift_JIS 読込対応・全件成功or全件ロールバック）、アプリ内キーワード検索 |
| 6.3 ビュー | ✅ 列・絞り込み・並び順を保存、リスト/カード表示、共有ビュー/個人ビュー |
| 6.4 ワークフロー | ✅ ステータス・作業者（作成者/ユーザー/グループ/フィールド）、直列＋条件分岐アクション、実行権限チェック、コメント（メンション）、変更履歴 |
| 6.5 権限・組織 | ✅ テナント完全分離、ユーザー・グループ、ロール（オーナー/管理者/メンバー）、アプリ単位の閲覧/追加/編集/削除/管理権限、レコード閲覧範囲（全件/作成者/同グループ）、招待リンク |
| 6.6 通知 | ✅ アプリ内通知（作業者割当・完了・メンション・コメント） / ⏳ メール通知は Phase 1 |
| 6.7 ダッシュボード | ✅ ホームの集計カード、アプリごとの件数・合計の棒グラフ集計（日/月/年） |
| 6.8 API | ✅ REST API、APIトークン（Bearer、テナント限定） / ⏳ Webhook・OAuth は Phase 1〜2 |
| 6.9 その他 | ✅ モバイル対応レイアウト、ダークモード（OS設定に追従）、日本語UI |
| 7.4 セキュリティ | Argon2id パスワードハッシュ、HttpOnly+SameSite Cookie、CSRFトークン、全SQLパラメータ化、CSP等のセキュリティヘッダー、ログイン試行制限、監査ログ、楽観ロック |

## 動かし方（ローカル）

必要なもの: Rust 1.85+、Node.js 20+

```powershell
cd frontend; npm install; npm run build; cd ..
```

```powershell
cd backend; cargo run --release
```

ブラウザで http://127.0.0.1:8080 を開き、「新規登録」からアカウントと組織を作成します。

### 開発モード（ホットリロード）

```powershell
cd backend; cargo run
```

```powershell
cd frontend; npm run dev
```

http://localhost:5173 を開きます（`/api` は 8080 にプロキシされます）。

### 環境変数

| 変数 | 既定値 | 説明 |
|---|---|---|
| `GENBA_BIND` | `127.0.0.1:8080` | 待ち受けアドレス（公開時は `0.0.0.0:8080`） |
| `GENBA_DATA_DIR` | `./data` | DB・添付ファイルの保存先 |
| `GENBA_STATIC_DIR` | `../frontend/dist` | フロントエンドのビルド成果物 |
| `GENBA_SECURE_COOKIE` | `false` | HTTPS 配信時は `true`（Cookie に Secure 属性） |
| `GENBA_ALLOW_SIGNUP` | `true` | `false` で招待制に |
| `GENBA_MAX_UPLOAD_MB` | `10` | 添付ファイルの上限 |

本番運用では HTTPS 終端（Cloudflare Tunnel / Caddy 等）の背後に置き、`GENBA_SECURE_COOKIE=true` を設定してください。

### バックアップ

`GENBA_DATA_DIR` 配下（`control.sqlite3`、`tenants/*.sqlite3`、`files/`）を丸ごとコピーすれば完全バックアップです。
稼働中に取る場合は `sqlite3 <db> ".backup <dest>"` を各DBに実行してください。復旧手順は [docs/architecture.md](docs/architecture.md#バックアップと復旧) を参照。

## ディレクトリ構成

```
backend/src/
  main.rs        設定・ルーター・セキュリティヘッダー
  db.rs          コントロールDB / テナントDB の管理とマイグレーション
  auth.rs        セッション・APIトークン・CSRF・テナントコンテキスト
  perm.rs        RBAC（アプリ権限・レコード閲覧範囲）
  model.rs       フォーム定義・ワークフロー定義と検証
  calc.rs        計算フィールドの式パーサー
  routes/        account / org / apps / records / views / files / csv_io
frontend/src/
  pages/         画面（ホーム・ウィザード・フォームデザイナー・一覧・詳細・組織・通知・アカウント）
  components/    フィールド入力/表示、フィルタ、レコードフォーム、共通UI
  templates.ts   アプリテンプレート
docs/            アーキテクチャと移行計画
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
```

`filters` は `[{"field":"amount","op":"gte","value":10000}]` 形式。演算子: `eq ne contains not_contains gt gte lt lte in not_in empty not_empty`。
システム項目 `$id $status $assignee $created_by $created_at $updated_by $updated_at`、値 `"$me"` はログインユーザー。

## テスト

```powershell
cd backend; cargo test
```

```powershell
cd frontend; npm run typecheck
```

## ライセンス

MIT（ソース公開方針は別途決定）

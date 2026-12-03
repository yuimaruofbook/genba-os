# 現場OS

誰でも無料で業務アプリ（フォーム・ワークフロー・データ管理）を作れる、kintone ライクなマルチテナント型プラットフォーム。
要件定義書 v1.0 の Must / Should 項目を実装済み。**10万レコードのアプリで一覧・並び替え・絞り込み・検索が約2〜11ms**。
同じPC・同じ10万件で OSS 競合 **NocoDB 0.301.3 / Directus 12.7.0 / NocoBase 2.2.53（PostgreSQL）** を実測比較し、**3製品すべてに対して全13項目で上回りました**（操作ごとに1.4〜44倍速く、同時アクセスの処理量は2.8〜6.6倍）。
Baserow 2.4.3 も Windows 上の非公式構成で計測し全13項目で上回りましたが、こちらは参考値です（[ベンチマークと競合比較](docs/benchmark.md)）。

自動化（ワークフロー）・AI（OpenAI / Claude / ローカル Ollama）・AI エージェント向け MCP サーバー・OpenAPI、**外部連携**（Chatwork・LINE・Teams・kintone・Backlog・freee・Notion などの API / MCP サーバー、郵便番号・祝日・インボイス登録番号）を内蔵（[自動化・AI・MCP ガイド](docs/automation.md)、[外部連携ガイド](docs/integrations.md)、[参考リポジトリとの機能比較](docs/feature-parity.md)）。

- バックエンド: Rust（Axum + Tokio + SQLite / rusqlite）
- フロントエンド: TypeScript + React + Vite（依存は React のみ）
- データ: テナントごとの SQLite ファイル（Cloudflare D1 / 共有 PostgreSQL への移行パスは [docs/architecture.md](docs/architecture.md)）

## 機能（要件定義書との対応）

| 要件 | 実装状況 |
|---|---|
| 6.1 アプリ・フォーム管理 | ✅ 作成/編集/削除/複製、ドラッグ＆ドロップのフォームデザイナー、14種のフィールド（文字列1行/複数行・数値・日付・日時・ラジオ・チェック・ドロップダウン・ユーザー選択・添付・ルックアップ・計算・グループ見出し・**テーブル（明細行。行内計算と `SUM(items.amount)` のような列合計）**）、必須・重複禁止・初期値・半幅、公開/非公開、**業務テンプレート102種**（総務・バックオフィス22／経理・財務15／給与・社会保険10／法務・コンプライアンス5／営業・顧客7／サポート5／建設・現場12／製造・品質9／人事・労務11／店舗・サービス6。**追加分: 社内ヘルプデスク・PC/IT資産台帳（Windows 10 残存・期限管理）・会議室予約・来客受付/入館管理・安否確認・SaaS/定期契約（解約申し出期限・利用率）・個人情報の開示等請求・受注〜出荷〜請求〜入金（税率別の消費税）・展示会リード・返品/交換/返金・NPS・重機の始業前点検・産廃マニフェスト（B2/D/E票の返送期限）・追加変更工事と施主承認・受入検査（不良率・特採）・設備の保全依頼（停止時間）・労働者名簿（法定記載事項・保存期限）・外国人雇用（在留期限・資格外活動）・シフト希望・顧客カルテ**。日報・経費精算・休暇申請・稟議・備品貸出・社用車・議事録・タスク・契約書・FAQ・出張・慶弔見舞金・郵便物受付・**電話伝言メモ・証明書の発行依頼・ITアカウント申請・法定保存文書の保存/廃棄**／**支払依頼（インボイス登録番号・源泉徴収税額の自動計算）・購買申請〜検収・証憑保管（電子帳簿保存法）・固定資産台帳（定額法の償却額）・新規取引先登録（反社チェック・与信）・請求書発行/入金消込（適格請求書・税率ごとの端数処理・一部入金）・小口現金（金種表で実査差額）・仮払金の精算・交際費（1人1万円基準）・法人カード照合・月次決算チェックリスト・部門別予実・資金繰り表・税務/社会保険の届出カレンダー**／**給与・社会保険: 月次給与計算（ダブルチェック・前月比）・賞与計算（標準賞与額・保険料・源泉所得税）と賞与支払届・年末調整・住民税の特別徴収（6月分と月額）・随時改定（月額変更届）・算定基礎届・退職手続き・産休/育休（給付の目安）・労災（休業補償・死傷病報告）・勤怠修正**／**押印申請・押印台帳・契約審査（下請法/取適法）・内部通報窓口（通報者と窓口だけが閲覧）・情報セキュリティ事故（個人情報保護委員会への速報/確報）**／顧客・案件・見積・営業活動・リード／問い合わせ・クレーム・修理受付／安全パトロール・ヒヤリハット・工事台帳・作業指示・資材発注・工事写真・**KY活動（4ラウンド法・WBGT）・出面表（人工×単価）・新規入場者教育/作業員名簿（CCUS・高齢者/年少者の通知）**／品質不具合・設備点検・在庫・**4M変更点管理・改善提案（効果額・回収月数）・生産日報（良品率・稼働率・OEE）・計測器の校正管理**／採用・入退社・資格・1on1・**残業の事前申請（36協定の月45h/100h未満チェック）・通勤手当・健康診断/面接指導・目標管理/人事評価（MBO）・身上異動届**／予約・売上報告・店舗巡回・**HACCP衛生管理記録**）。分類タブとキーワード検索で選択。テンプレートは**ビュー・自動化・サンプルデータまで一括作成**。初期値・絞り込みに**動的な値**（`$today` / `$today-7` / `$now` / `$me`）、新規入力で「**前回の内容から入力**」 |
| 見本アプリ：日報 | ✅ 作業明細（案件・作業内容・時間）と合計時間、**提出 → 上長確認 / 差し戻し（理由入力必須）→ 再提出**、ビュー6種（今日・自分・確認待ち（自分宛て）・直近7日・カレンダー・提出状況ボード）、自動化4種（平日17:30 提出リマインド、差し戻し時のコメントと通知、確認日時の自動記入、平日9:00 確認待ち件数の通知）、営業日8件のサンプル |
| 6.2 レコード管理 | ✅ CRUD・複製、一覧（テーブル）、フィルタ・ソート・ページネーション、詳細画面、一括編集・一括削除、CSV入出力（UTF-8 BOM / Shift_JIS 読込対応・全件成功or全件ロールバック）、アプリ内キーワード検索 |
| 6.3 ビュー | ✅ 列・絞り込み・並び順を保存、**リスト / カード / カンバン（ドラッグで値変更・タッチ対応）/ カレンダー**、共有ビュー/個人ビュー |
| 6.4 ワークフロー | ✅ ステータス・作業者（作成者/ユーザー/グループ/フィールド）、直列＋条件分岐アクション、実行権限チェック、コメント（メンション）、変更履歴 |
| 6.5 権限・組織 | ✅ テナント完全分離、ユーザー・グループ、ロール（オーナー/管理者/メンバー）、アプリ単位の閲覧/追加/編集/削除/管理権限、レコード閲覧範囲（全件/作成者/同グループ）、招待リンク |
| 6.6 通知 | ✅ アプリ内通知、**メール通知**（Resend 互換 API、トランザクショナル・アウトボックスで再送）、ユーザーごとの通知設定 |
| 6.7 ダッシュボード | ✅ ホームの集計カード、アプリごとの件数・合計の棒グラフ集計（日/月/年） |
| 6.8 API | ✅ REST API（呼び出し回数の上限なし）、APIトークン（Bearer、テナント限定）、**Webhook**（HMAC-SHA256 署名・SSRF 対策・自動再送・送信履歴・テスト送信） / ⏳ OAuth は Phase 2 |
| 自動化（ワークフロー） | ✅ **トリガー → 条件 → ステップ**の自動化（Home Assistant / n8n 方式）。トリガー: 追加・更新（項目指定）・ステータス変更・削除・スケジュール（HH:MM・曜日指定 / N分ごと）・手動ボタン・**受信 Webhook URL**。ステップ: 絞り込み・レコード更新/作成（別アプリへも）・コメント・通知・**HTTP リクエスト**（Slack/Teams/外部API）・**AI**・プロセスを進める・件数集計。`{{record.項目}}` `{{steps.1.text}}` などの変数、**テンプレート53種（通知・リマインド／承認・プロセス／データ自動入力／定期実行／外部連携／AI）。アプリの項目・ステータス・アクションを読み取って自動で当てはめる**（例: 少額は自動承認、添付のない申請は自動で差し戻し、承認の停滞をエスカレーション、期限3日前のリマインド、1週間動きのないものの通知、AI で本文から項目を自動入力・緊急度判定・翻訳、Slack/Google Chat/LINE/Backlog/kintone/Notion/GitHub/スプレッドシートへの連携、インボイス登録番号の照会、祝日を除く営業日だけの通知）、**曜日指定のスケジュール（平日のみ・毎週月曜など）**、通知先「メンバー全員」「管理者」、**実行履歴（各ステップの入出力・所要時間・エラー、Prefect 風タイムライン）**、テスト実行。**ステップごとの実行条件・再試行（回数/間隔）・実行モード（single/parallel）**、**シークレット（`{{secrets.名前}}`、履歴では伏せ字）**、失敗時の通知、**履歴からの再実行**。自動化の連鎖ループ防止、作成者の権限で実行 |
| AI | ✅ OpenAI 互換（OpenAI・Ollama・LM Studio・vLLM 等）/ Anthropic（Claude）を組織ごとに設定。**説明文からアプリを自動設計**、**自然文で検索（「今月の高額で未完了」→ 絞り込み条件）**、自動化の AI ステップ（要約・分類・下書き → 項目に保存）。ローカルの Ollama ならデータは外部に出ない。**AI アシスタント**（右下ボタン / Ctrl+J）がツールを使って検索・集計・登録・更新（操作内容を表示、本人の権限で実行）。**AI ログ**（用途・モデル・所要時間・失敗） |
| AI エージェント連携 | ✅ **MCP サーバー**（`/api/mcp`、Streamable HTTP）。Claude Code / Claude Desktop / Cursor / VS Code / Dify / n8n から 13 ツール（アプリ構造の取得、レコード検索・登録・更新・削除、承認フロー、コメント、集計、アプリ作成、自動化の実行）。設定スニペットを画面で生成。`/api/llms.txt`（AI 向けガイド）。**公式 MCP SDK クライアントで CI 検証** |
| 外部連携 | ✅ **連携先を組織で一度登録して、自動化・AI アシスタント・MCP から共通に使う**（n8n の Credentials＋ノード相当）。API コネクタ: Chatwork・LINE 公式アカウント・Slack・Teams（ワークフロー）・Google Chat・Discord・kintone・Backlog・GitHub・Notion・Google スプレッドシート（GAS）・郵便番号→住所・日本の祝日・インボイス登録番号（国税庁）・汎用 REST。**MCP クライアント**: Streamable HTTP と stdio（freee・kintone・Backlog・Chatwork・LINE・Notion の公式 MCP サーバー、任意のコマンド）。認証情報は伏せ字で保存し応答・履歴・エラーでも伏せる、接続テスト・試し実行、「AI からの利用を許可」したものだけ AI が使える（監査ログあり） |
| 管理コンソール | ✅ 利用状況（レコード・アプリ・メンバー・容量）、14日間の登録推移、自動化の成功/失敗と最近の失敗、Webhook 失敗・配信待ちの警告、シークレット、AI 設定（接続テスト付き）、AI ログ、システム情報。レコードの**変更履歴から1クリックで取り消し** |
| API | ✅ **OpenAPI 3.1 仕様**（`/api/openapi.json`）、API・連携ページ（トークン発行、curl 例） |
| 6.9 その他 | ✅ サイドバー（アプリ一覧）、**Ctrl+K の検索・移動パレット**、キーボードショートカット（`?` で一覧）、トースト通知・確認ダイアログ、詳細画面の前後移動、ダーク/ライト/自動テーマ切替、スマホではドロワーメニュー、日本語UI |
| 7.1 性能 | 読み取り接続プール、アプリ別の自動式インデックス、FTS5 trigram 全文検索、複数値索引表、応答圧縮。要件（一覧2秒・保存1秒）に対し実測 10ms / 3ms |
| 7.4 セキュリティ | Argon2id、HttpOnly+SameSite Cookie、CSRFトークン、全SQLパラメータ化、CSP等のヘッダー、ログイン試行制限、監査ログ、楽観ロック、**添付・ルックアップもレコード単位の閲覧範囲で判定**、パスワード再設定（1時間・1回限り・全セッション失効） |

## ワンタッチで起動

**Windows: `現場OSを起動.bat` をダブルクリックするだけ。** ブラウザが自動で開きます。

- Rust / Node.js が入っていれば、変更があった分だけ自動でビルドしてから起動します（初回のみ数分、2回目以降は数秒）。
- `デスクトップにショートカットを作成.bat` を一度実行すると、デスクトップの「現場OS」アイコンから起動できます。
- 開発環境が無いPCでは、CI が作る配布物 **genba-os-windows**（GitHub の Actions → 最新の実行 → Artifacts）を展開して `genba-os.exe` をダブルクリック。exe 1つに画面まで埋め込まれています。
- macOS / Linux は `./start.sh`。
- すでに起動中ならブラウザを開くだけ。8080番が他のアプリに使われていれば、空いているポートを自動で使います。
- データはフォルダ内の `data` に保存されます。黒いウィンドウを閉じると終了します。

**ログインは不要です（既定）。** 起動するとそのまま「ローカルユーザー」として「マイ組織」に入ります。
ログインなしモードはこのPCからのアクセス専用で、`127.0.0.1` 以外で待ち受けようとすると起動を止めます（誰でも全データを操作できてしまうため）。
メール＋パスワードでのログインに戻す場合は `GENBA_AUTH=password` を設定します（新しいサインイン方式は別途追加予定）。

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

### 環境変数

| 変数 | 既定値 | 説明 |
|---|---|---|
| `GENBA_BIND` | `127.0.0.1:8080` | 待ち受けアドレス（公開時は `0.0.0.0:8080`） |
| `GENBA_DATA_DIR` | `./data` | DB・添付ファイルの保存先 |
| `GENBA_STATIC_DIR` | （exe に埋め込み） | 指定すると画面をそのフォルダから配信（開発用） |
| `GENBA_AUTH` | `none` | `none`: ログインなし（ローカル専用、ローカルユーザーを自動作成）/ `password`: メール＋パスワードでログイン |
| `GENBA_OPEN_BROWSER` | `true`（CI では `false`） | 起動時にブラウザを開く |
| `GENBA_SECURE_COOKIE` | `false` | HTTPS 配信時は `true`（Cookie に Secure 属性） |
| `GENBA_ALLOW_SIGNUP` | `true` | `false` で招待制に |
| `GENBA_MAX_UPLOAD_MB` | `10` | 添付ファイルの上限 |
| `GENBA_PUBLIC_URL` | 実際に起動したアドレス | メール内リンクに使う公開URL |
| `GENBA_MAIL` | `off` | `off` / `log`（ログに出力・開発用）/ `api`（Resend 互換 API で送信） |
| `GENBA_MAIL_API_URL` | `https://api.resend.com/emails` | メール API のエンドポイント |
| `GENBA_MAIL_API_KEY` | | メール API キー |
| `GENBA_MAIL_FROM` | `現場OS <noreply@example.com>` | 差出人 |
| `GENBA_WEBHOOK_ALLOW_PRIVATE` | `false` | 社内ネットワーク宛て・http の Webhook を許可（セルフホスト用） |
| `GENBA_DB_READERS` | CPU数（2〜8） | 1DBあたりの読み取り接続数 |
| `GENBA_MAX_OPEN_TENANTS` | `512` | 同時に開くテナントDBの上限（超えたら使われていない順に閉じる） |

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
  search.rs      自動インデックス・全文検索・複数値索引
  outbox.rs      Webhook・メールの非同期配信（アウトボックス、署名、SSRF対策、再送）
  routes/        account / org / apps / records / views / files / csv_io
frontend/src/
  pages/         画面（ホーム・ウィザード・フォームデザイナー・一覧・詳細・組織・通知・アカウント）
  components/    フィールド入力/表示、フィルタ、レコードフォーム、共通UI
  templates.ts   アプリテンプレート（templates/ に分類別の定義と部品 kit.ts）
docs/            アーキテクチャと移行計画、ベンチマーク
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

API 結合テスト（88項目。Git Bash 等で実行。サーバーは `GENBA_AUTH=password GENBA_MAIL=log GENBA_WEBHOOK_ALLOW_PRIVATE=true` で起動しておく）:

```powershell
bash tools/smoke.sh
```

性能計測:

```powershell
node tools/bench.mjs --records 100000
```

## ライセンス

MIT（ソース公開方針は別途決定）

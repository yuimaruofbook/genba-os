# 外部連携ガイド（API コネクタ・MCP クライアント）

画面: サイドバー「外部連携」（登録・変更は組織の管理者）。

現場OS と外部サービスのつなぎ方は 2 方向あります。

| 方向 | 仕組み | 説明 |
|---|---|---|
| 外部 → 現場OS | MCP サーバー（`/api/mcp`）・REST API・受信 Webhook | [automation.md](automation.md#ai-エージェントmcp) を参照 |
| **現場OS → 外部** | **外部連携（コネクション）** | このページ。連携先を一度登録すれば、自動化・AI アシスタント・MCP から同じ接続を使える |

## しくみ

```
  外部連携（組織ごとに登録・認証情報は伏せ字で保存）
        │
        ├─ 自動化のステップ「外部サービス連携」  … 作成者の権限で実行、結果は {{steps.N.…}}
        ├─ AI アシスタント（list_connections / call_connection）
        └─ MCP（list_connections / call_connection）… 外部の AI エージェントから
                     ↑ 「AI からの利用を許可」した連携先だけ
```

連携先には 2 種類あります。

- **API コネクタ**: 現場OS が REST API を直接呼ぶ。操作（例: Chatwork の「ルームに投稿」）とパラメーターが決まっているので、自動化で選ぶだけで使える。
- **MCP コネクタ**: 現場OS が **MCP クライアント**になり、外部の MCP サーバーのツールを呼ぶ。接続テストでツール一覧（名前・入力スキーマ）を取得し、自動化・AI から選べるようになる。
  - Streamable HTTP（リモートの MCP サーバー。SSE 応答・`Mcp-Session-Id` 対応）
  - stdio（この PC でコマンドを起動。Claude Desktop の `command` / `args` / `env` と同じ形式）。起動したプロセスは使い回し、10分使われなければ止める

## 連携できるサービス

料金は 2026年12月時点の各社の公開情報にもとづく目安です。変更されることがあるので、利用前に公式の情報を確認してください。

### チャット・通知

| サービス | 種類 | できること | 料金の目安 |
|---|---|---|---|
| Chatwork | API | ルームに投稿・タスク作成・ルーム一覧 | フリープランでも API トークンを発行して利用可 |
| Chatwork（MCP） | MCP / stdio | 公式 `@chatwork/mcp-server` | 無料 |
| LINE 公式アカウント | API | プッシュ送信・全員に送信・今月の送信数 | コミュニケーションプランは月200通まで無料（LINE Notify は 2025年3月で終了したため、その代わりに） |
| LINE 公式アカウント（MCP） | MCP / stdio | 公式 `@line/line-bot-mcp-server` | 無料 |
| Slack（Incoming Webhook / Bot） | API | チャンネルに投稿 | フリープランで利用可 |
| Microsoft Teams（ワークフロー） | API | Webhook にアダプティブカードを投稿（旧 Office 365 コネクタの後継） | Microsoft 365 の範囲で追加費用なし |
| Google Chat | API | スペースの Webhook に投稿 | Google Workspace の範囲で追加費用なし |
| Discord | API | Webhook に投稿 | 無料 |

### 業務・会計

| サービス | 種類 | できること | 料金の目安 |
|---|---|---|---|
| kintone | API | レコード登録・更新・検索（`{"フィールドコード": 値}` で指定すると `{"value": …}` 形式に自動変換） | 有料（開発者ライセンスは無料） |
| kintone（MCP） | MCP / stdio | 公式 `@kintone/mcp-server` | 無料 |
| freee（会計・人事労務・請求書） | MCP / stdio | 公式 `freee-mcp`。初回だけこの PC で `npx freee-mcp configure` を実行して OAuth 認証 | MCP サーバーは無料（freee の契約範囲で利用） |

### プロジェクト・開発

| サービス | 種類 | できること | 料金の目安 |
|---|---|---|---|
| Backlog | API | 課題の追加・コメント・プロジェクト/種別一覧 | フリープランあり |
| Backlog（MCP） | MCP / stdio | 公式 `backlog-mcp-server` | 無料 |
| GitHub | API | Issue 作成 | 無料 |
| GitHub（MCP） | MCP / HTTP | 公式リモート MCP（`https://api.githubcopilot.com/mcp/`） | 無料 |

### ドキュメント・表計算

| サービス | 種類 | できること | 料金の目安 |
|---|---|---|---|
| Google スプレッドシート（GAS） | API | Apps Script のウェブアプリ経由で行を追加（OAuth 設定なし。スクリプトは登録画面に表示） | 無料 |
| Notion | API | データベースにページ追加・検索 | フリープランで利用可 |
| Notion（MCP） | MCP / stdio | 公式 `@notionhq/notion-mcp-server` | 無料 |

### 公的データ（無料）

| サービス | できること | 料金の目安 |
|---|---|---|
| 郵便番号→住所（zipcloud） | 郵便番号から `address` `prefecture` `city` `town` | 無料・登録不要 |
| 日本の祝日（holidays-jp） | `is_holiday` `name`。「休日ならこの自動化を終了する」で営業日だけ動く定期実行ができる | 無料・登録不要 |
| インボイス登録番号（国税庁 適格請求書発行事業者公表システム Web-API） | 登録番号から名称・所在地・登録日 | 無料（アプリケーション ID の申請が必要） |

### 汎用

| 種類 | 説明 |
|---|---|
| 汎用 REST API | 自社システム・基幹系など。ベース URL と認証ヘッダーを一度登録すれば、メソッド・パス・本文だけで呼べる。登録したホスト以外には送らない |
| MCP サーバー（URL 指定） | Streamable HTTP の MCP サーバー（社内の MCP サーバー、別の現場OS の `/api/mcp` など） |
| MCP サーバー（コマンド起動） | `npx` / `uvx` / `docker` などで起動する任意の MCP サーバー |
| Microsoft Learn（MCP） | 認証不要の公式ドキュメント検索。MCP 連携の動作確認にも使える |

freee のリモート MCP（`https://mcp.freee.co.jp/mcp`）や Notion のリモート MCP のように **OAuth でログインが必要なリモート MCP サーバー**には、まだ対応していません（ローカル版の公式 MCP サーバーを使ってください）。

## 自動化で使う

1. 外部連携で連携先を登録し、接続テストが「接続OK」になることを確認する
2. 自動化のステップ「外部サービス連携」で、連携先 → 操作（MCP ならツール）を選び、パラメーターを入力する。値には `{{record.項目}}` などの変数が使える
3. 結果は後のステップで使える

| 連携先 | 主な結果 |
|---|---|
| API コネクタ | `{{steps.N.status}}` `{{steps.N.body.…}}`（応答の JSON） |
| MCP | `{{steps.N.text}}`（ツールのテキスト結果）、`{{steps.N.json.…}}`（structuredContent、またはテキストが JSON ならそれ） |
| 郵便番号 | `{{steps.N.address}}` `{{steps.N.prefecture}}` `{{steps.N.city}}` `{{steps.N.town}}` |
| 祝日 | `{{steps.N.is_holiday}}` `{{steps.N.name}}` `{{steps.N.weekday}}` |
| インボイス | `{{steps.N.found}}` `{{steps.N.name}}` `{{steps.N.address}}` `{{steps.N.registration_date}}` |

自動化のテンプレート（外部連携・データ自動入力）:
- 新しいレコードを Chatwork に投稿
- ステータスの変化を LINE で知らせる
- 平日の朝に未完了件数を Teams へ（祝日は休み）
- 郵便番号から住所を自動入力

## AI から使う

連携先の「AI からの利用を許可する」をオンにすると、次の 2 つのツールで使えるようになります。

- `list_connections`: 許可された連携先と、その操作（API: 操作 ID とパラメーター / MCP: ツール名と入力スキーマ）
- `call_connection`: `{"connection_id": 1, "operation": "send_message", "arguments": {...}}`

画面右下の AI アシスタントと、MCP で接続した外部の AI エージェント（Claude Code など）の両方で使えます。認証情報は AI に渡らず、実行は監査ログ（`connection.call`）に残ります。

## 安全のための決まり

- **認証情報**（API トークン・Webhook URL・環境変数）はテナントDBの `connections.secrets` にだけ保存し、API の応答・画面・実行履歴・エラーメッセージには出さない（値が含まれていれば `****` に置き換える）。編集画面では「設定済み」とだけ表示し、空欄のまま保存すれば変更されない
- **登録・変更・削除・接続テスト・試し実行は組織の管理者のみ**。一覧と操作の定義はメンバー全員が見られる（自動化で選ぶため）
- 送信先は Webhook と同じ **SSRF 対策**（名前解決した IP を検査して固定、リダイレクトを追わない）。社内ネットワーク宛ては `GENBA_WEBHOOK_ALLOW_PRIVATE=true` か、このPCを1人で使う構成（[設定](configuration.md#このpcを1人で使う構成)）のときだけ
- パスに埋め込む値は URL エンコードし、登録したホスト以外へは送らない
- **stdio（コマンド起動）** はサーバー上で任意のコマンドを起動できてしまうため、既定ではこのPCを1人で使う構成（[設定](configuration.md#このpcを1人で使う構成)）でだけ有効。サーバー運用で使う場合は `GENBA_MCP_ALLOW_STDIO=true` を明示する。子プロセスには `PATH` など起動に必要な環境変数と、連携先に登録した値だけを渡す（現場OS 自身の設定値は渡さない）

## API

| メソッド | パス | 説明 |
|---|---|---|
| GET | `/api/t/{tid}/integrations/catalog` | 連携できるサービスの一覧 |
| GET | `/api/t/{tid}/connections` | 登録済みの連携先（認証情報は `secrets_set` に名前だけ） |
| POST | `/api/t/{tid}/connections` | 登録 `{name, connector, config, secrets, allow_agents}` |
| PUT | `/api/t/{tid}/connections/{id}` | 更新（`secrets` の空文字は変更なし、`clear_secrets` で削除） |
| DELETE | `/api/t/{tid}/connections/{id}` | 削除 |
| POST | `/api/t/{tid}/connections/{id}/test` | 接続テスト（MCP はツール一覧を取得して保存） |
| POST | `/api/t/{tid}/connections/{id}/call` | 試し実行 `{op, args}` |

## 連携先を増やすには

API コネクタは `backend/src/integrations.rs` の `build_catalog()` に JSON で 1 件追加するだけです（コードの追加は不要）。

```jsonc
{
  "id": "example", "name": "サービス名", "category": "chat", "kind": "api", "icon": "send",
  "desc": "説明", "pricing": "料金の目安", "docs": "https://…",
  "fields": [ /* 登録画面の入力欄。secret: true は伏せ字で保存 */ ],
  "base_url": "https://api.example.com/v1",
  "headers": {"Authorization": "Bearer {{secret.token}}"},
  "test": {"action": "me"},
  "actions": [
    {"id": "send", "label": "送信", "method": "POST", "path": "/rooms/{{params.room}}/messages", "body_type": "json",
     "body": {"text": "{{params.text}}"}, "params": [ /* 自動化の入力欄 */ ]}
  ]
}
```

テンプレートで使える値: `{{config.項目}}`（登録画面の値）、`{{secret.項目}}`（伏せ字の値）、`{{params.項目}}`（操作のパラメーター）。`cargo test` の `catalog_is_consistent` が、参照している項目・パラメーターがすべて定義済みかを検査します。

MCP コネクタは `"kind": "mcp"` と `"transport": "stdio"`（`command` / `args` / `env`）または `"http"`（`url` / `headers`）を指定します。

## テスト

`tools/smoke-automation.sh` の「外部連携」で、自分自身の `/api/mcp` への HTTP MCP 接続、`tools/mcp-stdio-echo.mjs`（依存なしのテスト用 stdio MCP サーバー）、汎用 REST、自動化ステップ、AI 利用の許可、伏せ字を確認します。`SMOKE_INTERNET=1` を付けると郵便番号・祝日の実際の API も呼びます。

# 自動化・AI・MCP ガイド

参考にした考え方:
- **Home Assistant**: 「トリガー → 条件 → アクション」とテンプレート（ブループリント）
- **n8n**: ノードを順につなぐステップ、HTTP リクエスト、受信 Webhook
- **Prefect**: 実行ごとの状態（成功・失敗・中止）と、各ステップの入出力・所要時間を残す実行履歴
- **Dify**: LLM をワークフローの1ステップとして使う、接続先（OpenAI 互換 / Anthropic / ローカル）の切り替え
- **Plane**: 管理画面（God mode）での利用状況の一覧
- **Paca**: 画面内の AI アシスタント、変更履歴の取り消し

機能ごとの比較表は [feature-parity.md](feature-parity.md)。

## 自動化

画面: サイドバー「自動化」、またはアプリ設定 →「自動化」タブ。

### トリガー

| 種類 | いつ動くか | 補足 |
|---|---|---|
| レコードが追加されたとき | 登録直後 | |
| レコードが更新されたとき | 更新のたび | 「この項目が変わったときだけ」に絞れる |
| ステータスが変わったとき | プロセスのアクション実行後 | 変わった先のステータスで絞れる |
| レコードが削除されたとき | 削除直後 | 削除前の値を `{{record.項目}}` で使える |
| スケジュール | 毎日 HH:MM / N 分ごと（5〜10080分） | サーバーのローカル時刻 |
| ボタンで手動実行 | レコード詳細画面のボタン | 編集権限のある人が実行できる |
| 外部から呼び出し | 専用 URL に POST されたとき | 受け取った JSON は `{{trigger.body.名前}}` |

### 条件とステップ

- 条件（任意）: レコードの値に対する条件をすべて満たすときだけ実行。満たさない場合は「中止」として履歴に残る。
- ステップは上から順に実行。失敗したらそこで止まる。
- ステップの「詳細設定」:
  - **実行条件**（n8n の IF）: 満たさないときはそのステップだけ飛ばす
  - **再試行**（Prefect の retries）: 失敗したら最大5回、0〜300秒おきにやり直す。履歴に試行回数が残る
  - **失敗しても次のステップに進む**
- **実行モード**（Home Assistant の mode）: 「毎回すぐ実行する」（既定）／「実行中なら新しい実行をスキップ」
- 失敗すると作成者に通知が届く。実行履歴の「もう一度実行」で同じ対象に再実行できる。

| ステップ | 内容 | 後のステップで使える値 |
|---|---|---|
| 条件で絞り込む | 途中で条件を確認し、合わなければ終了 | |
| レコードを更新 | 対象レコードの項目を書き換え | |
| レコードを作成 | このアプリ／別アプリに登録 | `{{steps.N.record_id}}` |
| コメントを追加 | 対象レコードにコメント | |
| 通知を送る | 作成者・作業者・ユーザー選択項目・指定ユーザー/グループ | |
| HTTP リクエスト | Slack / Teams / 外部 API へ送信（JSON・ヘッダー指定可） | `{{steps.N.body}}` `{{steps.N.status}}` |
| AI に依頼 | プロンプトを送り、回答を項目に保存も可 | `{{steps.N.text}}` `{{steps.N.json.キー}}` |
| プロセスを進める | 承認フローのアクションを実行 | |
| 件数を数える | 条件に合うレコード数 | `{{steps.N.count}}` |

### 変数（テンプレート）

`{{record.項目コード}}` `{{record.$id}}` `{{record.$status}}` `{{trigger.body.xxx}}` `{{steps.1.text}}` `{{today}}`（YYYY-MM-DD） `{{now}}` `{{app.name}}` `{{automation.name}}`

HTTP リクエストのステップでは `{{secrets.名前}}` も使える（管理コンソール →「シークレット」で登録。n8n の Credentials に相当）。値は画面に再表示されず、実行履歴では `****` に置き換えて記録する。

値が `{{...}}` だけのときは型（数値・配列）をそのまま渡す。例: 数値項目に `{{record.$id}}`。

### 安全のための決まり

- 自動化は**作成した人の権限**で動く。作成者が閲覧できないレコードは処理できない。
- 自動化が行った変更からは、別の自動化を起動しない（無限ループ防止）。変更履歴には「自動化: 名前」と記録される。
- レコードのイベントは業務データと同じトランザクションで記録し、コミット後に実行する（保存に失敗したのに実行される、ということがない）。
- HTTP リクエストは Webhook と同じ SSRF 対策（社内ネットワーク宛ては既定で拒否、リダイレクトを追わない）。社内向けに使う場合は `GENBA_WEBHOOK_ALLOW_PRIVATE=true`。
- 実行履歴は自動化ごとに直近 1000 件を保存。失敗は管理コンソールに表示される。

## AI

画面: 管理コンソール →「AI 設定」（組織の管理者）。

| 接続先 | 方式 | URL の例 |
|---|---|---|
| OpenAI | OpenAI 互換 | `https://api.openai.com/v1` |
| Anthropic（Claude） | Anthropic | `https://api.anthropic.com` |
| Ollama（このPC） | OpenAI 互換 | `http://127.0.0.1:11434/v1`（キー不要。データは外部に出ない） |
| LM Studio / vLLM | OpenAI 互換 | `http://127.0.0.1:1234/v1` など |

使える場所:
- アプリ作成 →「AI に作ってもらう」: 説明文からフォーム（項目・種類・選択肢・計算式）を設計
- レコード一覧 →「AI に聞く」: 自然文を絞り込み条件に変換（例: 「今月作成されて金額が10万円以上のもの」）
- 自動化の「AI に依頼」ステップ: 要約・分類・返信文の下書きなど
- **AI アシスタント**（画面右下のボタン、または Ctrl+J）: 会話しながらデータを調べる・集計する・登録や更新をする。MCP と同じツール（`list_apps` `describe_app` `search_records` `get_record` `aggregate` `create_record` `update_record` `add_comment` `run_process_action`）を、**ログインしている人の権限で**使う。削除と自動化の実行はさせない。回答ごとに使ったツールと引数を表示する。OpenAI 互換の tools と Anthropic の tool_use の両方に対応（ツール対応モデルが必要）
- **AI ログ**（管理コンソール）: 呼び出しごとの用途・モデル・所要時間・成否・入出力文字数（Dify の LLMOps に相当）

## AI エージェント（MCP）

画面: サイドバー「API・連携」。接続用のコマンド・設定ファイルを生成できる。

- エンドポイント: `http://<サーバー>/api/mcp`（Streamable HTTP, JSON-RPC 2.0, プロトコル 2025-06-18 / 2025-03-26 / 2024-11-05）
- 認証: `Authorization: Bearer gos_...`（API トークン）。ログインなしモードでは、このPCからはトークンなしで接続できる
- 別のサイトからブラウザ経由で呼ばれないよう、Origin と Content-Type を検証する

```powershell
claude mcp add --transport http genba-os http://127.0.0.1:8080/api/mcp
```

ツール: `list_apps` `describe_app` `search_records` `get_record` `create_record` `update_record` `delete_record` `run_process_action` `add_comment` `aggregate` `create_app` `list_automations` `run_automation`

公式 SDK（`@modelcontextprotocol/sdk`）のクライアントでの動作確認:

```powershell
npm i --no-save --prefix $env:TEMP\mcp-sdk @modelcontextprotocol/sdk@1.32.2
$env:MCP_SDK_DIR="$env:TEMP\mcp-sdk\node_modules"; $env:GENBA_URL="http://127.0.0.1:8080"; node tools/mcp-client-check.mjs
```

## テスト

```powershell
bash tools/smoke-automation.sh
```

（`GENBA_URL` で対象サーバー、`AI_BASE_URL` と `AI_MODEL` を指定すると AI（アシスタントのツール呼び出しを含む）の確認も行う。CI では AI 以外の約 55 項目と、公式 MCP SDK クライアントでの確認を毎回実行）

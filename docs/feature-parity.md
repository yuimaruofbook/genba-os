# 参考リポジトリとの機能比較

対象: [Plane](https://github.com/makeplane/plane) / [Paca](https://github.com/Paca-AI/paca) / [Devlane](https://github.com/Devlaner/devlane) / [Prefect](https://github.com/PrefectHQ/prefect) / [n8n](https://github.com/n8n-io/n8n) / [Dify](https://github.com/langgenius/dify) / [Home Assistant](https://github.com/home-assistant/core)

記号: ✅ 実装済み（自動テストあり） / 🟡 一部（説明欄に範囲） / ❌ 未実装（理由・代わりの手段）

現場OS は「現場の業務アプリ（kintone 型）」なので、各リポジトリの**全機能を真似るのではなく、業務アプリ基盤に効く仕組み**を取り込んだ。
取り込まなかったものも理由とあわせて残す。テストは `tools/smoke-automation.sh`（81項目＋公開 API 2項目）と `tools/mcp-client-check.mjs`（公式 MCP SDK クライアントで 18項目）、`tools/smoke.sh`（88項目）。

## 自動化・ワークフロー（n8n / Prefect / Home Assistant）

| 機能 | 参考元 | 現場OS | 説明 |
|---|---|---|---|
| トリガー → 条件 → アクション | Home Assistant | ✅ | レコード追加・更新（項目指定）・ステータス変更・削除・スケジュール・ボタン・受信 Webhook |
| 実行モード（single / parallel） | Home Assistant | ✅ | single は実行中なら新しい実行を「スキップ」として記録。queued / restart は ❌（業務データの二重更新を避けるため採用せず） |
| ステップごとの実行条件（IF） | n8n | ✅ | 満たさないステップだけ飛ばし、履歴に理由を残す |
| 再試行（retries / retry_delay） | Prefect | ✅ | 0〜5回・0〜300秒。履歴に試行回数 |
| 失敗しても続行 | n8n（Continue On Fail） | ✅ | |
| 失敗時の通知 | n8n Error Workflow / Prefect Automations | ✅ | 作成者にアプリ内通知 → クリックで自動化を開く |
| 実行履歴（ステップごとの入出力・所要時間） | Prefect / HA トレース / n8n Executions | ✅ | 直近1000件。管理コンソールで状態絞り込み |
| 履歴から再実行 | Prefect / n8n Retry | ✅ | 同じ対象でもう一度実行 |
| スケジュール | Prefect / n8n Cron | 🟡 | 毎日 HH:MM と N 分ごと。cron 式は未対応 |
| 受信 Webhook | n8n Webhook ノード | ✅ | 専用 URL（トークンはハッシュ保存）。`{{trigger.body.x}}` |
| HTTP リクエスト | n8n HTTP Request | ✅ | SSRF 対策つき |
| 認証情報の保管（Credentials） | n8n | ✅ | 管理コンソール「シークレット」。`{{secrets.名前}}` は HTTP ステップのみ、履歴では `****` |
| テンプレート変数 | HA テンプレート / n8n 式 | ✅ | `{{record.x}}` `{{steps.N.x}}` `{{today}}` 等。JavaScript 式は ❌（任意コード実行を避ける） |
| AI ステップ | n8n AI / Dify LLM ノード | ✅ | 回答を項目に保存、JSON 抽出 |
| ビジュアルなノード編集（キャンバス） | n8n | 🟡 | 縦に並ぶフローカード（現場の利用者向けに分岐なしの一直線）。分岐・ループ・並列は ❌ |
| 外部サービス連携ノード | n8n | 🟡 | 日本の業務で多いサービスに絞った API コネクタ（Chatwork・LINE・Teams・kintone・Backlog など）＋外部 MCP サーバー。カタログは JSON 定義で追加できる。数百種の網羅はしない（HTTP リクエスト・汎用 REST・MCP で補う） |
| コード実行ノード | n8n Code / Prefect | ❌ | マルチテナント SaaS で任意コードを動かさない方針 |
| ブループリント（テンプレートから作成） | Home Assistant | 🟡 | 一覧画面のテンプレートから作成。共有・インポートは未対応 |
| 無限ループ防止 | — | ✅ | 自動化による変更からは別の自動化を起動しない |
| トランザクショナルアウトボックス | — | ✅ | 業務データのコミット後に必ず1回実行 |

## AI（Dify / Paca / Plane）

| 機能 | 参考元 | 現場OS | 説明 |
|---|---|---|---|
| モデルプロバイダーの切り替え | Dify / n8n | ✅ | OpenAI 互換（OpenAI・Ollama・LM Studio・vLLM）と Anthropic |
| ツールを使うエージェント | Dify Agent / Paca AI agents | ✅ | 画面右下の AI アシスタント（Ctrl+J）。MCP と同じツールで検索・集計・登録・更新。削除と自動化の実行はさせない |
| エージェントの操作の可視化 | Dify / Paca | ✅ | 回答ごとに「どのツールを何の引数で呼んだか」を表示 |
| LLM 利用ログ（LLMOps） | Dify | ✅ | 管理コンソール「AI ログ」: 用途・モデル・所要時間・失敗・入出力文字数・7日集計 |
| 自然文 → アプリ設計 | Plane / Paca | ✅ | アプリ作成「AI に作ってもらう」 |
| 自然文 → 検索条件 | Plane（AI 検索） | ✅ | 一覧「AI に聞く」 |
| ページ（ドキュメント）での AI 執筆 | Plane Pages | ❌ | ドキュメント機能自体を持たない（業務アプリ基盤のため） |
| RAG（ナレッジベース） | Dify | ❌ | 将来課題。現在は search_records ツールの全文検索で代替 |
| プロンプト IDE / 評価 | Dify | ❌ | |
| トークン数・料金の集計 | Dify | 🟡 | 文字数で記録（プロバイダー間で共通に取れるため） |

## MCP・API（Dify / Paca / n8n）

| 機能 | 参考元 | 現場OS | 説明 |
|---|---|---|---|
| MCP サーバー | Paca / n8n MCP Server Trigger / Dify | ✅ | Streamable HTTP、プロトコル 2025-06-18 / 2025-03-26 / 2024-11-05、13 ツール |
| 公式 SDK クライアントでの検証 | — | ✅ | `@modelcontextprotocol/sdk` の Client + StreamableHTTPClientTransport で初期化・ツール一覧・CRUD・エラー（CI で毎回実行） |
| MCP の認証 | — | ✅ | API トークン（Bearer）。Origin・Content-Type 検証で CSRF を防止 |
| MCP クライアント（外部 MCP をツールとして使う） | Dify / n8n | ✅ | Streamable HTTP（SSE・セッション ID 対応）と stdio（プロセスを使い回し）。自動化のステップ・AI アシスタント・MCP の `call_connection` から使う。OAuth が必要なリモート MCP は未対応 |
| REST API + OpenAPI | Plane / Dify BaaS / Prefect | ✅ | `/api/openapi.json`（3.1）、`/api/llms.txt` |
| API トークン | Plane / Dify | ✅ | 組織ごと、ハッシュ保存 |
| 送信 Webhook | Plane / n8n | ✅ | 署名つき、再送・配信履歴 |

## 管理画面・UI（Plane / Devlane / Paca）

| 機能 | 参考元 | 現場OS | 説明 |
|---|---|---|---|
| 管理コンソール（God mode / Instance admin） | Plane / Devlane | ✅ | 概要（件数・容量・失敗）、自動化の実行履歴、シークレット、AI 設定、AI ログ、システム |
| 監査ログ | Plane | ✅ | シークレットの変更も記録 |
| 変更履歴の取り消し | Paca（Activity revert） | ✅ | 項目の更新を1クリックで変更前に戻す（取り消しも履歴に残る） |
| 自動化による変更の明示 | — | ✅ | 変更履歴に「自動化: 名前」 |
| 一覧・カンバン・カレンダー・カード表示 | Plane / Devlane Views | ✅ | 保存ビュー |
| 集計・グラフ | Plane Analytics | ✅ | 項目別・期間別集計。横棒・縦棒・積み上げ・折れ線・円・表、クロス集計（2軸）、合計/平均/最大/最小 |
| ガントチャート | Paca / Plane | ❌ | |
| サイクル・モジュール（スプリント） | Plane / Devlane | ❌ | プロジェクト管理ツール固有の概念。プロセス管理（ステータス・承認）で代替 |
| コマンドパレット・ショートカット | Plane / Devlane | ✅ | Ctrl+K（AI アシスタントも呼べる）、Ctrl+J、? |
| 通知（メンション・担当・失敗） | Plane | ✅ | |
| ダークモード・スマホ表示 | Plane | ✅ | |

## まとめ

- **取り込み済み**: HA の実行モード・トリガー/条件/アクション・トレース、Prefect の再試行と実行状態・再実行、n8n の Credentials・IF・Continue On Fail・Error Workflow・Webhook、Dify のプロバイダー切替・エージェント・LLMOps ログ、Paca の AI アシスタント・MCP・Activity revert、Plane/Devlane の管理コンソール・ビュー・コマンドパレット。
- **意図的に採用しなかった**: 任意コード実行（Code ノード）、JavaScript 式、queued/restart モード（マルチテナントでの安全性・二重更新防止のため）。
- **今後の候補**: cron 式、分岐（IF/Switch）を持つフロー、OAuth が必要なリモート MCP サーバーへの接続、RAG、ガントチャート。

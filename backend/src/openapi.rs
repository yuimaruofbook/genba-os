//! OpenAPI 3.1 仕様と、AI エージェント向けの利用ガイド（llms.txt）

use axum::{extract::State, http::header, response::IntoResponse, Json};
use serde_json::{json, Map, Value};

use crate::AppState;

struct Ep(&'static str, &'static str, &'static str, &'static str, Option<&'static str>);

const EPS: &[Ep] = &[
    Ep("get", "/t/{tid}/apps", "アプリ", "アプリ一覧", None),
    Ep("post", "/t/{tid}/apps", "アプリ", "アプリを作成", Some("AppInput")),
    Ep("get", "/t/{tid}/apps/{aid}", "アプリ", "アプリの定義（項目・設定・権限）", None),
    Ep("put", "/t/{tid}/apps/{aid}", "アプリ", "アプリの定義を更新", Some("AppInput")),
    Ep("delete", "/t/{tid}/apps/{aid}", "アプリ", "アプリを削除", None),
    Ep("get", "/t/{tid}/apps/{aid}/records", "レコード", "レコード一覧（q, filters, sort, order, limit, offset, view）", None),
    Ep("post", "/t/{tid}/apps/{aid}/records", "レコード", "レコードを作成", Some("RecordInput")),
    Ep("get", "/t/{tid}/apps/{aid}/records/{rid}", "レコード", "レコード1件と実行可能なアクション", None),
    Ep("put", "/t/{tid}/apps/{aid}/records/{rid}", "レコード", "レコードを更新（revision で楽観ロック）", Some("RecordInput")),
    Ep("delete", "/t/{tid}/apps/{aid}/records/{rid}", "レコード", "レコードを削除", None),
    Ep("post", "/t/{tid}/apps/{aid}/records/bulk-update", "レコード", "一括更新", None),
    Ep("post", "/t/{tid}/apps/{aid}/records/bulk-delete", "レコード", "一括削除", None),
    Ep("post", "/t/{tid}/apps/{aid}/records/{rid}/actions", "プロセス", "プロセスのアクションを実行（ステータスを進める）", None),
    Ep("get", "/t/{tid}/apps/{aid}/records/{rid}/comments", "レコード", "コメント一覧", None),
    Ep("post", "/t/{tid}/apps/{aid}/records/{rid}/comments", "レコード", "コメントを追加", None),
    Ep("get", "/t/{tid}/apps/{aid}/records/{rid}/history", "レコード", "変更履歴", None),
    Ep("post", "/t/{tid}/apps/{aid}/records/{rid}/history/{hid}/revert", "レコード", "変更履歴の1件を取り消す（変更前の値に戻す）", None),
    Ep("get", "/t/{tid}/apps/{aid}/aggregate", "レコード", "集計（group_by, sum, unit）", None),
    Ep("get", "/t/{tid}/apps/{aid}/export.csv", "CSV", "CSV 出力", None),
    Ep("post", "/t/{tid}/apps/{aid}/import", "CSV", "CSV 取込（text/csv）", None),
    Ep("post", "/t/{tid}/apps/{aid}/files", "ファイル", "添付ファイルをアップロード（multipart, file）", None),
    Ep("get", "/t/{tid}/apps/{aid}/views", "ビュー", "ビュー一覧", None),
    Ep("get", "/t/{tid}/automations", "自動化", "自動化一覧（app_id で絞り込み）", None),
    Ep("post", "/t/{tid}/automations", "自動化", "自動化を作成", Some("AutomationInput")),
    Ep("get", "/t/{tid}/automations/{id}", "自動化", "自動化の定義", None),
    Ep("put", "/t/{tid}/automations/{id}", "自動化", "自動化を更新", Some("AutomationInput")),
    Ep("delete", "/t/{tid}/automations/{id}", "自動化", "自動化を削除", None),
    Ep("post", "/t/{tid}/automations/{id}/run", "自動化", "今すぐ実行（record_id, body）", None),
    Ep("get", "/t/{tid}/automation-runs", "自動化", "実行履歴", None),
    Ep("get", "/t/{tid}/automation-runs/{run_id}", "自動化", "実行の詳細（各ステップの入出力）", None),
    Ep("post", "/t/{tid}/automation-runs/{run_id}/rerun", "自動化", "同じ対象でもう一度実行", None),
    Ep("get", "/t/{tid}/secrets", "自動化", "シークレット一覧（値は伏せ字、管理者）", None),
    Ep("put", "/t/{tid}/secrets/{name}", "自動化", "シークレットを保存（value、管理者）", None),
    Ep("delete", "/t/{tid}/secrets/{name}", "自動化", "シークレットを削除（管理者）", None),
    Ep("get", "/t/{tid}/integrations/catalog", "外部連携", "連携できるサービスの一覧（API コネクタ・MCP サーバー）", None),
    Ep("get", "/t/{tid}/connections", "外部連携", "登録済みの連携先（認証情報は返さない）", None),
    Ep("post", "/t/{tid}/connections", "外部連携", "連携先を登録（name, connector, config, secrets, allow_agents。管理者）", None),
    Ep("put", "/t/{tid}/connections/{id}", "外部連携", "連携先を更新（secrets の空文字は変更なし。管理者）", None),
    Ep("delete", "/t/{tid}/connections/{id}", "外部連携", "連携先を削除（管理者）", None),
    Ep("post", "/t/{tid}/connections/{id}/test", "外部連携", "接続テスト（MCP はツール一覧を取得。管理者）", None),
    Ep("post", "/t/{tid}/connections/{id}/call", "外部連携", "操作を試し実行（op, args。管理者）", None),
    Ep("post", "/hooks/{token}", "自動化", "受信 Webhook（認証不要、トークン付き URL）", None),
    Ep("post", "/t/{tid}/ai/generate-app", "AI", "説明文からアプリ定義を生成", None),
    Ep("post", "/t/{tid}/apps/{aid}/ai/query", "AI", "自然文を絞り込み条件に変換", None),
    Ep("post", "/t/{tid}/ai/chat", "AI", "AI アシスタント（messages。ツールを使って検索・集計・登録・更新）", None),
    Ep("get", "/t/{tid}/ai/logs", "AI", "AI の呼び出しログ（管理者）", None),
    Ep("post", "/me/totp/setup", "アカウント", "2段階認証セットアップ（secret と otpauth URI を発行）", None),
    Ep("post", "/me/totp/enable", "アカウント", "2段階認証を有効化（code。リカバリコード8件を一度だけ返す）", None),
    Ep("post", "/me/totp/disable", "アカウント", "2段階認証を無効化（password, code）", None),
    Ep("get", "/me/sessions", "アカウント", "セッション一覧（トークン自体は返さない）", None),
    Ep("delete", "/me/sessions/{id}", "アカウント", "セッションを1件取り消す", None),
    Ep("post", "/me/sessions/revoke-others", "アカウント", "現在のセッション以外を取り消す", None),
    Ep("delete", "/me", "アカウント", "アカウントを削除（password。唯一のオーナーの組織がある場合は不可）", None),
    Ep("delete", "/t/{tid}", "組織", "組織を削除（オーナーのみ。confirm_name と password）", None),
    Ep("get", "/t/{tid}/tokens", "組織", "API トークン一覧（expires_at を含む）", None),
    Ep("post", "/t/{tid}/tokens", "組織", "API トークンを発行（expires_in_days: 30/90/365/null）", None),
    Ep("get", "/t/{tid}/members", "組織", "メンバー一覧", None),
    Ep("get", "/t/{tid}/notifications", "組織", "通知一覧", None),
    Ep("get", "/t/{tid}/audit-logs.csv", "組織", "監査ログ CSV 出力（管理者）", None),
    Ep("post", "/t/{tid}/admin/backup", "管理", "今すぐバックアップを作成（管理者。添付ファイルは含まない）", None),
    Ep("get", "/t/{tid}/admin/backups", "管理", "バックアップ一覧（管理者）", None),
    Ep("get", "/t/{tid}/admin/backups/{name}", "管理", "バックアップをダウンロード（管理者）", None),
    Ep("post", "/mcp", "MCP", "MCP（JSON-RPC 2.0, Streamable HTTP）", None),
];

pub fn spec(base_url: &str) -> Value {
    let mut paths = Map::new();
    for Ep(method, path, tag, summary, body) in EPS {
        let params: Vec<Value> = path
            .split('/')
            .filter(|s| s.starts_with('{'))
            .map(|s| {
                let name = s.trim_matches(|c| c == '{' || c == '}');
                json!({"name": name, "in": "path", "required": true, "schema": {"type": if matches!(name, "tid" | "token" | "name") { "string" } else { "integer" }}})
            })
            .collect();
        let mut op = json!({"tags": [tag], "summary": summary, "parameters": params, "responses": {"200": {"description": "OK", "content": {"application/json": {}}}, "4XX": {"$ref": "#/components/responses/Error"}}});
        if let Some(b) = body {
            op["requestBody"] = json!({"required": true, "content": {"application/json": {"schema": {"$ref": format!("#/components/schemas/{b}")}}}});
        }
        if *path == "/hooks/{token}" {
            op["security"] = json!([]);
        }
        paths.entry(path.to_string()).or_insert_with(|| json!({}))[*method] = op;
    }
    json!({
        "openapi": "3.1.0",
        "info": {"title": "現場OS API", "version": env!("CARGO_PKG_VERSION"),
                 "description": "業務アプリ（フォーム・レコード・プロセス・自動化）を操作する REST API。認証は `Authorization: Bearer gos_...`（アカウント設定 → API トークン）。tid は組織 ID。"},
        "servers": [{"url": format!("{base_url}/api")}],
        "security": [{"bearer": []}],
        "paths": paths,
        "components": {
            "securitySchemes": {"bearer": {"type": "http", "scheme": "bearer"}},
            "responses": {"Error": {"description": "エラー", "content": {"application/json": {"schema": {"type": "object", "properties": {"error": {"type": "string"}, "message": {"type": "string"}, "fields": {"type": "array"}}}}}}},
            "schemas": {
                "RecordInput": {"type": "object", "properties": {"values": {"type": "object", "description": "{項目コード: 値}"}, "revision": {"type": "integer"}}, "required": ["values"]},
                "AppInput": {"type": "object", "properties": {"name": {"type": "string"}, "description": {"type": "string"}, "icon": {"type": "string"}, "fields": {"type": "array", "items": {"type": "object"}}, "settings": {"type": "object"}}, "required": ["name"]},
                "AutomationInput": {"type": "object", "required": ["app_id", "name", "trigger", "steps"], "properties": {
                    "app_id": {"type": "integer"}, "name": {"type": "string"}, "enabled": {"type": "boolean"},
                    "trigger": {"type": "object", "properties": {"type": {"enum": crate::automation::TRIGGERS}, "fields": {"type": "array"}, "to_status": {"type": "string"}, "every_minutes": {"type": "integer"}, "at": {"type": "string", "description": "HH:MM"}}},
                    "conditions": {"type": "array"},
                    "steps": {"type": "array", "items": {"type": "object", "properties": {"type": {"enum": crate::automation::STEP_TYPES}, "name": {"type": "string"}, "config": {"type": "object"}, "continue_on_error": {"type": "boolean"}}}}}},
            }
        }
    })
}

pub async fn openapi(State(st): State<AppState>) -> Json<Value> {
    Json(spec(&st.config.public_url))
}

/// AI エージェント向けの利用ガイド（llms.txt 形式）
pub async fn llms_txt(State(st): State<AppState>) -> impl IntoResponse {
    let u = &st.config.public_url;
    let body = format!(
        r#"# 現場OS

> 誰でも業務アプリ（フォーム・ワークフロー・データ管理）を作れる業務プラットフォーム。AI エージェントは MCP か REST API で操作できる。

## つなぎ方
- MCP（推奨）: {u}/api/mcp （Streamable HTTP, JSON-RPC 2.0）。ヘッダー `Authorization: Bearer <APIトークン>`
  - Claude Code: `claude mcp add --transport http genba-os {u}/api/mcp --header "Authorization: Bearer gos_..."`
- REST API: {u}/api （OpenAPI: {u}/api/openapi.json）
- API トークンは画面の「API・連携」から発行する。トークンは1つの組織専用で、発行したユーザーの権限で動く。

## データモデル
- 組織（tid）> アプリ（aid）> レコード（rid）。レコードの値は {{項目コード: 値}}。
- 項目の種類: text textarea number date(YYYY-MM-DD) datetime(YYYY-MM-DDTHH:MM) radio dropdown checkbox(配列) user(ユーザーID配列) file lookup calc(自動計算) table(行オブジェクトの配列)
- プロセス管理: レコードには status と assignees（作業者）があり、アクション（action_id）で次のステータスへ進める。
- 絞り込み: filters=[{{"field":"amount","op":"gte","value":10000}}]。op: eq ne contains not_contains gt gte lt lte in not_in empty not_empty。
  システム項目 $id $status $assignee $created_by $created_at $updated_at、値 "$me" は自分。

## 手順の例
1. list_apps → describe_app で項目コードを確認
2. search_records で探す / create_record で登録 / update_record で更新
3. 承認フローは get_record で actions を見て run_process_action
4. 外部サービス（Chatwork・LINE・Slack・Teams・kintone・Backlog・freee など）は list_connections → call_connection。
   組織の管理者が「外部連携」で登録し、AI からの利用を許可したものだけが使える（認証情報は AI に渡らない）

## 自動化（ワークフロー）
- トリガー: {triggers}
- ステップ: {steps}
- テンプレート: {{{{record.項目コード}}}} {{{{trigger.body.xxx}}}} {{{{steps.1.text}}}} {{{{today}}}} {{{{now}}}}
"#,
        triggers = crate::automation::TRIGGERS.join(", "),
        steps = crate::automation::STEP_TYPES.join(", "),
    );
    ([(header::CONTENT_TYPE, "text/markdown; charset=utf-8")], body)
}

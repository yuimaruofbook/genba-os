//! MCP（Model Context Protocol）サーバー。
//!
//! Claude Code / Claude Desktop / Cursor / Dify / n8n などの AI エージェントが、
//! 現場OS のアプリ・レコード・プロセス・自動化を「ツール」として直接使えるようにする。
//!
//! * トランスポート: Streamable HTTP（POST /api/mcp に JSON-RPC 2.0、応答は JSON）
//! * 認証: `Authorization: Bearer gos_...`（API トークン。トークンの組織・ユーザーの権限で動く）
//!   ログインなしモードでは、トークンなしでもローカル（127.0.0.1）からの接続を受け付ける
//! * ブラウザ経由の不正呼び出し（DNS リバインディング・CSRF）対策として Origin / Host を検証し、
//!   Content-Type は application/json のみ受け付ける

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use rusqlite::OptionalExtension;
use serde_json::{json, Value};

use crate::{
    auth::{ctx_for_user, TenantCtx},
    automation,
    error::AppError,
    routes::{apps, records, views},
    util::{now, sha256_hex},
    AppState,
};

const PROTOCOLS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

fn is_local_host(h: &str) -> bool {
    let host = h.rsplit_once(':').map(|(a, p)| if p.chars().all(|c| c.is_ascii_digit()) { a } else { h }).unwrap_or(h);
    matches!(host, "127.0.0.1" | "localhost" | "[::1]")
}

/// 読み取り専用トークンで使えるツール（許可リスト。新しいツールは既定で書き込み扱い）
const READ_TOOLS: &[&str] = &["list_apps", "describe_app", "search_records", "get_record", "aggregate", "list_automations", "list_connections"];

async fn resolve_actor(st: &AppState, headers: &HeaderMap) -> Result<(String, String, Option<String>), Response> {
    let deny = |code: StatusCode, msg: &str| (code, Json(json!({"error": msg}))).into_response();
    if let Some(auth) = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()) {
        let token = auth.strip_prefix("Bearer ").unwrap_or("").trim().to_string();
        let hash = sha256_hex(&token);
        let found: Option<(String, String, String)> = st
            .store
            .control
            .call(move |c| {
                let r = c
                    .query_row("SELECT user_id, tenant_id, id, COALESCE(scope, 'write'), expires_at FROM api_tokens WHERE token_hash = ?1", [&hash], |r| {
                        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, Option<String>>(4)?))
                    })
                    .optional()?;
                if let Some((_, _, _, _, Some(e))) = &r {
                    if e < &now() {
                        return Ok(None);
                    }
                }
                if let Some((_, _, id, _, _)) = &r {
                    c.execute("UPDATE api_tokens SET last_used_at = ?1 WHERE id = ?2", rusqlite::params![now(), id])?;
                }
                Ok(r.map(|(u, t, _, s, _)| (u, t, s)))
            })
            .await
            .map_err(|_| deny(StatusCode::INTERNAL_SERVER_ERROR, "token lookup failed"))?;
        return found.map(|(u, t, s)| (u, t, Some(s))).ok_or_else(|| deny(StatusCode::UNAUTHORIZED, "API トークンが無効です"));
    }
    // トークンなし: ログインなしモードかつローカル接続のときだけ、ローカルユーザーとして扱う
    let host_ok = headers.get(header::HOST).and_then(|v| v.to_str().ok()).map(is_local_host).unwrap_or(false);
    if st.config.auth_mode != "none" || !host_ok {
        return Err(deny(StatusCode::UNAUTHORIZED, "Authorization: Bearer <APIトークン> が必要です"));
    }
    let email = crate::routes::account::LOCAL_USER_EMAIL;
    let found: Option<(String, String)> = st
        .store
        .control
        .read(move |c| {
            Ok(c.query_row(
                "SELECT u.id, m.tenant_id FROM users u JOIN memberships m ON m.user_id = u.id WHERE u.email = ?1 ORDER BY m.created_at LIMIT 1",
                [email],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
        })
        .await
        .map_err(|_| deny(StatusCode::INTERNAL_SERVER_ERROR, "lookup failed"))?;
    found.map(|(u, t)| (u, t, None)).ok_or_else(|| deny(StatusCode::UNAUTHORIZED, "先にブラウザで現場OSを一度開いてください"))
}

/// GET /api/mcp はサーバー発のストリームを提供しない（JSON 応答のみ）
pub async fn get_stream() -> Response {
    (StatusCode::METHOD_NOT_ALLOWED, [(header::ALLOW, "POST")], "").into_response()
}

pub async fn handle(State(st): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    if let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
        let ok = origin.strip_prefix("http://").or_else(|| origin.strip_prefix("https://")).map(is_local_host).unwrap_or(false)
            || origin.trim_end_matches('/') == st.config.public_url;
        if !ok {
            return (StatusCode::FORBIDDEN, Json(json!({"error": "この Origin からの接続は許可されていません"}))).into_response();
        }
    }
    let ct = headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("");
    if !ct.starts_with("application/json") {
        return (StatusCode::UNSUPPORTED_MEDIA_TYPE, Json(json!({"error": "Content-Type: application/json が必要です"}))).into_response();
    }
    let (uid, tid, scope) = match resolve_actor(&st, &headers).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let msg: Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(_) => return Json(rpc_error(Value::Null, -32700, "Parse error")).into_response(),
    };
    let mut ctx = match ctx_for_user(&st, &tid, &uid, None).await {
        Ok(c) => c,
        Err(_) => return (StatusCode::FORBIDDEN, Json(json!({"error": "組織に所属していません"}))).into_response(),
    };
    ctx.user.token_scope = scope;
    let out = match msg {
        Value::Array(items) => {
            let mut res = Vec::new();
            for m in items {
                if let Some(r) = dispatch(&st, &ctx, m).await {
                    res.push(r);
                }
            }
            if res.is_empty() {
                return StatusCode::ACCEPTED.into_response();
            }
            Value::Array(res)
        }
        m => match dispatch(&st, &ctx, m).await {
            Some(r) => r,
            None => return StatusCode::ACCEPTED.into_response(),
        },
    };
    st.kicker.kick(&tid);
    Json(out).into_response()
}

fn rpc_error(id: Value, code: i64, msg: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": msg}})
}

async fn dispatch(st: &AppState, ctx: &TenantCtx, m: Value) -> Option<Value> {
    let id = m.get("id").cloned();
    let method = m["method"].as_str().unwrap_or("");
    // 通知（id なし）には応答しない
    let id = id?;
    let result = match method {
        "initialize" => {
            let req = m["params"]["protocolVersion"].as_str().unwrap_or("");
            let ver = if PROTOCOLS.contains(&req) { req } else { PROTOCOLS[0] };
            Ok(json!({
                "protocolVersion": ver,
                "capabilities": {"tools": {"listChanged": false}},
                "serverInfo": {"name": "genba-os", "title": "現場OS", "version": env!("CARGO_PKG_VERSION")},
                "instructions": "現場OS（業務アプリ基盤）のツールです。まず list_apps でアプリを探し、describe_app で項目コードを確認してから search_records / create_record などを使ってください。値は項目コードをキーにした JSON で渡します。"
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({"tools": tools()})),
        "tools/call" => {
            let name = m["params"]["name"].as_str().unwrap_or("").to_string();
            let args = m["params"]["arguments"].clone();
            if !tools().as_array().map(|a| a.iter().any(|t| t["name"] == name.as_str())).unwrap_or(false) {
                return Some(rpc_error(id, -32602, &format!("Unknown tool: {name}")));
            }
            Ok(match call_tool(st, ctx, &name, &args).await {
                Ok(v) => {
                    let text = serde_json::to_string_pretty(&v).unwrap_or_default();
                    let text = if text.chars().count() > 60_000 { format!("{}\n…（省略）", text.chars().take(60_000).collect::<String>()) } else { text };
                    json!({"content": [{"type": "text", "text": text}], "structuredContent": v, "isError": false})
                }
                Err(e) => json!({"content": [{"type": "text", "text": e}], "isError": true}),
            })
        }
        "resources/list" => Ok(json!({"resources": []})),
        "prompts/list" => Ok(json!({"prompts": []})),
        _ => Err((-32601, format!("Method not found: {method}"))),
    };
    Some(match result {
        Ok(r) => json!({"jsonrpc": "2.0", "id": id, "result": r}),
        Err((code, msg)) => rpc_error(id, code, &msg),
    })
}

fn obj(props: Value, required: &[&str]) -> Value {
    json!({"type": "object", "properties": props, "required": required})
}

pub fn tools() -> Value {
    let filters = json!({"type": "array", "description": "絞り込み条件 [{\"field\":\"項目コード\",\"op\":\"eq|ne|contains|not_contains|gt|gte|lt|lte|in|empty|not_empty\",\"value\":...}]。システム項目 $id $status $assignee $created_by $created_at $updated_at、値 \"$me\" は自分", "items": {"type": "object"}});
    let ro = json!({"readOnlyHint": true});
    json!([
        {"name": "list_apps", "title": "アプリ一覧", "description": "利用できる業務アプリの一覧（ID・名前・説明・権限）を返す", "inputSchema": obj(json!({}), &[]), "annotations": ro},
        {"name": "describe_app", "title": "アプリの構造", "description": "アプリの項目（コード・名前・種類・選択肢・必須）、プロセス管理（ステータスとアクション）、ビューを返す。レコードを読み書きする前に必ず確認する",
         "inputSchema": obj(json!({"app_id": {"type": "integer"}}), &["app_id"]), "annotations": ro},
        {"name": "search_records", "title": "レコード検索", "description": "条件・キーワード・並び順でレコードを検索する（最大500件/回）",
         "inputSchema": obj(json!({"app_id": {"type": "integer"}, "query": {"type": "string", "description": "キーワード（部分一致・全項目）"}, "filters": filters,
            "sort": {"type": "string", "description": "並び替える項目コード"}, "order": {"type": "string", "enum": ["asc", "desc"]},
            "limit": {"type": "integer", "default": 50}, "offset": {"type": "integer", "default": 0}, "view_id": {"type": "integer"}}), &["app_id"]), "annotations": ro},
        {"name": "get_record", "title": "レコード取得", "description": "レコード1件と、実行できるプロセスのアクション、コメントを返す",
         "inputSchema": obj(json!({"app_id": {"type": "integer"}, "record_id": {"type": "integer"}}), &["app_id", "record_id"]), "annotations": ro},
        {"name": "create_record", "title": "レコード作成", "description": "レコードを作成する。values は {項目コード: 値}。ユーザー選択はユーザーIDの配列、チェックボックスは選択肢の配列、テーブルは行オブジェクトの配列",
         "inputSchema": obj(json!({"app_id": {"type": "integer"}, "values": {"type": "object"}}), &["app_id", "values"])},
        {"name": "update_record", "title": "レコード更新", "description": "指定した項目だけを更新する",
         "inputSchema": obj(json!({"app_id": {"type": "integer"}, "record_id": {"type": "integer"}, "values": {"type": "object"}}), &["app_id", "record_id", "values"])},
        {"name": "delete_record", "title": "レコード削除", "description": "レコードを削除する（元に戻せない）",
         "inputSchema": obj(json!({"app_id": {"type": "integer"}, "record_id": {"type": "integer"}}), &["app_id", "record_id"]), "annotations": {"destructiveHint": true}},
        {"name": "run_process_action", "title": "プロセスを進める", "description": "承認フローなどのアクション（例: 申請する・承認する）を実行してステータスを進める。action_id は get_record の actions から選ぶ",
         "inputSchema": obj(json!({"app_id": {"type": "integer"}, "record_id": {"type": "integer"}, "action_id": {"type": "string"}}), &["app_id", "record_id", "action_id"])},
        {"name": "add_comment", "title": "コメント追加", "description": "レコードにコメントを書く",
         "inputSchema": obj(json!({"app_id": {"type": "integer"}, "record_id": {"type": "integer"}, "body": {"type": "string"}}), &["app_id", "record_id", "body"])},
        {"name": "aggregate", "title": "集計", "description": "項目ごとの件数・合計を集計する（日付は day/month/year 単位）",
         "inputSchema": obj(json!({"app_id": {"type": "integer"}, "group_by": {"type": "string"}, "sum": {"type": "string", "description": "合計する数値項目コード"}, "unit": {"type": "string", "enum": ["day", "month", "year"]}, "filters": filters}), &["app_id", "group_by"]), "annotations": ro},
        {"name": "create_app", "title": "アプリ作成", "description": "新しい業務アプリを作る。fields は [{code, label, type, required?, options?, unit?, expression?, width?}]。type: text textarea number date datetime radio checkbox dropdown user file calc section",
         "inputSchema": obj(json!({"name": {"type": "string"}, "description": {"type": "string"}, "icon": {"type": "string"}, "fields": {"type": "array", "items": {"type": "object"}}}), &["name", "fields"])},
        {"name": "list_automations", "title": "自動化一覧", "description": "自動化（ワークフロー）の一覧と直近の実行状況", "inputSchema": obj(json!({"app_id": {"type": "integer"}}), &[]), "annotations": ro},
        {"name": "list_connections", "title": "外部連携の一覧", "description": "組織が登録した外部サービス（Chatwork・LINE・Slack・kintone・Backlog・freee などの API / MCP サーバー）のうち、AI からの利用が許可されたものと、その操作（操作 ID・パラメーター / ツール名・入力スキーマ）を返す",
         "inputSchema": obj(json!({}), &[]), "annotations": ro},
        {"name": "call_connection", "title": "外部連携を実行", "description": "登録済みの外部サービスの操作を実行する（例: Chatwork に投稿、LINE に送信、郵便番号から住所を取得、外部 MCP サーバーのツール）。operation は list_connections の operations[].id、arguments はそのパラメーター",
         "inputSchema": obj(json!({"connection_id": {"type": "integer"}, "operation": {"type": "string"}, "arguments": {"type": "object"}}), &["connection_id", "operation"])},
        {"name": "run_automation", "title": "自動化を実行", "description": "自動化を今すぐ実行し、各ステップの結果を返す",
         "inputSchema": obj(json!({"automation_id": {"type": "integer"}, "record_id": {"type": "integer"}, "body": {"type": "object"}}), &["automation_id"])},
    ])
}

fn arg_i64(a: &Value, k: &str) -> Result<i64, String> {
    a[k].as_i64().or_else(|| a[k].as_str().and_then(|s| s.parse().ok())).ok_or(format!("{k} が必要です"))
}

fn e(err: AppError) -> String {
    match err {
        AppError::BadRequest(m) | AppError::Forbidden(m) | AppError::Conflict(m) | AppError::PayloadTooLarge(m) => m,
        AppError::NotFound => "見つかりません（存在しないか、権限がありません）".into(),
        AppError::Validation(fs) => format!("入力エラー: {}", fs.iter().map(|f| format!("{}: {}", f.field, f.message)).collect::<Vec<_>>().join(" / ")),
        AppError::Unauthorized => "認証が必要です".into(),
        AppError::TooManyRequests => "試行回数が多すぎます".into(),
        AppError::Internal(_) => "サーバー内部エラー".into(),
    }
}

fn from<T: serde::de::DeserializeOwned>(v: Value) -> Result<T, String> {
    serde_json::from_value(v).map_err(|e| format!("引数が不正です: {e}"))
}

pub async fn call_tool(st: &AppState, ctx: &TenantCtx, name: &str, a: &Value) -> Result<Value, String> {
    if ctx.user.is_read_only() && !READ_TOOLS.contains(&name) {
        return Err("読み取り専用トークンでは読み取りしかできません".into());
    }
    let tid = ctx.tid.clone();
    let filters_str = |v: &Value| if v.is_array() { Some(v.to_string()) } else { None };
    Ok(match name {
        "list_apps" => apps::list(ctx.dup()).await.map_err(e)?.0,
        "describe_app" => {
            let aid = arg_i64(a, "app_id")?;
            let app = apps::get_one(ctx.dup(), Path((tid.clone(), aid))).await.map_err(e)?.0;
            let vs = views::list(ctx.dup(), Path((tid, aid))).await.map(|v| v.0["views"].clone()).unwrap_or(json!([]));
            let fields: Vec<Value> = app["fields"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter(|f| f["type"] != "section")
                .map(|f| json!({"code": f["code"], "label": f["label"], "type": f["type"], "required": f["required"], "options": f["options"], "columns": f["fields"], "expression": f["expression"]}))
                .collect();
            json!({"id": app["id"], "name": app["name"], "description": app["description"], "fields": fields,
                   "workflow": app["settings"]["workflow"], "views": vs.as_array().map(|v| v.iter().map(|x| json!({"id": x["id"], "name": x["name"]})).collect::<Vec<_>>()), "my_permissions": app["perms"]})
        }
        "search_records" => {
            let aid = arg_i64(a, "app_id")?;
            let p = records::ListParams {
                q: a["query"].as_str().map(String::from),
                filters: filters_str(&a["filters"]),
                sort: a["sort"].as_str().map(String::from),
                order: a["order"].as_str().map(String::from),
                limit: Some(a["limit"].as_i64().unwrap_or(50).clamp(1, 500)),
                offset: a["offset"].as_i64(),
                view: a["view_id"].as_i64(),
            };
            let r = records::list(ctx.dup(), Path((tid, aid)), Query(p)).await.map_err(e)?.0;
            json!({"total": r["total"], "offset": r["offset"], "records": r["records"]})
        }
        "get_record" => {
            let (aid, rid) = (arg_i64(a, "app_id")?, arg_i64(a, "record_id")?);
            let mut d = records::get_one(ctx.dup(), Path((tid.clone(), aid, rid))).await.map_err(e)?.0;
            d["comments"] = records::list_comments(ctx.dup(), Path((tid, aid, rid))).await.map(|c| c.0["comments"].clone()).unwrap_or(json!([]));
            d
        }
        "create_record" => {
            let aid = arg_i64(a, "app_id")?;
            let input = from(json!({"values": a["values"]}))?;
            records::create(State(st.clone()), ctx.dup(), Path((tid, aid)), Json(input)).await.map_err(e)?.0["record"].clone()
        }
        "update_record" => {
            let (aid, rid) = (arg_i64(a, "app_id")?, arg_i64(a, "record_id")?);
            let input = from(json!({"values": a["values"]}))?;
            records::update(State(st.clone()), ctx.dup(), Path((tid, aid, rid)), Json(input)).await.map_err(e)?.0["record"].clone()
        }
        "delete_record" => {
            let (aid, rid) = (arg_i64(a, "app_id")?, arg_i64(a, "record_id")?);
            records::delete(State(st.clone()), ctx.dup(), Path((tid, aid, rid))).await.map_err(e)?.0
        }
        "run_process_action" => {
            let (aid, rid) = (arg_i64(a, "app_id")?, arg_i64(a, "record_id")?);
            let input = from(json!({"action_id": a["action_id"]}))?;
            records::run_action(ctx.dup(), Path((tid, aid, rid)), Json(input)).await.map_err(e)?.0
        }
        "add_comment" => {
            let (aid, rid) = (arg_i64(a, "app_id")?, arg_i64(a, "record_id")?);
            let input = from(json!({"body": a["body"], "mentions": []}))?;
            records::add_comment(State(st.clone()), ctx.dup(), Path((tid, aid, rid)), Json(input)).await.map_err(e)?.0
        }
        "aggregate" => {
            let aid = arg_i64(a, "app_id")?;
            let p = from(json!({"group_by": a["group_by"], "sum": a["sum"], "unit": a["unit"], "filters": filters_str(&a["filters"])}))?;
            records::aggregate(ctx.dup(), Path((tid, aid)), Query(p)).await.map_err(e)?.0
        }
        "create_app" => {
            let input = from(json!({"name": a["name"], "description": a["description"].as_str().unwrap_or(""), "icon": a["icon"].as_str().unwrap_or("🤖"), "fields": a["fields"]}))?;
            let r = apps::create(State(st.clone()), ctx.dup(), Json(input)).await.map_err(e)?.0;
            json!({"app_id": r["id"], "url": format!("{}/#/t/{}/apps/{}", st.config.public_url, ctx.tid, r["id"])})
        }
        "list_automations" => {
            let q = from(json!({"app_id": a["app_id"]}))?;
            automation::list(State(st.clone()), ctx.dup(), Query(q)).await.map_err(e)?.0
        }
        "run_automation" => {
            let id = arg_i64(a, "automation_id")?;
            let body = from(json!({"record_id": a["record_id"], "body": a["body"]}))?;
            automation::run_now(State(st.clone()), ctx.dup(), Path((tid, id)), Some(Json(body))).await.map_err(e)?.0
        }
        "list_connections" => crate::integrations::agent_list(ctx).await?,
        "call_connection" => crate::integrations::agent_call(st, ctx, a).await?,
        _ => return Err(format!("未対応のツールです: {name}")),
    })
}

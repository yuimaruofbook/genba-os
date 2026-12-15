//! AI（LLM）連携。組織ごとに接続先を設定する。
//!   provider = "openai"    … OpenAI 互換 API（OpenAI / Ollama / LM Studio / vLLM / Azure OpenAI 互換ゲートウェイ等）
//!   provider = "anthropic" … Anthropic Messages API（Claude）
//! キーは組織のDBにのみ保存し、画面・APIには伏せ字で返す。

use std::time::Duration;

use axum::{extract::Path, Json};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{
    auth::TenantCtx,
    error::{bad, AppError, AppResult},
    model::{load_app, validate_fields, Field, FIELD_TYPES},
    perm,
    util::now,
    AppState,
};

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct AiSettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_provider")]
    pub provider: String,
    #[serde(default)]
    pub base_url: String,
    #[serde(default)]
    pub api_key: String,
    #[serde(default)]
    pub model: String,
}

fn default_provider() -> String {
    "openai".into()
}

pub async fn load_settings(ctx_db: &crate::db::Db, tid: &str) -> AppResult<AiSettings> {
    let tid = tid.to_string();
    let mut s: AiSettings = ctx_db
        .read(move |c| {
            let v: Option<String> = c
                .query_row("SELECT settings FROM ai_settings WHERE tenant_id = ?1", [&tid], |r| r.get(0))
                .optional()?;
            Ok(v.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default())
        })
        .await?;
    s.api_key = crate::secrets::decrypt_str(&s.api_key)?;
    Ok(s)
}

fn masked(s: &AiSettings) -> Value {
    let key = if s.api_key.len() > 8 { format!("{}…{}", &s.api_key[..4], &s.api_key[s.api_key.len() - 4..]) } else if s.api_key.is_empty() { String::new() } else { "••••".into() };
    json!({"enabled": s.enabled, "provider": s.provider, "base_url": s.base_url, "model": s.model, "api_key_masked": key, "has_key": !s.api_key.is_empty()})
}

fn endpoint(s: &AiSettings) -> String {
    let base = s.base_url.trim().trim_end_matches('/');
    match s.provider.as_str() {
        "anthropic" => format!("{}/v1/messages", if base.is_empty() { "https://api.anthropic.com" } else { base }),
        _ => format!("{}/chat/completions", if base.is_empty() { "https://api.openai.com/v1" } else { base }),
    }
}

/// LLM の API を1回呼び、応答の JSON を返す（プロバイダーごとの URL・ヘッダーの違いを吸収）
async fn post_llm(st: &AppState, s: &AiSettings, body: &Value) -> Result<Value, String> {
    if !s.enabled {
        return Err("AI 連携が無効です。管理 → AI 設定で有効にしてください".into());
    }
    if s.model.trim().is_empty() {
        return Err("AI のモデル名が設定されていません".into());
    }
    // Webhook / 外部連携と同じ SSRF 対策。このPCを1人で使う構成ではローカルの Ollama 等を許可する
    let allow_private = st.config.webhook_allow_private || st.single_user_local();
    let url = reqwest::Url::parse(&endpoint(s)).map_err(|e| format!("AI の接続先URLが不正です: {e}"))?;
    if url.scheme() != "https" && !(allow_private && url.scheme() == "http") {
        return Err("AI の接続先は https:// で始まる必要があります（http:// は GENBA_WEBHOOK_ALLOW_PRIVATE=true か、このPCを1人で使う構成のみ）".into());
    }
    let addr = crate::outbox::resolve_safe(&url, allow_private).await.map_err(|e| e.replace("Webhook", "AI への接続"))?;
    let host = url.host_str().unwrap_or_default().to_string();
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(180))
        .resolve(&host, addr)
        .build()
        .map_err(|e| e.to_string())?;
    let mut rb = client.post(url).header("content-type", "application/json").body(body.to_string());
    rb = match s.provider.as_str() {
        "anthropic" => rb.header("x-api-key", &s.api_key).header("anthropic-version", "2023-06-01"),
        _ if !s.api_key.is_empty() => rb.bearer_auth(&s.api_key),
        _ => rb,
    };
    let res = rb.send().await.map_err(|e| format!("AI への接続に失敗しました: {e}"))?;
    let status = res.status();
    let text = res.text().await.map_err(|e| e.to_string())?;
    if !status.is_success() {
        return Err(format!("AI API HTTP {}: {}", status.as_u16(), text.chars().take(300).collect::<String>()));
    }
    serde_json::from_str(&text).map_err(|_| "AI の応答を解釈できません".to_string())
}

/// LLM に1回問い合わせてテキストを返す
pub async fn complete(st: &AppState, s: &AiSettings, system: &str, prompt: &str, max_tokens: u32) -> Result<String, String> {
    let body = match s.provider.as_str() {
        "anthropic" => json!({"model": s.model, "max_tokens": max_tokens, "system": system, "messages": [{"role": "user", "content": prompt}]}),
        _ => json!({"model": s.model, "max_tokens": max_tokens, "temperature": 0.2,
            "messages": [{"role": "system", "content": system}, {"role": "user", "content": prompt}]}),
    };
    let v = post_llm(st, s, &body).await?;
    let out = match s.provider.as_str() {
        "anthropic" => v["content"].as_array().map(|a| a.iter().filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join("")),
        _ => v["choices"][0]["message"]["content"].as_str().map(String::from),
    };
    out.map(|t| strip_think(&t)).filter(|t| !t.is_empty()).ok_or_else(|| "AI の応答が空でした".into())
}

/// 推論モデルの <think>…</think> を取り除く
fn strip_think(t: &str) -> String {
    match (t.find("<think>"), t.find("</think>")) {
        (Some(a), Some(b)) if b > a => format!("{}{}", &t[..a], &t[b + 8..]).trim().to_string(),
        _ => t.trim().to_string(),
    }
}

/// 呼び出しを AI ログ（利用状況・所要時間・失敗）に記録する（Dify の LLMOps に相当）
pub async fn log_call(db: &crate::db::Db, tid: &str, s: &AiSettings, purpose: &str, ms: u128, prompt_chars: usize, result: &Result<String, String>) {
    let (tid, purpose, provider, model) = (tid.to_string(), purpose.to_string(), s.provider.clone(), s.model.clone());
    let (ok, err, out_chars) = match result {
        Ok(t) => (1i64, None, t.chars().count() as i64),
        Err(e) => (0, Some(e.chars().take(500).collect::<String>()), 0),
    };
    let _ = db
        .call(move |c| {
            c.execute(
                "INSERT INTO ai_logs (tenant_id, purpose, provider, model, ok, error, ms, prompt_chars, output_chars, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![tid, purpose, provider, model, ok, err, ms as i64, prompt_chars as i64, out_chars, now()],
            )?;
            c.execute("DELETE FROM ai_logs WHERE tenant_id = ?1 AND id < (SELECT COALESCE(MAX(id), 0) - 5000 FROM ai_logs WHERE tenant_id = ?1)", [&tid])?;
            Ok(())
        })
        .await;
}

pub async fn complete_logged(st: &AppState, db: &crate::db::Db, tid: &str, s: &AiSettings, purpose: &str, system: &str, prompt: &str, max_tokens: u32) -> Result<String, String> {
    let t = std::time::Instant::now();
    let r = complete(st, s, system, prompt, max_tokens).await;
    log_call(db, tid, s, purpose, t.elapsed().as_millis(), system.chars().count() + prompt.chars().count(), &r).await;
    r
}

/// 応答から JSON 部分を取り出す（```json フェンスや前置きの文章に対応）
pub fn extract_json(text: &str) -> Option<Value> {
    let t = text.trim();
    if let Ok(v) = serde_json::from_str(t) {
        return Some(v);
    }
    let body = if let Some(i) = t.find("```") {
        let rest = &t[i + 3..];
        let rest = rest.strip_prefix("json").unwrap_or(rest);
        rest.split("```").next().unwrap_or(rest)
    } else {
        t
    };
    let start = body.find(['{', '['])?;
    let end = body.rfind(['}', ']'])?;
    serde_json::from_str(&body[start..=end]).ok()
}

// ============================================================ API

pub async fn get_settings(ctx: TenantCtx) -> AppResult<Json<Value>> {
    ctx.require_admin()?;
    let s = load_settings(&ctx.db, &ctx.tid).await?;
    Ok(Json(masked(&s)))
}

#[derive(Deserialize)]
pub struct SettingsReq {
    enabled: bool,
    provider: String,
    #[serde(default)]
    base_url: String,
    /// 空文字なら既存のキーを維持
    #[serde(default)]
    api_key: Option<String>,
    #[serde(default)]
    model: String,
}

pub async fn put_settings(ctx: TenantCtx, Json(r): Json<SettingsReq>) -> AppResult<Json<Value>> {
    ctx.require_admin()?;
    if !matches!(r.provider.as_str(), "openai" | "anthropic") {
        return Err(bad("provider は openai（互換）または anthropic です"));
    }
    let base = r.base_url.trim().to_string();
    if !base.is_empty() && !(base.starts_with("https://") || base.starts_with("http://")) {
        return Err(bad("接続先URLは http:// または https:// で始めてください"));
    }
    let mut s = load_settings(&ctx.db, &ctx.tid).await?;
    s.enabled = r.enabled;
    s.provider = r.provider;
    s.base_url = base;
    s.model = r.model.trim().to_string();
    if let Some(k) = r.api_key.filter(|k| !k.trim().is_empty()) {
        s.api_key = k.trim().to_string();
    }
    let mut stored = s.clone();
    if !stored.api_key.is_empty() {
        stored.api_key = crate::secrets::encrypt_str(&stored.api_key)?;
    }
    let (tid, uid, json_s) = (ctx.tid.clone(), ctx.user.id.clone(), serde_json::to_string(&stored)?);
    ctx.db
        .call(move |c| {
            c.execute(
                "INSERT INTO ai_settings (tenant_id, settings, updated_at) VALUES (?1, ?2, ?3) ON CONFLICT (tenant_id) DO UPDATE SET settings = excluded.settings, updated_at = excluded.updated_at",
                params![tid, json_s, now()],
            )?;
            crate::db::audit(c, &tid, &uid, "ai.settings", "", json!({}))
        })
        .await?;
    Ok(Json(masked(&s)))
}

pub async fn test(axum::extract::State(st): axum::extract::State<AppState>, ctx: TenantCtx) -> AppResult<Json<Value>> {
    ctx.require_admin()?;
    let s = load_settings(&ctx.db, &ctx.tid).await?;
    let t = std::time::Instant::now();
    Ok(Json(match complete_logged(&st, &ctx.db, &ctx.tid, &s, "test", "あなたは接続テスト用のアシスタントです。", "「接続OK」とだけ返してください。", 300).await {
        Ok(text) => json!({"ok": true, "reply": text, "ms": t.elapsed().as_millis() as u64}),
        Err(e) => json!({"ok": false, "error": e}),
    }))
}

#[derive(Deserialize)]
pub struct GenerateAppReq {
    description: String,
}

/// 説明文からアプリ（フォーム定義）を生成する
pub async fn generate_app(axum::extract::State(st): axum::extract::State<AppState>, ctx: TenantCtx, Json(r): Json<GenerateAppReq>) -> AppResult<Json<Value>> {
    st.rate.check(&format!("ai:{}", ctx.tid), 60, Duration::from_secs(60))?;
    let desc = r.description.trim();
    if desc.is_empty() || desc.chars().count() > 2000 {
        return Err(bad("作りたいアプリの説明を1〜2000文字で入力してください"));
    }
    let s = load_settings(&ctx.db, &ctx.tid).await?;
    let system = format!(
        "あなたは業務アプリのフォーム設計者です。ユーザーの説明から、業務アプリのフォーム定義を JSON だけで出力します。\n\
         出力形式: {{\"name\": アプリ名, \"icon\": 絵文字1つ, \"description\": 1文の説明, \"fields\": [フィールド...]}}\n\
         フィールド: {{\"code\": 半角英小文字とアンダースコア, \"label\": 日本語の項目名, \"type\": 種類, \"required\": 真偽, \"options\": [選択肢] (radio/dropdown/checkbox のみ), \"width\": \"full\"|\"half\", \"unit\": 単位(任意), \"expression\": 計算式(calc のみ。上にある number/calc のコードを + - * / と SUM/ROUND で参照)}}\n\
         種類は次から選ぶ: {}。table は使わない。8〜15項目程度。最初の項目はレコードのタイトルになる text にする。JSON 以外は出力しない。",
        FIELD_TYPES.iter().filter(|t| !matches!(**t, "table" | "lookup" | "section" | "related")).cloned().collect::<Vec<_>>().join(", ")
    );
    let text = complete_logged(&st, &ctx.db, &ctx.tid, &s, "generate_app", &system, desc, 4000).await.map_err(bad)?;
    let mut v = extract_json(&text).ok_or_else(|| bad("AI の出力から JSON を読み取れませんでした。もう一度お試しください"))?;
    let fields: Vec<Field> = serde_json::from_value(v["fields"].clone()).map_err(|e| bad(format!("AI が出力したフィールド定義が不正です: {e}")))?;
    validate_fields(&fields).map_err(|e| bad(format!("AI が出力したフィールド定義が不正です: {e}")))?;
    v["fields"] = serde_json::to_value(&fields)?;
    Ok(Json(v))
}

#[derive(Deserialize)]
pub struct QueryReq {
    question: String,
}

/// 自然文の質問をレコード一覧の絞り込み条件に変換する
pub async fn nl_query(
    axum::extract::State(st): axum::extract::State<AppState>,
    ctx: TenantCtx,
    Path((_, aid)): Path<(String, i64)>,
    Json(r): Json<QueryReq>,
) -> AppResult<Json<Value>> {
    st.rate.check(&format!("ai:{}", ctx.tid), 60, Duration::from_secs(60))?;
    let (tid, actor) = (ctx.tid.clone(), ctx.actor());
    let app = ctx
        .db
        .read(move |c| {
            let app = load_app(c, &tid, aid)?;
            if !perm::compute(&actor, &app).view {
                return Err(AppError::NotFound);
            }
            Ok(app)
        })
        .await?;
    let s = load_settings(&ctx.db, &ctx.tid).await?;
    let fields: Vec<Value> = app
        .fields
        .iter()
        .filter(|f| f.has_value() && f.ftype != "table")
        .map(|f| json!({"code": f.code, "label": f.label, "type": f.ftype, "options": f.options}))
        .collect();
    let system = format!(
        "あなたは業務データベースの検索条件を作るアシスタントです。質問を次の JSON に変換して JSON だけを出力します。\n\
         {{\"filters\": [{{\"field\": コード, \"op\": 演算子, \"value\": 値}}], \"sort\": {{\"field\": コード, \"dir\": \"asc\"|\"desc\"}} または null, \"q\": キーワード または \"\"}}\n\
         演算子: eq ne contains not_contains gt gte lt lte empty not_empty。日付は YYYY-MM-DD。今日は {}。\n\
         システム項目: $id(番号) $status(ステータス) $assignee(作業者, 値 \"$me\" で自分) $created_by $created_at $updated_at。\n\
         フィールド一覧: {}",
        chrono::Local::now().format("%Y-%m-%d"),
        serde_json::to_string(&fields)?
    );
    let text = complete_logged(&st, &ctx.db, &ctx.tid, &s, "nl_query", &system, r.question.trim(), 800).await.map_err(bad)?;
    let v = extract_json(&text).ok_or_else(|| bad("AI の出力を条件に変換できませんでした"))?;
    Ok(Json(json!({"filters": v["filters"].as_array().cloned().unwrap_or_default(), "sort": v["sort"], "q": v["q"].as_str().unwrap_or("")})))
}

// ============================================================ AI アシスタント（ツールを使うエージェント）

/// アシスタントが使えるツール（MCP と同じ実装。削除と自動化の実行は対象外）
const ASSISTANT_TOOLS: &[&str] = &[
    "list_apps", "describe_app", "search_records", "get_record", "aggregate", "create_record", "update_record", "add_comment", "run_process_action",
    "list_connections", "call_connection",
];

#[derive(Deserialize)]
pub struct ChatMsg {
    role: String,
    content: String,
}

#[derive(Deserialize)]
pub struct ChatReq {
    messages: Vec<ChatMsg>,
}

fn tool_defs(anthropic: bool) -> Vec<Value> {
    crate::mcp::tools()
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|t| ASSISTANT_TOOLS.contains(&t["name"].as_str().unwrap_or("")))
        .map(|t| {
            if anthropic {
                json!({"name": t["name"], "description": t["description"], "input_schema": t["inputSchema"]})
            } else {
                json!({"type": "function", "function": {"name": t["name"], "description": t["description"], "parameters": t["inputSchema"]}})
            }
        })
        .collect()
}

/// 会話しながらアプリのデータを調べ・登録・更新するアシスタント（Paca のプロジェクト AI チャット / Dify のエージェントに相当）
pub async fn chat(axum::extract::State(st): axum::extract::State<AppState>, ctx: TenantCtx, Json(r): Json<ChatReq>) -> AppResult<Json<Value>> {
    st.rate.check(&format!("ai:{}", ctx.tid), 60, Duration::from_secs(60))?;
    let s = load_settings(&ctx.db, &ctx.tid).await?;
    if r.messages.is_empty() || r.messages.len() > 40 {
        return Err(bad("メッセージが不正です"));
    }
    let apps = crate::routes::apps::list(ctx.dup()).await.map(|v| v.0["apps"].clone()).unwrap_or(json!([]));
    let app_list: Vec<String> = apps.as_array().cloned().unwrap_or_default().iter().map(|a| format!("#{} {}", a["id"], a["name"].as_str().unwrap_or(""))).collect();
    let system = format!(
        "あなたは業務アプリ基盤「現場OS」に組み込まれたアシスタントです。ユーザー（{}）の代わりに、ツールでアプリのデータを調べたり登録・更新したりします。\n\
         - 事実はツールで確認してから答える。推測で数字を作らない\n\
         - レコードを登録・更新する前に describe_app で項目コードを確認する\n\
         - 日本語で簡潔に答える。レコードに触れたら「アプリ名 #番号」を示す\n\
         今日は {}。利用できるアプリ: {}",
        ctx.user.name,
        chrono::Local::now().format("%Y-%m-%d"),
        app_list.join(", ")
    );
    let anthropic = s.provider == "anthropic";
    let mut msgs: Vec<Value> = Vec::new();
    if !anthropic {
        msgs.push(json!({"role": "system", "content": system}));
    }
    for m in r.messages.iter().rev().take(20).collect::<Vec<_>>().into_iter().rev() {
        let role = if m.role == "assistant" { "assistant" } else { "user" };
        msgs.push(json!({"role": role, "content": m.content.chars().take(8000).collect::<String>()}));
    }
    let tools = tool_defs(anthropic);
    let mut trace: Vec<Value> = Vec::new();
    let started = std::time::Instant::now();
    let mut reply = String::new();
    for _ in 0..8 {
        let body = if anthropic {
            json!({"model": s.model, "max_tokens": 2000, "system": system, "messages": msgs, "tools": tools})
        } else {
            json!({"model": s.model, "max_tokens": 2000, "temperature": 0.2, "messages": msgs, "tools": tools})
        };
        let v = match post_llm(&st, &s, &body).await {
            Ok(v) => v,
            Err(e) => {
                log_call(&ctx.db, &ctx.tid, &s, "assistant", started.elapsed().as_millis(), system.len(), &Err(e.clone())).await;
                return Err(bad(e));
            }
        };
        // ---- ツール呼び出しを取り出す
        let calls: Vec<(String, String, Value)> = if anthropic {
            v["content"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .iter()
                .filter(|b| b["type"] == "tool_use")
                .map(|b| (b["id"].as_str().unwrap_or("").to_string(), b["name"].as_str().unwrap_or("").to_string(), b["input"].clone()))
                .collect()
        } else {
            v["choices"][0]["message"]["tool_calls"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .iter()
                .map(|c| {
                    let args = &c["function"]["arguments"];
                    let parsed = args.as_str().and_then(|a| serde_json::from_str(a).ok()).unwrap_or_else(|| if args.is_object() { args.clone() } else { json!({}) });
                    (c["id"].as_str().unwrap_or("call").to_string(), c["function"]["name"].as_str().unwrap_or("").to_string(), parsed)
                })
                .collect()
        };
        if calls.is_empty() {
            reply = if anthropic {
                v["content"].as_array().map(|a| a.iter().filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join("")).unwrap_or_default()
            } else {
                v["choices"][0]["message"]["content"].as_str().unwrap_or("").to_string()
            };
            reply = strip_think(&reply);
            break;
        }
        // ---- ツールを実行して結果を返す
        if anthropic {
            msgs.push(json!({"role": "assistant", "content": v["content"]}));
        } else {
            msgs.push(v["choices"][0]["message"].clone());
        }
        let mut results = Vec::new();
        for (id, name, args) in calls {
            let (ok, text) = if ASSISTANT_TOOLS.contains(&name.as_str()) {
                match crate::mcp::call_tool(&st, &ctx, &name, &args).await {
                    Ok(out) => (true, out.to_string()),
                    Err(e) => (false, e),
                }
            } else {
                (false, format!("ツール {name} は使えません"))
            };
            let text: String = text.chars().take(12_000).collect();
            trace.push(json!({"tool": name, "args": args, "ok": ok, "result": text.chars().take(600).collect::<String>()}));
            if anthropic {
                results.push(json!({"type": "tool_result", "tool_use_id": id, "content": text, "is_error": !ok}));
            } else {
                msgs.push(json!({"role": "tool", "tool_call_id": id, "content": text}));
            }
        }
        if anthropic {
            msgs.push(json!({"role": "user", "content": results}));
        }
    }
    if reply.is_empty() {
        reply = "ツールの実行回数の上限に達しました。質問を分けてもう一度お試しください。".into();
    }
    let ok: Result<String, String> = Ok(reply.clone());
    log_call(&ctx.db, &ctx.tid, &s, "assistant", started.elapsed().as_millis(), system.len(), &ok).await;
    st.kicker.kick(&ctx.tid);
    Ok(Json(json!({"reply": reply, "steps": trace})))
}

pub async fn logs(ctx: TenantCtx) -> AppResult<Json<Value>> {
    ctx.require_admin()?;
    let tid = ctx.tid.clone();
    let v = ctx
        .db
        .read(move |c| {
            let mut s = c.prepare("SELECT id, purpose, provider, model, ok, error, ms, prompt_chars, output_chars, created_at FROM ai_logs WHERE tenant_id = ?1 ORDER BY id DESC LIMIT 200")?;
            let rows = s
                .query_map([&tid], |r| {
                    Ok(json!({"id": r.get::<_, i64>(0)?, "purpose": r.get::<_, String>(1)?, "provider": r.get::<_, String>(2)?, "model": r.get::<_, String>(3)?,
                        "ok": r.get::<_, i64>(4)? != 0, "error": r.get::<_, Option<String>>(5)?, "ms": r.get::<_, i64>(6)?,
                        "prompt_chars": r.get::<_, i64>(7)?, "output_chars": r.get::<_, i64>(8)?, "created_at": r.get::<_, String>(9)?}))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            let (n, fails, avg): (i64, i64, f64) = c.query_row(
                "SELECT COUNT(*), COALESCE(SUM(1 - ok), 0), COALESCE(AVG(ms), 0) FROM ai_logs WHERE tenant_id = ?1 AND created_at >= ?2",
                params![tid, (chrono::Utc::now() - chrono::Duration::days(7)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true)],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            Ok(json!({"logs": rows, "week": {"calls": n, "failures": fails, "avg_ms": avg.round()}}))
        })
        .await?;
    Ok(Json(v))
}

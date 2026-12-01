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
    ctx_db
        .read(move |c| {
            let v: Option<String> = c
                .query_row("SELECT settings FROM ai_settings WHERE tenant_id = ?1", [&tid], |r| r.get(0))
                .optional()?;
            Ok(v.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default())
        })
        .await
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

/// LLM に1回問い合わせてテキストを返す
pub async fn complete(st: &AppState, s: &AiSettings, system: &str, prompt: &str, max_tokens: u32) -> Result<String, String> {
    let _ = st;
    if !s.enabled {
        return Err("AI 連携が無効です。管理 → AI 設定で有効にしてください".into());
    }
    if s.model.trim().is_empty() {
        return Err("AI のモデル名が設定されていません".into());
    }
    let client = reqwest::Client::builder().timeout(Duration::from_secs(120)).build().map_err(|e| e.to_string())?;
    let url = endpoint(s);
    let res = match s.provider.as_str() {
        "anthropic" => {
            let body = json!({"model": s.model, "max_tokens": max_tokens, "system": system, "messages": [{"role": "user", "content": prompt}]});
            client
                .post(&url)
                .header("x-api-key", &s.api_key)
                .header("anthropic-version", "2023-06-01")
                .header("content-type", "application/json")
                .body(body.to_string())
                .send()
                .await
        }
        _ => {
            let body = json!({"model": s.model, "max_tokens": max_tokens, "temperature": 0.2,
                "messages": [{"role": "system", "content": system}, {"role": "user", "content": prompt}]});
            let mut rb = client.post(&url).header("content-type", "application/json").body(body.to_string());
            if !s.api_key.is_empty() {
                rb = rb.bearer_auth(&s.api_key);
            }
            rb.send().await
        }
    }
    .map_err(|e| format!("AI への接続に失敗しました: {e}"))?;
    let status = res.status();
    let text = res.text().await.map_err(|e| e.to_string())?;
    if !status.is_success() {
        return Err(format!("AI API HTTP {}: {}", status.as_u16(), text.chars().take(300).collect::<String>()));
    }
    let v: Value = serde_json::from_str(&text).map_err(|_| "AI の応答を解釈できません".to_string())?;
    let out = match s.provider.as_str() {
        "anthropic" => v["content"].as_array().map(|a| a.iter().filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join("")),
        _ => v["choices"][0]["message"]["content"].as_str().map(String::from),
    };
    out.filter(|t| !t.is_empty()).ok_or_else(|| "AI の応答が空でした".into())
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
    let (tid, uid, json_s) = (ctx.tid.clone(), ctx.user.id.clone(), serde_json::to_string(&s)?);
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
    Ok(Json(match complete(&st, &s, "あなたは接続テスト用のアシスタントです。", "「接続OK」とだけ返してください。", 300).await {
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
        FIELD_TYPES.iter().filter(|t| !matches!(**t, "table" | "lookup" | "section")).cloned().collect::<Vec<_>>().join(", ")
    );
    let text = complete(&st, &s, &system, desc, 4000).await.map_err(bad)?;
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
    let text = complete(&st, &s, &system, r.question.trim(), 800).await.map_err(bad)?;
    let v = extract_json(&text).ok_or_else(|| bad("AI の出力を条件に変換できませんでした"))?;
    Ok(Json(json!({"filters": v["filters"].as_array().cloned().unwrap_or_default(), "sort": v["sort"], "q": v["q"].as_str().unwrap_or("")})))
}

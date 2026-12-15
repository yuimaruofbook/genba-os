//! 自動化（ワークフロー）エンジン。
//!
//! Home Assistant の「トリガー → 条件 → アクション」と、n8n / Prefect の「実行履歴（各ステップの入出力・所要時間）」を
//! 業務アプリ向けにまとめたもの。
//!
//! * トリガー: レコード作成 / 更新（特定項目の変更）/ ステータス変更 / 削除 / スケジュール / 手動ボタン / 受信 Webhook
//! * 条件: レコードの値に対する条件（すべて満たすときだけ実行）
//! * ステップ: 絞り込み / レコード更新 / レコード作成 / コメント / 通知 / HTTP リクエスト / AI / プロセスのアクション / 件数集計 /
//!   外部サービス連携（登録済みのコネクション: Chatwork・LINE・kintone・外部 MCP サーバーなど）
//! * テンプレート: `{{record.amount}}` `{{trigger.body.name}}` `{{steps.2.text}}` `{{now}}` `{{today}}`
//!
//! レコードのイベントは業務データと同じトランザクションでアウトボックスに積み、ワーカーが実行する。
//! 自動化は「作成した人」の権限で動く。自動化による変更からは自動化を起動しない（無限ループ防止）。

use std::time::{Duration, Instant};

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    Json,
};
use chrono::{Local, NaiveTime, TimeZone};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::{
    ai,
    auth::{ctx_for_user, TenantCtx},
    db::{audit, notify},
    error::{bad, forbidden, AppError, AppResult},
    model::{eval_condition, load_app, value_text, AppRow, Condition},
    perm,
    routes::records,
    util::{is_valid_code, now, random_token, sha256_hex},
    AppState,
};

pub const TRIGGERS: &[&str] = &["record.created", "record.updated", "record.status", "record.deleted", "schedule", "manual", "webhook"];
pub const STEP_TYPES: &[&str] =
    &["filter", "update_record", "create_record", "add_comment", "notify", "http_request", "ai", "run_action", "count_records", "connector"];

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Trigger {
    #[serde(rename = "type")]
    pub kind: String,
    /// record.updated: この項目のどれかが変わったときだけ
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<String>,
    /// record.status: このステータスになったときだけ
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_status: Option<String>,
    /// schedule: N 分ごと
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub every_minutes: Option<u32>,
    /// schedule: 毎日 HH:MM（サーバーのローカル時刻）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    /// schedule: 実行する曜日（1=月〜7=日）。空なら毎日
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub days: Vec<u8>,
    /// 実行モード（Home Assistant 方式）: parallel = 毎回すぐ実行（既定） / single = 実行中なら新しい実行をスキップ
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Step {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub config: Value,
    /// 失敗しても次のステップに進む
    #[serde(default)]
    pub continue_on_error: bool,
    /// 失敗時の再試行回数（Prefect の retries。0〜5）
    #[serde(default, skip_serializing_if = "is_zero")]
    pub retries: u32,
    /// 再試行までの待ち秒数（0〜300）
    #[serde(default, skip_serializing_if = "is_zero")]
    pub retry_delay: u32,
    /// このステップを実行する条件（n8n の IF。満たさなければこのステップだけ飛ばす）
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub when: Vec<Condition>,
    /// 一時的に無効化（設定は残したまま実行時に飛ばす）
    #[serde(default, skip_serializing_if = "is_false")]
    pub disabled: bool,
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

#[derive(Clone, Debug)]
pub struct Auto {
    pub id: i64,
    pub app_id: i64,
    pub name: String,
    pub description: String,
    pub enabled: bool,
    pub trigger: Trigger,
    pub conditions: Vec<Condition>,
    pub steps: Vec<Step>,
    pub created_by: String,
    pub created_at: String,
    pub updated_at: String,
    pub last_run_at: Option<String>,
    pub last_status: Option<String>,
    pub run_count: i64,
    pub hook_token: Option<String>,
}

const COLS: &str = "id, app_id, name, description, enabled, trigger, conditions, steps, created_by, created_at, updated_at, last_run_at, last_status, run_count, hook_token";

fn map_auto(r: &rusqlite::Row) -> rusqlite::Result<Auto> {
    let t: String = r.get(5)?;
    let c: String = r.get(6)?;
    let s: String = r.get(7)?;
    Ok(Auto {
        id: r.get(0)?,
        app_id: r.get(1)?,
        name: r.get(2)?,
        description: r.get(3)?,
        enabled: r.get::<_, i64>(4)? != 0,
        trigger: serde_json::from_str(&t).unwrap_or_default(),
        conditions: serde_json::from_str(&c).unwrap_or_default(),
        steps: serde_json::from_str(&s).unwrap_or_default(),
        created_by: r.get(8)?,
        created_at: r.get(9)?,
        updated_at: r.get(10)?,
        last_run_at: r.get(11)?,
        last_status: r.get(12)?,
        run_count: r.get(13)?,
        hook_token: r.get(14)?,
    })
}

impl Auto {
    fn to_json(&self, public_url: &str) -> Value {
        json!({
            "id": self.id, "app_id": self.app_id, "name": self.name, "description": self.description, "enabled": self.enabled,
            "trigger": self.trigger, "conditions": self.conditions, "steps": self.steps, "created_by": self.created_by,
            "created_at": self.created_at, "updated_at": self.updated_at, "last_run_at": self.last_run_at,
            "last_status": self.last_status, "run_count": self.run_count,
            "hook_url": self.hook_token.as_ref().map(|t| format!("{public_url}/api/hooks/{t}")),
        })
    }
}

fn load(c: &Connection, tid: &str, id: i64) -> AppResult<Auto> {
    c.query_row(&format!("SELECT {COLS} FROM automations WHERE tenant_id = ?1 AND id = ?2"), params![tid, id], map_auto)
        .optional()?
        .ok_or(AppError::NotFound)
}

// ============================================================ 検証

fn validate(name: &str, trigger: &Trigger, conditions: &[Condition], steps: &[Step], app: &AppRow) -> Result<(), String> {
    if name.trim().is_empty() || name.chars().count() > 100 {
        return Err("自動化の名前を1〜100文字で入力してください".into());
    }
    if !TRIGGERS.contains(&trigger.kind.as_str()) {
        return Err("トリガーの種類が不正です".into());
    }
    for f in &trigger.fields {
        if app.field(f).is_none() {
            return Err(format!("トリガーの項目「{f}」がありません"));
        }
    }
    if let Some(s) = &trigger.to_status {
        if !s.is_empty() && app.settings.workflow.status(s).is_none() {
            return Err(format!("ステータス「{s}」がありません"));
        }
    }
    if !matches!(trigger.mode.as_deref(), None | Some("parallel") | Some("single")) {
        return Err("実行モードは parallel / single です".into());
    }
    if trigger.days.iter().any(|d| !(1..=7).contains(d)) {
        return Err("曜日の指定が不正です".into());
    }
    if trigger.kind == "schedule" {
        match (&trigger.every_minutes, &trigger.at) {
            (Some(m), _) if (5..=10080).contains(m) => {}
            (_, Some(at)) if NaiveTime::parse_from_str(at, "%H:%M").is_ok() => {}
            _ => return Err("スケジュールは「5〜10080 分ごと」か「毎日 HH:MM」を指定してください".into()),
        }
    }
    for c in conditions {
        if !c.field.is_empty() && c.field != "$status" && app.field(&c.field).is_none() {
            return Err(format!("条件の項目「{}」がありません", c.field));
        }
    }
    if steps.is_empty() || steps.len() > 30 {
        return Err("ステップを1〜30個設定してください".into());
    }
    if steps.iter().all(|s| s.disabled) {
        return Err("有効なステップが1つもありません".into());
    }
    let record_less = matches!(trigger.kind.as_str(), "schedule" | "webhook" | "record.deleted");
    for (i, s) in steps.iter().enumerate() {
        let n = i + 1;
        if !STEP_TYPES.contains(&s.kind.as_str()) {
            return Err(format!("ステップ{n}: 種類が不正です"));
        }
        let cfg = &s.config;
        if s.retries > 5 || s.retry_delay > 300 {
            return Err(format!("ステップ{n}: 再試行は5回・300秒までです"));
        }
        if !s.when.is_empty() && record_less {
            return Err(format!("ステップ{n}: このトリガーには対象レコードが無いため、ステップの実行条件は使えません"));
        }
        for c in &s.when {
            if !c.field.is_empty() && c.field != "$status" && app.field(&c.field).is_none() {
                return Err(format!("ステップ{n}: 実行条件の項目「{}」がありません", c.field));
            }
        }
        let needs_record = matches!(s.kind.as_str(), "update_record" | "add_comment" | "run_action" | "filter");
        if needs_record && record_less {
            return Err(format!("ステップ{n}: このトリガーには対象レコードが無いため「{}」は使えません", step_label(&s.kind)));
        }
        if s.disabled {
            continue; // 無効化中のステップは設定途中でも保存できる
        }
        match s.kind.as_str() {
            "update_record" => {
                let vals = cfg["values"].as_object().ok_or(format!("ステップ{n}: 更新する項目を指定してください"))?;
                if vals.is_empty() {
                    return Err(format!("ステップ{n}: 更新する項目を指定してください"));
                }
                for k in vals.keys() {
                    if !app.field(k).map(|f| f.has_value() && f.ftype != "calc").unwrap_or(false) {
                        return Err(format!("ステップ{n}: 項目「{k}」は更新できません"));
                    }
                }
            }
            "create_record" => {
                if !cfg["values"].is_object() {
                    return Err(format!("ステップ{n}: 作成する値を指定してください"));
                }
            }
            "add_comment" => {
                if cfg["body"].as_str().map(str::trim).unwrap_or("").is_empty() {
                    return Err(format!("ステップ{n}: コメント本文を入力してください"));
                }
            }
            "notify" => {
                if cfg["to"].as_array().map(|a| a.is_empty()).unwrap_or(true) || cfg["title"].as_str().unwrap_or("").is_empty() {
                    return Err(format!("ステップ{n}: 通知先と件名を指定してください"));
                }
            }
            "http_request" => {
                let u = cfg["url"].as_str().unwrap_or("");
                if !(u.starts_with("https://") || u.starts_with("http://") || u.starts_with("{{")) {
                    return Err(format!("ステップ{n}: URL は http(s):// で始めてください"));
                }
                if !matches!(cfg["method"].as_str().unwrap_or("POST"), "GET" | "POST" | "PUT" | "PATCH" | "DELETE") {
                    return Err(format!("ステップ{n}: HTTP メソッドが不正です"));
                }
            }
            "ai" => {
                if cfg["prompt"].as_str().map(str::trim).unwrap_or("").is_empty() {
                    return Err(format!("ステップ{n}: AI への指示を入力してください"));
                }
                if let Some(code) = cfg["save_to"].as_str().filter(|c| !c.is_empty()) {
                    if record_less || !app.field(code).map(|f| f.has_value() && f.ftype != "calc").unwrap_or(false) {
                        return Err(format!("ステップ{n}: 保存先の項目「{code}」が不正です"));
                    }
                }
            }
            "connector" => {
                if cfg["connection_id"].as_i64().is_none() {
                    return Err(format!("ステップ{n}: 連携先を選んでください"));
                }
                if cfg["op"].as_str().map(str::trim).unwrap_or("").is_empty() {
                    return Err(format!("ステップ{n}: 実行する操作を選んでください"));
                }
            }
            "run_action" => {
                let id = cfg["action_id"].as_str().unwrap_or("");
                if !app.settings.workflow.actions.iter().any(|a| a.id == id) {
                    return Err(format!("ステップ{n}: プロセス管理のアクションを選んでください"));
                }
            }
            _ => {}
        }
    }
    Ok(())
}

pub fn step_label(kind: &str) -> &'static str {
    match kind {
        "filter" => "条件で絞り込む",
        "update_record" => "レコードを更新",
        "create_record" => "レコードを作成",
        "add_comment" => "コメントを追加",
        "notify" => "通知を送る",
        "http_request" => "HTTP リクエスト",
        "ai" => "AI に依頼",
        "run_action" => "プロセスを進める",
        "count_records" => "件数を数える",
        "connector" => "外部サービス連携",
        _ => "ステップ",
    }
}

// ============================================================ イベント → キュー

/// レコードのイベントを、該当する自動化の実行待ちとしてアウトボックスに積む（業務データと同じトランザクション）
pub fn record_event(c: &Connection, tid: &str, app: &AppRow, event: &str, rid: i64, extra: &Value, suppressed: bool) -> AppResult<()> {
    if suppressed {
        return Ok(());
    }
    let mut st = c.prepare_cached(
        "SELECT id, trigger FROM automations WHERE tenant_id = ?1 AND app_id = ?2 AND enabled = 1 AND json_extract(trigger, '$.type') = ?3",
    )?;
    let rows = st
        .query_map(params![tid, app.id, event], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    for (id, t) in rows {
        let trig: Trigger = serde_json::from_str(&t).unwrap_or_default();
        if event == "record.updated" && !trig.fields.is_empty() {
            let changed = extra["changes"].as_object();
            if !trig.fields.iter().any(|f| changed.map(|m| m.contains_key(f)).unwrap_or(false)) {
                continue;
            }
        }
        if event == "record.status" {
            if let Some(to) = trig.to_status.as_ref().filter(|s| !s.is_empty()) {
                if extra["to"].as_str() != Some(to.as_str()) {
                    continue;
                }
            }
        }
        crate::outbox::enqueue(c, tid, "automation", &json!({"automation_id": id, "record_id": rid, "event": event, "extra": extra}))?;
    }
    Ok(())
}

// ============================================================ テンプレート

fn lookup<'a>(cx: &'a Value, path: &str) -> Option<&'a Value> {
    let segs: Vec<&str> = path.split('.').map(str::trim).collect();
    let mut cur = cx;
    for (i, s) in segs.iter().enumerate() {
        if i == 1 && segs[0] == "steps" {
            // 人が書きやすいよう steps は 1 始まり
            let n: usize = s.parse().ok()?;
            cur = cur.get(n.checked_sub(1)?)?;
            continue;
        }
        cur = match cur {
            Value::Object(o) => o.get(*s)?,
            Value::Array(a) => a.get(s.parse::<usize>().ok()?)?,
            _ => return None,
        };
    }
    Some(cur)
}

fn render_str(tpl: &str, cx: &Value) -> Value {
    let t = tpl.trim();
    // テンプレートが1つだけなら型（数値・配列）を保つ
    if t.starts_with("{{") && t.ends_with("}}") && t.matches("{{").count() == 1 {
        return lookup(cx, &t[2..t.len() - 2]).cloned().unwrap_or(Value::Null);
    }
    let mut out = String::new();
    let mut rest = tpl;
    while let Some(i) = rest.find("{{") {
        out.push_str(&rest[..i]);
        match rest[i + 2..].find("}}") {
            Some(j) => {
                let key = &rest[i + 2..i + 2 + j];
                if let Some(v) = lookup(cx, key) {
                    out.push_str(&match v {
                        Value::Object(_) => v.to_string(),
                        Value::Array(a) if a.iter().any(|x| x.is_object()) => v.to_string(),
                        other => value_text(other),
                    });
                }
                rest = &rest[i + 2 + j + 2..];
            }
            None => {
                out.push_str(&rest[i..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    Value::String(out)
}

pub fn render(v: &Value, cx: &Value) -> Value {
    match v {
        Value::String(s) => render_str(s, cx),
        Value::Array(a) => Value::Array(a.iter().map(|x| render(x, cx)).collect()),
        Value::Object(o) => Value::Object(o.iter().map(|(k, x)| (k.clone(), render(x, cx))).collect()),
        other => other.clone(),
    }
}

fn flat_record(rec: &Value) -> Value {
    let mut m = rec["values"].as_object().cloned().unwrap_or_default();
    for (k, src) in [("$id", "id"), ("$status", "status"), ("$assignees", "assignees"), ("$created_by", "created_by"), ("$created_at", "created_at"), ("$updated_at", "updated_at")] {
        m.insert(k.into(), rec[src].clone());
    }
    Value::Object(m)
}

// ============================================================ 実行

enum StepOut {
    Ok(Value),
    Skip(String),
    Err(String),
}

fn truncate(v: Value) -> Value {
    let s = v.to_string();
    if s.len() > 8000 {
        Value::String(format!("{}…（{}文字）", s.chars().take(2000).collect::<String>(), s.chars().count()))
    } else {
        v
    }
}

/// 自動化を1回実行し、実行記録（run）を返す
pub async fn execute(st: &AppState, tid: &str, auto_id: i64, record_id: Option<i64>, event: &str, extra: Value) -> AppResult<Value> {
    let db = st.store.tenant(tid)?;
    let t2 = tid.to_string();
    let auto = db.read(move |c| load(c, &t2, auto_id)).await?;
    let started = now();
    if auto.trigger.mode.as_deref() == Some("single") {
        let (t2, since) = (tid.to_string(), (chrono::Utc::now() - chrono::Duration::minutes(10)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
        let busy: i64 = db
            .read(move |c| {
                Ok(c.query_row(
                    "SELECT COUNT(*) FROM automation_runs WHERE tenant_id = ?1 AND automation_id = ?2 AND status = 'running' AND started_at >= ?3",
                    params![t2, auto_id, since],
                    |r| r.get(0),
                )?)
            })
            .await?;
        if busy > 0 {
            let (t2, ev, st0) = (tid.to_string(), event.to_string(), started.clone());
            let why = "前回の実行が終わっていないためスキップしました（実行モード: single）";
            let run_id = db
                .call(move |c| {
                    c.execute(
                        "INSERT INTO automation_runs (tenant_id, automation_id, app_id, record_id, event, status, started_at, finished_at, duration_ms, error) VALUES (?1, ?2, ?3, ?4, ?5, 'skipped', ?6, ?6, 0, ?7)",
                        params![t2, auto_id, auto.app_id, record_id, ev, st0, why],
                    )?;
                    Ok(c.last_insert_rowid())
                })
                .await?;
            return Ok(json!({"id": run_id, "automation_id": auto_id, "status": "skipped", "error": why, "duration_ms": 0, "steps": [], "started_at": started, "event": event, "record_id": record_id}));
        }
    }
    let (t2, ev, st0) = (tid.to_string(), event.to_string(), started.clone());
    let app_id = auto.app_id;
    let run_id = db
        .call(move |c| {
            c.execute(
                "INSERT INTO automation_runs (tenant_id, automation_id, app_id, record_id, event, status, started_at) VALUES (?1, ?2, ?3, ?4, ?5, 'running', ?6)",
                params![t2, auto_id, app_id, record_id, ev, st0],
            )?;
            Ok(c.last_insert_rowid())
        })
        .await?;
    let t0 = Instant::now();
    let mut log: Vec<Value> = Vec::new();
    let result = run_inner(st, tid, &auto, record_id, event, extra, &mut log).await;
    let (status, error) = match result {
        Ok(None) => ("success", None),
        Ok(Some(skip)) => ("skipped", Some(skip)),
        Err(e) => ("failed", Some(e)),
    };
    let ms = t0.elapsed().as_millis() as i64;
    let (t2, log_s, err2) = (tid.to_string(), Value::Array(log.clone()).to_string(), error.clone());
    db.call(move |c| {
        let fin = now();
        c.execute(
            "UPDATE automation_runs SET status = ?1, finished_at = ?2, duration_ms = ?3, steps = ?4, error = ?5 WHERE id = ?6",
            params![status, fin, ms, log_s, err2, run_id],
        )?;
        c.execute(
            "UPDATE automations SET last_run_at = ?1, last_status = ?2, run_count = run_count + 1 WHERE tenant_id = ?3 AND id = ?4",
            params![fin, status, t2, auto_id],
        )?;
        // 実行履歴は自動化ごとに直近1000件まで
        c.execute(
            "DELETE FROM automation_runs WHERE tenant_id = ?1 AND automation_id = ?2 AND id < (SELECT COALESCE(MIN(id), 0) FROM (SELECT id FROM automation_runs WHERE tenant_id = ?1 AND automation_id = ?2 ORDER BY id DESC LIMIT 1000))",
            params![t2, auto_id],
        )?;
        Ok(())
    })
    .await?;
    if status == "failed" {
        tracing::warn!("automation {auto_id} failed: {:?}", error);
        // 失敗は作成者に通知（n8n の Error Workflow / Prefect の通知に相当）
        let (t2, owner, name, err) = (tid.to_string(), auto.created_by.clone(), auto.name.clone(), error.clone().unwrap_or_default());
        let _ = db
            .call(move |c| {
                crate::db::notify(
                    c,
                    &t2,
                    &[owner],
                    "",
                    "automation_failed",
                    &format!("自動化「{name}」が失敗しました"),
                    &err.chars().take(200).collect::<String>(),
                    json!({"automation_id": auto_id, "run_id": run_id}),
                )
            })
            .await;
    }
    Ok(json!({"id": run_id, "automation_id": auto_id, "status": status, "error": error, "duration_ms": ms, "steps": log, "started_at": started, "event": event, "record_id": record_id}))
}

/// Ok(None)=成功 / Ok(Some(理由))=条件不一致で中止 / Err=失敗
async fn run_inner(st: &AppState, tid: &str, auto: &Auto, record_id: Option<i64>, event: &str, extra: Value, log: &mut Vec<Value>) -> Result<Option<String>, String> {
    let ctx = ctx_for_user(st, tid, &auto.created_by, Some(auto.name.clone()))
        .await
        .map_err(|e| format!("作成者の権限で実行できません: {e:?}"))?;
    let (t2, aid) = (tid.to_string(), auto.app_id);
    let app = ctx.db.read(move |c| load_app(c, &t2, aid)).await.map_err(|_| "対象のアプリが見つかりません".to_string())?;

    let record = match (record_id, event) {
        (_, "record.deleted") => extra["record"].clone(),
        (Some(rid), _) => {
            let d = records::get_one(ctx.dup(), Path((tid.to_string(), app.id, rid)))
                .await
                .map_err(|e| format!("レコード #{rid} を読み込めません（削除済みか、作成者に閲覧権限がありません）: {e:?}"))?;
            d.0["record"].clone()
        }
        _ => Value::Null,
    };
    let mut cx = json!({
        "record": if record.is_null() { Value::Null } else { flat_record(&record) },
        "trigger": {"event": event, "body": extra.get("body").cloned().unwrap_or(Value::Null), "changes": extra.get("changes").cloned().unwrap_or(Value::Null),
                    "from": extra.get("from").cloned().unwrap_or(Value::Null), "to": extra.get("to").cloned().unwrap_or(Value::Null)},
        "steps": [],
        "now": Local::now().format("%Y-%m-%dT%H:%M").to_string(),
        "today": Local::now().format("%Y-%m-%d").to_string(),
        "app": {"id": app.id, "name": app.name},
        "automation": {"id": auto.id, "name": auto.name},
    });

    if !record.is_null() && !check_conditions(&app, &record, &auto.conditions) {
        return Ok(Some("条件に一致しないため実行しませんでした".into()));
    }

    for (i, step) in auto.steps.iter().enumerate() {
        let name = if step.name.is_empty() { step_label(&step.kind).to_string() } else { step.name.clone() };
        if step.disabled {
            log.push(json!({"index": i + 1, "type": step.kind, "name": name, "status": "skipped", "error": "無効化中のため、このステップを飛ばしました", "ms": 0}));
            cx["steps"].as_array_mut().unwrap().push(Value::Null);
            continue;
        }
        // ステップごとの実行条件（満たさなければこのステップだけ飛ばす）
        if !step.when.is_empty() {
            let rec = &cx["record"];
            let values: Map<String, Value> = rec.as_object().map(|o| o.iter().filter(|(k, _)| !k.starts_with('$')).map(|(k, v)| (k.clone(), v.clone())).collect()).unwrap_or_default();
            let status = rec["$status"].as_str();
            if !step.when.iter().filter(|c| !c.field.is_empty()).all(|c| eval_condition(&app, &values, status, c)) {
                log.push(json!({"index": i + 1, "type": step.kind, "name": name, "status": "skipped", "error": "実行条件に合わないため、このステップを飛ばしました", "ms": 0}));
                cx["steps"].as_array_mut().unwrap().push(Value::Null);
                continue;
            }
        }
        let t0 = Instant::now();
        let mut attempts = 0;
        let out = loop {
            attempts += 1;
            let o = run_step(st, &ctx, &app, step, &mut cx, record_id).await;
            match o {
                StepOut::Err(_) if attempts <= step.retries as usize => {
                    tokio::time::sleep(std::time::Duration::from_secs(step.retry_delay as u64)).await;
                }
                other => break other,
            }
        };
        let ms = t0.elapsed().as_millis() as u64;
        match out {
            StepOut::Ok(v) => {
                log.push(json!({"index": i + 1, "type": step.kind, "name": name, "status": "success", "output": truncate(v.clone()), "ms": ms, "attempts": attempts}));
                cx["steps"].as_array_mut().unwrap().push(v);
            }
            StepOut::Skip(why) => {
                log.push(json!({"index": i + 1, "type": step.kind, "name": name, "status": "skipped", "error": why, "ms": ms}));
                return Ok(Some(why));
            }
            StepOut::Err(e) => {
                log.push(json!({"index": i + 1, "type": step.kind, "name": name, "status": "failed", "error": e, "ms": ms, "attempts": attempts}));
                cx["steps"].as_array_mut().unwrap().push(json!({"error": e}));
                if !step.continue_on_error {
                    return Err(format!("ステップ{}「{}」: {}", i + 1, name, e));
                }
            }
        }
    }
    Ok(None)
}

fn check_conditions(app: &AppRow, record: &Value, conds: &[Condition]) -> bool {
    let values: Map<String, Value> = record["values"].as_object().cloned().unwrap_or_default();
    let status = record["status"].as_str();
    conds.iter().filter(|c| !c.field.is_empty()).all(|c| eval_condition(app, &values, status, c))
}

fn err<E: std::fmt::Debug>(e: E) -> String {
    let s = format!("{e:?}");
    // AppError の中のメッセージを読みやすく
    s.trim_start_matches("BadRequest(").trim_start_matches("Forbidden(").trim_end_matches(')').trim_matches('"').to_string()
}

async fn refresh_record(ctx: &TenantCtx, app: &AppRow, rid: i64, cx: &mut Value) {
    if let Ok(d) = records::get_one(ctx.dup(), Path((ctx.tid.clone(), app.id, rid))).await {
        cx["record"] = flat_record(&d.0["record"]);
    }
}

async fn run_step(st: &AppState, ctx: &TenantCtx, app: &AppRow, step: &Step, cx: &mut Value, record_id: Option<i64>) -> StepOut {
    let cfg = &step.config;
    let tid = ctx.tid.clone();
    match step.kind.as_str() {
        "filter" => {
            let conds: Vec<Condition> = serde_json::from_value(render(&cfg["conditions"], cx)).unwrap_or_default();
            let Some(rid) = record_id else { return StepOut::Err("対象レコードがありません".into()) };
            let rec = match records::get_one(ctx.dup(), Path((tid, app.id, rid))).await {
                Ok(d) => d.0["record"].clone(),
                Err(e) => return StepOut::Err(err(e)),
            };
            if check_conditions(app, &rec, &conds) {
                StepOut::Ok(json!({"matched": true}))
            } else {
                StepOut::Skip("絞り込み条件に一致しないため、ここで終了しました".into())
            }
        }
        "update_record" => {
            let Some(rid) = record_id else { return StepOut::Err("対象レコードがありません".into()) };
            let values = render(&cfg["values"], cx);
            let input = match serde_json::from_value(json!({"values": values})) {
                Ok(v) => v,
                Err(e) => return StepOut::Err(e.to_string()),
            };
            match records::update(State(st.clone()), ctx.dup(), Path((tid, app.id, rid)), Json(input)).await {
                Ok(d) => {
                    cx["record"] = flat_record(&d.0["record"]);
                    StepOut::Ok(json!({"record_id": rid, "values": values}))
                }
                Err(e) => StepOut::Err(err(e)),
            }
        }
        "create_record" => {
            let target = cfg["app_id"].as_i64().unwrap_or(app.id);
            let values = render(&cfg["values"], cx);
            let input = match serde_json::from_value(json!({"values": values})) {
                Ok(v) => v,
                Err(e) => return StepOut::Err(e.to_string()),
            };
            match records::create(State(st.clone()), ctx.dup(), Path((tid, target)), Json(input)).await {
                Ok(d) => StepOut::Ok(json!({"record_id": d.0["record"]["id"], "app_id": target})),
                Err(e) => StepOut::Err(err(e)),
            }
        }
        "add_comment" => {
            let Some(rid) = record_id else { return StepOut::Err("対象レコードがありません".into()) };
            let body = value_text(&render(&cfg["body"], cx));
            let input = match serde_json::from_value(json!({"body": body, "mentions": []})) {
                Ok(v) => v,
                Err(e) => return StepOut::Err(e.to_string()),
            };
            match records::add_comment(State(st.clone()), ctx.dup(), Path((tid, app.id, rid)), Json(input)).await {
                Ok(_) => StepOut::Ok(json!({"comment": body})),
                Err(e) => StepOut::Err(err(e)),
            }
        }
        "notify" => {
            let title = value_text(&render(&cfg["title"], cx));
            let body = value_text(&render(&cfg["body"], cx));
            let targets: Vec<String> = cfg["to"].as_array().cloned().unwrap_or_default().iter().filter_map(|x| x.as_str().map(String::from)).collect();
            let rec = cx["record"].clone();
            let (aid, link) = (app.id, record_id.map(|r| json!({"app_id": app.id, "record_id": r})).unwrap_or(json!({"app_id": app.id})));
            // 「全員」「管理者」は組織のメンバー一覧（コントロールDB）から解決する
            let mut org_users: Vec<String> = Vec::new();
            if targets.iter().any(|t| t == "all" || t == "admins") {
                if let Ok(ms) = crate::routes::org::members_of(st, &tid).await {
                    let all = targets.iter().any(|t| t == "all");
                    org_users = ms.into_iter().filter(|m| all || m.role == "owner" || m.role == "admin").map(|m| m.id).collect();
                }
            }
            let r = ctx
                .db
                .call(move |c| {
                    let mut users: Vec<String> = org_users;
                    for t in &targets {
                        if t == "creator" {
                            if let Some(u) = rec["$created_by"].as_str() {
                                users.push(u.into());
                            }
                        } else if t == "assignees" {
                            users.extend(rec["$assignees"].as_array().cloned().unwrap_or_default().iter().filter_map(|x| x.as_str().map(String::from)));
                        } else if let Some(u) = t.strip_prefix("user:") {
                            users.push(u.into());
                        } else if let Some(g) = t.strip_prefix("group:") {
                            let mut s = c.prepare("SELECT user_id FROM group_members WHERE tenant_id = ?1 AND group_id = ?2")?;
                            for u in s.query_map(params![tid, g], |r| r.get::<_, String>(0))? {
                                users.push(u?);
                            }
                        } else if let Some(code) = t.strip_prefix("field:") {
                            users.extend(rec[code].as_array().cloned().unwrap_or_default().iter().filter_map(|x| x.as_str().map(String::from)));
                        }
                    }
                    users.sort();
                    users.dedup();
                    let _ = aid;
                    notify(c, &tid, &users, "", "automation", &title, &body, link)?;
                    Ok(users.len())
                })
                .await;
            match r {
                Ok(n) => StepOut::Ok(json!({"notified": n})),
                Err(e) => StepOut::Err(err(e)),
            }
        }
        "http_request" => {
            // シークレット（n8n の Credentials）は HTTP ステップの中だけで {{secrets.名前}} として使える
            let secrets = match load_secrets(&ctx.db, &ctx.tid).await {
                Ok(s) => s,
                Err(e) => return StepOut::Err(err(e)),
            };
            let mut cx2 = cx.clone();
            cx2["secrets"] = Value::Object(secrets.clone());
            let url = value_text(&render(&cfg["url"], &cx2));
            let method = cfg["method"].as_str().unwrap_or("POST").to_string();
            let headers = render(&cfg["headers"], &cx2);
            let body = if cfg["body"].is_null() { None } else { Some(render(&cfg["body"], &cx2)) };
            let mask = |s: String| secrets.values().filter_map(|v| v.as_str()).filter(|v| v.len() >= 4).fold(s, |acc, v| acc.replace(v, "****"));
            match crate::outbox::http_call(st, &method, &url, &headers, body.as_ref()).await {
                Ok(v) => StepOut::Ok(serde_json::from_str(&mask(v.to_string())).unwrap_or(v)),
                Err(e) => StepOut::Err(mask(e)),
            }
        }
        "ai" => {
            let settings = match ai::load_settings(&ctx.db, &ctx.tid).await {
                Ok(s) => s,
                Err(e) => return StepOut::Err(err(e)),
            };
            let prompt = value_text(&render(&cfg["prompt"], cx));
            let system = cfg["system"].as_str().filter(|s| !s.is_empty()).map(|s| value_text(&render(&Value::String(s.into()), cx))).unwrap_or_else(|| {
                "あなたは日本の業務アプリに組み込まれたアシスタントです。指示に簡潔に答えてください。前置きや説明は不要です。".into()
            });
            let text = match ai::complete_logged(st, &ctx.db, &ctx.tid, &settings, "automation", &system, &prompt, cfg["max_tokens"].as_u64().unwrap_or(1000) as u32).await {
                Ok(t) => t.trim().to_string(),
                Err(e) => return StepOut::Err(e),
            };
            let parsed = if cfg["json"].as_bool().unwrap_or(false) { ai::extract_json(&text) } else { None };
            if let (Some(code), Some(rid)) = (cfg["save_to"].as_str().filter(|c| !c.is_empty()), record_id) {
                let input = serde_json::from_value(json!({"values": {code: text}})).unwrap();
                if let Err(e) = records::update(State(st.clone()), ctx.dup(), Path((ctx.tid.clone(), app.id, rid)), Json(input)).await {
                    return StepOut::Err(format!("AI の結果を保存できませんでした: {}", err(e)));
                }
                refresh_record(ctx, app, rid, cx).await;
            }
            StepOut::Ok(json!({"text": text, "json": parsed}))
        }
        "run_action" => {
            let Some(rid) = record_id else { return StepOut::Err("対象レコードがありません".into()) };
            let input = serde_json::from_value(json!({"action_id": cfg["action_id"]})).unwrap();
            match records::run_action(ctx.dup(), Path((tid, app.id, rid)), Json(input)).await {
                Ok(d) => {
                    cx["record"] = flat_record(&d.0["record"]);
                    StepOut::Ok(json!({"status": d.0["record"]["status"]}))
                }
                // 別の自動化や人がすでにステータスを進めていた（同時に動いた）ときは失敗にしない
                Err(AppError::Conflict(m)) => StepOut::Skip(format!("すでにステータスが変わっていたため、ここで終了しました（{m}）")),
                Err(e) => StepOut::Err(err(e)),
            }
        }
        "count_records" => {
            let target = cfg["app_id"].as_i64().unwrap_or(app.id);
            let filters = render(&cfg["filters"], cx);
            let p = records::ListParams { filters: Some(if filters.is_array() { filters.to_string() } else { "[]".into() }), limit: Some(1), ..Default::default() };
            match records::list(ctx.dup(), Path((tid, target)), Query(p)).await {
                Ok(d) => StepOut::Ok(json!({"count": d.0["total"]})),
                Err(e) => StepOut::Err(err(e)),
            }
        }
        "connector" => {
            let Some(cid) = cfg["connection_id"].as_i64() else { return StepOut::Err("連携先が選ばれていません".into()) };
            let op = cfg["op"].as_str().unwrap_or("");
            let args = render(&cfg["args"], cx);
            match crate::integrations::invoke(st, &ctx.db, &ctx.tid, cid, op, &args).await {
                // 「休日なら終了」など、連携先の結果で自動化を止める
                Ok(v) if v["_stop"].is_string() => StepOut::Skip(v["_stop"].as_str().unwrap_or("").to_string()),
                Ok(v) => StepOut::Ok(v),
                Err(e) => StepOut::Err(e),
            }
        }
        _ => StepOut::Err("未対応のステップです".into()),
    }
}

// ============================================================ スケジュール・受信 Webhook

fn next_run(trig: &Trigger) -> Option<String> {
    let now = Local::now();
    let next = if let Some(m) = trig.every_minutes {
        now + chrono::Duration::minutes(m as i64)
    } else {
        let t = NaiveTime::parse_from_str(trig.at.as_deref()?, "%H:%M").ok()?;
        // 指定時刻以降で、曜日の指定（無ければ毎日）に合う最初の日
        let mut found = None;
        for d in 0..8 {
            let date = now.date_naive() + chrono::Duration::days(d);
            let wd = chrono::Datelike::weekday(&date).number_from_monday() as u8;
            if !trig.days.is_empty() && !trig.days.contains(&wd) {
                continue;
            }
            let cand = Local.from_local_datetime(&date.and_time(t)).earliest()?;
            if cand > now {
                found = Some(cand);
                break;
            }
        }
        found?
    };
    Some(next.with_timezone(&chrono::Utc).to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
}

/// 保存・削除のたびに、スケジュールと受信 Webhook の登録（コントロールDB）を同期する
async fn sync_registry(st: &AppState, tid: &str, auto: Option<&Auto>, id: i64) -> AppResult<()> {
    let (tid, a) = (tid.to_string(), auto.cloned());
    st.store
        .control
        .call(move |c| {
            c.execute("DELETE FROM automation_schedules WHERE tenant_id = ?1 AND automation_id = ?2", params![tid, id])?;
            c.execute("DELETE FROM automation_hooks WHERE tenant_id = ?1 AND automation_id = ?2", params![tid, id])?;
            if let Some(a) = a.filter(|a| a.enabled) {
                if a.trigger.kind == "schedule" {
                    if let Some(n) = next_run(&a.trigger) {
                        c.execute(
                            "INSERT INTO automation_schedules (tenant_id, automation_id, spec, next_run_at) VALUES (?1, ?2, ?3, ?4)",
                            params![tid, id, serde_json::to_string(&a.trigger)?, n],
                        )?;
                    }
                }
                if let (true, Some(tok)) = (a.trigger.kind == "webhook", &a.hook_token) {
                    c.execute("INSERT INTO automation_hooks (token_hash, tenant_id, automation_id) VALUES (?1, ?2, ?3)", params![sha256_hex(tok), tid, id])?;
                }
            }
            Ok(())
        })
        .await
}

/// スケジュール実行のループ（20秒ごとに期限の来たものを実行）
pub fn spawn_scheduler(st: AppState) {
    tokio::spawn(async move {
        let mut maintenance_day = String::new();
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(20));
        loop {
            tick.tick().await;
            let due = st
                .store
                .control
                .call(|c| {
                    let nowts = now();
                    let mut s = c.prepare("SELECT tenant_id, automation_id, spec FROM automation_schedules WHERE next_run_at <= ?1 LIMIT 200")?;
                    let rows = s
                        .query_map([&nowts], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?)))?
                        .collect::<Result<Vec<_>, _>>()?;
                    for (t, a, spec) in &rows {
                        let trig: Trigger = serde_json::from_str(spec).unwrap_or_default();
                        match next_run(&trig) {
                            Some(n) => c.execute("UPDATE automation_schedules SET next_run_at = ?1 WHERE tenant_id = ?2 AND automation_id = ?3", params![n, t, a])?,
                            None => c.execute("DELETE FROM automation_schedules WHERE tenant_id = ?1 AND automation_id = ?2", params![t, a])?,
                        };
                    }
                    Ok(rows)
                })
                .await;
            if let Ok(rows) = due {
                for (t, a, _) in rows {
                    let st2 = st.clone();
                    tokio::spawn(async move {
                        if let Err(e) = execute(&st2, &t, a, None, "schedule", json!({})).await {
                            tracing::warn!("scheduled automation {a}: {e:?}");
                        }
                    });
                }
            }
            // 日次メンテナンス（全テナントの自動バックアップ＋監査ログの保持期限削除）をローカル03時台に1回だけ実行
            let local = Local::now();
            let today = local.format("%Y-%m-%d").to_string();
            if local.format("%H").to_string() == "03" && maintenance_day != today {
                maintenance_day = today;
                let st3 = st.clone();
                tokio::spawn(async move {
                    crate::admin::run_daily_maintenance(st3).await;
                });
            }
        }
    });
}

/// 受信 Webhook: POST /api/hooks/{token}（本文の JSON は {{trigger.body.xxx}} で参照できる）
pub async fn receive_hook(State(st): State<AppState>, Path(token): Path<String>, body: Bytes) -> AppResult<Json<Value>> {
    if token.len() != 64 || !token.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(AppError::NotFound);
    }
    st.rate.check(&format!("hook:{}", sha256_hex(&token)), 120, Duration::from_secs(60))?;
    let hash = sha256_hex(&token);
    let found: Option<(String, i64)> = st
        .store
        .control
        .read(move |c| {
            Ok(c.query_row("SELECT tenant_id, automation_id FROM automation_hooks WHERE token_hash = ?1", [&hash], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?)
        })
        .await?;
    let (tid, aid) = found.ok_or(AppError::NotFound)?;
    let payload: Value = if body.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&body).unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&body).chars().take(100_000).collect()))
    };
    let run = execute(&st, &tid, aid, None, "webhook", json!({"body": payload})).await?;
    st.kicker.kick(&tid);
    Ok(Json(json!({"run_id": run["id"], "status": run["status"], "error": run["error"]})))
}

// ============================================================ アウトボックスからの実行

pub async fn deliver(st: &AppState, tid: &str, p: &Value) -> Result<u16, String> {
    let aid = p["automation_id"].as_i64().ok_or("automation_id がありません")?;
    let rid = p["record_id"].as_i64();
    let event = p["event"].as_str().unwrap_or("").to_string();
    // 実行結果（失敗を含む）は実行履歴に残るので、ここでは再試行しない（副作用の二重実行を避ける）
    match execute(st, tid, aid, rid, &event, p["extra"].clone()).await {
        Ok(_) | Err(AppError::NotFound) => Ok(200),
        Err(e) => Err(format!("{e:?}")),
    }
}

// ============================================================ API

#[derive(Deserialize)]
pub struct ListQ {
    #[serde(default)]
    app_id: Option<i64>,
}

pub async fn list(State(st): State<AppState>, ctx: TenantCtx, Query(q): Query<ListQ>) -> AppResult<Json<Value>> {
    let (tid, actor, url) = (ctx.tid.clone(), ctx.actor(), st.config.public_url.clone());
    let v = ctx
        .db
        .read(move |c| {
            let mut s = c.prepare(&format!("SELECT {COLS} FROM automations WHERE tenant_id = ?1 AND (?2 IS NULL OR app_id = ?2) ORDER BY app_id, id"))?;
            let rows = s.query_map(params![tid, q.app_id], map_auto)?.collect::<Result<Vec<_>, _>>()?;
            let mut out = Vec::new();
            let mut apps = std::collections::HashMap::new();
            for a in rows {
                if !apps.contains_key(&a.app_id) {
                    apps.insert(a.app_id, load_app(c, &tid, a.app_id).ok());
                }
                let Some(Some(app)) = apps.get(&a.app_id) else { continue };
                let p = perm::compute(&actor, app);
                if !p.view {
                    continue;
                }
                let stats: (i64, i64) = c.query_row(
                    "SELECT COUNT(*) FILTER (WHERE status = 'success'), COUNT(*) FILTER (WHERE status = 'failed') FROM automation_runs WHERE tenant_id = ?1 AND automation_id = ?2 AND started_at >= ?3",
                    params![tid, a.id, (chrono::Utc::now() - chrono::Duration::days(1)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true)],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?;
                let mut j = a.to_json(&url);
                j["app_name"] = json!(app.name);
                j["app_icon"] = json!(app.icon);
                j["can_manage"] = json!(p.manage);
                j["can_run"] = json!(p.manage || (a.trigger.kind == "manual" && p.edit));
                j["success_24h"] = json!(stats.0);
                j["failed_24h"] = json!(stats.1);
                if !p.manage {
                    j["hook_url"] = Value::Null;
                }
                out.push(j);
            }
            Ok(out)
        })
        .await?;
    Ok(Json(json!({"automations": v})))
}

pub async fn get_one(State(st): State<AppState>, ctx: TenantCtx, Path((_, id)): Path<(String, i64)>) -> AppResult<Json<Value>> {
    let (tid, actor, url) = (ctx.tid.clone(), ctx.actor(), st.config.public_url.clone());
    let v = ctx
        .db
        .read(move |c| {
            let a = load(c, &tid, id)?;
            let app = load_app(c, &tid, a.app_id)?;
            let p = perm::compute(&actor, &app);
            if !p.view {
                return Err(AppError::NotFound);
            }
            let mut j = a.to_json(&url);
            j["can_manage"] = json!(p.manage);
            if !p.manage {
                j["hook_url"] = Value::Null;
            }
            Ok(j)
        })
        .await?;
    Ok(Json(v))
}

#[derive(Deserialize)]
pub struct AutoReq {
    app_id: i64,
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default = "yes")]
    enabled: bool,
    trigger: Trigger,
    #[serde(default)]
    conditions: Vec<Condition>,
    steps: Vec<Step>,
}
fn yes() -> bool {
    true
}

async fn save(st: &AppState, ctx: &TenantCtx, id: Option<i64>, r: AutoReq) -> AppResult<Value> {
    let (tid, actor) = (ctx.tid.clone(), ctx.actor());
    let saved = ctx
        .db
        .call(move |c| {
            let app = load_app(c, &tid, r.app_id).map_err(|_| bad("アプリが見つかりません"))?;
            if !perm::compute(&actor, &app).manage {
                return Err(AppError::Forbidden("自動化を設定できるのはアプリの管理者です".into()));
            }
            validate(&r.name, &r.trigger, &r.conditions, &r.steps, &app).map_err(bad)?;
            for s in &r.steps {
                if let Some(t) = s.config["app_id"].as_i64() {
                    let other = load_app(c, &tid, t).map_err(|_| bad("作成先のアプリが見つかりません"))?;
                    if !perm::compute(&actor, &other).add {
                        return Err(AppError::Forbidden(format!("アプリ「{}」にレコードを追加する権限がありません", other.name)));
                    }
                }
                if let Some(code) = s.config["save_to"].as_str() {
                    if !code.is_empty() && !is_valid_code(code) {
                        return Err(bad("保存先の項目コードが不正です"));
                    }
                }
            }
            let ts = now();
            let (t, cnd, stp) = (serde_json::to_string(&r.trigger)?, serde_json::to_string(&r.conditions)?, serde_json::to_string(&r.steps)?);
            let id = match id {
                Some(id) => {
                    let old = load(c, &tid, id)?;
                    if old.app_id != r.app_id {
                        let old_app = load_app(c, &tid, old.app_id)?;
                        if !perm::compute(&actor, &old_app).manage {
                            return Err(forbidden());
                        }
                    }
                    let token = if r.trigger.kind == "webhook" { old.hook_token.or_else(|| Some(random_token())) } else { None };
                    c.execute(
                        "UPDATE automations SET app_id = ?1, name = ?2, description = ?3, enabled = ?4, trigger = ?5, conditions = ?6, steps = ?7, updated_at = ?8, hook_token = ?9 WHERE tenant_id = ?10 AND id = ?11",
                        params![r.app_id, r.name.trim(), r.description, r.enabled as i64, t, cnd, stp, ts, token, tid, id],
                    )?;
                    id
                }
                None => {
                    let count: i64 = c.query_row("SELECT COUNT(*) FROM automations WHERE tenant_id = ?1", [&tid], |r| r.get(0))?;
                    if count >= 500 {
                        return Err(bad("自動化は1組織500件までです"));
                    }
                    let token = (r.trigger.kind == "webhook").then(random_token);
                    c.execute(
                        "INSERT INTO automations (tenant_id, app_id, name, description, enabled, trigger, conditions, steps, created_by, created_at, updated_at, hook_token) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10, ?11)",
                        params![tid, r.app_id, r.name.trim(), r.description, r.enabled as i64, t, cnd, stp, actor.uid, ts, token],
                    )?;
                    c.last_insert_rowid()
                }
            };
            audit(c, &tid, &actor.uid, "automation.save", &id.to_string(), json!({"name": r.name}))?;
            load(c, &tid, id)
        })
        .await?;
    sync_registry(st, &ctx.tid, Some(&saved), saved.id).await?;
    Ok(saved.to_json(&st.config.public_url))
}

pub async fn create(State(st): State<AppState>, ctx: TenantCtx, Json(r): Json<AutoReq>) -> AppResult<Json<Value>> {
    Ok(Json(save(&st, &ctx, None, r).await?))
}

pub async fn update(State(st): State<AppState>, ctx: TenantCtx, Path((_, id)): Path<(String, i64)>, Json(r): Json<AutoReq>) -> AppResult<Json<Value>> {
    Ok(Json(save(&st, &ctx, Some(id), r).await?))
}

pub async fn delete(State(st): State<AppState>, ctx: TenantCtx, Path((_, id)): Path<(String, i64)>) -> AppResult<Json<Value>> {
    let (tid, actor) = (ctx.tid.clone(), ctx.actor());
    ctx.db
        .call(move |c| {
            let a = load(c, &tid, id)?;
            let app = load_app(c, &tid, a.app_id)?;
            if !perm::compute(&actor, &app).manage {
                return Err(forbidden());
            }
            c.execute("DELETE FROM automation_runs WHERE tenant_id = ?1 AND automation_id = ?2", params![tid, id])?;
            c.execute("DELETE FROM automations WHERE tenant_id = ?1 AND id = ?2", params![tid, id])?;
            audit(c, &tid, &actor.uid, "automation.delete", &id.to_string(), json!({"name": a.name}))
        })
        .await?;
    sync_registry(&st, &ctx.tid, None, id).await?;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize, Default)]
pub struct RunReq {
    #[serde(default)]
    record_id: Option<i64>,
    #[serde(default)]
    body: Option<Value>,
}

/// 手動実行・テスト実行（その場で実行して結果を返す）
pub async fn run_now(State(st): State<AppState>, ctx: TenantCtx, Path((_, id)): Path<(String, i64)>, body: Option<Json<RunReq>>) -> AppResult<Json<Value>> {
    let r = body.map(|b| b.0).unwrap_or_default();
    let (tid, actor) = (ctx.tid.clone(), ctx.actor());
    let a = ctx
        .db
        .read(move |c| {
            let a = load(c, &tid, id)?;
            let app = load_app(c, &tid, a.app_id)?;
            let p = perm::compute(&actor, &app);
            if !(p.manage || (a.trigger.kind == "manual" && p.edit && a.enabled)) {
                return Err(forbidden());
            }
            Ok(a)
        })
        .await?;
    let needs_record = a.steps.iter().any(|s| matches!(s.kind.as_str(), "update_record" | "add_comment" | "run_action" | "filter"))
        || a.steps.iter().any(|s| s.config["save_to"].as_str().map(|x| !x.is_empty()).unwrap_or(false));
    if needs_record && r.record_id.is_none() {
        return Err(bad("この自動化は対象レコードが必要です。レコード番号を指定してください"));
    }
    let event = if a.trigger.kind == "manual" { "manual" } else { "test" };
    let run = execute(&st, &ctx.tid, id, r.record_id, event, json!({"body": r.body.unwrap_or(Value::Null)})).await?;
    Ok(Json(run))
}

#[derive(Deserialize)]
pub struct RunsQ {
    #[serde(default)]
    automation_id: Option<i64>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    before: Option<i64>,
}

pub async fn runs(ctx: TenantCtx, Query(q): Query<RunsQ>) -> AppResult<Json<Value>> {
    let (tid, actor, admin) = (ctx.tid.clone(), ctx.actor(), ctx.is_admin());
    let v = ctx
        .db
        .read(move |c| {
            if let Some(aid) = q.automation_id {
                let a = load(c, &tid, aid)?;
                if !perm::compute(&actor, &load_app(c, &tid, a.app_id)?).view {
                    return Err(AppError::NotFound);
                }
            } else if !admin {
                return Err(AppError::Forbidden("すべての実行履歴は組織の管理者のみ閲覧できます".into()));
            }
            let mut s = c.prepare(
                "SELECT r.id, r.automation_id, a.name, r.app_id, r.record_id, r.event, r.status, r.started_at, r.finished_at, r.duration_ms, r.error
                 FROM automation_runs r LEFT JOIN automations a ON a.id = r.automation_id
                 WHERE r.tenant_id = ?1 AND (?2 IS NULL OR r.automation_id = ?2) AND (?3 IS NULL OR r.status = ?3) AND r.id < ?4
                 ORDER BY r.id DESC LIMIT 100",
            )?;
            let rows = s
                .query_map(params![tid, q.automation_id, q.status, q.before.unwrap_or(i64::MAX)], |r| {
                    Ok(json!({"id": r.get::<_, i64>(0)?, "automation_id": r.get::<_, i64>(1)?, "automation_name": r.get::<_, Option<String>>(2)?,
                        "app_id": r.get::<_, Option<i64>>(3)?, "record_id": r.get::<_, Option<i64>>(4)?, "event": r.get::<_, String>(5)?,
                        "status": r.get::<_, String>(6)?, "started_at": r.get::<_, String>(7)?, "finished_at": r.get::<_, Option<String>>(8)?,
                        "duration_ms": r.get::<_, Option<i64>>(9)?, "error": r.get::<_, Option<String>>(10)?}))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .await?;
    Ok(Json(json!({"runs": v})))
}

pub async fn run_detail(ctx: TenantCtx, Path((_, run_id)): Path<(String, i64)>) -> AppResult<Json<Value>> {
    let (tid, actor) = (ctx.tid.clone(), ctx.actor());
    let v = ctx
        .db
        .read(move |c| {
            let row = c
                .query_row(
                    "SELECT id, automation_id, app_id, record_id, event, status, started_at, finished_at, duration_ms, steps, error FROM automation_runs WHERE tenant_id = ?1 AND id = ?2",
                    params![tid, run_id],
                    |r| {
                        let s: String = r.get(9)?;
                        Ok(json!({"id": r.get::<_, i64>(0)?, "automation_id": r.get::<_, i64>(1)?, "app_id": r.get::<_, Option<i64>>(2)?,
                            "record_id": r.get::<_, Option<i64>>(3)?, "event": r.get::<_, String>(4)?, "status": r.get::<_, String>(5)?,
                            "started_at": r.get::<_, String>(6)?, "finished_at": r.get::<_, Option<String>>(7)?, "duration_ms": r.get::<_, Option<i64>>(8)?,
                            "steps": serde_json::from_str::<Value>(&s).unwrap_or(json!([])), "error": r.get::<_, Option<String>>(10)?}))
                    },
                )
                .optional()?
                .ok_or(AppError::NotFound)?;
            if let Some(aid) = row["app_id"].as_i64() {
                if !perm::compute(&actor, &load_app(c, &tid, aid)?).view {
                    return Err(AppError::NotFound);
                }
            }
            Ok(row)
        })
        .await?;
    Ok(Json(v))
}

/// レコード詳細画面に出す手動実行ボタン
pub async fn manual_for_app(ctx: TenantCtx, Path((_, aid)): Path<(String, i64)>) -> AppResult<Json<Value>> {
    let (tid, actor) = (ctx.tid.clone(), ctx.actor());
    let v = ctx
        .db
        .read(move |c| {
            let app = load_app(c, &tid, aid)?;
            let p = perm::compute(&actor, &app);
            if !p.view {
                return Err(AppError::NotFound);
            }
            if !(p.edit || p.manage) {
                return Ok(vec![]);
            }
            let mut s = c.prepare(
                "SELECT id, name, description FROM automations WHERE tenant_id = ?1 AND app_id = ?2 AND enabled = 1 AND json_extract(trigger, '$.type') = 'manual' ORDER BY id",
            )?;
            let rows = s
                .query_map(params![tid, aid], |r| Ok(json!({"id": r.get::<_, i64>(0)?, "name": r.get::<_, String>(1)?, "description": r.get::<_, String>(2)?})))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .await?;
    Ok(Json(json!({"automations": v})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn templates() {
        let cx = json!({"record": {"title": "見積", "amount": 1200, "tags": ["A"]}, "steps": [{"text": "OK"}], "today": "2026-12-01"});
        assert_eq!(render(&json!("{{record.amount}}"), &cx), json!(1200));
        assert_eq!(render(&json!("{{ record.tags }}"), &cx), json!(["A"]));
        assert_eq!(render(&json!("件名: {{record.title}} / {{steps.1.text}} ({{today}})"), &cx), json!("件名: 見積 / OK (2026-12-01)"));
        assert_eq!(render(&json!("{{missing.x}}です"), &cx), json!("です"));
        assert_eq!(render(&json!({"a": ["{{record.title}}"]}), &cx), json!({"a": ["見積"]}));
    }

    #[test]
    fn schedule_next() {
        assert!(next_run(&Trigger { kind: "schedule".into(), every_minutes: Some(15), ..Default::default() }).is_some());
        assert!(next_run(&Trigger { kind: "schedule".into(), at: Some("09:00".into()), ..Default::default() }).is_some());
        assert!(next_run(&Trigger { kind: "schedule".into(), at: Some("bad".into()), ..Default::default() }).is_none());
    }
}

// ============================================================ シークレット・再実行

pub async fn load_secrets(db: &crate::db::Db, tid: &str) -> AppResult<Map<String, Value>> {
    let tid = tid.to_string();
    db.read(move |c| {
        let mut s = c.prepare("SELECT name, value FROM secrets WHERE tenant_id = ?1")?;
        let rows = s.query_map([&tid], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        let mut m = Map::new();
        for r in rows {
            let (k, v) = r?;
            m.insert(k, Value::String(crate::secrets::decrypt_str(&v)?));
        }
        Ok(m)
    })
    .await
}

/// 実行履歴から同じ対象でもう一度実行する（Prefect / n8n の Retry）
pub async fn rerun(State(st): State<AppState>, ctx: TenantCtx, Path((_, run_id)): Path<(String, i64)>) -> AppResult<Json<Value>> {
    let (tid, actor) = (ctx.tid.clone(), ctx.actor());
    let (aid, rid, event) = ctx
        .db
        .read(move |c| {
            let (aid, rid, event): (i64, Option<i64>, String) = c
                .query_row("SELECT automation_id, record_id, event FROM automation_runs WHERE tenant_id = ?1 AND id = ?2", params![tid, run_id], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })
                .optional()?
                .ok_or(AppError::NotFound)?;
            let a = load(c, &tid, aid)?;
            if !perm::compute(&actor, &load_app(c, &tid, a.app_id)?).manage {
                return Err(forbidden());
            }
            Ok((aid, rid, event))
        })
        .await?;
    let run = execute(&st, &ctx.tid, aid, rid, if event == "record.deleted" { "record.deleted" } else { "rerun" }, json!({})).await?;
    Ok(Json(run))
}

/// シークレット一覧（値は伏せる）。組織の管理者のみ
pub async fn secrets_list(ctx: TenantCtx) -> AppResult<Json<Value>> {
    ctx.require_admin()?;
    let tid = ctx.tid.clone();
    let v = ctx
        .db
        .read(move |c| {
            let mut s = c.prepare("SELECT name, value, updated_at, updated_by FROM secrets WHERE tenant_id = ?1 ORDER BY name")?;
            let rows: Vec<(String, String, String, String)> =
                s.query_map([&tid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect::<Result<Vec<_>, _>>()?;
            let mut out = Vec::new();
            for (name, raw, updated_at, updated_by) in rows {
                let v = crate::secrets::decrypt_str(&raw)?;
                let tail: String = v.chars().rev().take(if v.chars().count() > 8 { 3 } else { 0 }).collect::<Vec<_>>().into_iter().rev().collect();
                out.push(json!({"name": name, "preview": format!("****{tail}"), "updated_at": updated_at, "updated_by": updated_by}));
            }
            Ok(out)
        })
        .await?;
    Ok(Json(json!({"secrets": v})))
}

#[derive(Deserialize)]
pub struct SecretInput {
    value: String,
}

pub async fn secrets_put(ctx: TenantCtx, Path((_, name)): Path<(String, String)>, Json(r): Json<SecretInput>) -> AppResult<Json<Value>> {
    ctx.require_admin()?;
    if name.is_empty() || name.len() > 64 || !name.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_') {
        return Err(bad("名前は半角英数字と _ （64文字まで）で指定してください"));
    }
    if r.value.is_empty() || r.value.len() > 8000 {
        return Err(bad("値が空か、長すぎます"));
    }
    let (tid, uid) = (ctx.tid.clone(), ctx.user.id.clone());
    let enc_value = crate::secrets::encrypt_str(&r.value)?;
    ctx.db
        .call(move |c| {
            c.execute(
                "INSERT INTO secrets (tenant_id, name, value, updated_at, updated_by) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(tenant_id, name) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at, updated_by = excluded.updated_by",
                params![tid, name, enc_value, now(), uid],
            )?;
            crate::db::audit(c, &tid, &uid, "secret.put", &name, json!({}))?;
            Ok(())
        })
        .await?;
    Ok(Json(json!({"ok": true})))
}

pub async fn secrets_delete(ctx: TenantCtx, Path((_, name)): Path<(String, String)>) -> AppResult<Json<Value>> {
    ctx.require_admin()?;
    let (tid, uid) = (ctx.tid.clone(), ctx.user.id.clone());
    ctx.db
        .call(move |c| {
            let n = c.execute("DELETE FROM secrets WHERE tenant_id = ?1 AND name = ?2", params![tid, name])?;
            if n == 0 {
                return Err(AppError::NotFound);
            }
            crate::db::audit(c, &tid, &uid, "secret.delete", &name, json!({}))?;
            Ok(())
        })
        .await?;
    Ok(Json(json!({"ok": true})))
}

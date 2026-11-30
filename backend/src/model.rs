//! アプリ定義（フォーム・設定・ワークフロー）のモデルと検証。

use std::collections::HashSet;

use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::{
    calc,
    error::{AppError, AppResult},
    util::is_valid_code,
};

pub const FIELD_TYPES: &[&str] = &[
    "text", "textarea", "number", "date", "datetime", "radio", "checkbox", "dropdown", "user", "file",
    "lookup", "calc", "section",
];

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Field {
    pub code: String,
    pub label: String,
    #[serde(rename = "type")]
    pub ftype: String,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub unique: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expression: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lookup: Option<LookupCfg>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub help: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decimals: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
}

impl Field {
    pub fn has_value(&self) -> bool {
        self.ftype != "section"
    }
    pub fn is_array(&self) -> bool {
        matches!(self.ftype.as_str(), "checkbox" | "user" | "file")
    }
    pub fn is_number(&self) -> bool {
        matches!(self.ftype.as_str(), "number" | "calc")
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct LookupCfg {
    pub app_id: i64,
    pub key_field: String,
    #[serde(default)]
    pub copies: Vec<LookupCopy>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct LookupCopy {
    pub from: String,
    pub to: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct PermEntry {
    /// everyone | group | user
    #[serde(rename = "type")]
    pub subject_type: String,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub view: bool,
    #[serde(default)]
    pub add: bool,
    #[serde(default)]
    pub edit: bool,
    #[serde(default)]
    pub delete: bool,
    #[serde(default)]
    pub manage: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Condition {
    pub field: String,
    pub op: String,
    #[serde(default)]
    pub value: Value,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct AssigneeRule {
    /// none | creator | user | group | field
    #[serde(rename = "type", default = "default_none")]
    pub kind: String,
    #[serde(default)]
    pub value: Option<String>,
}

fn default_none() -> String {
    "none".into()
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct StatusDef {
    pub name: String,
    #[serde(default)]
    pub assignee: AssigneeRule,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ActionDef {
    pub id: String,
    pub name: String,
    pub from: String,
    pub to: String,
    /// 分岐条件（満たす場合のみ実行可能）
    #[serde(default)]
    pub condition: Option<Condition>,
    /// assignee | creator | anyone
    #[serde(default = "default_executor")]
    pub executor: String,
}

fn default_executor() -> String {
    "assignee".into()
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Workflow {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub statuses: Vec<StatusDef>,
    #[serde(default)]
    pub actions: Vec<ActionDef>,
}

impl Workflow {
    pub fn active(&self) -> bool {
        self.enabled && !self.statuses.is_empty()
    }
    pub fn status(&self, name: &str) -> Option<&StatusDef> {
        self.statuses.iter().find(|s| s.name == name)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct AppSettings {
    #[serde(default = "default_perms")]
    pub permissions: Vec<PermEntry>,
    /// all | creator | creator_group
    #[serde(default = "default_access")]
    pub record_access: String,
    #[serde(default)]
    pub workflow: Workflow,
    #[serde(default)]
    pub title_field: Option<String>,
    #[serde(default)]
    pub webhooks: Vec<crate::outbox::Webhook>,
}

impl Default for AppSettings {
    fn default() -> Self {
        AppSettings {
            permissions: default_perms(),
            record_access: default_access(),
            workflow: Workflow::default(),
            title_field: None,
            webhooks: vec![],
        }
    }
}

fn default_perms() -> Vec<PermEntry> {
    vec![PermEntry {
        subject_type: "everyone".into(),
        id: None,
        view: true,
        add: true,
        edit: true,
        delete: true,
        manage: false,
    }]
}

fn default_access() -> String {
    "all".into()
}

#[derive(Clone, Debug)]
pub struct AppRow {
    pub id: i64,
    pub name: String,
    pub description: String,
    pub icon: String,
    pub fields: Vec<Field>,
    pub settings: AppSettings,
    pub published: bool,
    pub created_by: String,
    pub created_at: String,
    pub updated_at: String,
    pub revision: i64,
}

impl AppRow {
    pub fn field(&self, code: &str) -> Option<&Field> {
        self.fields.iter().find(|f| f.code == code)
    }
    pub fn to_json(&self) -> Value {
        serde_json::json!({
            "id": self.id,
            "name": self.name,
            "description": self.description,
            "icon": self.icon,
            "fields": self.fields,
            "settings": self.settings,
            "published": self.published,
            "created_by": self.created_by,
            "created_at": self.created_at,
            "updated_at": self.updated_at,
            "revision": self.revision,
        })
    }
}

pub const APP_COLS: &str =
    "id, name, description, icon, fields, settings, published, created_by, created_at, updated_at, revision";

pub fn map_app(r: &rusqlite::Row) -> rusqlite::Result<AppRow> {
    let fields: String = r.get(4)?;
    let settings: String = r.get(5)?;
    Ok(AppRow {
        id: r.get(0)?,
        name: r.get(1)?,
        description: r.get(2)?,
        icon: r.get(3)?,
        fields: serde_json::from_str(&fields).unwrap_or_default(),
        settings: serde_json::from_str(&settings).unwrap_or_default(),
        published: r.get::<_, i64>(6)? != 0,
        created_by: r.get(7)?,
        created_at: r.get(8)?,
        updated_at: r.get(9)?,
        revision: r.get(10)?,
    })
}

pub fn load_app(conn: &Connection, tid: &str, aid: i64) -> AppResult<AppRow> {
    conn.query_row(
        &format!("SELECT {APP_COLS} FROM apps WHERE tenant_id = ?1 AND id = ?2"),
        rusqlite::params![tid, aid],
        map_app,
    )
    .optional()?
    .ok_or(AppError::NotFound)
}

pub fn list_apps(conn: &Connection, tid: &str) -> AppResult<Vec<AppRow>> {
    let mut st = conn.prepare(&format!("SELECT {APP_COLS} FROM apps WHERE tenant_id = ?1 ORDER BY id"))?;
    let rows = st.query_map([tid], map_app)?.collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// フォーム定義の検証
pub fn validate_fields(fields: &[Field]) -> Result<(), String> {
    if fields.len() > 300 {
        return Err("フィールドは300個までです".into());
    }
    let mut codes = HashSet::new();
    let mut numeric: HashSet<&str> = HashSet::new();
    for f in fields {
        if !is_valid_code(&f.code) {
            return Err(format!(
                "フィールドコード「{}」が不正です（半角英字で始まり、半角英数字と_のみ）",
                f.code
            ));
        }
        if f.code.starts_with('_') && f.code.starts_with("__") {
            return Err(format!("フィールドコード「{}」は予約されています", f.code));
        }
        if !codes.insert(f.code.as_str()) {
            return Err(format!("フィールドコード「{}」が重複しています", f.code));
        }
        if f.label.trim().is_empty() || f.label.chars().count() > 128 {
            return Err(format!("「{}」のフィールド名を1〜128文字で入力してください", f.code));
        }
        if !FIELD_TYPES.contains(&f.ftype.as_str()) {
            return Err(format!("未対応のフィールドタイプです: {}", f.ftype));
        }
        if matches!(f.ftype.as_str(), "radio" | "dropdown" | "checkbox") {
            if f.options.is_empty() {
                return Err(format!("「{}」の選択肢を1つ以上設定してください", f.label));
            }
            let set: HashSet<_> = f.options.iter().collect();
            if set.len() != f.options.len() || f.options.iter().any(|o| o.trim().is_empty()) {
                return Err(format!("「{}」の選択肢に空欄または重複があります", f.label));
            }
        }
        if f.unique && !matches!(f.ftype.as_str(), "text" | "number" | "date" | "lookup") {
            return Err(format!("「{}」には重複禁止を設定できません", f.label));
        }
        if f.ftype == "calc" {
            let src = f.expression.as_deref().unwrap_or("");
            let e = calc::parse(src).map_err(|m| format!("「{}」の計算式: {m}", f.label))?;
            let mut rs = Vec::new();
            calc::refs(&e, &mut rs);
            for r in rs {
                if !numeric.contains(r.as_str()) {
                    return Err(format!(
                        "「{}」の計算式: 「{r}」は、この項目より上にある数値・計算フィールドのコードではありません",
                        f.label
                    ));
                }
            }
        }
        if f.ftype == "lookup" {
            let l = f.lookup.as_ref().ok_or_else(|| format!("「{}」のルックアップ設定がありません", f.label))?;
            if !is_valid_code(&l.key_field) {
                return Err(format!("「{}」のルックアップ: キーフィールドが不正です", f.label));
            }
            for c in &l.copies {
                if !is_valid_code(&c.from) || !is_valid_code(&c.to) {
                    return Err(format!("「{}」のルックアップ: コピー設定が不正です", f.label));
                }
            }
        }
        if f.is_number() {
            numeric.insert(f.code.as_str());
        }
    }
    // ルックアップのコピー先が存在するか
    for f in fields {
        if let Some(l) = &f.lookup {
            for c in &l.copies {
                match fields.iter().find(|x| x.code == c.to) {
                    Some(t) if t.has_value() && t.ftype != "calc" && t.ftype != "lookup" && t.code != f.code => {}
                    _ => return Err(format!("「{}」のルックアップ: コピー先「{}」が不正です", f.label, c.to)),
                }
            }
        }
    }
    Ok(())
}

pub fn validate_settings(s: &AppSettings, fields: &[Field]) -> Result<(), String> {
    if !matches!(s.record_access.as_str(), "all" | "creator" | "creator_group") {
        return Err("レコードの閲覧範囲の設定が不正です".into());
    }
    for p in &s.permissions {
        match p.subject_type.as_str() {
            "everyone" => {}
            "user" | "group" if p.id.as_deref().map(|i| !i.is_empty()).unwrap_or(false) => {}
            _ => return Err("アクセス権の設定が不正です".into()),
        }
    }
    let wf = &s.workflow;
    let mut names = HashSet::new();
    for st in &wf.statuses {
        if st.name.trim().is_empty() || !names.insert(st.name.as_str()) {
            return Err("ステータス名が空か重複しています".into());
        }
        match st.assignee.kind.as_str() {
            "none" | "creator" => {}
            "user" | "group" if st.assignee.value.as_deref().map(|v| !v.is_empty()).unwrap_or(false) => {}
            "field" => {
                let code = st.assignee.value.as_deref().unwrap_or("");
                if !fields.iter().any(|f| f.code == code && f.ftype == "user") {
                    return Err(format!("ステータス「{}」の作業者フィールドが不正です", st.name));
                }
            }
            _ => return Err(format!("ステータス「{}」の作業者設定が不正です", st.name)),
        }
    }
    let mut ids = HashSet::new();
    for a in &wf.actions {
        if a.id.is_empty() || !ids.insert(a.id.as_str()) {
            return Err("アクションIDが空か重複しています".into());
        }
        if a.name.trim().is_empty() {
            return Err("アクション名を入力してください".into());
        }
        if !names.contains(a.from.as_str()) || !names.contains(a.to.as_str()) {
            return Err(format!("アクション「{}」の遷移元/遷移先ステータスが存在しません", a.name));
        }
        if !matches!(a.executor.as_str(), "assignee" | "creator" | "anyone") {
            return Err(format!("アクション「{}」の実行者設定が不正です", a.name));
        }
        if let Some(c) = &a.condition {
            if !c.field.is_empty() && !fields.iter().any(|f| f.code == c.field && f.has_value()) {
                return Err(format!("アクション「{}」の条件フィールドが存在しません", a.name));
            }
        }
    }
    if wf.enabled && wf.statuses.is_empty() {
        return Err("プロセス管理を有効にするにはステータスを1つ以上設定してください".into());
    }
    Ok(())
}

pub fn is_empty_value(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::String(s) => s.is_empty(),
        Value::Array(a) => a.is_empty(),
        _ => false,
    }
}

pub fn value_text(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Array(a) => a
            .iter()
            .map(|x| match x {
                Value::Object(o) => o.get("name").map(value_text).unwrap_or_default(),
                other => value_text(other),
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Value::Object(_) => v.to_string(),
    }
}

pub fn num_value(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 9.0e15 {
        Value::from(n as i64)
    } else {
        serde_json::Number::from_f64(n).map(Value::Number).unwrap_or(Value::Null)
    }
}

/// メモリ上のレコード値に対して条件を評価する（ワークフロー分岐用）
pub fn eval_condition(app: &AppRow, values: &Map<String, Value>, status: Option<&str>, c: &Condition) -> bool {
    if c.field.is_empty() {
        return true;
    }
    let v = if c.field == "$status" {
        status.map(|s| Value::String(s.into())).unwrap_or(Value::Null)
    } else {
        values.get(&c.field).cloned().unwrap_or(Value::Null)
    };
    let is_num = app.field(&c.field).map(|f| f.is_number()).unwrap_or(false);
    let target_text = value_text(&c.value);
    match c.op.as_str() {
        "empty" => is_empty_value(&v),
        "not_empty" => !is_empty_value(&v),
        op => {
            if let Value::Array(items) = &v {
                let has = items.iter().any(|x| match op {
                    "contains" => value_text(x).contains(&target_text),
                    _ => value_text(x) == target_text,
                });
                return match op {
                    "eq" | "contains" | "in" => has,
                    "ne" | "not_contains" => !has,
                    _ => false,
                };
            }
            if is_num {
                let a = v.as_f64().or_else(|| value_text(&v).parse().ok());
                let b = c.value.as_f64().or_else(|| target_text.trim().parse().ok());
                let (Some(a), Some(b)) = (a, b) else { return op == "ne" };
                return match op {
                    "eq" => a == b,
                    "ne" => a != b,
                    "gt" => a > b,
                    "gte" => a >= b,
                    "lt" => a < b,
                    "lte" => a <= b,
                    _ => false,
                };
            }
            let a = value_text(&v);
            match op {
                "eq" => a == target_text,
                "ne" => a != target_text,
                "contains" => a.contains(&target_text),
                "not_contains" => !a.contains(&target_text),
                "gt" => a > target_text,
                "gte" => a >= target_text,
                "lt" => a < target_text,
                "lte" => a <= target_text,
                "in" => c.value.as_array().map(|xs| xs.iter().any(|x| value_text(x) == a)).unwrap_or(false),
                _ => false,
            }
        }
    }
}

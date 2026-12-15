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
    "lookup", "calc", "section", "table", "link", "email", "phone", "autonumber", "related",
];

/// テーブル（明細）の中で使えるフィールドタイプ
pub const TABLE_SUB_TYPES: &[&str] = &[
    "text", "textarea", "number", "date", "datetime", "radio", "checkbox", "dropdown", "user", "calc", "link", "email", "phone",
];
pub const MAX_TABLE_ROWS: usize = 200;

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
    /// 関連レコード一覧（詳細画面に表示する参照アプリのレコード一覧）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub related: Option<RelatedCfg>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub help: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decimals: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    /// テーブル（明細）の列定義
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<Field>,
    /// 項目単位の権限。上から順に最初に当てはまった行を使う。空なら全員が編集できる。
    /// どの行にも当てはまらない人には項目ごと見せない（アプリの管理権限を持つ人には常に全項目）
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub access: Vec<FieldAccess>,
    /// 表示条件。満たさないときは入力欄を隠し、必須チェックもしない（値は保存したまま）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_if: Option<Condition>,
    /// 自動採番の接頭辞。{YYYY} {YY} {MM} {DD} は登録日に置き換え、接頭辞ごとに 1 から数える
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefix: Option<String>,
    /// 自動採番の桁数（ゼロ埋め、1〜12。既定 5）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digits: Option<u8>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct FieldAccess {
    /// everyone | group | user
    #[serde(rename = "type")]
    pub subject_type: String,
    #[serde(default)]
    pub id: Option<String>,
    /// edit | view | none
    pub level: String,
}

impl Field {
    pub fn has_value(&self) -> bool {
        !matches!(self.ftype.as_str(), "section" | "related")
    }
    pub fn is_array(&self) -> bool {
        matches!(self.ftype.as_str(), "checkbox" | "user" | "file")
    }
    pub fn is_number(&self) -> bool {
        matches!(self.ftype.as_str(), "number" | "calc")
    }
    /// 利用者が値を入力しない（サーバーが決める）項目
    pub fn is_computed(&self) -> bool {
        matches!(self.ftype.as_str(), "calc" | "autonumber")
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

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct RelatedCfg {
    /// 参照先のアプリID
    pub app_id: i64,
    /// このアプリ側のフィールドコード（一致判定に使う値）
    pub this_field: String,
    /// 参照先アプリ側のフィールドコード（このアプリの this_field と一致する値）
    pub match_field: String,
    /// 一覧に表示するフィールドコード
    #[serde(default)]
    pub show_fields: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<i64>,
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
    /// 実行時にコメント（理由）を求める: "required" | "optional"。未設定なら求めない
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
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

/// Webhook secrets are stored encrypted in settings JSON; decrypt for in-memory use.
fn decrypt_app(mut app: AppRow) -> AppResult<AppRow> {
    for h in &mut app.settings.webhooks {
        if !h.secret.is_empty() {
            h.secret = crate::secrets::decrypt_str(&h.secret)?;
        }
    }
    Ok(app)
}

pub fn load_app(conn: &Connection, tid: &str, aid: i64) -> AppResult<AppRow> {
    let app = conn.query_row(
        &format!("SELECT {APP_COLS} FROM apps WHERE tenant_id = ?1 AND id = ?2"),
        rusqlite::params![tid, aid],
        map_app,
    )
    .optional()?
    .ok_or(AppError::NotFound)?;
    decrypt_app(app)
}

pub fn list_apps(conn: &Connection, tid: &str) -> AppResult<Vec<AppRow>> {
    // 一覧表示では webhook シークレットを使わないので復号しない
    // （1つのアプリの復号失敗で一覧全体を落とさない。load_app だけが復号する）
    let mut st = conn.prepare(&format!("SELECT {APP_COLS} FROM apps WHERE tenant_id = ?1 ORDER BY id"))?;
    let rows = st.query_map([tid], map_app)?.collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

fn check_field_common(f: &Field, codes: &mut HashSet<String>) -> Result<(), String> {
    if !is_valid_code(&f.code) {
        return Err(format!(
            "フィールドコード「{}」が不正です（半角英字で始まり、半角英数字と_のみ）",
            f.code
        ));
    }
    if f.code.starts_with("__") {
        return Err(format!("フィールドコード「{}」は予約されています", f.code));
    }
    if !codes.insert(f.code.clone()) {
        return Err(format!("フィールドコード「{}」が重複しています", f.code));
    }
    if f.label.trim().is_empty() || f.label.chars().count() > 128 {
        return Err(format!("「{}」のフィールド名を1〜128文字で入力してください", f.code));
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
    Ok(())
}

fn check_calc(f: &Field, numeric: &HashSet<String>, scope: &str) -> Result<(), String> {
    let src = f.expression.as_deref().unwrap_or("");
    let e = calc::parse(src).map_err(|m| format!("「{}」の計算式: {m}", f.label))?;
    let mut rs = Vec::new();
    calc::refs(&e, &mut rs);
    for r in rs {
        if !numeric.contains(&r) {
            return Err(format!("「{}」の計算式: 「{r}」は、{scope}にある数値・計算フィールドのコードではありません", f.label));
        }
    }
    Ok(())
}

/// フォーム定義の検証
pub fn validate_fields(fields: &[Field]) -> Result<(), String> {
    if fields.len() > 300 {
        return Err("フィールドは300個までです".into());
    }
    let mut codes = HashSet::new();
    // 計算式から参照できるもの（上にある数値・計算フィールド、テーブル列の合計 "table.col"）
    let mut numeric: HashSet<String> = HashSet::new();
    for f in fields {
        check_field_common(f, &mut codes)?;
        if !FIELD_TYPES.contains(&f.ftype.as_str()) {
            return Err(format!("未対応のフィールドタイプです: {}", f.ftype));
        }
        check_field_extras(f)?;
        if f.unique && !matches!(f.ftype.as_str(), "text" | "number" | "date" | "lookup" | "link" | "email" | "phone") {
            return Err(format!("「{}」には重複禁止を設定できません", f.label));
        }
        if f.ftype == "calc" {
            check_calc(f, &numeric, "この項目より上")?;
        }
        if f.ftype == "table" {
            if f.fields.is_empty() || f.fields.len() > 50 {
                return Err(format!("テーブル「{}」には列を1〜50個設定してください", f.label));
            }
            let mut row_numeric: HashSet<String> = HashSet::new();
            for sf in &f.fields {
                check_field_common(sf, &mut codes)?;
                if !TABLE_SUB_TYPES.contains(&sf.ftype.as_str()) {
                    return Err(format!("テーブル「{}」に「{}」型の列は追加できません", f.label, sf.ftype));
                }
                if sf.unique {
                    return Err(format!("テーブルの列「{}」には重複禁止を設定できません", sf.label));
                }
                if sf.ftype == "calc" {
                    check_calc(sf, &row_numeric, "同じ行の左側")?;
                }
                if sf.is_number() {
                    row_numeric.insert(sf.code.clone());
                    numeric.insert(format!("{}.{}", f.code, sf.code));
                }
            }
        } else if !f.fields.is_empty() {
            return Err(format!("「{}」に列定義は設定できません", f.label));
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
        if f.ftype == "related" {
            let r = f.related.as_ref().ok_or_else(|| format!("「{}」の関連レコード設定がありません", f.label))?;
            if r.app_id <= 0 {
                return Err(format!("「{}」の関連レコード: 参照先アプリを選択してください", f.label));
            }
            if !is_valid_code(&r.this_field) || !is_valid_code(&r.match_field) {
                return Err(format!("「{}」の関連レコード: フィールドの指定が不正です", f.label));
            }
        }
        if f.is_number() {
            numeric.insert(f.code.clone());
        }
    }
    // 表示条件が参照する項目が存在するか
    for f in fields {
        if let Some(c) = f.show_if.as_ref().filter(|c| !c.field.is_empty()) {
            let ok = c.field == "$status" || fields.iter().any(|x| x.code == c.field && x.has_value() && x.code != f.code);
            if !ok {
                return Err(format!("「{}」の表示条件の項目が見つかりません", f.label));
            }
        }
    }
    // ルックアップのコピー先が存在するか
    for f in fields {
        if let Some(l) = &f.lookup {
            for c in &l.copies {
                match fields.iter().find(|x| x.code == c.to) {
                    Some(t) if t.has_value() && !matches!(t.ftype.as_str(), "calc" | "lookup" | "table") && t.code != f.code => {}
                    _ => return Err(format!("「{}」のルックアップ: コピー先「{}」が不正です", f.label, c.to)),
                }
            }
        }
    }
    Ok(())
}

fn check_field_extras(f: &Field) -> Result<(), String> {
    if f.access.len() > 50 {
        return Err(format!("「{}」の項目権限は50行までです", f.label));
    }
    for a in &f.access {
        let subject_ok = match a.subject_type.as_str() {
            "everyone" => true,
            "user" | "group" => a.id.as_deref().map(|i| !i.is_empty()).unwrap_or(false),
            _ => false,
        };
        if !subject_ok || !matches!(a.level.as_str(), "edit" | "view" | "none") {
            return Err(format!("「{}」の項目権限の設定が不正です", f.label));
        }
    }
    if f.ftype == "autonumber" {
        if f.prefix.as_deref().map(|p| p.chars().count() > 40).unwrap_or(false) {
            return Err(format!("「{}」の接頭辞は40文字以内にしてください", f.label));
        }
        if f.digits.map(|d| !(1..=12).contains(&d)).unwrap_or(false) {
            return Err(format!("「{}」の桁数は1〜12にしてください", f.label));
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
                // 添付ファイル（id+name）はファイル名、テーブルの行はセルの値
                Value::Object(o) if o.contains_key("id") && o.contains_key("name") => o.get("name").map(value_text).unwrap_or_default(),
                Value::Object(_) => value_text(x),
                other => value_text(other),
            })
            .collect::<Vec<_>>()
            .join("\n"),
        // テーブルの行: 各セルの値をスペース区切りで
        Value::Object(o) => o.values().map(value_text).filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" "),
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
    // 日付の動的な値（$today / $today+3 / $now）は、一覧の絞り込みと同じく実際の値にしてから比べる
    let c = &Condition { value: match c.value.as_str() { Some(s) if s.starts_with("$today") || s == "$now" => crate::routes::records::resolve_dynamic(&c.value, ""), _ => c.value.clone() }, ..c.clone() };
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

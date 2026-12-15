//! レコード管理: CRUD・検索/フィルタ/ソート・一括操作・ワークフロー・コメント・履歴・集計

use std::collections::HashSet;

use axum::{
    extract::{Path, Query, State},
    Json,
};
use rusqlite::{params, params_from_iter, types::Value as Sql, Connection, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Map, Value};

use super::{org::member_ids, views::load_view};
use crate::{
    auth::TenantCtx,
    calc,
    db::{audit, notify},
    error::{bad, forbidden, AppError, AppResult, FieldError},
    model::{
        eval_condition, is_empty_value, load_app, num_value, value_text, ActionDef, AppRow, AssigneeRule, Condition,
        Field,
    },
    perm::{self, Access, Actor, AppPerms, FieldPerms},
    automation, outbox, search,
    util::{is_valid_code, like_pattern, now},
    AppState,
};

// ============================================================
// レコード行
// ============================================================

#[derive(Clone, Debug)]
pub struct RecordRow {
    pub id: i64,
    pub app_id: i64,
    pub data: Map<String, Value>,
    pub status: Option<String>,
    pub assignees: Vec<String>,
    pub created_by: String,
    pub updated_by: String,
    pub created_at: String,
    pub updated_at: String,
    pub revision: i64,
}

impl RecordRow {
    pub fn to_json(&self) -> Value {
        json!({
            "id": self.id, "app_id": self.app_id, "values": self.data, "status": self.status,
            "assignees": self.assignees, "created_by": self.created_by, "updated_by": self.updated_by,
            "created_at": self.created_at, "updated_at": self.updated_at, "revision": self.revision,
        })
    }
}

pub const REC_COLS: &str = "records.id, records.app_id, records.data, records.status, records.assignees, records.created_by, records.updated_by, records.created_at, records.updated_at, records.revision";

pub fn map_rec(r: &rusqlite::Row) -> rusqlite::Result<RecordRow> {
    let data: String = r.get(2)?;
    let asg: String = r.get(4)?;
    Ok(RecordRow {
        id: r.get(0)?,
        app_id: r.get(1)?,
        data: serde_json::from_str(&data).unwrap_or_default(),
        status: r.get(3)?,
        assignees: serde_json::from_str(&asg).unwrap_or_default(),
        created_by: r.get(5)?,
        updated_by: r.get(6)?,
        created_at: r.get(7)?,
        updated_at: r.get(8)?,
        revision: r.get(9)?,
    })
}

pub fn get_record(c: &Connection, tid: &str, aid: i64, rid: i64) -> AppResult<RecordRow> {
    c.query_row(
        &format!("SELECT {REC_COLS} FROM records WHERE records.tenant_id = ?1 AND records.app_id = ?2 AND records.id = ?3"),
        params![tid, aid, rid],
        map_rec,
    )
    .optional()?
    .ok_or(AppError::NotFound)
}

/// アプリ・権限・閲覧範囲を確認したうえでレコードを取得
fn visible_record(
    c: &Connection,
    tid: &str,
    actor: &Actor,
    aid: i64,
    rid: i64,
) -> AppResult<(AppRow, AppPerms, RecordRow)> {
    let app = load_app(c, tid, aid)?;
    let perms = perm::compute(actor, &app);
    if !perms.view {
        return Err(AppError::NotFound);
    }
    let rec = get_record(c, tid, aid, rid)?;
    let access = Access::build(c, tid, actor, &app, &perms)?;
    if !access.can_see(&rec.created_by, &rec.assignees) {
        return Err(AppError::NotFound);
    }
    Ok((app, perms, rec))
}

// ============================================================
// クエリ構築（フィルタ・検索・ソート）
// ============================================================

#[derive(Deserialize, Default, Clone, Debug)]
pub struct ListParams {
    #[serde(default)]
    pub q: Option<String>,
    /// JSON配列: [{"field":"code","op":"eq","value":...}]
    #[serde(default)]
    pub filters: Option<String>,
    #[serde(default)]
    pub sort: Option<String>,
    #[serde(default)]
    pub order: Option<String>,
    #[serde(default)]
    pub limit: Option<i64>,
    #[serde(default)]
    pub offset: Option<i64>,
    #[serde(default)]
    pub view: Option<i64>,
}

pub struct Built {
    pub where_sql: String,
    pub params: Vec<Sql>,
    pub order_sql: String,
    /// 索引表だけで件数を数えられる場合の SQL とパラメータ
    pub fast_count: Option<(String, Vec<Sql>)>,
    /// 索引表から表示対象の ID を直接取れる場合の SQL（末尾に LIMIT ? OFFSET ?）
    pub fast_ids: Option<(String, Vec<Sql>)>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Str,
    Num,
    Arr,
}

/// フィールドコード → SQL式。ユーザー定義コードは is_valid_code 済みなので安全に埋め込める。
pub fn target(app: &AppRow, code: &str) -> AppResult<(String, Kind)> {
    Ok(match code {
        "$id" => ("records.id".into(), Kind::Num),
        "$status" => ("records.status".into(), Kind::Str),
        "$created_by" => ("records.created_by".into(), Kind::Str),
        "$updated_by" => ("records.updated_by".into(), Kind::Str),
        "$created_at" => ("records.created_at".into(), Kind::Str),
        "$updated_at" => ("records.updated_at".into(), Kind::Str),
        "$assignee" => ("records.assignees".into(), Kind::Arr),
        _ => {
            let f = app
                .field(code)
                .filter(|f| f.has_value())
                .ok_or_else(|| bad(format!("フィールド「{code}」が見つかりません")))?;
            if !is_valid_code(code) {
                return Err(bad("フィールドコードが不正です"));
            }
            if f.is_number() {
                (format!("CAST(json_extract(records.data, '$.{code}') AS REAL)"), Kind::Num)
            } else if f.is_array() || f.ftype == "table" {
                (format!("records.data, '$.{code}'"), Kind::Arr)
            } else {
                (format!("json_extract(records.data, '$.{code}')"), Kind::Str)
            }
        }
    })
}

/// 動的な値を実際の値にする: "$today" / "$today-7" / "$today+1"（日付）, "$now"（日時）, "$me"（ログインユーザー）
pub fn resolve_dynamic(v: &Value, me: &str) -> Value {
    let Some(s) = v.as_str() else { return v.clone() };
    if s == "$me" {
        return Value::String(me.into());
    }
    if s == "$now" {
        return Value::String(chrono::Local::now().format("%Y-%m-%dT%H:%M").to_string());
    }
    if let Some(rest) = s.strip_prefix("$today") {
        let offset: i64 = if rest.is_empty() { 0 } else { rest.trim().parse().unwrap_or(0) };
        let d = chrono::Local::now().date_naive() + chrono::Duration::days(offset);
        return Value::String(d.format("%Y-%m-%d").to_string());
    }
    v.clone()
}

fn sqlv(kind: Kind, v: &Value, me: &str) -> AppResult<Sql> {
    let v = &resolve_dynamic(v, me);
    match kind {
        Kind::Num => {
            let n = v
                .as_f64()
                .or_else(|| v.as_str().and_then(|s| s.trim().replace(',', "").parse().ok()))
                .ok_or_else(|| bad("数値の条件が不正です"))?;
            Ok(Sql::Real(n))
        }
        _ => Ok(Sql::Text(value_text(v))),
    }
}

fn in_list(kind: Kind, v: &Value, me: &str, ps: &mut Vec<Sql>) -> AppResult<Option<String>> {
    let arr = v.as_array().cloned().unwrap_or_else(|| vec![v.clone()]);
    if arr.is_empty() {
        return Ok(None);
    }
    let mut q = Vec::new();
    for x in arr.iter().take(200) {
        ps.push(sqlv(kind, x, me)?);
        q.push("?");
    }
    Ok(Some(q.join(",")))
}

pub fn cond_sql(app: &AppRow, tid: &str, c: &Condition, me: &str, ps: &mut Vec<Sql>) -> AppResult<String> {
    let (e, kind) = target(app, &c.field)?;
    let op = c.op.as_str();
    let bad_op = || bad(format!("条件の演算子「{op}」はこのフィールドに使えません"));
    if app.field(&c.field).map(|f| f.ftype == "table").unwrap_or(false) && !matches!(op, "empty" | "not_empty") {
        return Err(bad_op());
    }
    // チェックボックス・ユーザー選択・作業者は record_multi（値ごとの索引表）で引く
    let multi = c.field == "$assignee" || app.field(&c.field).map(|f| f.ftype == "checkbox" || f.ftype == "user").unwrap_or(false);
    if kind == Kind::Arr && multi && matches!(op, "eq" | "ne" | "contains" | "not_contains" | "in" | "not_in") {
        let code = &c.field; // is_valid_code 済み または "$assignee"
        ps.push(Sql::Text(tid.into()));
        let cmp = match op {
            "eq" | "ne" => {
                ps.push(sqlv(kind, &c.value, me)?);
                "value = ?".to_string()
            }
            "contains" | "not_contains" => {
                ps.push(Sql::Text(like_pattern(&value_text(&c.value))));
                "value LIKE ? ESCAPE '\\'".to_string()
            }
            _ => match in_list(kind, &c.value, me, ps)? {
                Some(q) => format!("value IN ({q})"),
                None => "0".into(),
            },
        };
        let neg = matches!(op, "ne" | "not_contains" | "not_in");
        return Ok(format!(
            "records.id {}IN (SELECT record_id FROM record_multi WHERE tenant_id = ? AND app_id = {} AND code = '{code}' AND {cmp})",
            if neg { "NOT " } else { "" },
            app.id
        ));
    }
    Ok(match kind {
        Kind::Arr => match op {
            "empty" => format!("NOT EXISTS (SELECT 1 FROM json_each({e}))"),
            "not_empty" => format!("EXISTS (SELECT 1 FROM json_each({e}))"),
            "eq" | "ne" | "contains" | "not_contains" | "in" | "not_in" => {
                let cmp = match op {
                    "eq" | "ne" => {
                        ps.push(sqlv(kind, &c.value, me)?);
                        "value = ?".to_string()
                    }
                    "contains" | "not_contains" => {
                        ps.push(Sql::Text(like_pattern(&value_text(&c.value))));
                        "value LIKE ? ESCAPE '\\'".to_string()
                    }
                    _ => match in_list(kind, &c.value, me, ps)? {
                        Some(q) => format!("value IN ({q})"),
                        None => "0".into(),
                    },
                };
                let neg = matches!(op, "ne" | "not_contains" | "not_in");
                format!("{}EXISTS (SELECT 1 FROM json_each({e}) WHERE {cmp})", if neg { "NOT " } else { "" })
            }
            _ => return Err(bad_op()),
        },
        _ => match op {
            "eq" => {
                ps.push(sqlv(kind, &c.value, me)?);
                format!("{e} = ?")
            }
            "ne" => {
                ps.push(sqlv(kind, &c.value, me)?);
                format!("({e} IS NULL OR {e} <> ?)")
            }
            "gt" | "gte" | "lt" | "lte" => {
                let sym = match op {
                    "gt" => ">",
                    "gte" => ">=",
                    "lt" => "<",
                    _ => "<=",
                };
                ps.push(sqlv(kind, &c.value, me)?);
                format!("{e} {sym} ?")
            }
            "contains" => {
                ps.push(Sql::Text(like_pattern(&value_text(&c.value))));
                format!("{e} LIKE ? ESCAPE '\\'")
            }
            "not_contains" => {
                ps.push(Sql::Text(like_pattern(&value_text(&c.value))));
                format!("({e} IS NULL OR {e} NOT LIKE ? ESCAPE '\\')")
            }
            "in" => match in_list(kind, &c.value, me, ps)? {
                Some(q) => format!("{e} IN ({q})"),
                None => "0".into(),
            },
            "not_in" => match in_list(kind, &c.value, me, ps)? {
                Some(q) => format!("({e} IS NULL OR {e} NOT IN ({q}))"),
                None => "1".into(),
            },
            "empty" => {
                if kind == Kind::Num {
                    format!("{e} IS NULL")
                } else {
                    format!("({e} IS NULL OR {e} = '')")
                }
            }
            "not_empty" => {
                if kind == Kind::Num {
                    format!("{e} IS NOT NULL")
                } else {
                    format!("({e} IS NOT NULL AND {e} <> '')")
                }
            }
            _ => return Err(bad_op()),
        },
    })
}

pub fn build_query(
    c: &Connection,
    tid: &str,
    app: &AppRow,
    actor: &Actor,
    perms: &AppPerms,
    p: &ListParams,
) -> AppResult<Built> {
    let mut params: Vec<Sql> = vec![Sql::Text(tid.into())];
    // app_id はリテラルで埋め込む（i64）。アプリ単位の部分インデックスをプランナーに使わせるため
    let mut wh = vec!["records.tenant_id = ?".to_string(), format!("records.app_id = {}", app.id)];
    let access = Access::build(c, tid, actor, app, perms)?;
    wh.push(access.sql(&mut params));
    // 項目単位の権限: 利用者が指定する絞り込み・並び替え・検索は、見せてよい項目だけを対象にする
    // （見えない項目で絞り込めると、値を推測できてしまうため）。共有ビューの条件は作成者が決めたものなので全項目で評価する
    let fp = FieldPerms::compute(actor, app, perms);
    let vapp = fp.visible_app(app);

    let mut conds: Vec<Condition> = Vec::new();
    let mut sort: Option<(String, String)> = None;
    let mut sort_from_shared_view = false;
    let mut view_conds: Vec<Condition> = Vec::new();
    if let Some(vid) = p.view {
        let v = load_view(c, tid, app.id, vid, &actor.uid)?;
        let shared = v.shared;
        view_conds = v.config.filters.clone();
        for cnd in v.config.filters.iter().filter(|c| !c.field.is_empty()) {
            wh.push(cond_sql(if shared { app } else { &vapp }, tid, cnd, &actor.uid, &mut params)?);
        }
        if let Some(s) = v.config.sort.filter(|s| !s.field.is_empty()) {
            sort = Some((s.field, s.dir));
            sort_from_shared_view = shared;
        }
    }
    if let Some(f) = p.filters.as_deref().filter(|s| !s.trim().is_empty()) {
        let extra: Vec<Condition> = serde_json::from_str(f).map_err(|_| bad("filters の形式が不正です"))?;
        conds.extend(extra);
    }
    if conds.len() > 50 {
        return Err(bad("条件が多すぎます"));
    }
    for cnd in conds.iter().filter(|c| !c.field.is_empty()) {
        wh.push(cond_sql(&vapp, tid, cnd, &actor.uid, &mut params)?);
    }
    // 見えない項目があるときは、全文索引で候補を絞ったうえで、見える項目のどれかに語が含まれることを確かめる
    let visible_text: Option<String> = (!fp.hidden.is_empty()).then(|| {
        let cols: Vec<String> = vapp
            .fields
            .iter()
            .filter(|f| f.has_value() && f.ftype != "user" && is_valid_code(&f.code))
            .map(|f| format!("SELECT lower(CAST(json_extract(records.data, '$.{}') AS TEXT)) AS t", f.code))
            .collect();
        if cols.is_empty() { "SELECT NULL AS t".to_string() } else { cols.join(" UNION ALL ") }
    });
    if let Some(q) = &p.q {
        for term in q.split_whitespace().take(10) {
            let t = term.to_lowercase();
            if let Some(vt) = &visible_text {
                wh.push(format!("EXISTS (SELECT 1 FROM ({vt}) WHERE t LIKE ? ESCAPE '\\')"));
                params.push(Sql::Text(like_pattern(&t)));
            }
            // FTS5 trigram は ESCAPE 付きの LIKE を索引化できないため、特殊文字を含む語だけ ESCAPE を使う
            if t.contains(['%', '_', '\\']) {
                wh.push("records.id IN (SELECT rowid FROM records_fts WHERE body LIKE ? ESCAPE '\\')".into());
                params.push(Sql::Text(like_pattern(&t)));
            } else {
                wh.push("records.id IN (SELECT rowid FROM records_fts WHERE body LIKE ?)".into());
                params.push(Sql::Text(format!("%{t}%")));
            }
        }
    }
    if let Some(s) = p.sort.as_deref().filter(|s| !s.is_empty()) {
        sort = Some((s.to_string(), p.order.clone().unwrap_or_else(|| "desc".into())));
    }
    let order_sql = match sort {
        Some((f, d)) => {
            let (e, k) = target(if sort_from_shared_view && p.sort.as_deref().map(|s| s.is_empty()).unwrap_or(true) { app } else { &vapp }, &f)?;
            if k == Kind::Arr {
                return Err(bad("このフィールドでは並び替えできません"));
            }
            let dir = if d.eq_ignore_ascii_case("asc") { "ASC" } else { "DESC" };
            format!("{e} {dir}, records.id DESC")
        }
        None => "records.id DESC".into(),
    };
    // 件数の高速化: 条件が「複数値フィールド（チェックボックス・ユーザー・作業者）= 値」の1つだけで、
    // 閲覧範囲の制限も検索語もなければ、索引表 record_multi だけで数えられる（本体の行を1件ずつ確かめない）
    let active: Vec<&Condition> = view_conds.iter().chain(conds.iter()).filter(|c| !c.field.is_empty()).collect();
    let default_order = order_sql == "records.id DESC";
    let fast_count = match (&access, active.as_slice(), &p.q) {
        (Access::All, [c], None) if c.op == "eq" && is_multi_field(app, &c.field) => Some((
            format!(
                "SELECT COUNT(DISTINCT record_id) FROM record_multi WHERE tenant_id = ? AND app_id = {} AND code = '{}' AND value = ?",
                app.id, c.field
            ),
            vec![Sql::Text(tid.into()), sqlv(Kind::Arr, &c.value, &actor.uid)?],
        )),
        _ => None,
    };
    // 既定の並び（新しい順）なら、表示する ID も索引表から降順に取れる（LIMIT/OFFSET は呼び出し側で付ける）
    let fast_ids = fast_count.as_ref().filter(|_| default_order).map(|(sql, ps)| {
        (sql.replace("COUNT(DISTINCT record_id)", "DISTINCT record_id") + " ORDER BY record_id DESC LIMIT ? OFFSET ?", ps.clone())
    });
    Ok(Built { where_sql: wh.join(" AND "), params, order_sql, fast_count, fast_ids })
}

/// record_multi に展開されるフィールドか（コードは is_valid_code 済み、または "$assignee"）
fn is_multi_field(app: &AppRow, code: &str) -> bool {
    code == "$assignee" || app.field(code).map(|f| f.ftype == "checkbox" || f.ftype == "user").unwrap_or(false)
}

// ============================================================
// 値の正規化・検証
// ============================================================

pub struct SaveCtx {
    pub tid: String,
    pub actor: Actor,
    pub members: HashSet<String>,
    /// 自動化からの変更なら自動化名（自動化の連鎖を起こさない）
    pub via: Option<String>,
}

fn as_str(v: Value) -> Result<String, String> {
    match v {
        Value::Null => Ok(String::new()),
        Value::String(s) => Ok(s.trim().to_string()),
        Value::Number(n) => Ok(n.to_string()),
        _ => Err("値の形式が不正です".into()),
    }
}

fn str_array(v: Value) -> Result<Vec<String>, String> {
    match v {
        Value::Null => Ok(vec![]),
        Value::String(s) if s.trim().is_empty() => Ok(vec![]),
        Value::String(s) => Ok(s.split('\n').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()),
        Value::Array(a) => a
            .into_iter()
            .map(|x| match x {
                Value::String(s) => Ok(s),
                Value::Number(n) => Ok(n.to_string()),
                Value::Object(o) => o.get("id").and_then(|i| i.as_str()).map(String::from).ok_or_else(|| "値の形式が不正です".into()),
                _ => Err("値の形式が不正です".into()),
            })
            .collect(),
        _ => Err("値の形式が不正です".into()),
    }
}

pub fn normalize_one(f: &Field, raw: Option<&Value>) -> Result<Value, String> {
    let raw = raw.cloned().unwrap_or(Value::Null);
    match f.ftype.as_str() {
        "text" | "textarea" | "lookup" => {
            let s = match raw {
                Value::Null => String::new(),
                Value::String(s) => s,
                Value::Number(n) => n.to_string(),
                Value::Bool(b) => b.to_string(),
                _ => return Err("文字列を入力してください".into()),
            };
            let (s, max) = if f.ftype == "textarea" {
                (s, 100_000)
            } else {
                (s.replace(['\r', '\n'], " ").trim().to_string(), 1_000)
            };
            if s.chars().count() > max {
                return Err(format!("{max}文字以内で入力してください"));
            }
            Ok(Value::String(s))
        }
        "number" => match raw {
            Value::Null => Ok(Value::Null),
            Value::Number(n) => n.as_f64().map(num_value).ok_or_else(|| "数値が不正です".into()),
            Value::String(s) => {
                let t = s.trim().replace(',', "");
                if t.is_empty() {
                    Ok(Value::Null)
                } else {
                    t.parse::<f64>()
                        .ok()
                        .filter(|x| x.is_finite())
                        .map(num_value)
                        .ok_or_else(|| "数値を入力してください".into())
                }
            }
            _ => Err("数値を入力してください".into()),
        },
        "date" => {
            let s = as_str(raw)?;
            if s.is_empty() {
                return Ok(Value::String(s));
            }
            ["%Y-%m-%d", "%Y/%m/%d"]
                .iter()
                .find_map(|fmt| chrono::NaiveDate::parse_from_str(&s, fmt).ok())
                .map(|d| Value::String(d.format("%Y-%m-%d").to_string()))
                .ok_or_else(|| "日付は YYYY-MM-DD 形式で入力してください".into())
        }
        "datetime" => {
            let s = as_str(raw)?;
            if s.is_empty() {
                return Ok(Value::String(s));
            }
            let parsed = chrono::DateTime::parse_from_rfc3339(&s).map(|d| d.naive_local()).ok().or_else(|| {
                ["%Y-%m-%dT%H:%M", "%Y-%m-%dT%H:%M:%S", "%Y-%m-%d %H:%M", "%Y-%m-%d %H:%M:%S", "%Y/%m/%d %H:%M"]
                    .iter()
                    .find_map(|fmt| chrono::NaiveDateTime::parse_from_str(&s, fmt).ok())
            });
            parsed
                .map(|d| Value::String(d.format("%Y-%m-%dT%H:%M").to_string()))
                .ok_or_else(|| "日時は YYYY-MM-DD HH:MM 形式で入力してください".into())
        }
        "link" | "email" | "phone" | "autonumber" => {
            let s = match raw {
                Value::Null => String::new(),
                Value::String(s) => s.trim().to_string(),
                Value::Number(n) => n.to_string(),
                _ => return Err("文字列を入力してください".into()),
            };
            if s.chars().count() > 1_000 {
                return Err("1000文字以内で入力してください".into());
            }
            if s.is_empty() {
                return Ok(Value::String(s));
            }
            let ok = match f.ftype.as_str() {
                "link" => (s.starts_with("https://") || s.starts_with("http://")) && !s.contains(char::is_whitespace),
                "email" => {
                    let mut it = s.splitn(2, '@');
                    let (a, b) = (it.next().unwrap_or(""), it.next().unwrap_or(""));
                    !a.is_empty() && b.contains('.') && !b.starts_with('.') && !b.ends_with('.') && !s.contains(char::is_whitespace) && !b.contains('@')
                }
                "phone" => s.chars().all(|c| c.is_ascii_digit() || "+-() ".contains(c)) && s.chars().any(|c| c.is_ascii_digit()),
                _ => true,
            };
            if !ok {
                return Err(match f.ftype.as_str() {
                    "link" => "http:// または https:// から始まる URL を入力してください",
                    "email" => "メールアドレスの形式が正しくありません",
                    _ => "電話番号は数字と + - ( ) で入力してください",
                }
                .into());
            }
            Ok(Value::String(s))
        }
        "radio" | "dropdown" => {
            let s = as_str(raw)?;
            if !s.is_empty() && !f.options.contains(&s) {
                return Err(format!("「{s}」は選択肢にありません"));
            }
            Ok(Value::String(s))
        }
        "checkbox" => {
            let mut seen = HashSet::new();
            let mut out = Vec::new();
            for s in str_array(raw)? {
                if !f.options.contains(&s) {
                    return Err(format!("「{s}」は選択肢にありません"));
                }
                if seen.insert(s.clone()) {
                    out.push(Value::String(s));
                }
            }
            Ok(Value::Array(out))
        }
        "user" | "file" => {
            let mut seen = HashSet::new();
            let ids: Vec<Value> =
                str_array(raw)?.into_iter().filter(|s| seen.insert(s.clone())).map(Value::String).collect();
            if ids.len() > 50 {
                return Err("指定できるのは50件までです".into());
            }
            Ok(Value::Array(ids))
        }
        _ => Ok(Value::Null),
    }
}

/// 計算式の参照を数値にする。`table.col` はその列の全行合計
fn number_of(values: &Map<String, Value>, code: &str) -> f64 {
    match code.split_once('.') {
        Some((t, col)) => values
            .get(t)
            .and_then(|v| v.as_array())
            .map(|rows| rows.iter().filter_map(|r| r.get(col).and_then(|x| x.as_f64())).sum())
            .unwrap_or(0.0),
        None => values.get(code).and_then(|v| v.as_f64()).unwrap_or(0.0),
    }
}

/// テーブル（明細）の値を検証・正規化する。行は列コード→値のオブジェクト
fn normalize_table(f: &Field, raw: &Value, members: &HashSet<String>) -> Result<Value, String> {
    let rows = match raw {
        Value::Null => return Ok(Value::Array(vec![])),
        Value::Array(a) => a,
        Value::String(s) if s.trim().is_empty() => return Ok(Value::Array(vec![])),
        // CSV 取込では JSON 文字列で受け取る
        Value::String(s) => return normalize_table(f, &serde_json::from_str(s).map_err(|_| "テーブルの値は JSON 配列で指定してください".to_string())?, members),
        _ => return Err("テーブルの値は行の配列で指定してください".into()),
    };
    if rows.len() > crate::model::MAX_TABLE_ROWS {
        return Err(format!("テーブルは{}行までです", crate::model::MAX_TABLE_ROWS));
    }
    let mut out = Vec::with_capacity(rows.len());
    for (i, row) in rows.iter().enumerate() {
        let n = i + 1;
        let obj = row.as_object().ok_or_else(|| format!("{n}行目の形式が不正です"))?;
        // 何も入力されていない行は保存しない（必須チェックの対象外）
        if f.fields.iter().filter(|sf| sf.ftype != "calc").all(|sf| obj.get(&sf.code).map(is_empty_value).unwrap_or(true)) {
            continue;
        }
        let mut r = Map::new();
        for sf in f.fields.iter().filter(|sf| sf.ftype != "calc") {
            let v = normalize_one(sf, obj.get(&sf.code)).map_err(|m| format!("{n}行目「{}」: {m}", sf.label))?;
            if sf.required && is_empty_value(&v) {
                return Err(format!("{n}行目「{}」: 必須項目です", sf.label));
            }
            if sf.ftype == "user" {
                if let Value::Array(a) = &v {
                    if a.iter().any(|u| !members.contains(u.as_str().unwrap_or(""))) {
                        return Err(format!("{n}行目「{}」: 組織のメンバーではないユーザーが含まれています", sf.label));
                    }
                }
            }
            r.insert(sf.code.clone(), v);
        }
        // 行内の計算
        for sf in f.fields.iter().filter(|sf| sf.ftype == "calc") {
            let v = sf
                .expression
                .as_deref()
                .and_then(|src| calc::parse(src).ok())
                .and_then(|e| calc::eval(&e, &|code: &str| r.get(code).and_then(|v| v.as_f64()).unwrap_or(0.0)))
                .map(|x| match sf.decimals {
                    Some(d) => calc::round_to(x, d.min(10) as i32),
                    None => x,
                })
                .map(num_value)
                .unwrap_or(Value::Null);
            r.insert(sf.code.clone(), v);
        }
        out.push(Value::Object(r));
    }
    Ok(Value::Array(out))
}

fn json_to_sql(v: &Value) -> Sql {
    match v {
        Value::Number(n) => n.as_i64().map(Sql::Integer).unwrap_or_else(|| Sql::Real(n.as_f64().unwrap_or(0.0))),
        other => Sql::Text(value_text(other)),
    }
}

/// 入力値を検証・正規化し、ルックアップ・計算フィールドを解決した値マップを返す
pub fn prepare_values(
    c: &Connection,
    sc: &SaveCtx,
    app: &AppRow,
    input: &Map<String, Value>,
    existing: Option<&RecordRow>,
) -> AppResult<Map<String, Value>> {
    let mut out = Map::new();
    let mut errs: Vec<FieldError> = Vec::new();
    let has_err = |errs: &Vec<FieldError>, code: &str| errs.iter().any(|e| e.field == code);

    // 項目単位の権限: 編集できない項目への入力は受け取らない（既存の値・初期値のまま）
    let fp = FieldPerms::compute(&sc.actor, app, &perm::compute(&sc.actor, app));
    let filtered: Map<String, Value>;
    let input = if fp.is_empty() {
        input
    } else {
        filtered = input
            .iter()
            .filter(|(k, _)| !fp.hidden.contains(*k) && !fp.readonly.contains(*k))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        &filtered
    };

    for f in app.fields.iter().filter(|f| f.has_value() && !f.is_computed()) {
        if f.ftype == "table" {
            let raw = match input.get(&f.code) {
                Some(v) => v.clone(),
                None => existing.and_then(|r| r.data.get(&f.code).cloned()).unwrap_or(Value::Array(vec![])),
            };
            match normalize_table(f, &raw, &sc.members) {
                Ok(v) => {
                    out.insert(f.code.clone(), v);
                }
                Err(m) => errs.push(FieldError::new(&f.code, m)),
            }
            continue;
        }
        let raw = match input.get(&f.code) {
            Some(v) => Some(v.clone()),
            None => match existing {
                Some(r) => r.data.get(&f.code).cloned(),
                None => f.default.as_ref().map(|d| resolve_dynamic(d, &sc.actor.uid)),
            },
        };
        match normalize_one(f, raw.as_ref()) {
            Ok(v) => {
                out.insert(f.code.clone(), v);
            }
            Err(m) => errs.push(FieldError::new(&f.code, m)),
        }
    }

    // ユーザー選択: 組織メンバーのみ
    for f in app.fields.iter().filter(|f| f.ftype == "user") {
        if let Some(Value::Array(a)) = out.get(&f.code) {
            if a.iter().any(|u| !sc.members.contains(u.as_str().unwrap_or(""))) {
                errs.push(FieldError::new(&f.code, "組織のメンバーではないユーザーが含まれています"));
            }
        }
    }

    // ファイル: このアプリにアップロード済みのファイルのみ（メタ情報はサーバー側の値を使う）
    for f in app.fields.iter().filter(|f| f.ftype == "file") {
        let Some(Value::Array(ids)) = out.get(&f.code).cloned() else { continue };
        let mut objs = Vec::new();
        for id in ids {
            let id = id.as_str().unwrap_or("").to_string();
            let row = c
                .query_row(
                    "SELECT id, name, size, mime FROM files WHERE tenant_id = ?1 AND app_id = ?2 AND id = ?3",
                    params![sc.tid, app.id, id],
                    |r| {
                        Ok(json!({"id": r.get::<_, String>(0)?, "name": r.get::<_, String>(1)?, "size": r.get::<_, i64>(2)?, "mime": r.get::<_, String>(3)?}))
                    },
                )
                .optional()?;
            match row {
                Some(o) => objs.push(o),
                None => {
                    errs.push(FieldError::new(&f.code, "添付ファイルが見つかりません"));
                    break;
                }
            }
        }
        out.insert(f.code.clone(), Value::Array(objs));
    }

    // ルックアップ: 参照先アプリからキーで1件取得し、値をコピー
    for f in app.fields.iter().filter(|f| f.ftype == "lookup") {
        let Some(l) = &f.lookup else { continue };
        if has_err(&errs, &f.code) {
            continue;
        }
        let key = out.get(&f.code).map(value_text).unwrap_or_default();
        let copy_targets: Vec<&Field> =
            l.copies.iter().filter_map(|cp| app.field(&cp.to)).filter(|t| t.ftype != "file").collect();
        if key.is_empty() {
            for t in &copy_targets {
                out.insert(t.code.clone(), normalize_one(t, None).unwrap_or(Value::Null));
            }
            continue;
        }
        let src = if l.app_id == app.id { app.clone() } else { load_app(c, &sc.tid, l.app_id)? };
        if !perm::compute(&sc.actor, &src).view {
            errs.push(FieldError::new(&f.code, "参照先アプリの閲覧権限がありません"));
            continue;
        }
        let Some(kf) = src.field(&l.key_field) else {
            errs.push(FieldError::new(&f.code, "参照先のキーフィールドが存在しません"));
            continue;
        };
        // 参照先で見せていない項目の値はコピーさせない
        let src_fp = FieldPerms::compute(&sc.actor, &src, &perm::compute(&sc.actor, &src));
        if src_fp.hidden.contains(&l.key_field) || l.copies.iter().any(|cp| src_fp.hidden.contains(&cp.from)) {
            errs.push(FieldError::new(&f.code, "参照先アプリに閲覧権限のない項目があります"));
            continue;
        }
        let (expr, val) = if kf.is_number() {
            match key.parse::<f64>() {
                Ok(n) => (format!("CAST(json_extract(records.data, '$.{}') AS REAL)", kf.code), Sql::Real(n)),
                Err(_) => {
                    errs.push(FieldError::new(&f.code, "参照先のキーは数値です"));
                    continue;
                }
            }
        } else {
            (format!("json_extract(records.data, '$.{}')", kf.code), Sql::Text(key.clone()))
        };
        // 参照先アプリのレコード閲覧範囲も適用する（見えないレコードの値はコピーさせない）
        let src_perms = perm::compute(&sc.actor, &src);
        let src_access = Access::build(c, &sc.tid, &sc.actor, &src, &src_perms)?;
        let mut lp: Vec<Sql> = vec![Sql::Text(sc.tid.clone()), val];
        let acc = src_access.sql(&mut lp);
        let src_data: Option<String> = c
            .query_row(
                &format!(
                    "SELECT records.data FROM records WHERE records.tenant_id = ? AND records.app_id = {} AND {expr} = ? AND {acc} ORDER BY records.id LIMIT 1",
                    src.id
                ),
                params_from_iter(lp.iter()),
                |r| r.get(0),
            )
            .optional()?;
        let Some(src_data) = src_data else {
            errs.push(FieldError::new(&f.code, format!("「{key}」に一致するレコードが参照先にありません")));
            continue;
        };
        let src_map: Map<String, Value> = serde_json::from_str(&src_data).unwrap_or_default();
        for cp in &l.copies {
            let Some(t) = app.field(&cp.to).filter(|t| t.ftype != "file") else { continue };
            let v = normalize_one(t, src_map.get(&cp.from)).unwrap_or(Value::Null);
            out.insert(t.code.clone(), v);
        }
    }

    // 自動採番: 登録時に採番し、以後は変えない（採番前からあるレコードは次の保存時に採番）
    for f in app.fields.iter().filter(|f| f.ftype == "autonumber") {
        let current = existing.and_then(|r| r.data.get(&f.code)).filter(|v| !is_empty_value(v)).cloned();
        let v = match current {
            Some(v) => v,
            None => Value::String(next_autonumber(c, &sc.tid, app.id, f)?),
        };
        out.insert(f.code.clone(), v);
    }

    // 計算フィールド（定義順に評価。前の計算結果も参照可能）
    for f in app.fields.iter().filter(|f| f.ftype == "calc") {
        let v = f
            .expression
            .as_deref()
            .and_then(|src| calc::parse(src).ok())
            .and_then(|e| calc::eval(&e, &|code: &str| number_of(&out, code)))
            .map(|n| match f.decimals {
                Some(d) => calc::round_to(n, d.min(10) as i32),
                None => n,
            })
            .map(num_value)
            .unwrap_or(Value::Null);
        out.insert(f.code.clone(), v);
    }

    // 必須（表示条件を満たさず隠れている項目は対象外）
    let status = existing.and_then(|r| r.status.as_deref());
    for f in app
        .fields
        .iter()
        .filter(|f| f.has_value() && f.required && !f.is_computed())
        .filter(|f| f.show_if.as_ref().map(|c| eval_condition(app, &out, status, c)).unwrap_or(true))
    {
        if !has_err(&errs, &f.code) && out.get(&f.code).map(is_empty_value).unwrap_or(true) {
            errs.push(FieldError::new(&f.code, "必須項目です"));
        }
    }

    // 重複禁止
    for f in app.fields.iter().filter(|f| f.unique) {
        let Some(v) = out.get(&f.code) else { continue };
        if is_empty_value(v) || has_err(&errs, &f.code) {
            continue;
        }
        let dup: Option<i64> = c
            .query_row(
                &format!(
                    "SELECT id FROM records WHERE tenant_id = ?1 AND app_id = ?2 AND json_extract(data, '$.{}') = ?3 AND id <> ?4 LIMIT 1",
                    f.code
                ),
                params![sc.tid, app.id, json_to_sql(v), existing.map(|r| r.id).unwrap_or(-1)],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(d) = dup {
            errs.push(FieldError::new(&f.code, format!("レコード #{d} と値が重複しています")));
        }
    }

    if !errs.is_empty() {
        return Err(AppError::Validation(errs));
    }
    Ok(out)
}

/// 自動採番の次の値（呼び出し側のトランザクション内で数える。保存に失敗すれば番号も戻る）
fn next_autonumber(c: &Connection, tid: &str, aid: i64, f: &Field) -> AppResult<String> {
    let today = chrono::Local::now().date_naive();
    let prefix = f
        .prefix
        .as_deref()
        .unwrap_or("")
        .replace("{YYYY}", &today.format("%Y").to_string())
        .replace("{YY}", &today.format("%y").to_string())
        .replace("{MM}", &today.format("%m").to_string())
        .replace("{DD}", &today.format("%d").to_string());
    let n: i64 = c.query_row(
        "INSERT INTO autonumbers (tenant_id, app_id, code, prefix, value) VALUES (?1, ?2, ?3, ?4, 1)
         ON CONFLICT (tenant_id, app_id, code, prefix) DO UPDATE SET value = value + 1 RETURNING value",
        params![tid, aid, f.code, prefix],
        |r| r.get(0),
    )?;
    let digits = f.digits.unwrap_or(5).clamp(1, 12) as usize;
    Ok(format!("{prefix}{n:0digits$}"))
}

fn search_text(app: &AppRow, values: &Map<String, Value>) -> String {
    let mut parts = Vec::new();
    for f in app.fields.iter().filter(|f| f.has_value() && f.ftype != "user") {
        if let Some(v) = values.get(&f.code) {
            let t = value_text(v);
            if !t.is_empty() {
                parts.push(t);
            }
        }
    }
    let s = parts.join(" ").to_lowercase();
    s.chars().take(200_000).collect()
}

fn add_history(c: &Connection, tid: &str, aid: i64, rid: i64, uid: &str, action: &str, detail: Value) -> AppResult<()> {
    c.execute(
        "INSERT INTO record_history (tenant_id, app_id, record_id, user_id, action, detail, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![tid, aid, rid, uid, action, detail.to_string(), now()],
    )?;
    Ok(())
}

fn compute_assignees(
    c: &Connection,
    tid: &str,
    rule: &AssigneeRule,
    values: &Map<String, Value>,
    creator: &str,
) -> AppResult<Vec<String>> {
    Ok(match rule.kind.as_str() {
        "creator" => vec![creator.to_string()],
        "user" => rule.value.clone().into_iter().collect(),
        "group" => {
            let mut s = c.prepare("SELECT user_id FROM group_members WHERE tenant_id = ?1 AND group_id = ?2")?;
            let rows = s
                .query_map(params![tid, rule.value.clone().unwrap_or_default()], |r| r.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            rows
        }
        "field" => values
            .get(rule.value.as_deref().unwrap_or(""))
            .and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
            .unwrap_or_default(),
        _ => vec![],
    })
}

fn record_link(app: &AppRow, rid: i64) -> Value {
    json!({"app_id": app.id, "record_id": rid})
}

pub fn insert_record(c: &Connection, sc: &SaveCtx, app: &AppRow, values: Map<String, Value>) -> AppResult<RecordRow> {
    let wf = &app.settings.workflow;
    let (status, assignees) = if wf.active() {
        let s = &wf.statuses[0];
        (Some(s.name.clone()), compute_assignees(c, &sc.tid, &s.assignee, &values, &sc.actor.uid)?)
    } else {
        (None, vec![])
    };
    let ts = now();
    c.execute(
        "INSERT INTO records (tenant_id, app_id, data, search_text, status, assignees, created_by, updated_by, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7, ?8, ?8)",
        params![
            sc.tid,
            app.id,
            serde_json::to_string(&values)?,
            "",
            status,
            serde_json::to_string(&assignees)?,
            sc.actor.uid,
            ts
        ],
    )?;
    let id = c.last_insert_rowid();
    search::fts_upsert(c, id, &search_text(app, &values))?;
    search::multi_sync(c, &sc.tid, app, id, &values, &assignees)?;
    link_files(c, &sc.tid, app, id, &values)?;
    add_history(c, &sc.tid, app.id, id, &sc.actor.uid, "create", json!({}))?;
    if !assignees.is_empty() {
        notify(
            c,
            &sc.tid,
            &assignees,
            &sc.actor.uid,
            "assigned",
            &format!("{} #{id} の作業者になりました", app.name),
            status.as_deref().unwrap_or(""),
            record_link(app, id),
        )?;
    }
    let rec = RecordRow {
        id,
        app_id: app.id,
        data: values,
        status,
        assignees,
        created_by: sc.actor.uid.clone(),
        updated_by: sc.actor.uid.clone(),
        created_at: ts.clone(),
        updated_at: ts,
        revision: 1,
    };
    outbox::webhook_event(c, &sc.tid, app, "record.created", &rec.to_json())?;
    automation::record_event(c, &sc.tid, app, "record.created", rec.id, &json!({}), sc.via.is_some())?;
    Ok(rec)
}

/// 変更があれば更新して履歴を残す。変更がなければ None
pub fn update_record(
    c: &Connection,
    sc: &SaveCtx,
    app: &AppRow,
    old: &RecordRow,
    values: Map<String, Value>,
) -> AppResult<Option<RecordRow>> {
    let mut changes = Map::new();
    for f in app.fields.iter().filter(|f| f.has_value()) {
        let a = old.data.get(&f.code).cloned().unwrap_or(Value::Null);
        let b = values.get(&f.code).cloned().unwrap_or(Value::Null);
        if a != b && !(is_empty_value(&a) && is_empty_value(&b)) {
            changes.insert(f.code.clone(), json!({"from": a, "to": b}));
        }
    }
    if changes.is_empty() {
        return Ok(None);
    }
    let ts = now();
    c.execute(
        "UPDATE records SET data = ?1, updated_by = ?2, updated_at = ?3, revision = revision + 1 WHERE tenant_id = ?4 AND app_id = ?5 AND id = ?6",
        params![serde_json::to_string(&values)?, sc.actor.uid, ts, sc.tid, app.id, old.id],
    )?;
    search::fts_upsert(c, old.id, &search_text(app, &values))?;
    search::multi_sync(c, &sc.tid, app, old.id, &values, &old.assignees)?;
    link_files(c, &sc.tid, app, old.id, &values)?;
    add_history(c, &sc.tid, app.id, old.id, &sc.actor.uid, "update", json!({"changes": changes, "via": sc.via}))?;
    let mut r = old.clone();
    r.data = values;
    r.updated_by = sc.actor.uid.clone();
    r.updated_at = ts;
    r.revision += 1;
    outbox::webhook_event(c, &sc.tid, app, "record.updated", &json!({"record": r.to_json(), "changes": changes}))?;
    automation::record_event(c, &sc.tid, app, "record.updated", r.id, &json!({"changes": changes}), sc.via.is_some())?;
    Ok(Some(r))
}

/// 添付ファイルを所属レコードに紐付ける（ダウンロード時のレコード単位の権限確認に使う）
fn link_files(c: &Connection, tid: &str, app: &AppRow, rid: i64, values: &Map<String, Value>) -> AppResult<()> {
    let ids: Vec<String> = app
        .fields
        .iter()
        .filter(|f| f.ftype == "file")
        .filter_map(|f| values.get(&f.code).and_then(|v| v.as_array()))
        .flatten()
        .filter_map(|o| o.get("id").and_then(|i| i.as_str()).map(String::from))
        .collect();
    if !ids.is_empty() {
        c.execute(
            "UPDATE files SET record_id = ?1 WHERE tenant_id = ?2 AND app_id = ?3 AND id IN (SELECT value FROM json_each(?4))",
            params![rid, tid, app.id, serde_json::to_string(&ids)?],
        )?;
    }
    Ok(())
}

fn file_ids_of(app: &AppRow, rec: &RecordRow) -> Vec<String> {
    app.fields
        .iter()
        .filter(|f| f.ftype == "file")
        .filter_map(|f| rec.data.get(&f.code).and_then(|v| v.as_array()).cloned())
        .flatten()
        .filter_map(|o| o.get("id").and_then(|i| i.as_str()).map(String::from))
        .collect()
}

fn delete_record_tx(c: &Connection, tid: &str, app: &AppRow, rec: &RecordRow, suppress: bool) -> AppResult<Vec<String>> {
    let fids = file_ids_of(app, rec);
    outbox::webhook_event(c, tid, app, "record.deleted", &rec.to_json())?;
    automation::record_event(c, tid, app, "record.deleted", rec.id, &json!({"record": rec.to_json()}), suppress)?;
    for t in ["comments", "record_history"] {
        c.execute(&format!("DELETE FROM {t} WHERE tenant_id = ?1 AND app_id = ?2 AND record_id = ?3"), params![tid, app.id, rec.id])?;
    }
    c.execute("DELETE FROM records WHERE tenant_id = ?1 AND app_id = ?2 AND id = ?3", params![tid, app.id, rec.id])?;
    search::fts_delete(c, rec.id)?;
    c.execute("DELETE FROM record_multi WHERE record_id = ?1", [rec.id])?;
    for f in &fids {
        c.execute("DELETE FROM files WHERE tenant_id = ?1 AND id = ?2", params![tid, f])?;
    }
    Ok(fids)
}

async fn remove_files(st: &AppState, tid: &str, ids: Vec<String>) {
    let dir = st.store.files_dir(tid);
    for id in ids {
        let _ = tokio::fs::remove_file(dir.join(id)).await;
    }
}

// ============================================================
// ワークフロー
// ============================================================

fn can_execute(app: &AppRow, a: &ActionDef, rec: &RecordRow, actor: &Actor, perms: &AppPerms) -> bool {
    if rec.status.as_deref() != Some(a.from.as_str()) {
        return false;
    }
    if let Some(cond) = &a.condition {
        if !eval_condition(app, &rec.data, rec.status.as_deref(), cond) {
            return false;
        }
    }
    match a.executor.as_str() {
        "anyone" => perms.edit,
        "creator" => rec.created_by == actor.uid,
        _ => {
            if rec.assignees.is_empty() {
                perms.edit
            } else {
                rec.assignees.contains(&actor.uid)
            }
        }
    }
}

fn detail_json(app: &AppRow, perms: &AppPerms, rec: &RecordRow, actor: &Actor) -> Value {
    let actions: Vec<Value> = if app.settings.workflow.active() {
        app.settings
            .workflow
            .actions
            .iter()
            .filter(|a| can_execute(app, a, rec, actor, perms))
            .map(|a| json!({"id": a.id, "name": a.name, "to": a.to, "comment": a.comment}))
            .collect()
    } else {
        vec![]
    };
    let fp = FieldPerms::compute(actor, app, perms);
    let mut shown = rec.clone();
    fp.redact(&mut shown.data);
    json!({"record": shown.to_json(), "actions": actions, "perms": perms, "field_perms": fp.to_json()})
}

// ============================================================
// ハンドラー
// ============================================================

pub async fn list(ctx: TenantCtx, Path((_, aid)): Path<(String, i64)>, Query(p): Query<ListParams>) -> AppResult<Json<Value>> {
    let (tid, actor) = (ctx.tid.clone(), ctx.actor());
    let v = ctx
        .db
        .read(move |c| {
            let app = load_app(c, &tid, aid)?;
            let perms = perm::compute(&actor, &app);
            if !perms.view {
                return Err(AppError::NotFound);
            }
            let b = build_query(c, &tid, &app, &actor, &perms, &p)?;
            let limit = p.limit.unwrap_or(50).clamp(1, 500);
            let offset = p.offset.unwrap_or(0).max(0);
            let total: i64 = match &b.fast_count {
                Some((sql, ps)) => c.query_row(sql, params_from_iter(ps.iter()), |r| r.get(0))?,
                None => c.query_row(
                    &format!("SELECT COUNT(*) FROM records WHERE {}", b.where_sql),
                    params_from_iter(b.params.iter()),
                    |r| r.get(0),
                )?,
            };
            let rows = match &b.fast_ids {
                Some((sql, ps)) => {
                    // 索引表から ID を降順に取り、本体は主キーで引く
                    let mut ps = ps.clone();
                    ps.push(Sql::Integer(limit));
                    ps.push(Sql::Integer(offset));
                    let ids: Vec<i64> = c
                        .prepare(sql)?
                        .query_map(params_from_iter(ps.iter()), |r| r.get(0))?
                        .collect::<Result<Vec<_>, _>>()?;
                    let mut st = c.prepare(&format!(
                        "SELECT {REC_COLS} FROM records WHERE records.tenant_id = ?1 AND records.app_id = {} AND records.id IN (SELECT value FROM json_each(?2)) ORDER BY records.id DESC",
                        app.id
                    ))?;
                    let rows = st.query_map(params![tid, serde_json::to_string(&ids)?], map_rec)?.collect::<Result<Vec<_>, _>>()?;
                    rows
                }
                None => {
                    let mut ps = b.params.clone();
                    ps.push(Sql::Integer(limit));
                    ps.push(Sql::Integer(offset));
                    let mut st = c.prepare(&format!(
                        "SELECT {REC_COLS} FROM records WHERE {} ORDER BY {} LIMIT ? OFFSET ?",
                        b.where_sql, b.order_sql
                    ))?;
                    let rows = st.query_map(params_from_iter(ps.iter()), map_rec)?.collect::<Result<Vec<_>, _>>()?;
                    rows
                }
            };
            let fp = FieldPerms::compute(&actor, &app, &perms);
            Ok(json!({
                "records": rows
                    .into_iter()
                    .map(|mut r| {
                        fp.redact(&mut r.data);
                        r.to_json()
                    })
                    .collect::<Vec<_>>(),
                "total": total, "limit": limit, "offset": offset, "perms": perms,
            }))
        })
        .await?;
    Ok(Json(v))
}

#[derive(Deserialize)]
pub struct RecordInput {
    #[serde(default)]
    values: Map<String, Value>,
    #[serde(default)]
    revision: Option<i64>,
}

async fn save_ctx(st: &AppState, ctx: &TenantCtx) -> AppResult<SaveCtx> {
    Ok(SaveCtx { tid: ctx.tid.clone(), actor: ctx.actor(), members: member_ids(st, &ctx.tid).await?, via: ctx.via_automation.clone() })
}

pub async fn create(
    State(st): State<AppState>,
    ctx: TenantCtx,
    Path((_, aid)): Path<(String, i64)>,
    Json(r): Json<RecordInput>,
) -> AppResult<Json<Value>> {
    let sc = save_ctx(&st, &ctx).await?;
    let v = ctx
        .db
        .call(move |c| {
            let app = load_app(c, &sc.tid, aid)?;
            let perms = perm::compute(&sc.actor, &app);
            if !perms.view {
                return Err(AppError::NotFound);
            }
            if !perms.add {
                return Err(forbidden());
            }
            let tx = c.transaction()?;
            let values = prepare_values(&tx, &sc, &app, &r.values, None)?;
            let rec = insert_record(&tx, &sc, &app, values)?;
            tx.commit()?;
            Ok(detail_json(&app, &perms, &rec, &sc.actor))
        })
        .await?;
    Ok(Json(v))
}

pub async fn get_one(ctx: TenantCtx, Path((_, aid, rid)): Path<(String, i64, i64)>) -> AppResult<Json<Value>> {
    let (tid, actor) = (ctx.tid.clone(), ctx.actor());
    let v = ctx
        .db
        .read(move |c| {
            let (app, perms, rec) = visible_record(c, &tid, &actor, aid, rid)?;
            Ok(detail_json(&app, &perms, &rec, &actor))
        })
        .await?;
    Ok(Json(v))
}

pub async fn update(
    State(st): State<AppState>,
    ctx: TenantCtx,
    Path((_, aid, rid)): Path<(String, i64, i64)>,
    Json(r): Json<RecordInput>,
) -> AppResult<Json<Value>> {
    let sc = save_ctx(&st, &ctx).await?;
    let v = ctx
        .db
        .call(move |c| {
            let (app, perms, old) = visible_record(c, &sc.tid, &sc.actor, aid, rid)?;
            if !perms.edit {
                return Err(forbidden());
            }
            if let Some(rev) = r.revision {
                if rev != old.revision {
                    return Err(AppError::Conflict(
                        "他のユーザーがこのレコードを更新しました。再読み込みしてから編集してください".into(),
                    ));
                }
            }
            let tx = c.transaction()?;
            let values = prepare_values(&tx, &sc, &app, &r.values, Some(&old))?;
            let rec = update_record(&tx, &sc, &app, &old, values)?.unwrap_or(old);
            tx.commit()?;
            Ok(detail_json(&app, &perms, &rec, &sc.actor))
        })
        .await?;
    Ok(Json(v))
}

pub async fn delete(
    State(st): State<AppState>,
    ctx: TenantCtx,
    Path((_, aid, rid)): Path<(String, i64, i64)>,
) -> AppResult<Json<Value>> {
    let (tid, actor) = (ctx.tid.clone(), ctx.actor());
    let via = ctx.via_automation.is_some();
    let fids = ctx
        .db
        .call(move |c| {
            let (app, perms, rec) = visible_record(c, &tid, &actor, aid, rid)?;
            if !perms.delete {
                return Err(forbidden());
            }
            let tx = c.transaction()?;
            let fids = delete_record_tx(&tx, &tid, &app, &rec, via)?;
            audit(&tx, &tid, &actor.uid, "record.delete", &format!("{aid}/{rid}"), json!({}))?;
            tx.commit()?;
            Ok(fids)
        })
        .await?;
    remove_files(&st, &ctx.tid, fids).await;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
pub struct BulkReq {
    ids: Vec<i64>,
    #[serde(default)]
    values: Map<String, Value>,
}

pub async fn bulk_update(
    State(st): State<AppState>,
    ctx: TenantCtx,
    Path((_, aid)): Path<(String, i64)>,
    Json(r): Json<BulkReq>,
) -> AppResult<Json<Value>> {
    if r.ids.is_empty() || r.ids.len() > 500 {
        return Err(bad("一括編集できるのは1〜500件です"));
    }
    if r.values.is_empty() {
        return Err(bad("変更する項目を指定してください"));
    }
    let sc = save_ctx(&st, &ctx).await?;
    let n = ctx
        .db
        .call(move |c| {
            let app = load_app(c, &sc.tid, aid)?;
            let perms = perm::compute(&sc.actor, &app);
            if !perms.edit {
                return Err(forbidden());
            }
            for k in r.values.keys() {
                if !app.field(k).map(|f| f.has_value() && f.ftype != "calc").unwrap_or(false) {
                    return Err(bad(format!("フィールド「{k}」は一括編集できません")));
                }
            }
            let access = Access::build(c, &sc.tid, &sc.actor, &app, &perms)?;
            let tx = c.transaction()?;
            let mut n = 0;
            for id in &r.ids {
                let old = get_record(&tx, &sc.tid, aid, *id)?;
                if !access.can_see(&old.created_by, &old.assignees) {
                    return Err(AppError::NotFound);
                }
                let values = prepare_values(&tx, &sc, &app, &r.values, Some(&old)).map_err(|e| match e {
                    AppError::Validation(fs) => AppError::Validation(
                        fs.into_iter().map(|f| FieldError::new(f.field, format!("#{id}: {}", f.message))).collect(),
                    ),
                    other => other,
                })?;
                if update_record(&tx, &sc, &app, &old, values)?.is_some() {
                    n += 1;
                }
            }
            audit(&tx, &sc.tid, &sc.actor.uid, "record.bulk_update", &aid.to_string(), json!({"ids": r.ids, "fields": r.values.keys().collect::<Vec<_>>()}))?;
            tx.commit()?;
            Ok(n)
        })
        .await?;
    Ok(Json(json!({"updated": n})))
}

pub async fn bulk_delete(
    State(st): State<AppState>,
    ctx: TenantCtx,
    Path((_, aid)): Path<(String, i64)>,
    Json(r): Json<BulkReq>,
) -> AppResult<Json<Value>> {
    if r.ids.is_empty() || r.ids.len() > 500 {
        return Err(bad("一括削除できるのは1〜500件です"));
    }
    let (tid, actor) = (ctx.tid.clone(), ctx.actor());
    let via = ctx.via_automation.is_some();
    let (n, fids) = ctx
        .db
        .call(move |c| {
            let app = load_app(c, &tid, aid)?;
            let perms = perm::compute(&actor, &app);
            if !perms.delete {
                return Err(forbidden());
            }
            let access = Access::build(c, &tid, &actor, &app, &perms)?;
            let tx = c.transaction()?;
            let mut fids = Vec::new();
            let mut n = 0;
            for id in &r.ids {
                let Ok(rec) = get_record(&tx, &tid, aid, *id) else { continue };
                if !access.can_see(&rec.created_by, &rec.assignees) {
                    continue;
                }
                fids.extend(delete_record_tx(&tx, &tid, &app, &rec, via)?);
                n += 1;
            }
            audit(&tx, &tid, &actor.uid, "record.bulk_delete", &aid.to_string(), json!({"ids": r.ids}))?;
            tx.commit()?;
            Ok((n, fids))
        })
        .await?;
    remove_files(&st, &ctx.tid, fids).await;
    Ok(Json(json!({"deleted": n})))
}

#[derive(Deserialize)]
pub struct ActionReq {
    action_id: String,
    /// 差し戻し理由など。レコードのコメントとして残す
    #[serde(default)]
    comment: Option<String>,
}

pub async fn run_action(
    ctx: TenantCtx,
    Path((_, aid, rid)): Path<(String, i64, i64)>,
    Json(r): Json<ActionReq>,
) -> AppResult<Json<Value>> {
    let (tid, actor) = (ctx.tid.clone(), ctx.actor());
    let via = ctx.via_automation.is_some();
    let v = ctx
        .db
        .call(move |c| {
            let (app, perms, rec) = visible_record(c, &tid, &actor, aid, rid)?;
            let wf = &app.settings.workflow;
            if !wf.active() {
                return Err(bad("このアプリではプロセス管理が有効になっていません"));
            }
            let act = wf.actions.iter().find(|a| a.id == r.action_id).ok_or_else(|| bad("アクションが見つかりません"))?;
            if rec.status.as_deref() != Some(act.from.as_str()) {
                return Err(AppError::Conflict("ステータスが変更されています。再読み込みしてください".into()));
            }
            if !can_execute(&app, act, &rec, &actor, &perms) {
                return Err(AppError::Forbidden("このアクションを実行する権限がないか、条件を満たしていません".into()));
            }
            let comment = r.comment.as_deref().map(str::trim).filter(|x| !x.is_empty()).map(str::to_string);
            if act.comment.as_deref() == Some("required") && comment.is_none() && !via {
                return Err(bad(&format!("「{}」の理由・コメントを入力してください", act.name)));
            }
            if comment.as_ref().is_some_and(|x| x.chars().count() > 10_000) {
                return Err(bad("コメントは10000文字以内で入力してください"));
            }
            let to = wf.status(&act.to).ok_or_else(|| bad("遷移先ステータスが存在しません"))?;
            let assignees = compute_assignees(c, &tid, &to.assignee, &rec.data, &rec.created_by)?;
            let tx = c.transaction()?;
            let ts = now();
            tx.execute(
                "UPDATE records SET status = ?1, assignees = ?2, updated_by = ?3, updated_at = ?4, revision = revision + 1 WHERE tenant_id = ?5 AND app_id = ?6 AND id = ?7",
                params![to.name, serde_json::to_string(&assignees)?, actor.uid, ts, tid, aid, rid],
            )?;
            search::multi_sync(&tx, &tid, &app, rid, &rec.data, &assignees)?;
            {
                let mut r2 = rec.clone();
                r2.status = Some(to.name.clone());
                r2.assignees = assignees.clone();
                outbox::webhook_event(&tx, &tid, &app, "record.status", &json!({"record": r2.to_json(), "action": act.name, "from": act.from, "to": act.to}))?;
                automation::record_event(&tx, &tid, &app, "record.status", rid, &json!({"action": act.name, "from": act.from, "to": act.to}), via)?;
            }
            add_history(&tx, &tid, aid, rid, &actor.uid, "status", json!({"action": act.name, "from": act.from, "to": act.to}))?;
            if let Some(body) = &comment {
                tx.execute(
                    "INSERT INTO comments (tenant_id, app_id, record_id, user_id, body, mentions, created_at) VALUES (?1, ?2, ?3, ?4, ?5, '[]', ?6)",
                    params![tid, aid, rid, actor.uid, format!("【{}】{}", act.name, body), ts],
                )?;
            }
            notify(
                &tx,
                &tid,
                &assignees,
                &actor.uid,
                "assigned",
                &format!("{} #{rid}「{}」の作業者になりました", app.name, to.name),
                &act.name,
                record_link(&app, rid),
            )?;
            let terminal = !wf.actions.iter().any(|a| a.from == to.name);
            if terminal {
                notify(
                    &tx,
                    &tid,
                    &[rec.created_by.clone()],
                    &actor.uid,
                    "status",
                    &format!("{} #{rid} が「{}」になりました", app.name, to.name),
                    &act.name,
                    record_link(&app, rid),
                )?;
            }
            tx.commit()?;
            let rec = get_record(c, &tid, aid, rid)?;
            Ok(detail_json(&app, &perms, &rec, &actor))
        })
        .await?;
    Ok(Json(v))
}

// ---------- コメント ----------

pub async fn list_comments(ctx: TenantCtx, Path((_, aid, rid)): Path<(String, i64, i64)>) -> AppResult<Json<Value>> {
    let (tid, actor) = (ctx.tid.clone(), ctx.actor());
    let v = ctx
        .db
        .read(move |c| {
            visible_record(c, &tid, &actor, aid, rid)?;
            let mut s = c.prepare(
                "SELECT id, user_id, body, mentions, created_at FROM comments WHERE tenant_id = ?1 AND app_id = ?2 AND record_id = ?3 ORDER BY id DESC LIMIT 200",
            )?;
            let rows = s
                .query_map(params![tid, aid, rid], |r| {
                    let m: String = r.get(3)?;
                    Ok(json!({"id": r.get::<_, i64>(0)?, "user_id": r.get::<_, String>(1)?, "body": r.get::<_, String>(2)?,
                        "mentions": serde_json::from_str::<Value>(&m).unwrap_or(json!([])), "created_at": r.get::<_, String>(4)?}))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .await?;
    Ok(Json(json!({"comments": v})))
}

#[derive(Deserialize)]
pub struct CommentReq {
    body: String,
    #[serde(default)]
    mentions: Vec<String>,
}

pub async fn add_comment(
    State(st): State<AppState>,
    ctx: TenantCtx,
    Path((_, aid, rid)): Path<(String, i64, i64)>,
    Json(r): Json<CommentReq>,
) -> AppResult<Json<Value>> {
    let body = r.body.trim().to_string();
    if body.is_empty() || body.chars().count() > 10_000 {
        return Err(bad("コメントを1〜10000文字で入力してください"));
    }
    let members = member_ids(&st, &ctx.tid).await?;
    let mentions: Vec<String> = r.mentions.into_iter().filter(|m| members.contains(m)).collect::<HashSet<_>>().into_iter().collect();
    let (tid, actor) = (ctx.tid.clone(), ctx.actor());
    let name = ctx.user.name.clone();
    let id = ctx
        .db
        .call(move |c| {
            let (app, _, rec) = visible_record(c, &tid, &actor, aid, rid)?;
            c.execute(
                "INSERT INTO comments (tenant_id, app_id, record_id, user_id, body, mentions, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![tid, aid, rid, actor.uid, body, serde_json::to_string(&mentions)?, now()],
            )?;
            let id = c.last_insert_rowid();
            let snippet: String = body.chars().take(100).collect();
            notify(c, &tid, &mentions, &actor.uid, "mention", &format!("{name}さんがあなたをメンションしました（{} #{rid}）", app.name), &snippet, record_link(&app, rid))?;
            let others: Vec<String> = std::iter::once(rec.created_by.clone())
                .chain(rec.assignees.iter().cloned())
                .filter(|u| !mentions.contains(u))
                .collect();
            notify(c, &tid, &others, &actor.uid, "comment", &format!("{name}さんがコメントしました（{} #{rid}）", app.name), &snippet, record_link(&app, rid))?;
            Ok(id)
        })
        .await?;
    Ok(Json(json!({"id": id})))
}

pub async fn history(ctx: TenantCtx, Path((_, aid, rid)): Path<(String, i64, i64)>) -> AppResult<Json<Value>> {
    let (tid, actor) = (ctx.tid.clone(), ctx.actor());
    let v = ctx
        .db
        .read(move |c| {
            let (app, perms, _) = visible_record(c, &tid, &actor, aid, rid)?;
            let fp = FieldPerms::compute(&actor, &app, &perms);
            let mut s = c.prepare(
                "SELECT id, user_id, action, detail, created_at FROM record_history WHERE tenant_id = ?1 AND app_id = ?2 AND record_id = ?3 ORDER BY id DESC LIMIT 200",
            )?;
            let rows = s
                .query_map(params![tid, aid, rid], |r| {
                    let d: String = r.get(3)?;
                    let mut detail = serde_json::from_str::<Value>(&d).unwrap_or(json!({}));
                    fp.redact_history(&mut detail);
                    Ok(json!({"id": r.get::<_, i64>(0)?, "user_id": r.get::<_, String>(1)?, "action": r.get::<_, String>(2)?,
                        "detail": detail, "created_at": r.get::<_, String>(4)?}))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .await?;
    Ok(Json(json!({"history": v})))
}

// ---------- 集計 ----------

#[derive(Deserialize)]
pub struct AggParams {
    group_by: String,
    /// 2つ目の軸（クロス集計の列）
    #[serde(default)]
    group_by2: Option<String>,
    #[serde(default)]
    sum: Option<String>,
    /// sum | avg | max | min（既定 sum。sum が指定されたときだけ使う）
    #[serde(default)]
    agg: Option<String>,
    /// day | month | year（日付系のみ）
    #[serde(default)]
    unit: Option<String>,
    #[serde(default)]
    unit2: Option<String>,
    #[serde(default)]
    view: Option<i64>,
    #[serde(default)]
    filters: Option<String>,
    #[serde(default)]
    q: Option<String>,
}

/// 集計の軸 → (SELECT に置く式, FROM に足す json_each, 日付軸か)
fn agg_axis(app: &AppRow, code: &str, unit: Option<&str>, alias: &str) -> AppResult<(String, String, bool)> {
    let (e, kind) = target(app, code)?;
    let date_like = code == "$created_at"
        || code == "$updated_at"
        || app.field(code).map(|f| f.ftype == "date" || f.ftype == "datetime").unwrap_or(false);
    Ok(if kind == Kind::Arr {
        (format!("{alias}.value"), format!(", json_each({e}) AS {alias}"), false)
    } else if date_like {
        let len = match unit {
            Some("year") => 4,
            Some("day") => 10,
            _ => 7,
        };
        (format!("substr({e}, 1, {len})"), String::new(), true)
    } else {
        (e, String::new(), false)
    })
}

fn sql_to_json(k: Sql) -> Value {
    match k {
        Sql::Null => Value::Null,
        Sql::Integer(i) => json!(i),
        Sql::Real(f) => json!(f),
        Sql::Text(t) => json!(t),
        Sql::Blob(_) => Value::Null,
    }
}

pub async fn aggregate(ctx: TenantCtx, Path((_, aid)): Path<(String, i64)>, Query(p): Query<AggParams>) -> AppResult<Json<Value>> {
    let (tid, actor) = (ctx.tid.clone(), ctx.actor());
    let v = ctx
        .db
        .read(move |c| {
            let app = load_app(c, &tid, aid)?;
            let perms = perm::compute(&actor, &app);
            if !perms.view {
                return Err(AppError::NotFound);
            }
            let lp = ListParams { q: p.q, filters: p.filters, view: p.view, ..Default::default() };
            let b = build_query(c, &tid, &app, &actor, &perms, &lp)?;
            // 集計の軸・集計値は見せてよい項目だけ
            let app = FieldPerms::compute(&actor, &app, &perms).visible_app(&app);
            let (key, join, date_like) = agg_axis(&app, &p.group_by, p.unit.as_deref(), "j")?;
            let second = match p.group_by2.as_deref().filter(|s| !s.is_empty()) {
                Some(g2) => Some(agg_axis(&app, g2, p.unit2.as_deref(), "j2")?),
                None => None,
            };
            let func = match p.agg.as_deref().unwrap_or("sum") {
                "sum" => "SUM",
                "avg" => "AVG",
                "max" => "MAX",
                "min" => "MIN",
                _ => return Err(bad("集計方法が不正です")),
            };
            let value = match p.sum.as_deref().filter(|s| !s.is_empty()) {
                Some(s) => {
                    let (se, sk) = target(&app, s)?;
                    if sk != Kind::Num {
                        return Err(bad("集計できるのは数値フィールドのみです"));
                    }
                    format!("{func}({se})")
                }
                None => "NULL".into(),
            };
            let rows = match second {
                None => {
                    let order = if date_like { "k ASC" } else { "2 DESC" };
                    let sql = format!(
                        "SELECT {key} AS k, COUNT(*), {value} FROM records{join} WHERE {} GROUP BY k ORDER BY {order} LIMIT 200",
                        b.where_sql
                    );
                    let mut s = c.prepare(&sql)?;
                    let rows = s
                        .query_map(params_from_iter(b.params.iter()), |r| {
                            Ok(json!({"key": sql_to_json(r.get(0)?), "count": r.get::<_, i64>(1)?, "sum": r.get::<_, Option<f64>>(2)?}))
                        })?
                        .collect::<Result<Vec<_>, _>>()?;
                    rows
                }
                Some((key2, join2, _)) => {
                    let sql = format!(
                        "SELECT {key} AS k, {key2} AS k2, COUNT(*), {value} FROM records{join}{join2} WHERE {} GROUP BY k, k2 ORDER BY k ASC, k2 ASC LIMIT 5000",
                        b.where_sql
                    );
                    let mut s = c.prepare(&sql)?;
                    let rows = s
                        .query_map(params_from_iter(b.params.iter()), |r| {
                            Ok(json!({"key": sql_to_json(r.get(0)?), "key2": sql_to_json(r.get(1)?), "count": r.get::<_, i64>(2)?, "sum": r.get::<_, Option<f64>>(3)?}))
                        })?
                        .collect::<Result<Vec<_>, _>>()?;
                    rows
                }
            };
            Ok(json!({"groups": rows}))
        })
        .await?;
    Ok(Json(v))
}

/// 変更履歴の1件を取り消す（Paca の Activity revert）。その変更の「変更前」の値に戻す更新を行い、新しい履歴として残す
pub async fn revert(
    State(st): State<AppState>,
    ctx: TenantCtx,
    Path((tid, aid, rid, hid)): Path<(String, i64, i64, i64)>,
) -> AppResult<Json<Value>> {
    let (t2, actor) = (ctx.tid.clone(), ctx.actor());
    let values = ctx
        .db
        .read(move |c| {
            visible_record(c, &t2, &actor, aid, rid)?;
            let (action, detail): (String, String) = c
                .query_row(
                    "SELECT action, detail FROM record_history WHERE tenant_id = ?1 AND app_id = ?2 AND record_id = ?3 AND id = ?4",
                    params![t2, aid, rid, hid],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?
                .ok_or(AppError::NotFound)?;
            if action != "update" {
                return Err(AppError::BadRequest("取り消せるのは項目の更新だけです".into()));
            }
            let d: Value = serde_json::from_str(&detail).unwrap_or(json!({}));
            let mut m = Map::new();
            for (k, v) in d["changes"].as_object().cloned().unwrap_or_default() {
                m.insert(k, v["from"].clone());
            }
            Ok(m)
        })
        .await?;
    if values.is_empty() {
        return Err(AppError::BadRequest("取り消す変更がありません".into()));
    }
    let input = RecordInput { values, revision: None };
    update(State(st), ctx, Path((tid, aid, rid)), Json(input)).await
}

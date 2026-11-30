//! 検索・並び替えの高速化。
//!
//! * フィールド索引: アプリごとに、スカラー型フィールドの JSON 式インデックスを部分インデックスとして自動作成する。
//!   `CREATE INDEX ix_a{app}_{code} ON records(tenant_id, <式>, id) WHERE app_id = {app}`
//!   クエリ側（records::target）と同じ式・同じリテラル app_id を使うことで SQLite のプランナーが利用できる。
//! * 全文検索: FTS5 trigram トークナイザーで日本語を含む部分一致検索を索引化する（3文字以上は索引、未満は索引表の走査）。

use std::collections::HashSet;

use rusqlite::{params, Connection};

use crate::{error::AppResult, model::AppRow, util::is_valid_code};

/// 1アプリあたりの自動索引の上限（書き込み性能とのバランス）
pub const MAX_INDEXED_FIELDS: usize = 40;

pub fn index_expr(ftype: &str, code: &str) -> Option<String> {
    if !is_valid_code(code) {
        return None;
    }
    match ftype {
        "number" | "calc" => Some(format!("CAST(json_extract(data, '$.{code}') AS REAL)")),
        "text" | "date" | "datetime" | "dropdown" | "radio" | "lookup" => Some(format!("json_extract(data, '$.{code}')")),
        _ => None,
    }
}

fn index_name(aid: i64, code: &str) -> String {
    format!("ix_a{aid}_{code}")
}

/// アプリの定義に合わせて索引を作成・削除する（writer 接続で呼ぶ）
pub fn ensure_indexes(c: &Connection, app: &AppRow) -> AppResult<()> {
    let mut want = HashSet::new();
    for f in app.fields.iter().filter(|f| f.has_value()) {
        if want.len() >= MAX_INDEXED_FIELDS {
            break;
        }
        let Some(expr) = index_expr(&f.ftype, &f.code) else { continue };
        let name = index_name(app.id, &f.code);
        // 型が変わった場合に備え、定義が異なれば作り直す
        // 先頭に tenant_id を置くと「tenant_id = ? AND 式で並び替え / 絞り込み」を1本の索引で処理でき、件数集計も索引だけで済む
        let sql = format!("CREATE INDEX \"{name}\" ON records(tenant_id, {expr}, id) WHERE app_id = {}", app.id);
        let existing: Option<String> = c
            .query_row("SELECT sql FROM sqlite_master WHERE type = 'index' AND name = ?1", [&name], |r| r.get(0))
            .ok();
        match existing {
            Some(s) if s == sql => {}
            Some(_) => {
                c.execute_batch(&format!("DROP INDEX \"{name}\"; {sql};"))?;
            }
            None => c.execute_batch(&sql)?,
        }
        want.insert(name);
    }
    drop_indexes_except(c, app.id, &want)
}

pub fn drop_app_indexes(c: &Connection, aid: i64) -> AppResult<()> {
    drop_indexes_except(c, aid, &HashSet::new())
}

fn drop_indexes_except(c: &Connection, aid: i64, keep: &HashSet<String>) -> AppResult<()> {
    let prefix = format!("ix_a{aid}_");
    let mut s = c.prepare("SELECT name FROM sqlite_master WHERE type = 'index' AND substr(name, 1, ?2) = ?1")?;
    let names = s
        .query_map(params![prefix, prefix.len() as i64], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    for n in names {
        if !keep.contains(&n) {
            c.execute_batch(&format!("DROP INDEX IF EXISTS \"{n}\""))?;
        }
    }
    Ok(())
}

/// テナントDBを開いたときに全アプリの索引を整える（旧バージョンからの移行用）
pub fn ensure_all(c: &Connection, tid: &str) -> AppResult<()> {
    for app in crate::model::list_apps(c, tid)? {
        ensure_indexes(c, &app)?;
    }
    Ok(())
}

// ---------- 全文検索 ----------

pub fn fts_upsert(c: &Connection, rid: i64, body: &str) -> AppResult<()> {
    c.execute("DELETE FROM records_fts WHERE rowid = ?1", [rid])?;
    c.execute("INSERT INTO records_fts (rowid, body) VALUES (?1, ?2)", params![rid, body])?;
    Ok(())
}

pub fn fts_delete(c: &Connection, rid: i64) -> AppResult<()> {
    c.execute("DELETE FROM records_fts WHERE rowid = ?1", [rid])?;
    Ok(())
}

pub fn fts_delete_app(c: &Connection, tid: &str, aid: i64) -> AppResult<()> {
    c.execute("DELETE FROM record_multi WHERE tenant_id = ?1 AND app_id = ?2", params![tid, aid])?;
    c.execute(
        "DELETE FROM records_fts WHERE rowid IN (SELECT id FROM records WHERE tenant_id = ?1 AND app_id = ?2)",
        params![tid, aid],
    )?;
    Ok(())
}

// ---------- 複数値フィールドの索引表 ----------

/// チェックボックス・ユーザー選択の値と作業者を record_multi に同期する
pub fn multi_sync(
    c: &Connection,
    tid: &str,
    app: &AppRow,
    rid: i64,
    values: &serde_json::Map<String, serde_json::Value>,
    assignees: &[String],
) -> AppResult<()> {
    c.execute("DELETE FROM record_multi WHERE record_id = ?1", [rid])?;
    let mut st = c.prepare_cached(
        "INSERT INTO record_multi (tenant_id, app_id, record_id, code, value) VALUES (?1, ?2, ?3, ?4, ?5)",
    )?;
    for f in app.fields.iter().filter(|f| f.ftype == "checkbox" || f.ftype == "user") {
        if let Some(arr) = values.get(&f.code).and_then(|v| v.as_array()) {
            for v in arr.iter().filter_map(|v| v.as_str()) {
                st.execute(params![tid, app.id, rid, f.code, v])?;
            }
        }
    }
    for a in assignees {
        st.execute(params![tid, app.id, rid, "$assignee", a])?;
    }
    Ok(())
}

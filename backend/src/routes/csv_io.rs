//! CSVエクスポート / インポート（UTF-8 BOM付き、Excelで開ける形式）

use std::collections::HashMap;

use axum::{
    extract::{Path, Query, State},
    http::header,
    response::{IntoResponse, Response},
    Json,
};
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use rusqlite::params_from_iter;
use serde_json::{json, Map, Value};

use super::{
    org::members_of,
    records::{build_query, get_record, insert_record, map_rec, prepare_values, update_record, ListParams, SaveCtx, REC_COLS},
};
use crate::{
    auth::TenantCtx,
    db::audit,
    error::{bad, forbidden, AppError, AppResult, FieldError},
    model::{load_app, value_text},
    perm::{self, Access},
    AppState,
};

const ID_HEADER: &str = "レコード番号";
const MAX_EXPORT: i64 = 50_000;
const MAX_IMPORT: usize = 10_000;

pub async fn export(
    State(st): State<AppState>,
    ctx: TenantCtx,
    Path((_, aid)): Path<(String, i64)>,
    Query(p): Query<ListParams>,
) -> AppResult<Response> {
    let emails: HashMap<String, String> = members_of(&st, &ctx.tid).await?.into_iter().map(|m| (m.id, m.email)).collect();
    let (tid, actor) = (ctx.tid.clone(), ctx.actor());
    let (name, bytes) = ctx
        .db
        .call(move |c| {
            let app = load_app(c, &tid, aid)?;
            let perms = perm::compute(&actor, &app);
            if !perms.view {
                return Err(AppError::NotFound);
            }
            let b = build_query(c, &tid, &app, &actor, &perms, &p)?;
            let mut ps = b.params.clone();
            ps.push(MAX_EXPORT.into());
            let mut s = c.prepare(&format!(
                "SELECT {REC_COLS} FROM records WHERE {} ORDER BY {} LIMIT ?",
                b.where_sql, b.order_sql
            ))?;
            let rows = s.query_map(params_from_iter(ps.iter()), map_rec)?.collect::<Result<Vec<_>, _>>()?;

            let fields: Vec<_> = app.fields.iter().filter(|f| f.has_value()).collect();
            let wf = app.settings.workflow.active();
            let user = |id: &str| emails.get(id).cloned().unwrap_or_else(|| id.to_string());
            let mut w = csv::Writer::from_writer(Vec::new());
            let mut header = vec![ID_HEADER.to_string()];
            header.extend(fields.iter().map(|f| f.label.clone()));
            if wf {
                header.extend(["ステータス".to_string(), "作業者".to_string()]);
            }
            header.extend(["作成者", "作成日時", "更新者", "更新日時"].map(String::from));
            w.write_record(&header).map_err(|e| AppError::Internal(e.to_string()))?;
            for r in &rows {
                let mut line = vec![r.id.to_string()];
                for f in &fields {
                    let v = r.data.get(&f.code).cloned().unwrap_or(Value::Null);
                    let t = if f.ftype == "table" {
                        if v.as_array().map(|a| a.is_empty()).unwrap_or(true) { String::new() } else { v.to_string() }
                    } else if f.ftype == "user" {
                        v.as_array()
                            .map(|a| a.iter().filter_map(|x| x.as_str()).map(user).collect::<Vec<_>>().join("\n"))
                            .unwrap_or_default()
                    } else {
                        value_text(&v)
                    };
                    line.push(t);
                }
                if wf {
                    line.push(r.status.clone().unwrap_or_default());
                    line.push(r.assignees.iter().map(|a| user(a)).collect::<Vec<_>>().join("\n"));
                }
                line.extend([user(&r.created_by), r.created_at.clone(), user(&r.updated_by), r.updated_at.clone()]);
                w.write_record(&line).map_err(|e| AppError::Internal(e.to_string()))?;
            }
            let mut out = vec![0xEF, 0xBB, 0xBF];
            out.extend(w.into_inner().map_err(|e| AppError::Internal(e.to_string()))?);
            audit(c, &tid, &actor.uid, "record.export", &aid.to_string(), json!({"count": rows.len()}))?;
            Ok((app.name, out))
        })
        .await?;
    let disp = format!(
        "attachment; filename*=UTF-8''{}",
        utf8_percent_encode(&format!("{name}.csv"), NON_ALPHANUMERIC)
    );
    Ok((
        [(header::CONTENT_TYPE, "text/csv; charset=utf-8".to_string()), (header::CONTENT_DISPOSITION, disp)],
        bytes,
    )
        .into_response())
}

pub async fn import(
    State(st): State<AppState>,
    ctx: TenantCtx,
    Path((_, aid)): Path<(String, i64)>,
    body: String,
) -> AppResult<Json<Value>> {
    let members = members_of(&st, &ctx.tid).await?;
    let by_email: HashMap<String, String> = members.iter().map(|m| (m.email.to_lowercase(), m.id.clone())).collect();
    let sc = SaveCtx { tid: ctx.tid.clone(), actor: ctx.actor(), members: members.iter().map(|m| m.id.clone()).collect(), via: None };
    let v = ctx
        .db
        .call(move |c| {
            let app = load_app(c, &sc.tid, aid)?;
            let perms = perm::compute(&sc.actor, &app);
            if !perms.view {
                return Err(AppError::NotFound);
            }
            if !perms.add && !perms.edit {
                return Err(forbidden());
            }
            let access = Access::build(c, &sc.tid, &sc.actor, &app, &perms)?;
            let text = body.trim_start_matches('\u{feff}');
            let mut rdr = csv::ReaderBuilder::new().flexible(true).from_reader(text.as_bytes());
            let headers = rdr.headers().map_err(|e| bad(format!("CSVのヘッダーを読み取れません: {e}")))?.clone();
            let mut id_col = None;
            let mut cols = Vec::new();
            for (i, h) in headers.iter().enumerate() {
                let h = h.trim();
                if h == ID_HEADER || h == "$id" {
                    id_col = Some(i);
                    continue;
                }
                if let Some(f) = app
                    .fields
                    .iter()
                    .find(|f| f.code == h)
                    .or_else(|| app.fields.iter().find(|f| f.label == h))
                    .filter(|f| f.has_value() && !matches!(f.ftype.as_str(), "calc" | "file"))
                {
                    cols.push((i, f.clone()));
                }
            }
            if cols.is_empty() {
                return Err(bad("取り込める列がありません。1行目にフィールド名またはフィールドコードを書いてください"));
            }
            let tx = c.transaction()?;
            let (mut created, mut updated) = (0, 0);
            let mut errs: Vec<FieldError> = Vec::new();
            for (n, row) in rdr.records().enumerate() {
                let line = n + 2;
                if n >= MAX_IMPORT {
                    return Err(bad(format!("一度に取り込めるのは{MAX_IMPORT}行までです")));
                }
                if errs.len() >= 50 {
                    break;
                }
                let row = row.map_err(|e| bad(format!("{line}行目: CSVの形式が不正です: {e}")))?;
                if row.iter().all(|s| s.trim().is_empty()) {
                    continue;
                }
                let mut input = Map::new();
                let mut row_err = false;
                for (i, f) in &cols {
                    let s = row.get(*i).unwrap_or("");
                    let v = if f.ftype == "user" {
                        let mut ids = Vec::new();
                        for e in s.split(['\n', ',']).map(str::trim).filter(|e| !e.is_empty()) {
                            match by_email.get(&e.to_lowercase()) {
                                Some(id) => ids.push(Value::String(id.clone())),
                                None if sc.members.contains(e) => ids.push(Value::String(e.to_string())),
                                None => {
                                    errs.push(FieldError::new(&f.code, format!("{line}行目: ユーザー「{e}」が見つかりません")));
                                    row_err = true;
                                }
                            }
                        }
                        Value::Array(ids)
                    } else {
                        Value::String(s.to_string())
                    };
                    input.insert(f.code.clone(), v);
                }
                if row_err {
                    continue;
                }
                let id = id_col.and_then(|i| row.get(i)).and_then(|s| s.trim().parse::<i64>().ok());
                let res = match id {
                    Some(id) => (|| {
                        if !perms.edit {
                            return Err(forbidden());
                        }
                        let old = get_record(&tx, &sc.tid, aid, id).map_err(|_| bad(format!("レコード #{id} が見つかりません")))?;
                        if !access.can_see(&old.created_by, &old.assignees) {
                            return Err(bad(format!("レコード #{id} が見つかりません")));
                        }
                        let values = prepare_values(&tx, &sc, &app, &input, Some(&old))?;
                        if update_record(&tx, &sc, &app, &old, values)?.is_some() {
                            updated += 1;
                        }
                        Ok(())
                    })(),
                    None => (|| {
                        if !perms.add {
                            return Err(forbidden());
                        }
                        let values = prepare_values(&tx, &sc, &app, &input, None)?;
                        insert_record(&tx, &sc, &app, values)?;
                        created += 1;
                        Ok(())
                    })(),
                };
                match res {
                    Ok(()) => {}
                    Err(AppError::Validation(fs)) => {
                        errs.extend(fs.into_iter().map(|f| {
                            let label = app.field(&f.field).map(|x| x.label.clone()).unwrap_or(f.field.clone());
                            FieldError::new(f.field, format!("{line}行目「{label}」: {}", f.message))
                        }));
                    }
                    Err(AppError::BadRequest(m)) | Err(AppError::Forbidden(m)) => {
                        errs.push(FieldError::new("", format!("{line}行目: {m}")));
                    }
                    Err(e) => return Err(e),
                }
            }
            if !errs.is_empty() {
                // トランザクションは drop でロールバックされる（全件成功か全件失敗）
                return Err(AppError::Validation(errs));
            }
            audit(&tx, &sc.tid, &sc.actor.uid, "record.import", &aid.to_string(), json!({"created": created, "updated": updated}))?;
            tx.commit()?;
            Ok(json!({"created": created, "updated": updated}))
        })
        .await?;
    Ok(Json(v))
}

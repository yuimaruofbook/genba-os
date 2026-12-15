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
use serde::Deserialize;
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

/// スプレッドシートの数式注入対策。数式として解釈されうる先頭文字のセルは引用符で無害化する。
/// 数値として完全に解釈できる値（-5 など）は数値のまま残す
pub(crate) fn csv_safe(s: &str) -> String {
    if s.starts_with(['=', '+', '-', '@', '\t', '\r']) && s.parse::<f64>().is_err() {
        format!("'{s}")
    } else {
        s.to_string()
    }
}

fn csv_safe_row(row: Vec<String>) -> Vec<String> {
    row.into_iter().map(|s| csv_safe(&s)).collect()
}

#[derive(Debug, Default, Deserialize)]
pub struct ExportParams {
    #[serde(flatten)]
    list: ListParams,
    format: Option<String>,
}

pub async fn export(
    State(st): State<AppState>,
    ctx: TenantCtx,
    Path((_, aid)): Path<(String, i64)>,
    Query(p): Query<ExportParams>,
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
            let b = build_query(c, &tid, &app, &actor, &perms, &p.list)?;
            // 項目単位の権限: 見せない項目は列にも値にも出さない
            let fp = crate::perm::FieldPerms::compute(&actor, &app, &perms);
            let mut ps = b.params.clone();
            ps.push(MAX_EXPORT.into());
            let mut s = c.prepare(&format!(
                "SELECT {REC_COLS} FROM records WHERE {} ORDER BY {} LIMIT ?",
                b.where_sql, b.order_sql
            ))?;
            let mut rows = s.query_map(params_from_iter(ps.iter()), map_rec)?.collect::<Result<Vec<_>, _>>()?;
            for r in rows.iter_mut() {
                fp.redact(&mut r.data);
            }
            let app = fp.visible_app(&app);

            if let Some(format) = p.format.as_deref() {
                if !matches!(format, "journal" | "freee") {
                    return Err(bad("CSV形式が不正です"));
                }
                let freee_format = p.format.as_deref() == Some("freee");
                let has_field = |code: &str| app.fields.iter().any(|f| f.code == code && f.ftype == "table");
                if !(has_field("debit_lines") && has_field("credit_lines")) {
                    return Err(bad("仕訳インポートCSVは借方明細・貸方明細を持つ仕訳台帳でのみ出力できます"));
                }
                let mut w = csv::Writer::from_writer(Vec::new());
                if freee_format {
                    w.write_record([
                        "[表題行]", "日付", "伝票番号", "決算整理仕訳", "借方勘定科目", "借方補助科目", "借方取引先", "借方部門", "借方金額", "借方内税/外税", "借方税額", "借方税区分",
                        "貸方勘定科目", "貸方補助科目", "貸方取引先", "貸方部門", "貸方金額", "貸方内税/外税", "貸方税額", "貸方税区分", "摘要",
                    ])
                } else {
                    w.write_record([
                        "仕訳日", "伝票番号", "行番号", "会計期間",
                        "借方勘定科目", "借方金額", "借方税区分", "借方部門", "借方取引先", "借方案件",
                        "貸方勘定科目", "貸方金額", "貸方税区分", "貸方部門", "貸方取引先", "貸方案件", "摘要",
                    ])
                }
                .map_err(|e| AppError::Internal(e.to_string()))?;
                let mut exported = 0usize;
                for r in rows.iter().filter(|r| r.status.as_deref() == Some("計上済み")) {
                    let debits = r.data.get("debit_lines").and_then(Value::as_array).cloned().unwrap_or_default();
                    let credits = r.data.get("credit_lines").and_then(Value::as_array).cloned().unwrap_or_default();
                    for i in 0..debits.len().max(credits.len()) {
                        let debit = debits.get(i).and_then(Value::as_object);
                        let credit = credits.get(i).and_then(Value::as_object);
                        let get = |line: Option<&Map<String, Value>>, key: &str| {
                            line.and_then(|x| x.get(key)).map(value_text).unwrap_or_default()
                        };
                        let date = r.data.get("entry_date").map(value_text).unwrap_or_default();
                        let voucher = r.data.get("voucher_no").map(value_text).unwrap_or_default();
                        let summary = r.data.get("summary").map(value_text).unwrap_or_default();
                        if freee_format {
                            // freee は同じ伝票番号の行を複合仕訳としてまとめる。伝票番号欄は半角数字必須のため内部レコードIDを使い、元番号は摘要に残す。
                            let date = date.split('-').collect::<Vec<_>>().join("/");
                            let memo = [voucher, summary].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" / ");
                            let closing = if r.data.get("voucher_type").map(value_text).as_deref() == Some("決算整理") { "1" } else { "" };
                            w.write_record(csv_safe_row(vec![
                                "[明細行]".to_string(), date, r.id.to_string(), closing.to_string(),
                                get(debit, "account"), String::new(), get(debit, "partner"), get(debit, "department"), get(debit, "amount"), String::new(), String::new(), get(debit, "tax"),
                                get(credit, "credit_account"), String::new(), get(credit, "credit_partner"), get(credit, "credit_department"), get(credit, "credit_amount_line"), String::new(), String::new(), get(credit, "credit_tax"), memo,
                            ]))
                        } else {
                            w.write_record(csv_safe_row(vec![
                                date,
                                voucher,
                                (i + 1).to_string(),
                                r.data.get("period").map(value_text).unwrap_or_default(),
                                get(debit, "account"), get(debit, "amount"), get(debit, "tax"), get(debit, "department"), get(debit, "partner"), get(debit, "project"),
                                get(credit, "credit_account"), get(credit, "credit_amount_line"), get(credit, "credit_tax"), get(credit, "credit_department"), get(credit, "credit_partner"), get(credit, "credit_project"),
                                summary,
                            ]))
                        }
                        .map_err(|e| AppError::Internal(e.to_string()))?;
                        exported += 1;
                    }
                }
                let mut out = vec![0xEF, 0xBB, 0xBF];
                out.extend(w.into_inner().map_err(|e| AppError::Internal(e.to_string()))?);
                let format = if freee_format { "freee" } else { "journal" };
                audit(c, &tid, &actor.uid, "record.export", &aid.to_string(), json!({"format": format, "count": exported}))?;
                return Ok((format!("{}-{}仕訳インポート", app.name, format), out));
            }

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
            w.write_record(csv_safe_row(header)).map_err(|e| AppError::Internal(e.to_string()))?;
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
                    // 数値項目は負数も含め数値として残し、それ以外は数式注入対策をする
                    line.push(if matches!(f.ftype.as_str(), "number" | "calc") { t } else { csv_safe(&t) });
                }
                if wf {
                    line.push(csv_safe(&r.status.clone().unwrap_or_default()));
                    line.push(csv_safe(&r.assignees.iter().map(|a| user(a)).collect::<Vec<_>>().join("\n")));
                }
                line.extend([csv_safe(&user(&r.created_by)), r.created_at.clone(), csv_safe(&user(&r.updated_by)), r.updated_at.clone()]);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_formula_injection() {
        assert_eq!(csv_safe("=SUM(A1:A2)"), "'=SUM(A1:A2)");
        assert_eq!(csv_safe("+SUM(A1)"), "'+SUM(A1)");
        assert_eq!(csv_safe("@SUM(A1)"), "'@SUM(A1)");
        assert_eq!(csv_safe("\t=cmd"), "'\t=cmd");
        assert_eq!(csv_safe("\r=cmd"), "'\r=cmd");
        assert_eq!(csv_safe("-5"), "-5");
        assert_eq!(csv_safe("+5"), "+5");
        assert_eq!(csv_safe("-5+cmd"), "'-5+cmd");
        assert_eq!(csv_safe("通常の文字"), "通常の文字");
    }
}

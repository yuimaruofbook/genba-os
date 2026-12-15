//! 管理コンソール用の集計（組織の利用状況・自動化の健全性・ストレージ）

use std::path::{Path, PathBuf};

use axum::{
    extract::{Path as AxumPath, State},
    http::header,
    response::{IntoResponse, Response},
    Json,
};
use rusqlite::params;
use serde_json::{json, Value};

use crate::{ai, auth::TenantCtx, db::{audit, Db}, error::{AppError, AppResult}, util::{is_valid_id, now}, AppState};

fn dir_size(p: &std::path::Path) -> u64 {
    std::fs::read_dir(p)
        .map(|rd| rd.flatten().filter_map(|e| e.metadata().ok()).filter(|m| m.is_file()).map(|m| m.len()).sum())
        .unwrap_or(0)
}

pub async fn overview(State(st): State<AppState>, ctx: TenantCtx) -> AppResult<Json<Value>> {
    ctx.require_admin()?;
    let tid = ctx.tid.clone();
    let day_ago = (chrono::Utc::now() - chrono::Duration::days(1)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let week_ago = (chrono::Utc::now() - chrono::Duration::days(14)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let mut v = ctx
        .db
        .read(move |c| {
            let count = |sql: &str| -> rusqlite::Result<i64> { c.query_row(sql, [&tid], |r| r.get(0)) };
            let apps = count("SELECT COUNT(*) FROM apps WHERE tenant_id = ?1")?;
            let records = count("SELECT COUNT(*) FROM records WHERE tenant_id = ?1")?;
            let comments = count("SELECT COUNT(*) FROM comments WHERE tenant_id = ?1")?;
            let views = count("SELECT COUNT(*) FROM views WHERE tenant_id = ?1")?;
            let groups = count("SELECT COUNT(*) FROM groups WHERE tenant_id = ?1")?;
            let files: (i64, i64) = c.query_row("SELECT COUNT(*), COALESCE(SUM(size), 0) FROM files WHERE tenant_id = ?1", [&tid], |r| Ok((r.get(0)?, r.get(1)?)))?;
            let autos: (i64, i64) = c.query_row(
                "SELECT COUNT(*), COALESCE(SUM(enabled), 0) FROM automations WHERE tenant_id = ?1",
                [&tid],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            let mut s = c.prepare("SELECT status, COUNT(*) FROM automation_runs WHERE tenant_id = ?1 AND started_at >= ?2 GROUP BY status")?;
            let mut runs = serde_json::Map::new();
            for r in s.query_map(params![tid, day_ago], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))? {
                let (k, n) = r?;
                runs.insert(k, json!(n));
            }
            let mut s = c.prepare(
                "SELECT r.id, a.name, r.status, r.error, r.started_at, r.automation_id FROM automation_runs r LEFT JOIN automations a ON a.id = r.automation_id
                 WHERE r.tenant_id = ?1 AND r.status = 'failed' ORDER BY r.id DESC LIMIT 5",
            )?;
            let failures = s
                .query_map([&tid], |r| {
                    Ok(json!({"id": r.get::<_, i64>(0)?, "automation": r.get::<_, Option<String>>(1)?, "status": r.get::<_, String>(2)?,
                        "error": r.get::<_, Option<String>>(3)?, "started_at": r.get::<_, String>(4)?, "automation_id": r.get::<_, i64>(5)?}))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            let wh_failed: i64 = c.query_row(
                "SELECT COUNT(*) FROM webhook_deliveries WHERE tenant_id = ?1 AND status IS NULL AND created_at >= ?2",
                params![tid, day_ago],
                |r| r.get(0),
            )?;
            let outbox: i64 = c.query_row("SELECT COUNT(*) FROM outbox WHERE tenant_id = ?1", [&tid], |r| r.get(0))?;
            // 直近14日のレコード作成数（日別）
            let mut s = c.prepare(
                "SELECT substr(created_at, 1, 10) AS d, COUNT(*) FROM records WHERE tenant_id = ?1 AND created_at >= ?2 GROUP BY d ORDER BY d",
            )?;
            let activity = s
                .query_map(params![tid, week_ago], |r| Ok(json!({"date": r.get::<_, String>(0)?, "created": r.get::<_, i64>(1)?})))?
                .collect::<Result<Vec<_>, _>>()?;
            let mut s = c.prepare(
                "SELECT a.id, a.name, a.icon, COUNT(r.id) AS n FROM apps a LEFT JOIN records r ON r.app_id = a.id AND r.tenant_id = a.tenant_id
                 WHERE a.tenant_id = ?1 GROUP BY a.id ORDER BY n DESC LIMIT 8",
            )?;
            let top = s
                .query_map([&tid], |r| Ok(json!({"id": r.get::<_, i64>(0)?, "name": r.get::<_, String>(1)?, "icon": r.get::<_, String>(2)?, "records": r.get::<_, i64>(3)?})))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(json!({
                "counts": {"apps": apps, "records": records, "comments": comments, "views": views, "groups": groups,
                           "files": files.0, "automations": autos.0, "automations_enabled": autos.1},
                "storage": {"files_bytes": files.1},
                "runs_24h": runs, "recent_failures": failures, "webhook_failures_24h": wh_failed, "outbox_pending": outbox,
                "activity": activity, "top_apps": top,
            }))
        })
        .await?;
    let tid = ctx.tid.clone();
    let (members, tokens): (i64, i64) = st
        .store
        .control
        .read(move |c| {
            Ok((
                c.query_row("SELECT COUNT(*) FROM memberships WHERE tenant_id = ?1", [&tid], |r| r.get(0))?,
                c.query_row("SELECT COUNT(*) FROM api_tokens WHERE tenant_id = ?1", [&tid], |r| r.get(0))?,
            ))
        })
        .await?;
    v["counts"]["members"] = json!(members);
    v["counts"]["api_tokens"] = json!(tokens);
    v["storage"]["db_bytes"] = json!(st.store.tenant_db_size(&ctx.tid));
    v["storage"]["files_dir_bytes"] = json!(dir_size(&st.store.files_dir(&ctx.tid)));
    let ai = ai::load_settings(&ctx.db, &ctx.tid).await?;
    v["ai"] = json!({"enabled": ai.enabled, "provider": ai.provider, "model": ai.model});
    v["system"] = json!({
        "version": env!("CARGO_PKG_VERSION"), "auth_mode": st.config.auth_mode, "mail": st.config.mail_mode,
        "public_url": st.config.public_url, "data_dir": std::fs::canonicalize(&st.config.data_dir).unwrap_or(st.config.data_dir.clone()).display().to_string(),
        "webhook_allow_private": st.config.webhook_allow_private,
    });
    Ok(Json(v))
}

// ---------- バックアップ（テナントDBのスナップショット。添付ファイル files/ は含まない） ----------

/// 保持する世代数（新しい順にこの件数だけ残す）
const BACKUP_KEEP: usize = 14;

fn backups_dir(st: &AppState, tid: &str) -> PathBuf {
    st.config.data_dir.join("backups").join(tid)
}

fn backup_name_at(t: chrono::DateTime<chrono::Utc>) -> String {
    format!("{}.sqlite3", t.format("%Y%m%d-%H%M%S"))
}

/// 生成名（YYYYMMDD-HHMMSS.sqlite3）のみ許可する。パス区切り・余分な文字は弾く
fn is_valid_backup_name(name: &str) -> bool {
    let b = name.as_bytes();
    b.len() == 23
        && b[8] == b'-'
        && b[..8].iter().all(|c| c.is_ascii_digit())
        && b[9..15].iter().all(|c| c.is_ascii_digit())
        && &b[15..] == b".sqlite3"
}

/// (名前, サイズ, 作成日時RFC3339) を新しい順に返す
fn backup_entries(dir: &Path) -> Vec<(String, u64, String)> {
    let mut v: Vec<(String, u64, String)> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if !is_valid_backup_name(&name) {
                continue;
            }
            if let Ok(m) = e.metadata() {
                if !m.is_file() {
                    continue;
                }
                let created = m
                    .modified()
                    .ok()
                    .map(|t| chrono::DateTime::<chrono::Utc>::from(t).to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
                    .unwrap_or_default();
                v.push((name, m.len(), created));
            }
        }
    }
    v.sort_by(|a, b| b.0.cmp(&a.0));
    v
}

fn prune_backups(dir: &Path) {
    for (name, _, _) in backup_entries(dir).into_iter().skip(BACKUP_KEEP) {
        let _ = std::fs::remove_file(dir.join(name));
    }
}

/// VACUUM INTO で一貫性のあるスナップショットを作る（手動・自動共通）
async fn create_backup_for(st: &AppState, tid: &str, db: &Db) -> AppResult<Value> {
    let dir = backups_dir(st, tid);
    let mut name = String::new();
    let mut path = PathBuf::new();
    for _ in 0..5 {
        name = backup_name_at(chrono::Utc::now());
        path = dir.join(&name);
        if !path.exists() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    }
    if path.exists() {
        return Err(AppError::Internal("backup file already exists".into()));
    }
    let created_at = now();
    let sql_path = path.display().to_string().replace('\'', "''");
    let p2 = path.clone();
    let size = db
        .call(move |c| {
            if let Some(parent) = p2.parent() {
                std::fs::create_dir_all(parent)?;
            }
            c.execute_batch(&format!("VACUUM INTO '{sql_path}'"))?;
            Ok(std::fs::metadata(&p2)?.len())
        })
        .await?;
    prune_backups(&dir);
    Ok(json!({"name": name, "size": size, "created_at": created_at, "includes_files": false}))
}

pub async fn create_backup(State(st): State<AppState>, ctx: TenantCtx) -> AppResult<Json<Value>> {
    ctx.require_session()?;
    ctx.require_admin()?;
    let v = create_backup_for(&st, &ctx.tid, &ctx.db).await?;
    let (tid, uid) = (ctx.tid.clone(), ctx.user.id.clone());
    let target = v["name"].as_str().unwrap_or("").to_string();
    let size = v["size"].clone();
    ctx.db.call(move |c| audit(c, &tid, &uid, "backup.create", &target, json!({"size": size}))).await?;
    Ok(Json(v))
}

pub async fn list_backups(State(st): State<AppState>, ctx: TenantCtx) -> AppResult<Json<Value>> {
    ctx.require_admin()?;
    let entries = backup_entries(&backups_dir(&st, &ctx.tid));
    let backups: Vec<Value> = entries.iter().map(|(name, size, created_at)| json!({"name": name, "size": size, "created_at": created_at})).collect();
    let last_success_at = backups.first().and_then(|b| b["created_at"].as_str()).filter(|s| !s.is_empty()).map(String::from);
    Ok(Json(json!({"backups": backups, "includes_files": false, "last_success_at": last_success_at})))
}

pub async fn download_backup(State(st): State<AppState>, ctx: TenantCtx, AxumPath((_, name)): AxumPath<(String, String)>) -> AppResult<Response> {
    ctx.require_session()?;
    ctx.require_admin()?;
    if !is_valid_backup_name(&name) {
        return Err(AppError::NotFound);
    }
    let path = backups_dir(&st, &ctx.tid).join(&name);
    let size = tokio::fs::metadata(&path).await.map(|m| m.len()).map_err(|_| AppError::NotFound)?;
    let (tid, uid) = (ctx.tid.clone(), ctx.user.id.clone());
    let name2 = name.clone();
    ctx.db.call(move |c| audit(c, &tid, &uid, "backup.download", &name2, json!({"size": size}))).await?;
    // ファイル全体をメモリに載せずストリーミングで返す
    use tower::ServiceExt;
    let svc = tower_http::services::ServeFile::new(path);
    let resp = svc
        .oneshot(axum::http::Request::new(axum::body::Body::empty()))
        .await
        .map_err(|e| AppError::Internal(format!("backup download: {e:?}")))?;
    if resp.status() != axum::http::StatusCode::OK {
        return Err(AppError::NotFound);
    }
    let (mut parts, body) = resp.into_parts();
    parts.headers.insert(header::CONTENT_TYPE, "application/vnd.sqlite3".parse().expect("static header"));
    parts.headers.insert(
        header::CONTENT_DISPOSITION,
        format!("attachment; filename=\"{name}\"").parse().expect("static header"),
    );
    Ok(axum::response::Response::from_parts(parts, axum::body::Body::new(body)).into_response())
}

/// 日次メンテナンス: 全テナントの自動バックアップ＋400日より古い監査ログの削除
pub async fn run_daily_maintenance(st: AppState) {
    let tids: Vec<String> = match st
        .store
        .control
        .read(|c| {
            let mut s = c.prepare("SELECT id FROM tenants ORDER BY id")?;
            let rows = s.query_map([], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .await
    {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!("daily maintenance: list tenants failed: {e:?}");
            return;
        }
    };
    let cutoff = (chrono::Utc::now() - chrono::Duration::days(400)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    for tid in tids {
        let db = match st.store.tenant(&tid) {
            Ok(d) => d,
            Err(e) => {
                tracing::warn!("daily maintenance: tenant {tid} skipped: {e:?}");
                continue;
            }
        };
        let (t2, cut2) = (tid.clone(), cutoff.clone());
        if let Err(e) = db
            .call(move |c| {
                c.execute("DELETE FROM audit_logs WHERE tenant_id = ?1 AND created_at < ?2", params![t2, cut2])?;
                Ok(())
            })
            .await
        {
            tracing::warn!("daily maintenance: audit pruning failed for tenant {tid}: {e:?}");
        }
        // 孤児ファイルの削除: レコードにも変更履歴にも参照されておらず24時間以上前のもの。
        // files.record_id が残っているもの（履歴から復元されうるもの含む）は削除しない。
        let orphan_cutoff = (chrono::Utc::now() - chrono::Duration::hours(24)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let (t3, cut3) = (tid.clone(), orphan_cutoff);
        match db
            .call(move |c| {
                let ids: Vec<String> = {
                    let mut s = c.prepare(
                        "SELECT f.id FROM files f WHERE f.tenant_id = ?1 AND f.created_at < ?2 AND f.record_id IS NULL \
                         AND NOT EXISTS (SELECT 1 FROM records r, json_each(r.data) j, json_each(j.value) ff \
                             WHERE r.tenant_id = f.tenant_id AND r.app_id = f.app_id AND j.type = 'array' AND ff.type = 'object' \
                             AND json_extract(ff.value, '$.id') = f.id) \
                         AND NOT EXISTS (SELECT 1 FROM record_history h WHERE h.tenant_id = f.tenant_id AND h.app_id = f.app_id \
                             AND h.detail LIKE '%' || f.id || '%')",
                    )?;
                    let x = s.query_map(params![t3, cut3], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?; x
                };
                for id in &ids {
                    c.execute("DELETE FROM files WHERE tenant_id = ?1 AND id = ?2", params![t3, id])?;
                }
                Ok(ids)
            })
            .await
        {
            Ok(ids) => {
                if !ids.is_empty() {
                    let dir = st.store.files_dir(&tid);
                    for id in &ids {
                        if is_valid_id(id) {
                            let _ = tokio::fs::remove_file(dir.join(id)).await;
                        }
                    }
                    tracing::info!("daily maintenance: deleted {} orphan files for tenant {tid}", ids.len());
                }
            }
            Err(e) => tracing::warn!("daily maintenance: orphan file cleanup failed for tenant {tid}: {e:?}"),
        }
        match create_backup_for(&st, &tid, &db).await {
            Ok(v) => tracing::info!("daily backup created for tenant {tid}: {}", v["name"]),
            Err(e) => tracing::warn!("daily backup failed for tenant {tid}: {e:?}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backup_name_validation() {
        assert!(is_valid_backup_name("20261212-143000.sqlite3"));
        assert!(is_valid_backup_name("19700101-000000.sqlite3"));
        assert!(!is_valid_backup_name("../20261212-143000.sqlite3"));
        assert!(!is_valid_backup_name("..\\20261212-143000.sqlite3"));
        assert!(!is_valid_backup_name("20261212-143000.sqlite3 "));
        assert!(!is_valid_backup_name(" 20261212-143000.sqlite3"));
        assert!(!is_valid_backup_name("2026121-143000.sqlite3"));
        assert!(!is_valid_backup_name("20261212_143000.sqlite3"));
        assert!(!is_valid_backup_name("20261212-14300.sqlite3"));
        assert!(!is_valid_backup_name("20261212-143000.db"));
        assert!(!is_valid_backup_name("abcdefgh-ijklmn.sqlite3"));
        assert!(!is_valid_backup_name(""));
        assert!(!is_valid_backup_name("日本語日本語12-143000.sqlite3"));
    }
}

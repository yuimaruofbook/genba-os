//! 管理コンソール用の集計（組織の利用状況・自動化の健全性・ストレージ）

use axum::{extract::State, Json};
use rusqlite::params;
use serde_json::{json, Value};

use crate::{ai, auth::TenantCtx, error::AppResult, AppState};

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

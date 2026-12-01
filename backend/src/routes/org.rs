//! 組織管理: メンバー・グループ・招待・APIトークン・監査ログ・通知・ダッシュボード集計

use std::collections::{HashMap, HashSet};

use axum::{
    extract::{Path, Query, State},
    Json,
};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{
    auth::TenantCtx,
    db::audit,
    error::{bad, AppError, AppResult},
    model::list_apps,
    perm,
    util::{is_valid_id, new_id, now, now_plus_days, random_token, sha256_hex},
    AppState,
};

#[derive(Serialize, Clone, Debug)]
pub struct Member {
    pub id: String,
    pub name: String,
    pub email: String,
    pub role: String,
}

pub async fn members_of(st: &AppState, tid: &str) -> AppResult<Vec<Member>> {
    let tid = tid.to_string();
    st.store
        .control
        .read(move |c| {
            let mut s = c.prepare(
                "SELECT u.id, u.name, u.email, m.role FROM memberships m JOIN users u ON u.id = m.user_id WHERE m.tenant_id = ?1 ORDER BY u.name",
            )?;
            let rows = s
                .query_map([&tid], |r| Ok(Member { id: r.get(0)?, name: r.get(1)?, email: r.get(2)?, role: r.get(3)? }))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .await
}

pub async fn member_ids(st: &AppState, tid: &str) -> AppResult<HashSet<String>> {
    Ok(members_of(st, tid).await?.into_iter().map(|m| m.id).collect())
}

pub async fn tenant_info(State(st): State<AppState>, ctx: TenantCtx) -> AppResult<Json<Value>> {
    let tid = ctx.tid.clone();
    let name: String = st
        .store
        .control
        .read(move |c| Ok(c.query_row("SELECT name FROM tenants WHERE id = ?1", [&tid], |r| r.get(0))?))
        .await?;
    let ai = crate::ai::load_settings(&ctx.db, &ctx.tid).await?;
    Ok(Json(json!({"id": ctx.tid, "name": name, "role": ctx.role, "groups": ctx.groups, "ai_enabled": ai.enabled && !ai.model.is_empty()})))
}

#[derive(Deserialize)]
pub struct NameReq {
    name: String,
}

pub async fn update_tenant(State(st): State<AppState>, ctx: TenantCtx, Json(r): Json<NameReq>) -> AppResult<Json<Value>> {
    ctx.require_admin()?;
    let name = r.name.trim().to_string();
    if name.is_empty() || name.chars().count() > 100 {
        return Err(bad("組織名を1〜100文字で入力してください"));
    }
    let (tid, n2) = (ctx.tid.clone(), name.clone());
    st.store.control.call(move |c| Ok(c.execute("UPDATE tenants SET name = ?1 WHERE id = ?2", params![n2, tid])?)).await?;
    let (tid, uid) = (ctx.tid.clone(), ctx.user.id.clone());
    ctx.db.call(move |c| audit(c, &tid, &uid, "tenant.update", "", json!({"name": name}))).await?;
    Ok(Json(json!({"ok": true})))
}

pub async fn list_members(State(st): State<AppState>, ctx: TenantCtx) -> AppResult<Json<Value>> {
    let members = members_of(&st, &ctx.tid).await?;
    Ok(Json(json!({"members": members})))
}

#[derive(Deserialize)]
pub struct RoleReq {
    role: String,
}

fn owner_count(c: &rusqlite::Connection, tid: &str) -> AppResult<i64> {
    Ok(c.query_row("SELECT COUNT(*) FROM memberships WHERE tenant_id = ?1 AND role = 'owner'", [tid], |r| r.get(0))?)
}

pub async fn update_member(
    State(st): State<AppState>,
    ctx: TenantCtx,
    Path((_, uid)): Path<(String, String)>,
    Json(r): Json<RoleReq>,
) -> AppResult<Json<Value>> {
    ctx.require_admin()?;
    if !matches!(r.role.as_str(), "owner" | "admin" | "member") {
        return Err(bad("ロールが不正です"));
    }
    if r.role == "owner" && ctx.role != "owner" {
        return Err(AppError::Forbidden("オーナー権限を付与できるのはオーナーのみです".into()));
    }
    let (tid, u2, role, my_role) = (ctx.tid.clone(), uid.clone(), r.role.clone(), ctx.role.clone());
    st.store
        .control
        .call(move |c| {
            let cur: String = c
                .query_row("SELECT role FROM memberships WHERE tenant_id = ?1 AND user_id = ?2", [&tid, &u2], |r| r.get(0))
                .optional()?
                .ok_or(AppError::NotFound)?;
            if cur == "owner" && my_role != "owner" {
                return Err(AppError::Forbidden("オーナーのロールを変更できるのはオーナーのみです".into()));
            }
            if cur == "owner" && role != "owner" && owner_count(c, &tid)? <= 1 {
                return Err(bad("最後のオーナーのロールは変更できません"));
            }
            c.execute("UPDATE memberships SET role = ?1 WHERE tenant_id = ?2 AND user_id = ?3", params![role, tid, u2])?;
            Ok(())
        })
        .await?;
    let (tid, me) = (ctx.tid.clone(), ctx.user.id.clone());
    ctx.db.call(move |c| audit(c, &tid, &me, "member.role", &uid, json!({"role": r.role}))).await?;
    Ok(Json(json!({"ok": true})))
}

pub async fn remove_member(
    State(st): State<AppState>,
    ctx: TenantCtx,
    Path((_, uid)): Path<(String, String)>,
) -> AppResult<Json<Value>> {
    if uid != ctx.user.id {
        ctx.require_admin()?;
    }
    let (tid, u2, my_role) = (ctx.tid.clone(), uid.clone(), ctx.role.clone());
    st.store
        .control
        .call(move |c| {
            let cur: String = c
                .query_row("SELECT role FROM memberships WHERE tenant_id = ?1 AND user_id = ?2", [&tid, &u2], |r| r.get(0))
                .optional()?
                .ok_or(AppError::NotFound)?;
            if cur == "owner" {
                if my_role != "owner" {
                    return Err(AppError::Forbidden("オーナーを削除できるのはオーナーのみです".into()));
                }
                if owner_count(c, &tid)? <= 1 {
                    return Err(bad("最後のオーナーは削除できません"));
                }
            }
            c.execute("DELETE FROM memberships WHERE tenant_id = ?1 AND user_id = ?2", [&tid, &u2])?;
            c.execute("DELETE FROM api_tokens WHERE tenant_id = ?1 AND user_id = ?2", [&tid, &u2])?;
            Ok(())
        })
        .await?;
    let (tid, me) = (ctx.tid.clone(), ctx.user.id.clone());
    ctx.db
        .call(move |c| {
            c.execute("DELETE FROM group_members WHERE tenant_id = ?1 AND user_id = ?2", [&tid, &uid])?;
            audit(c, &tid, &me, "member.remove", &uid, json!({}))
        })
        .await?;
    Ok(Json(json!({"ok": true})))
}

// ---------- グループ ----------

pub async fn list_groups(ctx: TenantCtx) -> AppResult<Json<Value>> {
    let tid = ctx.tid.clone();
    let groups = ctx
        .db
        .read(move |c| {
            let mut members: HashMap<String, Vec<String>> = HashMap::new();
            let mut s = c.prepare("SELECT group_id, user_id FROM group_members WHERE tenant_id = ?1")?;
            for r in s.query_map([&tid], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
                let (g, u) = r?;
                members.entry(g).or_default().push(u);
            }
            let mut s = c.prepare("SELECT id, name FROM groups WHERE tenant_id = ?1 ORDER BY name")?;
            let rows = s
                .query_map([&tid], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows
                .into_iter()
                .map(|(id, name)| {
                    let m = members.remove(&id).unwrap_or_default();
                    json!({"id": id, "name": name, "members": m})
                })
                .collect::<Vec<_>>())
        })
        .await?;
    Ok(Json(json!({"groups": groups})))
}

#[derive(Deserialize)]
pub struct GroupReq {
    name: String,
    #[serde(default)]
    members: Vec<String>,
}

async fn save_group(st: &AppState, ctx: &TenantCtx, gid: Option<String>, r: GroupReq) -> AppResult<String> {
    ctx.require_admin()?;
    let name = r.name.trim().to_string();
    if name.is_empty() || name.chars().count() > 100 {
        return Err(bad("グループ名を1〜100文字で入力してください"));
    }
    let valid = member_ids(st, &ctx.tid).await?;
    if r.members.iter().any(|m| !valid.contains(m)) {
        return Err(bad("組織に所属していないユーザーが含まれています"));
    }
    let (tid, me) = (ctx.tid.clone(), ctx.user.id.clone());
    ctx.db
        .call(move |c| {
            let tx = c.transaction()?;
            let id = match gid {
                Some(id) => {
                    let n = tx.execute("UPDATE groups SET name = ?1 WHERE tenant_id = ?2 AND id = ?3", params![name, tid, id])?;
                    if n == 0 {
                        return Err(AppError::NotFound);
                    }
                    tx.execute("DELETE FROM group_members WHERE tenant_id = ?1 AND group_id = ?2", [&tid, &id])?;
                    id
                }
                None => {
                    let id = new_id();
                    tx.execute(
                        "INSERT INTO groups (id, tenant_id, name, created_at) VALUES (?1, ?2, ?3, ?4)",
                        params![id, tid, name, now()],
                    )?;
                    id
                }
            };
            for m in r.members.iter().collect::<HashSet<_>>() {
                tx.execute(
                    "INSERT INTO group_members (tenant_id, group_id, user_id) VALUES (?1, ?2, ?3)",
                    params![tid, id, m],
                )?;
            }
            audit(&tx, &tid, &me, "group.save", &id, json!({"name": name, "members": r.members}))?;
            tx.commit()?;
            Ok(id)
        })
        .await
}

pub async fn create_group(State(st): State<AppState>, ctx: TenantCtx, Json(r): Json<GroupReq>) -> AppResult<Json<Value>> {
    let id = save_group(&st, &ctx, None, r).await?;
    Ok(Json(json!({"id": id})))
}

pub async fn update_group(
    State(st): State<AppState>,
    ctx: TenantCtx,
    Path((_, gid)): Path<(String, String)>,
    Json(r): Json<GroupReq>,
) -> AppResult<Json<Value>> {
    let id = save_group(&st, &ctx, Some(gid), r).await?;
    Ok(Json(json!({"id": id})))
}

pub async fn delete_group(ctx: TenantCtx, Path((_, gid)): Path<(String, String)>) -> AppResult<Json<Value>> {
    ctx.require_admin()?;
    let (tid, me) = (ctx.tid.clone(), ctx.user.id.clone());
    ctx.db
        .call(move |c| {
            c.execute("DELETE FROM group_members WHERE tenant_id = ?1 AND group_id = ?2", [&tid, &gid])?;
            c.execute("DELETE FROM groups WHERE tenant_id = ?1 AND id = ?2", [&tid, &gid])?;
            audit(c, &tid, &me, "group.delete", &gid, json!({}))
        })
        .await?;
    Ok(Json(json!({"ok": true})))
}

// ---------- 招待 ----------

pub async fn list_invites(State(st): State<AppState>, ctx: TenantCtx) -> AppResult<Json<Value>> {
    ctx.require_admin()?;
    let tid = ctx.tid.clone();
    let rows = st
        .store
        .control
        .read(move |c| {
            let mut s = c.prepare(
                "SELECT token, role, created_at, expires_at, max_uses, uses FROM invites WHERE tenant_id = ?1 AND expires_at > ?2 ORDER BY created_at DESC",
            )?;
            let rows = s
                .query_map(params![tid, now()], |r| {
                    Ok(json!({
                        "token": r.get::<_, String>(0)?, "role": r.get::<_, String>(1)?,
                        "created_at": r.get::<_, String>(2)?, "expires_at": r.get::<_, String>(3)?,
                        "max_uses": r.get::<_, i64>(4)?, "uses": r.get::<_, i64>(5)?,
                    }))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .await?;
    Ok(Json(json!({"invites": rows})))
}

#[derive(Deserialize)]
pub struct InviteReq {
    #[serde(default = "default_role")]
    role: String,
    #[serde(default = "default_uses")]
    max_uses: i64,
    #[serde(default = "default_days")]
    days: i64,
}
fn default_role() -> String {
    "member".into()
}
fn default_uses() -> i64 {
    10
}
fn default_days() -> i64 {
    7
}

pub async fn create_invite(State(st): State<AppState>, ctx: TenantCtx, Json(r): Json<InviteReq>) -> AppResult<Json<Value>> {
    ctx.require_admin()?;
    if !matches!(r.role.as_str(), "admin" | "member") {
        return Err(bad("招待できるロールは admin / member です"));
    }
    let token = random_token();
    let (tid, me, t2) = (ctx.tid.clone(), ctx.user.id.clone(), token.clone());
    let max_uses = r.max_uses.clamp(1, 1000);
    let days = r.days.clamp(1, 30);
    st.store
        .control
        .call(move |c| {
            Ok(c.execute(
                "INSERT INTO invites (token, tenant_id, role, created_by, created_at, expires_at, max_uses) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![t2, tid, r.role, me, now(), now_plus_days(days), max_uses],
            )?)
        })
        .await?;
    Ok(Json(json!({"token": token})))
}

pub async fn delete_invite(State(st): State<AppState>, ctx: TenantCtx, Path((_, token)): Path<(String, String)>) -> AppResult<Json<Value>> {
    ctx.require_admin()?;
    let tid = ctx.tid.clone();
    st.store
        .control
        .call(move |c| Ok(c.execute("DELETE FROM invites WHERE tenant_id = ?1 AND token = ?2", [&tid, &token])?))
        .await?;
    Ok(Json(json!({"ok": true})))
}

// ---------- APIトークン ----------

pub async fn list_tokens(State(st): State<AppState>, ctx: TenantCtx) -> AppResult<Json<Value>> {
    let (tid, uid) = (ctx.tid.clone(), ctx.user.id.clone());
    let rows = st
        .store
        .control
        .read(move |c| {
            let mut s = c.prepare(
                "SELECT id, name, created_at, last_used_at FROM api_tokens WHERE tenant_id = ?1 AND user_id = ?2 ORDER BY created_at DESC",
            )?;
            let rows = s
                .query_map([&tid, &uid], |r| {
                    Ok(json!({"id": r.get::<_, String>(0)?, "name": r.get::<_, String>(1)?, "created_at": r.get::<_, String>(2)?, "last_used_at": r.get::<_, Option<String>>(3)?}))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .await?;
    Ok(Json(json!({"tokens": rows})))
}

pub async fn create_token(State(st): State<AppState>, ctx: TenantCtx, Json(r): Json<NameReq>) -> AppResult<Json<Value>> {
    if ctx.user.token_tenant.is_some() {
        return Err(AppError::Forbidden("APIトークンでAPIトークンは作成できません".into()));
    }
    let name = r.name.trim().to_string();
    if name.is_empty() || name.chars().count() > 100 {
        return Err(bad("トークン名を1〜100文字で入力してください"));
    }
    let token = format!("gos_{}", random_token());
    let (tid, uid, hash) = (ctx.tid.clone(), ctx.user.id.clone(), sha256_hex(&token));
    st.store
        .control
        .call(move |c| {
            Ok(c.execute(
                "INSERT INTO api_tokens (id, token_hash, user_id, tenant_id, name, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![new_id(), hash, uid, tid, name, now()],
            )?)
        })
        .await?;
    Ok(Json(json!({"token": token})))
}

pub async fn delete_token(State(st): State<AppState>, ctx: TenantCtx, Path((_, id)): Path<(String, String)>) -> AppResult<Json<Value>> {
    if !is_valid_id(&id) {
        return Err(AppError::NotFound);
    }
    let (tid, uid) = (ctx.tid.clone(), ctx.user.id.clone());
    st.store
        .control
        .call(move |c| {
            Ok(c.execute("DELETE FROM api_tokens WHERE tenant_id = ?1 AND user_id = ?2 AND id = ?3", [&tid, &uid, &id])?)
        })
        .await?;
    Ok(Json(json!({"ok": true})))
}

// ---------- 監査ログ ----------

#[derive(Deserialize)]
pub struct PageQ {
    #[serde(default)]
    before: Option<i64>,
    #[serde(default)]
    unread: Option<bool>,
}

pub async fn audit_logs(ctx: TenantCtx, Query(q): Query<PageQ>) -> AppResult<Json<Value>> {
    ctx.require_admin()?;
    let tid = ctx.tid.clone();
    let rows = ctx
        .db
        .read(move |c| {
            let mut s = c.prepare(
                "SELECT id, user_id, action, target, detail, created_at FROM audit_logs WHERE tenant_id = ?1 AND id < ?2 ORDER BY id DESC LIMIT 100",
            )?;
            let rows = s
                .query_map(params![tid, q.before.unwrap_or(i64::MAX)], |r| {
                    let d: String = r.get(4)?;
                    Ok(json!({"id": r.get::<_, i64>(0)?, "user_id": r.get::<_, String>(1)?, "action": r.get::<_, String>(2)?,
                        "target": r.get::<_, String>(3)?, "detail": serde_json::from_str::<Value>(&d).unwrap_or(Value::Null),
                        "created_at": r.get::<_, String>(5)?}))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .await?;
    Ok(Json(json!({"logs": rows})))
}

// ---------- 通知 ----------

pub async fn list_notifications(ctx: TenantCtx, Query(q): Query<PageQ>) -> AppResult<Json<Value>> {
    let (tid, uid) = (ctx.tid.clone(), ctx.user.id.clone());
    let v = ctx
        .db
        .read(move |c| {
            let unread_only = q.unread.unwrap_or(false);
            let mut s = c.prepare(
                "SELECT id, kind, title, body, link, is_read, created_at FROM notifications WHERE tenant_id = ?1 AND user_id = ?2 AND id < ?3 AND (?4 = 0 OR is_read = 0) ORDER BY id DESC LIMIT 50",
            )?;
            let rows = s
                .query_map(params![tid, uid, q.before.unwrap_or(i64::MAX), unread_only as i64], |r| {
                    let l: String = r.get(4)?;
                    Ok(json!({"id": r.get::<_, i64>(0)?, "kind": r.get::<_, String>(1)?, "title": r.get::<_, String>(2)?,
                        "body": r.get::<_, String>(3)?, "link": serde_json::from_str::<Value>(&l).unwrap_or(Value::Null),
                        "read": r.get::<_, i64>(5)? != 0, "created_at": r.get::<_, String>(6)?}))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            let unread: i64 = c.query_row(
                "SELECT COUNT(*) FROM notifications WHERE tenant_id = ?1 AND user_id = ?2 AND is_read = 0",
                [&tid, &uid],
                |r| r.get(0),
            )?;
            Ok(json!({"notifications": rows, "unread": unread}))
        })
        .await?;
    Ok(Json(v))
}

#[derive(Deserialize)]
pub struct ReadReq {
    #[serde(default)]
    ids: Vec<i64>,
    #[serde(default)]
    all: bool,
}

pub async fn read_notifications(ctx: TenantCtx, Json(r): Json<ReadReq>) -> AppResult<Json<Value>> {
    let (tid, uid) = (ctx.tid.clone(), ctx.user.id.clone());
    ctx.db
        .call(move |c| {
            if r.all {
                c.execute("UPDATE notifications SET is_read = 1 WHERE tenant_id = ?1 AND user_id = ?2", [&tid, &uid])?;
            } else {
                let ids = serde_json::to_string(&r.ids)?;
                c.execute(
                    "UPDATE notifications SET is_read = 1 WHERE tenant_id = ?1 AND user_id = ?2 AND id IN (SELECT value FROM json_each(?3))",
                    params![tid, uid, ids],
                )?;
            }
            Ok(())
        })
        .await?;
    Ok(Json(json!({"ok": true})))
}

// ---------- ダッシュボード ----------

pub async fn stats(ctx: TenantCtx) -> AppResult<Json<Value>> {
    let (tid, actor) = (ctx.tid.clone(), ctx.actor());
    let v = ctx
        .db
        .read(move |c| {
            let apps = list_apps(c, &tid)?;
            let mut out = Vec::new();
            let mut assigned_total = 0i64;
            for app in apps {
                let perms = perm::compute(&actor, &app);
                if !perms.view {
                    continue;
                }
                let access = perm::Access::build(c, &tid, &actor, &app, &perms)?;
                let mut ps: Vec<rusqlite::types::Value> = vec![tid.clone().into(), app.id.into()];
                let acc = access.sql(&mut ps);
                let total: i64 = c.query_row(
                    &format!("SELECT COUNT(*) FROM records WHERE tenant_id = ? AND app_id = ? AND {acc}"),
                    rusqlite::params_from_iter(ps.iter()),
                    |r| r.get(0),
                )?;
                let assigned: i64 = c.query_row(
                    "SELECT COUNT(*) FROM records WHERE tenant_id = ?1 AND app_id = ?2 AND EXISTS (SELECT 1 FROM json_each(records.assignees) WHERE value = ?3)",
                    params![tid, app.id, actor.uid],
                    |r| r.get(0),
                )?;
                let week_ago = (chrono::Utc::now() - chrono::Duration::days(7))
                    .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
                let mut ps: Vec<rusqlite::types::Value> = vec![tid.clone().into(), app.id.into(), week_ago.into()];
                let acc = access.sql(&mut ps);
                let recent: i64 = c.query_row(
                    &format!("SELECT COUNT(*) FROM records WHERE tenant_id = ? AND app_id = ? AND created_at >= ? AND {acc}"),
                    rusqlite::params_from_iter(ps.iter()),
                    |r| r.get(0),
                )?;
                assigned_total += assigned;
                out.push(json!({"id": app.id, "name": app.name, "icon": app.icon, "total": total, "assigned": assigned, "recent": recent}));
            }
            Ok(json!({"apps": out, "assigned_total": assigned_total}))
        })
        .await?;
    Ok(Json(v))
}

// ---------- 通知設定 ----------

#[derive(Deserialize, Serialize)]
pub struct NotifPrefs {
    email_assigned: bool,
    email_mention: bool,
    email_comment: bool,
    email_status: bool,
}

pub async fn get_notification_prefs(State(st): State<AppState>, ctx: TenantCtx) -> AppResult<Json<Value>> {
    let (tid, uid) = (ctx.tid.clone(), ctx.user.id.clone());
    let p = ctx
        .db
        .read(move |c| {
            Ok(c.query_row(
                "SELECT email_assigned, email_mention, email_comment, email_status FROM notification_prefs WHERE tenant_id = ?1 AND user_id = ?2",
                [&tid, &uid],
                |r| Ok(NotifPrefs { email_assigned: r.get::<_, i64>(0)? != 0, email_mention: r.get::<_, i64>(1)? != 0, email_comment: r.get::<_, i64>(2)? != 0, email_status: r.get::<_, i64>(3)? != 0 }),
            )
            .optional()?
            .unwrap_or(NotifPrefs { email_assigned: true, email_mention: true, email_comment: false, email_status: true }))
        })
        .await?;
    let mut v = serde_json::to_value(p)?;
    v["mail_enabled"] = json!(st.config.mail_mode != "off");
    Ok(Json(v))
}

pub async fn put_notification_prefs(ctx: TenantCtx, Json(p): Json<NotifPrefs>) -> AppResult<Json<Value>> {
    let (tid, uid) = (ctx.tid.clone(), ctx.user.id.clone());
    ctx.db
        .call(move |c| {
            c.execute(
                "INSERT INTO notification_prefs (tenant_id, user_id, email_assigned, email_mention, email_comment, email_status) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT (tenant_id, user_id) DO UPDATE SET email_assigned = excluded.email_assigned, email_mention = excluded.email_mention, email_comment = excluded.email_comment, email_status = excluded.email_status",
                params![tid, uid, p.email_assigned as i64, p.email_mention as i64, p.email_comment as i64, p.email_status as i64],
            )?;
            Ok(())
        })
        .await?;
    Ok(Json(json!({"ok": true})))
}

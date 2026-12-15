//! 組織管理: メンバー・グループ・招待・APIトークン・監査ログ・通知・ダッシュボード集計

use std::collections::{HashMap, HashSet};

use axum::{
    extract::{Path, Query, State},
    http::header,
    response::{IntoResponse, Response},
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
    // AI 設定が復号できない等で読み込めなくても、ホーム画面自体を落とさず「AI無効」として扱う
    let ai_enabled = match crate::ai::load_settings(&ctx.db, &ctx.tid).await {
        Ok(ai) => ai.enabled && !ai.model.is_empty(),
        Err(e) => {
            tracing::warn!("tenant_info: failed to load ai settings: {e:?}");
            false
        }
    };
    Ok(Json(json!({"id": ctx.tid, "name": name, "role": ctx.role, "groups": ctx.groups, "ai_enabled": ai_enabled})))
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

#[derive(Deserialize)]
pub struct DeleteTenantReq {
    confirm_name: String,
    #[serde(default)]
    password: Option<String>,
}

pub async fn delete_tenant(State(st): State<AppState>, ctx: TenantCtx, Json(r): Json<DeleteTenantReq>) -> AppResult<Json<Value>> {
    if ctx.user.token_tenant.is_some() {
        return Err(AppError::Forbidden("APIトークンでは組織を削除できません".into()));
    }
    if ctx.role != "owner" {
        return Err(AppError::Forbidden("組織を削除できるのはオーナーのみです".into()));
    }
    let tid = ctx.tid.clone();
    let (tid_name, tenant_count) = {
        let tid2 = tid.clone();
        st.store
            .control
            .read(move |c| {
                let name: String = c.query_row("SELECT name FROM tenants WHERE id = ?1", [&tid2], |r| r.get(0))?;
                let count: i64 = c.query_row("SELECT COUNT(*) FROM tenants", [], |r| r.get(0))?;
                Ok((name, count))
            })
            .await?
    };
    if r.confirm_name != tid_name {
        return Err(bad("組織名が一致しません"));
    }
    if st.config.auth_mode == "password" {
        let uid = ctx.user.id.clone();
        let hash: String = st
            .store
            .control
            .call(move |c| Ok(c.query_row("SELECT password_hash FROM users WHERE id = ?1", [&uid], |r| r.get(0))?))
            .await?;
        // SSO専用ユーザー（パスワード未設定）はセッション＋組織名確認で代用する
        if !crate::auth::password_hash_unusable(&hash) && !crate::auth::verify_password(r.password.clone().unwrap_or_default(), hash).await {
            return Err(bad("パスワードが正しくありません"));
        }
    } else if tenant_count <= 1 {
        return Err(bad("最後の組織は削除できません"));
    }
    let tenant_path = st.store.tenant_path(&tid);
    let files_dir = st.store.files_dir(&tid);
    let backups_dir = st.config.data_dir.join("backups").join(&tid);
    st.store.close_tenant(&tid);
    let tid2 = tid.clone();
    st.store
        .control
        .call(move |c| {
            let tx = c.transaction()?;
            tx.execute("DELETE FROM memberships WHERE tenant_id = ?1", [&tid2])?;
            tx.execute("DELETE FROM invites WHERE tenant_id = ?1", [&tid2])?;
            tx.execute("DELETE FROM api_tokens WHERE tenant_id = ?1", [&tid2])?;
            tx.execute("DELETE FROM automation_schedules WHERE tenant_id = ?1", [&tid2])?;
            tx.execute("DELETE FROM automation_hooks WHERE tenant_id = ?1", [&tid2])?;
            tx.execute("DELETE FROM tenants WHERE id = ?1", [&tid2])?;
            tx.commit()?;
            Ok(())
        })
        .await?;
    drop(ctx);
    // DB・添付・バックアップ・移行前スナップショットをすべて消す。失敗は黙殺せずエラーとして返す
    let mut targets: Vec<std::path::PathBuf> = ["", "-wal", "-shm"]
        .iter()
        .map(|s| std::path::PathBuf::from(format!("{}{s}", tenant_path.display())))
        .collect();
    targets.push(files_dir);
    targets.push(backups_dir);
    let pre_migrate_dir = st.config.data_dir.join("backups").join("pre-migrate");
    if let Ok(rd) = std::fs::read_dir(&pre_migrate_dir) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if n.starts_with(&format!("{tid}-v")) && n.ends_with(".sqlite3") {
                targets.push(e.path());
            }
        }
    }
    let mut first_err: Option<String> = None;
    for p in targets {
        if !p.exists() {
            continue;
        }
        let r = if p.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
        if let Err(e) = r {
            if first_err.is_none() {
                first_err = Some(format!("{}: {e}", p.display()));
            }
        }
    }
    if let Some(e) = first_err {
        return Err(AppError::Internal(format!("テナントデータの一部を削除できませんでした: {e}")));
    }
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

#[derive(Deserialize)]
pub struct ReassignQ {
    #[serde(default)]
    reassign_to: Option<String>,
}

pub async fn remove_member(
    State(st): State<AppState>,
    ctx: TenantCtx,
    Path((_, uid)): Path<(String, String)>,
    Query(q): Query<ReassignQ>,
) -> AppResult<Json<Value>> {
    if uid != ctx.user.id {
        ctx.require_admin()?;
    }
    // 作成した自動化がある場合は、引き継ぎ先の指定なしに削除できない
    let (tid0, u0) = (ctx.tid.clone(), uid.clone());
    let auto_names: Vec<String> = ctx
        .db
        .read(move |c| {
            let mut s = c.prepare("SELECT name FROM automations WHERE tenant_id = ?1 AND created_by = ?2 ORDER BY name")?;
            let rows = s.query_map(params![tid0, u0], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .await?;
    let reassign_to = if auto_names.is_empty() {
        None
    } else {
        let Some(target) = q.reassign_to.filter(|s| !s.is_empty()) else {
            return Err(AppError::Conflict(format!(
                "このユーザーが作成した自動化（{}）があります。引き継ぎ先（?reassign_to=<管理者・オーナーのユーザーID>）を指定してください",
                auto_names.join("、")
            )));
        };
        if target == uid {
            return Err(bad("引き継ぎ先は削除するユーザー本人以外を指定してください"));
        }
        let (tid1, t1) = (ctx.tid.clone(), target.clone());
        let role: Option<String> = st
            .store
            .control
            .read(move |c| {
                Ok(c.query_row("SELECT role FROM memberships WHERE tenant_id = ?1 AND user_id = ?2", [&tid1, &t1], |r| r.get(0)).optional()?)
            })
            .await?;
        if !matches!(role.as_deref(), Some("owner") | Some("admin")) {
            return Err(bad("引き継ぎ先はこの組織のオーナーまたは管理者を指定してください"));
        }
        Some(target)
    };
    let (tid, u2, my_role) = (ctx.tid.clone(), uid.clone(), ctx.role.clone());
    let existed = st
        .store
        .control
        .call(move |c| {
            let cur: Option<String> = c
                .query_row("SELECT role FROM memberships WHERE tenant_id = ?1 AND user_id = ?2", [&tid, &u2], |r| r.get::<_, String>(0))
                .optional()?;
            let Some(cur) = cur else {
                // すでに所属が無い場合は、テナントDB側の後片付けだけでも再実行できるよう「無かった」として返す
                return Ok(false);
            };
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
            Ok(true)
        })
        .await?;
    if !existed {
        // 所属が無くテナントDB側にも残骸が無い場合は本当に存在しないユーザーとして 404。
        // 残骸がある場合は前回の途中失敗とみなし、下の後片付けを再実行する（冪等）。
        let (tid0, u0) = (ctx.tid.clone(), uid.clone());
        let pending: bool = ctx
            .db
            .read(move |c| {
                let groups: i64 = c.query_row("SELECT COUNT(*) FROM group_members WHERE tenant_id = ?1 AND user_id = ?2", params![tid0, u0], |r| r.get(0))?;
                let autos: i64 = c.query_row("SELECT COUNT(*) FROM automations WHERE tenant_id = ?1 AND created_by = ?2", params![tid0, u0], |r| r.get(0))?;
                Ok(groups > 0 || autos > 0)
            })
            .await?;
        if !pending {
            return Err(AppError::NotFound);
        }
    }
    let (tid, me) = (ctx.tid.clone(), ctx.user.id.clone());
    ctx.db
        .call(move |c| {
            if let Some(t) = &reassign_to {
                c.execute("UPDATE automations SET created_by = ?1 WHERE tenant_id = ?2 AND created_by = ?3", params![t, tid, uid])?;
            }
            c.execute("DELETE FROM group_members WHERE tenant_id = ?1 AND user_id = ?2", [&tid, &uid])?;
            audit(c, &tid, &me, "member.remove", &uid, json!({"reassign_to": reassign_to}))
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
                "SELECT token_hash, role, created_at, expires_at, max_uses, uses FROM invites WHERE tenant_id = ?1 AND expires_at > ?2 ORDER BY created_at DESC",
            )?;
            let rows = s
                .query_map(params![tid, now()], |r| {
                    let hash = r.get::<_, String>(0)?;
                    Ok(json!({
                        "id": hash.clone(), "token_hash": hash, "role": r.get::<_, String>(1)?,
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
    let hash = sha256_hex(&token);
    let (tid, me) = (ctx.tid.clone(), ctx.user.id.clone());
    let max_uses = r.max_uses.clamp(1, 1000);
    let days = r.days.clamp(1, 30);
    let role = r.role.clone();
    let hash2 = hash.clone();
    st.store
        .control
        .call(move |c| {
            Ok(c.execute(
                "INSERT INTO invites (token_hash, tenant_id, role, created_by, created_at, expires_at, max_uses) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![hash, tid, role, me, now(), now_plus_days(days), max_uses],
            )?)
        })
        .await?;
    let (tid, me) = (ctx.tid.clone(), ctx.user.id.clone());
    ctx.db.call(move |c| audit(c, &tid, &me, "invite.create", &hash2, json!({"role": r.role, "max_uses": max_uses, "days": days}))).await?;
    // 平文トークンは作成時のこの応答で一度だけ返す
    Ok(Json(json!({"token": token})))
}

pub async fn delete_invite(State(st): State<AppState>, ctx: TenantCtx, Path((_, id)): Path<(String, String)>) -> AppResult<Json<Value>> {
    ctx.require_admin()?;
    let tid = ctx.tid.clone();
    // 画面は一覧の id（ハッシュ）で削除する。発行直後の平文トークンでも削除できるようにする
    let hash = sha256_hex(&id);
    let id2 = id.clone();
    st.store
        .control
        .call(move |c| Ok(c.execute("DELETE FROM invites WHERE tenant_id = ?1 AND (token_hash = ?2 OR token_hash = ?3)", params![tid, id, hash])?))
        .await?;
    let (tid, me) = (ctx.tid.clone(), ctx.user.id.clone());
    ctx.db.call(move |c| audit(c, &tid, &me, "invite.delete", &id2, json!({}))).await?;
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
                "SELECT id, name, created_at, last_used_at, expires_at, COALESCE(scope, 'write') FROM api_tokens WHERE tenant_id = ?1 AND user_id = ?2 ORDER BY created_at DESC",
            )?;
            let rows = s
                .query_map([&tid, &uid], |r| {
                    Ok(json!({"id": r.get::<_, String>(0)?, "name": r.get::<_, String>(1)?, "created_at": r.get::<_, String>(2)?, "last_used_at": r.get::<_, Option<String>>(3)?, "expires_at": r.get::<_, Option<String>>(4)?, "scope": r.get::<_, String>(5)?}))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .await?;
    Ok(Json(json!({"tokens": rows})))
}

#[derive(Deserialize)]
pub struct TokenCreateReq {
    name: String,
    /// 30 / 90 / 365 / null（省略時は無期限。画面は既定90日）
    #[serde(default)]
    expires_in_days: Option<Option<i64>>,
    /// "write"（省略時）/ "read"（読み取り専用）
    #[serde(default)]
    scope: Option<String>,
}

pub async fn create_token(State(st): State<AppState>, ctx: TenantCtx, Json(r): Json<TokenCreateReq>) -> AppResult<Json<Value>> {
    if ctx.user.token_tenant.is_some() {
        return Err(AppError::Forbidden("APIトークンでAPIトークンは作成できません".into()));
    }
    let name = r.name.trim().to_string();
    if name.is_empty() || name.chars().count() > 100 {
        return Err(bad("トークン名を1〜100文字で入力してください"));
    }
    let expires_at: Option<String> = match r.expires_in_days.flatten() {
        None => None,
        Some(d @ (30 | 90 | 365)) => Some(now_plus_days(d)),
        Some(_) => return Err(bad("有効期限は30日・90日・365日・無期限から選んでください")),
    };
    let scope = match r.scope.as_deref() {
        None | Some("write") => "write",
        Some("read") => "read",
        Some(_) => return Err(bad("スコープは読み書きか読み取り専用から選んでください")),
    };
    let token = format!("gos_{}", random_token());
    let (tid, uid, hash) = (ctx.tid.clone(), ctx.user.id.clone(), sha256_hex(&token));
    let token_id = new_id();
    let (token_id2, name2, exp2) = (token_id.clone(), name.clone(), expires_at.clone());
    st.store
        .control
        .call(move |c| {
            Ok(c.execute(
                "INSERT INTO api_tokens (id, token_hash, user_id, tenant_id, name, created_at, expires_at, scope) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![token_id, hash, uid, tid, name, now(), expires_at, scope],
            )?)
        })
        .await?;
    let (tid, uid) = (ctx.tid.clone(), ctx.user.id.clone());
    let (tid_id3, exp3) = (token_id2.clone(), exp2.clone());
    ctx.db.call(move |c| audit(c, &tid, &uid, "token.create", &tid_id3, json!({"name": name2, "expires_at": exp3, "scope": scope}))).await?;
    Ok(Json(json!({"token": token, "id": token_id2, "expires_at": exp2, "scope": scope})))
}

pub async fn delete_token(State(st): State<AppState>, ctx: TenantCtx, Path((_, id)): Path<(String, String)>) -> AppResult<Json<Value>> {
    if !is_valid_id(&id) {
        return Err(AppError::NotFound);
    }
    let (tid, uid) = (ctx.tid.clone(), ctx.user.id.clone());
    let id2 = id.clone();
    st.store
        .control
        .call(move |c| {
            Ok(c.execute("DELETE FROM api_tokens WHERE tenant_id = ?1 AND user_id = ?2 AND id = ?3", [&tid, &uid, &id])?)
        })
        .await?;
    let (tid, uid) = (ctx.tid.clone(), ctx.user.id.clone());
    ctx.db.call(move |c| audit(c, &tid, &uid, "token.delete", &id2, json!({}))).await?;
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

/// GET /api/t/{tid}/audit-logs.csv — 監査ログを CSV（UTF-8 BOM付き）で出力する（管理者のみ）
pub async fn audit_logs_csv(ctx: TenantCtx) -> AppResult<Response> {
    ctx.require_session()?;
    ctx.require_admin()?;
    let tid = ctx.tid.clone();
    let rows: Vec<(i64, String, String, String, String, String)> = ctx
        .db
        .read(move |c| {
            let mut s = c.prepare(
                "SELECT id, created_at, user_id, action, target, detail FROM audit_logs WHERE tenant_id = ?1 ORDER BY id DESC",
            )?;
            let rows = s
                .query_map([&tid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .await?;
    let count = rows.len();
    let mut w = csv::Writer::from_writer(Vec::new());
    w.write_record(["id", "created_at", "user_id", "action", "target", "detail"])
        .map_err(|e| AppError::Internal(e.to_string()))?;
    for (id, created_at, user_id, action, target, detail) in &rows {
        w.write_record([
            id.to_string(),
            super::csv_io::csv_safe(created_at),
            super::csv_io::csv_safe(user_id),
            super::csv_io::csv_safe(action),
            super::csv_io::csv_safe(target),
            super::csv_io::csv_safe(detail),
        ])
        .map_err(|e| AppError::Internal(e.to_string()))?;
    }
    let mut bytes = vec![0xEF, 0xBB, 0xBF];
    bytes.extend(w.into_inner().map_err(|e| AppError::Internal(e.to_string()))?);
    let (tid, uid) = (ctx.tid.clone(), ctx.user.id.clone());
    ctx.db.call(move |c| audit(c, &tid, &uid, "audit.export", "audit-logs.csv", json!({"count": count}))).await?;
    Ok((
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_string()),
            (header::CONTENT_DISPOSITION, "attachment; filename=\"audit-logs.csv\"".to_string()),
        ],
        bytes,
    )
        .into_response())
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

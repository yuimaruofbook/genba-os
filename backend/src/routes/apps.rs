use axum::{
    extract::{Path, State},
    Json,
};
use rusqlite::params;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{
    auth::TenantCtx,
    db::audit,
    error::{bad, forbidden, AppError, AppResult},
    model::{list_apps, load_app, validate_fields, validate_settings, AppSettings, Field},
    outbox::{deliver_webhook, validate_webhooks},
    perm, search,
    util::now,
    AppState,
};

pub async fn list(ctx: TenantCtx) -> AppResult<Json<Value>> {
    let (tid, actor) = (ctx.tid.clone(), ctx.actor());
    let apps = ctx
        .db
        .read(move |c| {
            let apps = list_apps(c, &tid)?;
            let mut out = Vec::new();
            for a in apps {
                let p = perm::compute(&actor, &a);
                if !p.view {
                    continue;
                }
                out.push(json!({
                    "id": a.id, "name": a.name, "description": a.description, "icon": a.icon,
                    "published": a.published, "updated_at": a.updated_at, "perms": p,
                    "field_count": a.fields.iter().filter(|f| f.has_value()).count(),
                }));
            }
            Ok(out)
        })
        .await?;
    Ok(Json(json!({"apps": apps})))
}

pub async fn get_one(ctx: TenantCtx, Path((_, aid)): Path<(String, i64)>) -> AppResult<Json<Value>> {
    let (tid, actor) = (ctx.tid.clone(), ctx.actor());
    let v = ctx
        .db
        .read(move |c| {
            let app = load_app(c, &tid, aid)?;
            let p = perm::compute(&actor, &app);
            if !p.view {
                return Err(AppError::NotFound);
            }
            // 項目単位の権限: 見せない項目は定義ごと返さない。編集できない項目は field_perms.readonly で伝える
            let fp = perm::FieldPerms::compute(&actor, &app, &p);
            let mut v = fp.visible_app(&app).to_json();
            if !p.manage {
                // Webhook の URL・署名シークレットは管理者以外に見せない
                v["settings"]["webhooks"] = json!([]);
            }
            v["perms"] = serde_json::to_value(p)?;
            v["field_perms"] = fp.to_json();
            Ok(v)
        })
        .await?;
    Ok(Json(v))
}

#[derive(Deserialize)]
pub struct AppReq {
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    icon: String,
    #[serde(default)]
    fields: Vec<Field>,
    #[serde(default)]
    settings: Option<AppSettings>,
    #[serde(default = "yes")]
    published: bool,
    #[serde(default)]
    revision: Option<i64>,
}

fn yes() -> bool {
    true
}

/// Encrypt webhook secrets before persisting app settings (load_app decrypts them).
fn encrypt_webhook_secrets(settings: &mut AppSettings) -> AppResult<()> {
    for h in &mut settings.webhooks {
        if !h.secret.is_empty() {
            h.secret = crate::secrets::encrypt_str(&h.secret)?;
        }
    }
    Ok(())
}

fn check_req(r: &AppReq, settings: &AppSettings) -> AppResult<()> {
    if r.name.trim().is_empty() || r.name.chars().count() > 100 {
        return Err(bad("アプリ名を1〜100文字で入力してください"));
    }
    if r.description.chars().count() > 2000 {
        return Err(bad("説明は2000文字までです"));
    }
    if r.icon.chars().count() > 8 {
        return Err(bad("アイコンが長すぎます"));
    }
    validate_fields(&r.fields).map_err(bad)?;
    validate_settings(settings, &r.fields).map_err(bad)?;
    if let Some(t) = &settings.title_field {
        if !t.is_empty() && !r.fields.iter().any(|f| &f.code == t) {
            return Err(bad("タイトルに使うフィールドが存在しません"));
        }
    }
    Ok(())
}

/// ルックアップの参照先アプリが同じテナントに存在するか確認
fn check_lookups(c: &rusqlite::Connection, tid: &str, fields: &[Field], self_id: Option<i64>) -> AppResult<()> {
    for f in fields {
        if let Some(l) = &f.lookup {
            if Some(l.app_id) == self_id {
                continue;
            }
            let src = load_app(c, tid, l.app_id).map_err(|_| bad(format!("「{}」の参照先アプリが存在しません", f.label)))?;
            if !src.fields.iter().any(|x| x.code == l.key_field) {
                return Err(bad(format!("「{}」の参照先キーフィールドが存在しません", f.label)));
            }
        }
    }
    Ok(())
}

/// 関連レコード一覧の参照先アプリと一致フィールドが存在するか確認
fn check_related(c: &rusqlite::Connection, tid: &str, fields: &[Field], self_id: Option<i64>) -> AppResult<()> {
    for f in fields {
        if let Some(r) = &f.related {
            if Some(r.app_id) == self_id {
                continue;
            }
            let src = load_app(c, tid, r.app_id).map_err(|_| bad(format!("「{}」の参照先アプリが存在しません", f.label)))?;
            if !src.fields.iter().any(|x| x.code == r.match_field) {
                return Err(bad(format!("「{}」の参照先で一致フィールド「{}」が存在しません", f.label, r.match_field)));
            }
        }
    }
    Ok(())
}

pub async fn create(State(st): State<AppState>, ctx: TenantCtx, Json(r): Json<AppReq>) -> AppResult<Json<Value>> {
    let mut settings = r.settings.clone().unwrap_or_default();
    validate_webhooks(&mut settings.webhooks, st.config.webhook_allow_private).map_err(bad)?;
    encrypt_webhook_secrets(&mut settings)?;
    check_req(&r, &settings)?;
    let (tid, uid) = (ctx.tid.clone(), ctx.user.id.clone());
    let id = ctx
        .db
        .call(move |c| {
            let count: i64 = c.query_row("SELECT COUNT(*) FROM apps WHERE tenant_id = ?1", [&tid], |r| r.get(0))?;
            if count >= 500 {
                return Err(bad("1つの組織で作成できるアプリは500個までです"));
            }
            check_lookups(c, &tid, &r.fields, None)?;
            check_related(c, &tid, &r.fields, None)?;
            let ts = now();
            c.execute(
                "INSERT INTO apps (tenant_id, name, description, icon, fields, settings, published, created_by, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)",
                params![tid, r.name.trim(), r.description, r.icon, serde_json::to_string(&r.fields)?, serde_json::to_string(&settings)?, r.published as i64, uid, ts],
            )?;
            let id = c.last_insert_rowid();
            search::ensure_indexes(c, &load_app(c, &tid, id)?)?;
            audit(c, &tid, &uid, "app.create", &id.to_string(), json!({"name": r.name}))?;
            Ok(id)
        })
        .await?;
    Ok(Json(json!({"id": id})))
}

pub async fn update(
    State(st): State<AppState>,
    ctx: TenantCtx,
    Path((_, aid)): Path<(String, i64)>,
    Json(r): Json<AppReq>,
) -> AppResult<Json<Value>> {
    let (tid, actor) = (ctx.tid.clone(), ctx.actor());
    let allow_private = st.config.webhook_allow_private;
    let v = ctx
        .db
        .call(move |c| {
            let app = load_app(c, &tid, aid)?;
            if !perm::compute(&actor, &app).manage {
                return Err(forbidden());
            }
            if let Some(rev) = r.revision {
                if rev != app.revision {
                    return Err(AppError::Conflict("他のユーザーがアプリ設定を更新しました。再読み込みしてください".into()));
                }
            }
            let mut settings = r.settings.clone().unwrap_or(app.settings.clone());
            // 既存 Webhook のシークレットは画面から送られてこなくても維持する
            for h in settings.webhooks.iter_mut() {
                if h.secret.is_empty() {
                    if let Some(old) = app.settings.webhooks.iter().find(|o| o.id == h.id) {
                        h.secret = old.secret.clone();
                    }
                }
            }
            validate_webhooks(&mut settings.webhooks, allow_private).map_err(bad)?;
            encrypt_webhook_secrets(&mut settings)?;
            check_req(&r, &settings)?;
            check_lookups(c, &tid, &r.fields, Some(aid))?;
            check_related(c, &tid, &r.fields, Some(aid))?;
            c.execute(
                "UPDATE apps SET name = ?1, description = ?2, icon = ?3, fields = ?4, settings = ?5, published = ?6, updated_at = ?7, revision = revision + 1 WHERE tenant_id = ?8 AND id = ?9",
                params![r.name.trim(), r.description, r.icon, serde_json::to_string(&r.fields)?, serde_json::to_string(&settings)?, r.published as i64, now(), tid, aid],
            )?;
            audit(c, &tid, &actor.uid, "app.update", &aid.to_string(), json!({"name": r.name, "fields": r.fields.len()}))?;
            let app = load_app(c, &tid, aid)?;
            search::ensure_indexes(c, &app)?;
            let mut v = app.to_json();
            v["perms"] = serde_json::to_value(perm::compute(&actor, &app))?;
            Ok(v)
        })
        .await?;
    Ok(Json(v))
}

pub async fn delete(State(st): State<AppState>, ctx: TenantCtx, Path((_, aid)): Path<(String, i64)>) -> AppResult<Json<Value>> {
    let (tid, actor) = (ctx.tid.clone(), ctx.actor());
    let file_ids = ctx
        .db
        .call(move |c| {
            let app = load_app(c, &tid, aid)?;
            if !perm::compute(&actor, &app).manage {
                return Err(forbidden());
            }
            let tx = c.transaction()?;
            let mut s = tx.prepare("SELECT id FROM files WHERE tenant_id = ?1 AND app_id = ?2")?;
            let ids = s.query_map(params![tid, aid], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
            drop(s);
            search::fts_delete_app(&tx, &tid, aid)?;
            search::drop_app_indexes(&tx, aid)?;
            for t in ["records", "record_history", "comments", "views", "files"] {
                tx.execute(&format!("DELETE FROM {t} WHERE tenant_id = ?1 AND app_id = ?2"), params![tid, aid])?;
            }
            tx.execute("DELETE FROM apps WHERE tenant_id = ?1 AND id = ?2", params![tid, aid])?;
            audit(&tx, &tid, &actor.uid, "app.delete", &aid.to_string(), json!({"name": app.name}))?;
            tx.commit()?;
            Ok(ids)
        })
        .await?;
    let dir = st.store.files_dir(&ctx.tid);
    for id in file_ids {
        let _ = tokio::fs::remove_file(dir.join(id)).await;
    }
    Ok(Json(json!({"ok": true})))
}

pub async fn duplicate(ctx: TenantCtx, Path((_, aid)): Path<(String, i64)>) -> AppResult<Json<Value>> {
    let (tid, actor) = (ctx.tid.clone(), ctx.actor());
    let id = ctx
        .db
        .call(move |c| {
            let app = load_app(c, &tid, aid)?;
            if !perm::compute(&actor, &app).manage {
                return Err(forbidden());
            }
            let ts = now();
            let name: String = format!("{}（コピー）", app.name).chars().take(100).collect();
            let mut settings = app.settings.clone();
            settings.webhooks.clear(); // 外部送信先は複製しない
            c.execute(
                "INSERT INTO apps (tenant_id, name, description, icon, fields, settings, published, created_by, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)",
                params![tid, name, app.description, app.icon, serde_json::to_string(&app.fields)?, serde_json::to_string(&settings)?, app.published as i64, actor.uid, ts],
            )?;
            let id = c.last_insert_rowid();
            // 共有ビューも複製
            c.execute(
                "INSERT INTO views (tenant_id, app_id, name, kind, config, shared, owner_id, created_at, updated_at) SELECT tenant_id, ?1, name, kind, config, shared, owner_id, ?2, ?2 FROM views WHERE tenant_id = ?3 AND app_id = ?4 AND shared = 1",
                params![id, ts, tid, aid],
            )?;
            search::ensure_indexes(c, &load_app(c, &tid, id)?)?;
            audit(c, &tid, &actor.uid, "app.duplicate", &id.to_string(), json!({"from": aid}))?;
            Ok(id)
        })
        .await?;
    Ok(Json(json!({"id": id})))
}

pub async fn webhook_deliveries(ctx: TenantCtx, Path((_, aid)): Path<(String, i64)>) -> AppResult<Json<Value>> {
    let (tid, actor) = (ctx.tid.clone(), ctx.actor());
    let rows = ctx
        .db
        .read(move |c| {
            let app = load_app(c, &tid, aid)?;
            if !perm::compute(&actor, &app).manage {
                return Err(forbidden());
            }
            let mut s = c.prepare(
                "SELECT id, webhook_id, event, url, status, error, attempts, created_at FROM webhook_deliveries WHERE tenant_id = ?1 AND app_id = ?2 ORDER BY id DESC LIMIT 100",
            )?;
            let rows = s
                .query_map(params![tid, aid], |r| {
                    Ok(json!({"id": r.get::<_, i64>(0)?, "webhook_id": r.get::<_, String>(1)?, "event": r.get::<_, String>(2)?,
                        "url": r.get::<_, String>(3)?, "status": r.get::<_, Option<i64>>(4)?, "error": r.get::<_, Option<String>>(5)?,
                        "attempts": r.get::<_, i64>(6)?, "created_at": r.get::<_, String>(7)?}))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            let pending: i64 = c.query_row("SELECT COUNT(*) FROM outbox WHERE kind = 'webhook' AND json_extract(payload, '$.app_id') = ?1", [aid], |r| r.get(0))?;
            Ok(json!({"deliveries": rows, "pending": pending}))
        })
        .await?;
    Ok(Json(rows))
}

/// Webhook の疎通テスト（ping イベントをその場で送信し、結果を返す）
pub async fn webhook_test(
    State(st): State<AppState>,
    ctx: TenantCtx,
    Path((_, aid, wid)): Path<(String, i64, String)>,
) -> AppResult<Json<Value>> {
    let (tid, actor) = (ctx.tid.clone(), ctx.actor());
    let (app_name, hook) = ctx
        .db
        .read(move |c| {
            let app = load_app(c, &tid, aid)?;
            if !perm::compute(&actor, &app).manage {
                return Err(forbidden());
            }
            let h = app.settings.webhooks.iter().find(|h| h.id == wid).cloned().ok_or(AppError::NotFound)?;
            Ok((app.name, h))
        })
        .await?;
    let payload = json!({"app_id": aid, "webhook_id": hook.id, "url": hook.url, "secret": hook.secret, "event": "ping",
        "body": {"event": "ping", "tenant_id": ctx.tid, "app": {"id": aid, "name": app_name}, "timestamp": now()}});
    Ok(Json(match deliver_webhook(&st, &payload).await {
        Ok(s) => json!({"ok": true, "status": s}),
        Err(e) => json!({"ok": false, "error": e}),
    }))
}

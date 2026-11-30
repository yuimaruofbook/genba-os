use axum::{extract::Path, Json};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{
    auth::TenantCtx,
    error::{bad, forbidden, AppError, AppResult},
    model::{load_app, Condition},
    perm,
    util::now,
};

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct SortSpec {
    pub field: String,
    #[serde(default = "desc")]
    pub dir: String,
}
fn desc() -> String {
    "desc".into()
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct ViewConfig {
    #[serde(default)]
    pub columns: Vec<String>,
    #[serde(default)]
    pub filters: Vec<Condition>,
    #[serde(default)]
    pub sort: Option<SortSpec>,
    #[serde(default)]
    pub card_fields: Vec<String>,
    /// カンバン: 列に使うフィールド（ドロップダウン・ラジオ・$status）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_field: Option<String>,
    /// カレンダー: 日付フィールド
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date_field: Option<String>,
}

pub struct ViewRow {
    pub id: i64,
    pub name: String,
    pub kind: String,
    pub config: ViewConfig,
    pub shared: bool,
    pub owner_id: String,
}

impl ViewRow {
    fn to_json(&self) -> Value {
        json!({"id": self.id, "name": self.name, "kind": self.kind, "config": self.config, "shared": self.shared, "owner_id": self.owner_id})
    }
}

fn map_view(r: &rusqlite::Row) -> rusqlite::Result<ViewRow> {
    let cfg: String = r.get(3)?;
    Ok(ViewRow {
        id: r.get(0)?,
        name: r.get(1)?,
        kind: r.get(2)?,
        config: serde_json::from_str(&cfg).unwrap_or_default(),
        shared: r.get::<_, i64>(4)? != 0,
        owner_id: r.get(5)?,
    })
}

/// 本人が利用できるビュー（共有ビュー＋自分の個人ビュー）を取得
pub fn load_view(c: &rusqlite::Connection, tid: &str, aid: i64, vid: i64, uid: &str) -> AppResult<ViewRow> {
    c.query_row(
        "SELECT id, name, kind, config, shared, owner_id FROM views WHERE tenant_id = ?1 AND app_id = ?2 AND id = ?3 AND (shared = 1 OR owner_id = ?4)",
        params![tid, aid, vid, uid],
        map_view,
    )
    .optional()?
    .ok_or(AppError::NotFound)
}

pub async fn list(ctx: TenantCtx, Path((_, aid)): Path<(String, i64)>) -> AppResult<Json<Value>> {
    let (tid, actor) = (ctx.tid.clone(), ctx.actor());
    let v = ctx
        .db
        .read(move |c| {
            let app = load_app(c, &tid, aid)?;
            if !perm::compute(&actor, &app).view {
                return Err(AppError::NotFound);
            }
            let mut s = c.prepare(
                "SELECT id, name, kind, config, shared, owner_id FROM views WHERE tenant_id = ?1 AND app_id = ?2 AND (shared = 1 OR owner_id = ?3) ORDER BY shared DESC, id",
            )?;
            let rows = s.query_map(params![tid, aid, actor.uid], map_view)?.collect::<Result<Vec<_>, _>>()?;
            Ok(rows.iter().map(|v| v.to_json()).collect::<Vec<_>>())
        })
        .await?;
    Ok(Json(json!({"views": v})))
}

#[derive(Deserialize)]
pub struct ViewReq {
    name: String,
    #[serde(default = "list_kind")]
    kind: String,
    #[serde(default)]
    config: ViewConfig,
    #[serde(default)]
    shared: bool,
}
fn list_kind() -> String {
    "list".into()
}

fn check(r: &ViewReq) -> AppResult<()> {
    if r.name.trim().is_empty() || r.name.chars().count() > 100 {
        return Err(bad("ビュー名を1〜100文字で入力してください"));
    }
    if !matches!(r.kind.as_str(), "list" | "card" | "kanban" | "calendar") {
        return Err(bad("ビューの種類が不正です"));
    }
    if r.config.filters.len() > 30 || r.config.columns.len() > 100 {
        return Err(bad("ビューの条件が多すぎます"));
    }
    Ok(())
}

pub async fn create(ctx: TenantCtx, Path((_, aid)): Path<(String, i64)>, Json(r): Json<ViewReq>) -> AppResult<Json<Value>> {
    check(&r)?;
    let (tid, actor) = (ctx.tid.clone(), ctx.actor());
    let id = ctx
        .db
        .call(move |c| {
            let app = load_app(c, &tid, aid)?;
            let p = perm::compute(&actor, &app);
            if !p.view {
                return Err(AppError::NotFound);
            }
            if r.shared && !p.manage {
                return Err(AppError::Forbidden("共有ビューを作成できるのはアプリ管理者のみです".into()));
            }
            let ts = now();
            c.execute(
                "INSERT INTO views (tenant_id, app_id, name, kind, config, shared, owner_id, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)",
                params![tid, aid, r.name.trim(), r.kind, serde_json::to_string(&r.config)?, r.shared as i64, actor.uid, ts],
            )?;
            Ok(c.last_insert_rowid())
        })
        .await?;
    Ok(Json(json!({"id": id})))
}

pub async fn update(
    ctx: TenantCtx,
    Path((_, aid, vid)): Path<(String, i64, i64)>,
    Json(r): Json<ViewReq>,
) -> AppResult<Json<Value>> {
    check(&r)?;
    let (tid, actor) = (ctx.tid.clone(), ctx.actor());
    ctx.db
        .call(move |c| {
            let app = load_app(c, &tid, aid)?;
            let p = perm::compute(&actor, &app);
            let v = load_view(c, &tid, aid, vid, &actor.uid)?;
            let can = if v.shared || r.shared { p.manage } else { v.owner_id == actor.uid };
            if !can {
                return Err(forbidden());
            }
            c.execute(
                "UPDATE views SET name = ?1, kind = ?2, config = ?3, shared = ?4, updated_at = ?5 WHERE tenant_id = ?6 AND id = ?7",
                params![r.name.trim(), r.kind, serde_json::to_string(&r.config)?, r.shared as i64, now(), tid, vid],
            )?;
            Ok(())
        })
        .await?;
    Ok(Json(json!({"ok": true})))
}

pub async fn delete(ctx: TenantCtx, Path((_, aid, vid)): Path<(String, i64, i64)>) -> AppResult<Json<Value>> {
    let (tid, actor) = (ctx.tid.clone(), ctx.actor());
    ctx.db
        .call(move |c| {
            let app = load_app(c, &tid, aid)?;
            let p = perm::compute(&actor, &app);
            let v = load_view(c, &tid, aid, vid, &actor.uid)?;
            if !(p.manage || (!v.shared && v.owner_id == actor.uid)) {
                return Err(forbidden());
            }
            c.execute("DELETE FROM views WHERE tenant_id = ?1 AND id = ?2", params![tid, vid])?;
            Ok(())
        })
        .await?;
    Ok(Json(json!({"ok": true})))
}

//! 添付ファイル。Phase 0 はローカルディスク（data/files/{tenant}/{id}）に保存。
//! Cloudflare 移行時は R2 に置き換える（キー = {tenant}/{id}）。

use axum::{
    extract::{Multipart, Path, State},
    http::header,
    response::{IntoResponse, Response},
    Json,
};
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};

use super::records::get_record;
use crate::{
    auth::TenantCtx,
    error::{bad, forbidden, AppError, AppResult},
    model::load_app,
    perm,
    util::{is_valid_id, new_id, now},
    AppState,
};

const INLINE_TYPES: &[&str] = &["image/png", "image/jpeg", "image/gif", "image/webp"];

fn sanitize_name(n: &str) -> String {
    let base = n.rsplit(['/', '\\']).next().unwrap_or(n);
    let s: String = base.chars().filter(|c| !c.is_control()).take(200).collect();
    if s.trim().is_empty() {
        "file".into()
    } else {
        s
    }
}

pub async fn upload(
    State(st): State<AppState>,
    ctx: TenantCtx,
    Path((_, aid)): Path<(String, i64)>,
    mut mp: Multipart,
) -> AppResult<Json<Value>> {
    let (tid, actor) = (ctx.tid.clone(), ctx.actor());
    let ok = ctx
        .db
        .call(move |c| {
            let app = load_app(c, &tid, aid)?;
            let p = perm::compute(&actor, &app);
            Ok(p.add || p.edit)
        })
        .await?;
    if !ok {
        return Err(forbidden());
    }
    let mut file = None;
    while let Some(field) = mp.next_field().await.map_err(|e| bad(format!("アップロードに失敗しました: {e}")))? {
        if field.name() == Some("file") {
            let name = sanitize_name(field.file_name().unwrap_or("file"));
            let mime = field
                .content_type()
                .filter(|m| m.len() <= 100 && m.is_ascii() && m.contains('/'))
                .unwrap_or("application/octet-stream")
                .to_string();
            let data = field.bytes().await.map_err(|e| bad(format!("アップロードに失敗しました: {e}")))?;
            file = Some((name, mime, data));
            break;
        }
    }
    let (name, mime, data) = file.ok_or_else(|| bad("ファイルが送信されていません"))?;
    if data.len() > st.config.max_upload_bytes {
        return Err(bad(format!("ファイルサイズの上限（{}MB）を超えています", st.config.max_upload_bytes / 1024 / 1024)));
    }
    let id = new_id();
    let dir = st.store.files_dir(&ctx.tid);
    tokio::fs::create_dir_all(&dir).await?;
    tokio::fs::write(dir.join(&id), &data).await?;
    let size = data.len() as i64;
    let (tid, uid, i2, n2, m2) = (ctx.tid.clone(), ctx.user.id.clone(), id.clone(), name.clone(), mime.clone());
    ctx.db
        .call(move |c| {
            c.execute(
                "INSERT INTO files (id, tenant_id, app_id, name, mime, size, created_by, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![i2, tid, aid, n2, m2, size, uid, now()],
            )?;
            Ok(())
        })
        .await?;
    Ok(Json(json!({"id": id, "name": name, "size": size, "mime": mime})))
}

pub async fn download(
    State(st): State<AppState>,
    ctx: TenantCtx,
    Path((_, fid)): Path<(String, String)>,
) -> AppResult<Response> {
    if !is_valid_id(&fid) {
        return Err(AppError::NotFound);
    }
    let (tid, actor, f2) = (ctx.tid.clone(), ctx.actor(), fid.clone());
    let (name, mime) = ctx
        .db
        .read(move |c| {
            let row: Option<(i64, String, String, Option<i64>, String)> = c
                .query_row(
                    "SELECT app_id, name, mime, record_id, created_by FROM files WHERE tenant_id = ?1 AND id = ?2",
                    params![tid, f2],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )
                .optional()?;
            let (aid, name, mime, rid, uploader) = row.ok_or(AppError::NotFound)?;
            let app = load_app(c, &tid, aid)?;
            let perms = perm::compute(&actor, &app);
            if !perms.view {
                return Err(AppError::NotFound);
            }
            // レコードに添付済みなら、そのレコードの閲覧範囲で判定。未添付ならアップロードした本人（と管理者）のみ
            let allowed = match rid {
                Some(rid) => match get_record(c, &tid, aid, rid) {
                    Ok(rec) => perm::Access::build(c, &tid, &actor, &app, &perms)?.can_see(&rec.created_by, &rec.assignees),
                    Err(_) => perms.manage,
                },
                None => uploader == actor.uid || perms.manage,
            };
            if !allowed {
                return Err(AppError::NotFound);
            }
            Ok((name, mime))
        })
        .await?;
    let bytes = tokio::fs::read(st.store.files_dir(&ctx.tid).join(&fid)).await.map_err(|_| AppError::NotFound)?;
    let inline = INLINE_TYPES.contains(&mime.as_str());
    let ctype = if inline { mime } else { "application/octet-stream".to_string() };
    let disp = format!(
        "{}; filename*=UTF-8''{}",
        if inline { "inline" } else { "attachment" },
        utf8_percent_encode(&name, NON_ALPHANUMERIC)
    );
    Ok((
        [
            (header::CONTENT_TYPE, ctype),
            (header::CONTENT_DISPOSITION, disp),
            (header::CACHE_CONTROL, "private, max-age=3600".to_string()),
        ],
        bytes,
    )
        .into_response())
}

//! 認証（セッションCookie / APIトークン）・CSRF対策・テナントコンテキストの抽出

use std::collections::HashMap;

use argon2::{
    password_hash::{rand_core::OsRng, PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
    Argon2,
};
use axum::{
    extract::{FromRequestParts, Path},
    http::{header, request::Parts, Method},
};
use rusqlite::OptionalExtension;

use crate::{
    db::Db,
    error::{AppError, AppResult},
    perm::Actor,
    util::{ct_eq, now, sha256_hex},
    AppState,
};

pub const SESSION_COOKIE: &str = "genba_session";
pub const SESSION_DAYS: i64 = 30;

pub async fn hash_password(pw: String) -> AppResult<String> {
    tokio::task::spawn_blocking(move || {
        let salt = SaltString::generate(&mut OsRng);
        Argon2::default()
            .hash_password(pw.as_bytes(), &salt)
            .map(|h| h.to_string())
            .map_err(|e| AppError::Internal(format!("hash: {e}")))
    })
    .await
    .map_err(|e| AppError::Internal(e.to_string()))?
}

pub async fn verify_password(pw: String, hash: String) -> bool {
    tokio::task::spawn_blocking(move || {
        PasswordHash::new(&hash)
            .map(|h| Argon2::default().verify_password(pw.as_bytes(), &h).is_ok())
            .unwrap_or(false)
    })
    .await
    .unwrap_or(false)
}

pub fn session_cookie(token: &str, secure: bool) -> String {
    format!(
        "{SESSION_COOKIE}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={}{}",
        SESSION_DAYS * 86400,
        if secure { "; Secure" } else { "" }
    )
}

pub fn clear_cookie(secure: bool) -> String {
    format!("{SESSION_COOKIE}=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0{}", if secure { "; Secure" } else { "" })
}

pub fn cookie_token(parts: &Parts) -> Option<String> {
    for v in parts.headers.get_all(header::COOKIE) {
        let Ok(s) = v.to_str() else { continue };
        for kv in s.split(';') {
            let kv = kv.trim();
            if let Some(t) = kv.strip_prefix(SESSION_COOKIE).and_then(|r| r.strip_prefix('=')) {
                if !t.is_empty() {
                    return Some(t.to_string());
                }
            }
        }
    }
    None
}

#[derive(Clone, Debug)]
pub struct CurrentUser {
    pub id: String,
    #[allow(dead_code)]
    pub email: String,
    pub name: String,
    /// セッション認証時のCSRFトークン
    pub csrf: Option<String>,
    /// APIトークン認証時に限定されるテナント
    pub token_tenant: Option<String>,
    pub session_hash: Option<String>,
}

impl FromRequestParts<AppState> for CurrentUser {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, st: &AppState) -> Result<Self, Self::Rejection> {
        // 1) APIトークン (Authorization: Bearer gos_...)
        if let Some(auth) = parts.headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()) {
            let token = auth.strip_prefix("Bearer ").ok_or(AppError::Unauthorized)?.trim().to_string();
            let hash = sha256_hex(&token);
            let found = st
                .store
                .control
                .call(move |c| {
                    let row = c
                        .query_row(
                            "SELECT u.id, u.email, u.name, t.tenant_id, t.id FROM api_tokens t JOIN users u ON u.id = t.user_id WHERE t.token_hash = ?1",
                            [&hash],
                            |r| {
                                Ok((
                                    r.get::<_, String>(0)?,
                                    r.get::<_, String>(1)?,
                                    r.get::<_, String>(2)?,
                                    r.get::<_, String>(3)?,
                                    r.get::<_, String>(4)?,
                                ))
                            },
                        )
                        .optional()?;
                    if let Some(r) = &row {
                        c.execute("UPDATE api_tokens SET last_used_at = ?1 WHERE id = ?2", rusqlite::params![now(), r.4])?;
                    }
                    Ok(row)
                })
                .await?;
            let (id, email, name, tenant, _) = found.ok_or(AppError::Unauthorized)?;
            return Ok(CurrentUser { id, email, name, csrf: None, token_tenant: Some(tenant), session_hash: None });
        }

        // 2) セッションCookie
        let token = cookie_token(parts).ok_or(AppError::Unauthorized)?;
        let hash = sha256_hex(&token);
        let h2 = hash.clone();
        let found = st
            .store
            .control
            .read(move |c| {
                Ok(c.query_row(
                    "SELECT u.id, u.email, u.name, s.csrf, s.expires_at FROM sessions s JOIN users u ON u.id = s.user_id WHERE s.token_hash = ?1",
                    [&h2],
                    |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, String>(3)?,
                            r.get::<_, String>(4)?,
                        ))
                    },
                )
                .optional()?)
            })
            .await?;
        let (id, email, name, csrf, expires) = found.ok_or(AppError::Unauthorized)?;
        if expires < now() {
            return Err(AppError::Unauthorized);
        }
        // 状態を変更するリクエストはCSRFトークン必須（ダブルサブミット方式: ヘッダーで送らせる）
        if !matches!(parts.method, Method::GET | Method::HEAD | Method::OPTIONS) {
            let sent = parts.headers.get("x-csrf-token").and_then(|v| v.to_str().ok()).unwrap_or("");
            if !ct_eq(sent, &csrf) {
                return Err(AppError::Forbidden("CSRFトークンが不正です。ページを再読み込みしてください".into()));
            }
        }
        Ok(CurrentUser { id, email, name, csrf: Some(csrf), token_tenant: None, session_hash: Some(hash) })
    }
}

/// /api/t/{tid}/... 配下で使うテナントコンテキスト
pub struct TenantCtx {
    pub user: CurrentUser,
    pub tid: String,
    pub role: String,
    pub db: Db,
    pub groups: Vec<String>,
    /// 自動化から実行されている場合の自動化名（自動化の連鎖ループ防止・履歴表示に使う）
    pub via_automation: Option<String>,
    /// 状態を変更するリクエストなら、処理後にアウトボックスのワーカーを起こす
    kick: Option<crate::outbox::Kicker>,
}

impl Drop for TenantCtx {
    fn drop(&mut self) {
        if let Some(k) = &self.kick {
            k.kick(&self.tid);
        }
    }
}

impl TenantCtx {
    pub fn actor(&self) -> Actor {
        Actor { uid: self.user.id.clone(), role: self.role.clone(), groups: self.groups.clone() }
    }
    pub fn is_admin(&self) -> bool {
        self.role == "owner" || self.role == "admin"
    }
    pub fn require_admin(&self) -> AppResult<()> {
        if self.is_admin() {
            Ok(())
        } else {
            Err(AppError::Forbidden("テナント管理者のみ実行できます".into()))
        }
    }
}

impl FromRequestParts<AppState> for TenantCtx {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, st: &AppState) -> Result<Self, Self::Rejection> {
        let user = CurrentUser::from_request_parts(parts, st).await?;
        let Path(params): Path<HashMap<String, String>> =
            Path::from_request_parts(parts, st).await.map_err(|_| AppError::NotFound)?;
        let tid = params.get("tid").cloned().ok_or(AppError::NotFound)?;
        let mutating = !matches!(parts.method, Method::GET | Method::HEAD | Method::OPTIONS);
        build_tenant_ctx(st, user, tid, mutating).await
    }
}

impl TenantCtx {
    /// 同じ利用者・テナントのコンテキストを複製する（内部から複数のハンドラーを呼ぶとき用）
    pub fn dup(&self) -> TenantCtx {
        TenantCtx {
            user: self.user.clone(),
            tid: self.tid.clone(),
            role: self.role.clone(),
            db: self.db.clone(),
            groups: self.groups.clone(),
            via_automation: self.via_automation.clone(),
            kick: self.kick.clone(),
        }
    }
}

/// サーバー内部（自動化・MCP）から、指定ユーザーとしてテナントのコンテキストを作る
pub async fn ctx_for_user(st: &AppState, tid: &str, uid: &str, via_automation: Option<String>) -> AppResult<TenantCtx> {
    let u2 = uid.to_string();
    let (email, name): (String, String) = st
        .store
        .control
        .read(move |c| {
            Ok(c.query_row("SELECT email, name FROM users WHERE id = ?1", [&u2], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?)
        })
        .await?
        .ok_or(AppError::Forbidden("実行ユーザーが存在しません".into()))?;
    let user = CurrentUser { id: uid.to_string(), email, name, csrf: None, token_tenant: Some(tid.to_string()), session_hash: None };
    let mut ctx = build_tenant_ctx(st, user, tid.to_string(), true).await?;
    ctx.via_automation = via_automation;
    Ok(ctx)
}

pub async fn build_tenant_ctx(st: &AppState, user: CurrentUser, tid: String, mutating: bool) -> AppResult<TenantCtx> {
    {
        if let Some(t) = &user.token_tenant {
            if t != &tid {
                return Err(AppError::Forbidden("このAPIトークンは別のテナント用です".into()));
            }
        }
        let (uid, t2) = (user.id.clone(), tid.clone());
        let role = st
            .store
            .control
            .read(move |c| {
                Ok(c.query_row(
                    "SELECT role FROM memberships WHERE tenant_id = ?1 AND user_id = ?2",
                    [&t2, &uid],
                    |r| r.get::<_, String>(0),
                )
                .optional()?)
            })
            .await?
            .ok_or(AppError::NotFound)?;
        let db = st.store.tenant(&tid)?;
        let (uid, t2) = (user.id.clone(), tid.clone());
        let groups = db
            .read(move |c| {
                let mut s = c.prepare("SELECT group_id FROM group_members WHERE tenant_id = ?1 AND user_id = ?2")?;
                let rows = s.query_map([&t2, &uid], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
                Ok(rows)
            })
            .await?;
        let kick = mutating.then(|| st.kicker.clone());
        Ok(TenantCtx { user, tid, role, db, groups, via_automation: None, kick })
    }
}

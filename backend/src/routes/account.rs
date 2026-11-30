use std::time::{Duration, Instant};

use axum::{
    extract::{Path, State},
    http::header,
    response::{IntoResponse, Response},
    Json,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{
    auth::{clear_cookie, hash_password, session_cookie, verify_password, CurrentUser, SESSION_DAYS},
    error::{bad, AppError, AppResult},
    util::{new_id, now, now_plus_days, random_token, sha256_hex},
    AppState,
};

const MAX_LOGIN_FAILURES: u32 = 10;
const LOGIN_WINDOW: Duration = Duration::from_secs(15 * 60);

fn validate_email(e: &str) -> AppResult<String> {
    let e = e.trim().to_lowercase();
    let ok = e.len() <= 254
        && e.split_once('@').map(|(l, d)| !l.is_empty() && d.contains('.') && !d.starts_with('.')).unwrap_or(false)
        && !e.contains(char::is_whitespace);
    if ok {
        Ok(e)
    } else {
        Err(bad("メールアドレスの形式が正しくありません"))
    }
}

fn validate_password(p: &str) -> AppResult<()> {
    if p.chars().count() < 8 || p.len() > 256 {
        return Err(bad("パスワードは8文字以上で入力してください"));
    }
    Ok(())
}

fn validate_name(n: &str, what: &str) -> AppResult<String> {
    let n = n.trim();
    if n.is_empty() || n.chars().count() > 100 {
        return Err(bad(format!("{what}を1〜100文字で入力してください")));
    }
    Ok(n.to_string())
}

/// 招待を受諾してメンバーシップを作成する（トランザクション内で呼ぶ）
fn accept_invite_tx(c: &Connection, token: &str, uid: &str) -> AppResult<String> {
    let inv: Option<(String, String)> = c
        .query_row(
            "SELECT tenant_id, role FROM invites WHERE token = ?1 AND expires_at > ?2 AND uses < max_uses",
            params![token, now()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let (tid, role) = inv.ok_or_else(|| bad("招待リンクが無効か、有効期限が切れています"))?;
    let n = c.execute(
        "INSERT OR IGNORE INTO memberships (tenant_id, user_id, role, created_at) VALUES (?1, ?2, ?3, ?4)",
        params![tid, uid, role, now()],
    )?;
    if n > 0 {
        c.execute("UPDATE invites SET uses = uses + 1 WHERE token = ?1", [token])?;
    }
    Ok(tid)
}

fn create_session(c: &Connection, uid: &str) -> AppResult<String> {
    let token = random_token();
    c.execute(
        "INSERT INTO sessions (token_hash, user_id, csrf, created_at, expires_at) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![sha256_hex(&token), uid, random_token(), now(), now_plus_days(SESSION_DAYS)],
    )?;
    // 期限切れセッションの掃除
    c.execute("DELETE FROM sessions WHERE expires_at < ?1", [now()])?;
    Ok(token)
}

pub async fn me_json(st: &AppState, uid: String) -> AppResult<Value> {
    st.store
        .control
        .read(move |c| {
            let (id, email, name, created_at): (String, String, String, String) = c
                .query_row("SELECT id, email, name, created_at FROM users WHERE id = ?1", [&uid], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                })
                .optional()?
                .ok_or(AppError::Unauthorized)?;
            let mut s = c.prepare(
                "SELECT t.id, t.name, m.role FROM memberships m JOIN tenants t ON t.id = m.tenant_id WHERE m.user_id = ?1 ORDER BY m.created_at",
            )?;
            let tenants = s
                .query_map([&uid], |r| {
                    Ok(json!({"id": r.get::<_, String>(0)?, "name": r.get::<_, String>(1)?, "role": r.get::<_, String>(2)?}))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(json!({"user": {"id": id, "email": email, "name": name, "created_at": created_at}, "tenants": tenants}))
        })
        .await
}

async fn session_response(st: &AppState, uid: String, token: String) -> AppResult<Response> {
    let mut me = me_json(st, uid).await?;
    let hash = sha256_hex(&token);
    let csrf = st
        .store
        .control
        .call(move |c| Ok(c.query_row("SELECT csrf FROM sessions WHERE token_hash = ?1", [&hash], |r| r.get::<_, String>(0))?))
        .await?;
    me["csrf"] = Value::String(csrf);
    me["auth_mode"] = json!(st.config.auth_mode);
    Ok(([(header::SET_COOKIE, session_cookie(&token, st.config.secure_cookie))], Json(me)).into_response())
}

#[derive(Deserialize)]
pub struct SignupReq {
    email: String,
    password: String,
    name: String,
    #[serde(default)]
    tenant_name: Option<String>,
    #[serde(default)]
    invite: Option<String>,
}

pub async fn signup(State(st): State<AppState>, Json(r): Json<SignupReq>) -> AppResult<Response> {
    require_password_mode(&st)?;
    let invite = r.invite.filter(|s| !s.is_empty());
    if !st.config.allow_signup && invite.is_none() {
        return Err(AppError::Forbidden("現在、新規登録は招待制です".into()));
    }
    let email = validate_email(&r.email)?;
    validate_password(&r.password)?;
    let name = validate_name(&r.name, "表示名")?;
    let tenant_name = match r.tenant_name.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(t) => validate_name(t, "組織名")?,
        None => format!("{name}の組織"),
    };
    let hash = hash_password(r.password).await?;
    let uid = new_id();
    let u2 = uid.clone();
    let token = st
        .store
        .control
        .call(move |c| {
            let tx = c.transaction()?;
            let exists: Option<String> =
                tx.query_row("SELECT id FROM users WHERE email = ?1", [&email], |r| r.get(0)).optional()?;
            if exists.is_some() {
                return Err(AppError::Conflict("このメールアドレスは既に登録されています".into()));
            }
            tx.execute(
                "INSERT INTO users (id, email, name, password_hash, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![u2, email, name, hash, now()],
            )?;
            if let Some(inv) = invite {
                accept_invite_tx(&tx, &inv, &u2)?;
            } else {
                let tid = new_id();
                tx.execute("INSERT INTO tenants (id, name, created_at) VALUES (?1, ?2, ?3)", params![tid, tenant_name, now()])?;
                tx.execute(
                    "INSERT INTO memberships (tenant_id, user_id, role, created_at) VALUES (?1, ?2, 'owner', ?3)",
                    params![tid, u2, now()],
                )?;
            }
            let token = create_session(&tx, &u2)?;
            tx.commit()?;
            Ok(token)
        })
        .await?;
    session_response(&st, uid, token).await
}

#[derive(Deserialize)]
pub struct LoginReq {
    email: String,
    password: String,
}

pub async fn login(State(st): State<AppState>, Json(r): Json<LoginReq>) -> AppResult<Response> {
    require_password_mode(&st)?;
    let email = r.email.trim().to_lowercase();
    {
        let mut m = st.login_attempts.lock().unwrap_or_else(|p| p.into_inner());
        m.retain(|_, (_, t)| t.elapsed() < LOGIN_WINDOW);
        if let Some((n, _)) = m.get(&email) {
            if *n >= MAX_LOGIN_FAILURES {
                return Err(AppError::TooManyRequests);
            }
        }
    }
    let e2 = email.clone();
    let user: Option<(String, String)> = st
        .store
        .control
        .call(move |c| {
            Ok(c.query_row("SELECT id, password_hash FROM users WHERE email = ?1", [&e2], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?)
        })
        .await?;
    let ok = match &user {
        Some((_, hash)) => verify_password(r.password.clone(), hash.clone()).await,
        None => {
            // ユーザー列挙を防ぐため、存在しない場合もハッシュ計算相当の時間をかける
            let _ = hash_password(r.password.clone()).await;
            false
        }
    };
    if !ok {
        let mut m = st.login_attempts.lock().unwrap_or_else(|p| p.into_inner());
        let e = m.entry(email).or_insert((0, Instant::now()));
        e.0 += 1;
        return Err(AppError::BadRequest("メールアドレスまたはパスワードが正しくありません".into()));
    }
    st.login_attempts.lock().unwrap_or_else(|p| p.into_inner()).remove(&email);
    let uid = user.map(|u| u.0).unwrap_or_default();
    let u2 = uid.clone();
    let token = st.store.control.call(move |c| create_session(c, &u2)).await?;
    session_response(&st, uid, token).await
}

pub async fn logout(State(st): State<AppState>, user: CurrentUser) -> AppResult<Response> {
    if let Some(h) = user.session_hash {
        st.store.control.call(move |c| Ok(c.execute("DELETE FROM sessions WHERE token_hash = ?1", [&h])?)).await?;
    }
    Ok(([(header::SET_COOKIE, clear_cookie(st.config.secure_cookie))], Json(json!({"ok": true}))).into_response())
}

async fn me_for(st: &AppState, user: CurrentUser) -> AppResult<Json<Value>> {
    let mut v = me_json(st, user.id.clone()).await?;
    if let Some(c) = user.csrf {
        v["csrf"] = Value::String(c);
    }
    v["auth_mode"] = json!(st.config.auth_mode);
    Ok(Json(v))
}

/// ログインなしモードで使うローカルユーザー（パスワードは設定しないのでログインには使えない）
pub const LOCAL_USER_EMAIL: &str = "local@genba-os.invalid";

/// ローカルユーザーと最初の組織を（無ければ）作り、セッションを発行する
async fn local_session(st: &AppState) -> AppResult<(String, String)> {
    st.store
        .control
        .call(|c| {
            let tx = c.transaction()?;
            let uid: Option<String> =
                tx.query_row("SELECT id FROM users WHERE email = ?1", [LOCAL_USER_EMAIL], |r| r.get(0)).optional()?;
            let uid = match uid {
                Some(u) => u,
                None => {
                    let u = new_id();
                    tx.execute(
                        "INSERT INTO users (id, email, name, password_hash, created_at) VALUES (?1, ?2, 'ローカルユーザー', '!', ?3)",
                        params![u, LOCAL_USER_EMAIL, now()],
                    )?;
                    u
                }
            };
            let tenants: i64 =
                tx.query_row("SELECT COUNT(*) FROM memberships WHERE user_id = ?1", [&uid], |r| r.get(0))?;
            if tenants == 0 {
                let tid = new_id();
                tx.execute("INSERT INTO tenants (id, name, created_at) VALUES (?1, 'マイ組織', ?2)", params![tid, now()])?;
                tx.execute(
                    "INSERT INTO memberships (tenant_id, user_id, role, created_at) VALUES (?1, ?2, 'owner', ?3)",
                    params![tid, uid, now()],
                )?;
            }
            let token = create_session(&tx, &uid)?;
            tx.commit()?;
            Ok((uid, token))
        })
        .await
}

/// GET /api/me — ログインなしモードでは、未ログインでも自動的にローカルユーザーとして入る
pub async fn me(State(st): State<AppState>, user: Result<CurrentUser, AppError>) -> AppResult<Response> {
    match user {
        Ok(u) => Ok(me_for(&st, u).await?.into_response()),
        Err(AppError::Unauthorized) if st.config.auth_mode == "none" => {
            let (uid, token) = local_session(&st).await?;
            session_response(&st, uid, token).await
        }
        Err(e) => Err(e),
    }
}

/// パスワード認証が無効なモードでは、ログイン関連の API を閉じる
fn require_password_mode(st: &AppState) -> AppResult<()> {
    if st.config.auth_mode == "password" {
        Ok(())
    } else {
        Err(AppError::NotFound)
    }
}

#[derive(Deserialize)]
pub struct UpdateMeReq {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    current_password: Option<String>,
    #[serde(default)]
    new_password: Option<String>,
}

pub async fn update_me(State(st): State<AppState>, user: CurrentUser, Json(r): Json<UpdateMeReq>) -> AppResult<Json<Value>> {
    if let Some(n) = &r.name {
        let n = validate_name(n, "表示名")?;
        let uid = user.id.clone();
        st.store.control.call(move |c| Ok(c.execute("UPDATE users SET name = ?1 WHERE id = ?2", params![n, uid])?)).await?;
    }
    if let Some(np) = r.new_password {
        validate_password(&np)?;
        let uid = user.id.clone();
        let hash: String = st
            .store
            .control
            .call(move |c| Ok(c.query_row("SELECT password_hash FROM users WHERE id = ?1", [&uid], |r| r.get(0))?))
            .await?;
        if !verify_password(r.current_password.unwrap_or_default(), hash).await {
            return Err(bad("現在のパスワードが正しくありません"));
        }
        let new_hash = hash_password(np).await?;
        let uid = user.id.clone();
        let keep = user.session_hash.clone().unwrap_or_default();
        st.store
            .control
            .call(move |c| {
                c.execute("UPDATE users SET password_hash = ?1 WHERE id = ?2", params![new_hash, uid])?;
                // 他の端末のセッションを無効化
                c.execute("DELETE FROM sessions WHERE user_id = ?1 AND token_hash <> ?2", params![uid, keep])?;
                Ok(())
            })
            .await?;
    }
    me_for(&st, user).await
}

#[derive(Deserialize)]
pub struct CreateTenantReq {
    name: String,
}

pub async fn create_tenant(State(st): State<AppState>, user: CurrentUser, Json(r): Json<CreateTenantReq>) -> AppResult<Json<Value>> {
    if user.token_tenant.is_some() {
        return Err(AppError::Forbidden("APIトークンでは組織を作成できません".into()));
    }
    let name = validate_name(&r.name, "組織名")?;
    let tid = new_id();
    let (t2, uid) = (tid.clone(), user.id.clone());
    st.store
        .control
        .call(move |c| {
            let tx = c.transaction()?;
            let count: i64 = tx.query_row(
                "SELECT COUNT(*) FROM memberships WHERE user_id = ?1 AND role = 'owner'",
                [&uid],
                |r| r.get(0),
            )?;
            if count >= 20 {
                return Err(bad("作成できる組織は20個までです"));
            }
            tx.execute("INSERT INTO tenants (id, name, created_at) VALUES (?1, ?2, ?3)", params![t2, name, now()])?;
            tx.execute(
                "INSERT INTO memberships (tenant_id, user_id, role, created_at) VALUES (?1, ?2, 'owner', ?3)",
                params![t2, uid, now()],
            )?;
            tx.commit()?;
            Ok(())
        })
        .await?;
    Ok(Json(json!({"id": tid})))
}

pub async fn invite_info(State(st): State<AppState>, Path(token): Path<String>) -> AppResult<Json<Value>> {
    let v = st
        .store
        .control
        .read(move |c| {
            Ok(c.query_row(
                "SELECT t.name, i.role FROM invites i JOIN tenants t ON t.id = i.tenant_id WHERE i.token = ?1 AND i.expires_at > ?2 AND i.uses < i.max_uses",
                params![token, now()],
                |r| Ok(json!({"tenant_name": r.get::<_, String>(0)?, "role": r.get::<_, String>(1)?})),
            )
            .optional()?)
        })
        .await?;
    v.map(Json).ok_or_else(|| bad("招待リンクが無効か、有効期限が切れています"))
}

pub async fn accept_invite(State(st): State<AppState>, user: CurrentUser, Path(token): Path<String>) -> AppResult<Json<Value>> {
    let uid = user.id.clone();
    let tid = st
        .store
        .control
        .call(move |c| {
            let tx = c.transaction()?;
            let tid = accept_invite_tx(&tx, &token, &uid)?;
            tx.commit()?;
            Ok(tid)
        })
        .await?;
    Ok(Json(json!({"tenant_id": tid})))
}

/// 画面が必要とする公開設定
pub async fn public_config(State(st): State<AppState>) -> Json<Value> {
    Json(json!({"allow_signup": st.config.allow_signup, "mail_enabled": st.config.mail_mode != "off", "auth_mode": st.config.auth_mode}))
}

#[derive(Deserialize)]
pub struct ForgotReq {
    email: String,
}

/// パスワード再設定メールを送る。ユーザーの存在有無は応答から分からないようにする
pub async fn forgot_password(State(st): State<AppState>, Json(r): Json<ForgotReq>) -> AppResult<Json<Value>> {
    require_password_mode(&st)?;
    if st.config.mail_mode == "off" {
        return Err(bad("メール送信が設定されていないため、パスワードを再設定できません。管理者に連絡してください"));
    }
    let email = r.email.trim().to_lowercase();
    {
        let key = format!("forgot:{email}");
        let mut m = st.login_attempts.lock().unwrap_or_else(|p| p.into_inner());
        m.retain(|_, (_, t)| t.elapsed() < LOGIN_WINDOW);
        let e = m.entry(key).or_insert((0, Instant::now()));
        e.0 += 1;
        if e.0 > 5 {
            return Err(AppError::TooManyRequests);
        }
    }
    let token = random_token();
    let hash = sha256_hex(&token);
    let e2 = email.clone();
    let found: Option<String> = st
        .store
        .control
        .call(move |c| {
            let uid: Option<String> = c.query_row("SELECT id FROM users WHERE email = ?1", [&e2], |r| r.get(0)).optional()?;
            if let Some(u) = &uid {
                c.execute("DELETE FROM password_resets WHERE user_id = ?1 OR expires_at < ?2", params![u, now()])?;
                let exp = (chrono::Utc::now() + chrono::Duration::hours(1)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
                c.execute(
                    "INSERT INTO password_resets (token_hash, user_id, created_at, expires_at) VALUES (?1, ?2, ?3, ?4)",
                    params![hash, u, now(), exp],
                )?;
            }
            Ok(uid)
        })
        .await?;
    if found.is_some() {
        let link = format!("{}/#/reset/{token}", st.config.public_url);
        let body = format!("現場OS のパスワード再設定のリクエストを受け付けました。\n1時間以内に次のリンクから新しいパスワードを設定してください。\n\n{link}\n\nお心当たりがない場合は、このメールを破棄してください。");
        let st2 = st.clone();
        tokio::spawn(async move {
            if let Err(e) = crate::outbox::send_mail(&st2, &email, "【現場OS】パスワード再設定", &body).await {
                tracing::warn!("password reset mail failed: {e}");
            }
        });
    }
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
pub struct ResetReq {
    token: String,
    password: String,
}

pub async fn reset_password(State(st): State<AppState>, Json(r): Json<ResetReq>) -> AppResult<Json<Value>> {
    require_password_mode(&st)?;
    validate_password(&r.password)?;
    let hash = sha256_hex(&r.token);
    let pw = hash_password(r.password).await?;
    st.store
        .control
        .call(move |c| {
            let tx = c.transaction()?;
            let uid: Option<String> = tx
                .query_row(
                    "SELECT user_id FROM password_resets WHERE token_hash = ?1 AND used = 0 AND expires_at > ?2",
                    params![hash, now()],
                    |r| r.get(0),
                )
                .optional()?;
            let uid = uid.ok_or_else(|| bad("リンクが無効か、有効期限が切れています。もう一度やり直してください"))?;
            tx.execute("UPDATE users SET password_hash = ?1 WHERE id = ?2", params![pw, uid])?;
            tx.execute("UPDATE password_resets SET used = 1 WHERE token_hash = ?1", [&hash])?;
            // 既存セッションはすべて無効化
            tx.execute("DELETE FROM sessions WHERE user_id = ?1", [&uid])?;
            tx.commit()?;
            Ok(())
        })
        .await?;
    Ok(Json(json!({"ok": true})))
}

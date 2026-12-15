use std::{
    net::{IpAddr, SocketAddr},
    time::{Duration, Instant},
};

use sha2::{Digest, Sha256};

use axum::{
    extract::{ConnectInfo, Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{
    auth::{clear_cookie, hash_password, password_hash_unusable, session_cookie, verify_password, CurrentUser, SESSION_DAYS},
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

fn ua_from(headers: &HeaderMap) -> Option<String> {
    headers.get(header::USER_AGENT).and_then(|v| v.to_str().ok()).map(|s| s.chars().take(512).collect())
}

fn record_login_failure(st: &AppState, email: &str) {
    let mut m = st.login_attempts.lock().unwrap_or_else(|p| p.into_inner());
    m.retain(|_, (_, t)| t.elapsed() < LOGIN_WINDOW);
    m.entry(email.to_string()).or_insert((0, Instant::now())).0 += 1;
}

fn normalize_recovery(code: &str) -> String {
    code.chars().filter(|c| c.is_ascii_alphanumeric()).flat_map(|c| c.to_uppercase()).collect()
}

fn gen_recovery_codes() -> Vec<String> {
    (0..8)
        .map(|_| {
            let t = random_token();
            let t = t[..16].to_uppercase();
            format!("{}-{}-{}-{}", &t[0..4], &t[4..8], &t[8..12], &t[12..16])
        })
        .collect()
}

/// 保存された TOTP シークレット（暗号化済み／旧平文の両対応）を検証用のバイト列にする
fn totp_secret_bytes(stored: &str) -> Vec<u8> {
    let plain = crate::secrets::decrypt_str(stored).unwrap_or_default();
    crate::totp::base32_decode(&plain).unwrap_or_default()
}

/// TOTP ステップの消費を1回の UPDATE でアトミックに行う（並行した同一コードの再利用を防ぐ）。
/// 1行更新できたときだけ成功とする。
async fn consume_totp_step(st: &AppState, uid: &str, step: i64) -> AppResult<bool> {
    let u = uid.to_string();
    let n = st
        .store
        .control
        .call(move |c| {
            Ok(c.execute(
                "UPDATE users SET totp_last_step = ?1 WHERE id = ?2 AND (totp_last_step IS NULL OR totp_last_step < ?1)",
                params![step, u],
            )?)
        })
        .await?;
    Ok(n == 1)
}

/// APIトークンではなくセッションログインでのみ許可する操作用
fn require_session(user: &CurrentUser) -> AppResult<()> {
    if user.token_tenant.is_some() {
        return Err(AppError::Forbidden("この操作にはログインが必要です".into()));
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
    let hash = sha256_hex(token);
    let inv: Option<(String, String)> = c
        .query_row(
            "SELECT tenant_id, role FROM invites WHERE token_hash = ?1 AND expires_at > ?2 AND uses < max_uses",
            params![hash, now()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let (tid, role) = inv.ok_or_else(|| bad("招待リンクが無効か、有効期限が切れています"))?;
    let n = c.execute(
        "INSERT OR IGNORE INTO memberships (tenant_id, user_id, role, created_at) VALUES (?1, ?2, ?3, ?4)",
        params![tid, uid, role, now()],
    )?;
    if n > 0 {
        c.execute("UPDATE invites SET uses = uses + 1 WHERE token_hash = ?1", [&hash])?;
    }
    Ok(tid)
}

fn create_session(c: &Connection, uid: &str, user_agent: Option<&str>) -> AppResult<String> {
    let token = random_token();
    let n = now();
    c.execute(
        "INSERT INTO sessions (token_hash, user_id, csrf, created_at, expires_at, user_agent, last_seen_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![sha256_hex(&token), uid, random_token(), n.clone(), now_plus_days(SESSION_DAYS), user_agent, n],
    )?;
    // 期限切れセッションの掃除
    c.execute("DELETE FROM sessions WHERE expires_at < ?1", [now()])?;
    Ok(token)
}

// ---------- メールアドレス確認（GENBA_VERIFY_EMAIL 有効時） ----------

const VERIFY_TOKEN_TTL_HOURS: i64 = 24;
const VERIFY_RESEND_INTERVAL_MINUTES: i64 = 10;

fn hash_verify_token(token: &str) -> String {
    sha256_hex(token)
}

fn verification_expires_at(now_dt: chrono::DateTime<chrono::Utc>) -> String {
    (now_dt + chrono::Duration::hours(VERIFY_TOKEN_TTL_HOURS)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// トークンが未使用で期限内か（expires_at / now は同じ書式の RFC3339 なので文字列比較できる）
fn verify_token_active(expires_at: &str, used: i64, now_rfc3339: &str) -> bool {
    used == 0 && expires_at > now_rfc3339
}

/// 前回の確認メールから10分以上経っていれば再送してよい
fn should_resend_verification(last_sent_at: Option<&str>, now_dt: chrono::DateTime<chrono::Utc>) -> bool {
    match last_sent_at.and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok()) {
        None => true,
        Some(last) => now_dt.signed_duration_since(last.with_timezone(&chrono::Utc)) >= chrono::Duration::minutes(VERIFY_RESEND_INTERVAL_MINUTES),
    }
}

/// 確認トークンを発行する（ハッシュのみ保存し、既存トークンは無効化する）。平文はメール送信側だけが使う
fn issue_verification_token(c: &Connection, uid: &str) -> AppResult<String> {
    let token = random_token();
    c.execute("DELETE FROM email_verifications WHERE user_id = ?1", [uid])?;
    c.execute(
        "INSERT INTO email_verifications (token_hash, user_id, created_at, expires_at) VALUES (?1, ?2, ?3, ?4)",
        params![hash_verify_token(&token), uid, now(), verification_expires_at(chrono::Utc::now())],
    )?;
    Ok(token)
}

fn spawn_verification_mail(st: &AppState, email: String, token: String) {
    let link = format!("{}/#/verify/{token}", st.config.public_url);
    let body = format!("現場OS の登録メールアドレスを確認してください。\n24時間以内に次のリンクを開いて登録を完了してください。\n\n{link}\n\nお心当たりがない場合は、このメールを破棄してください。");
    let st2 = st.clone();
    tokio::spawn(async move {
        if let Err(e) = crate::outbox::send_mail(&st2, &email, "【現場OS】メールアドレスを確認してください", &body).await {
            tracing::warn!("verification mail failed: {e}");
        }
    });
}

pub async fn me_json(st: &AppState, uid: String) -> AppResult<Value> {
    st.store
        .control
        .read(move |c| {
            let (id, email, name, created_at, totp_enabled, password_hash): (String, String, String, String, i64, String) = c
                .query_row("SELECT id, email, name, created_at, totp_enabled, password_hash FROM users WHERE id = ?1", [&uid], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?))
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
            Ok(json!({"user": {"id": id, "email": email, "name": name, "created_at": created_at, "totp_enabled": totp_enabled != 0, "has_password": !password_hash_unusable(&password_hash)}, "tenants": tenants}))
        })
        .await
}

/// ログイン/ログアウトを、そのユーザーが所属する各テナントの監査ログに記録する（記録の失敗で認証自体は止めない）
async fn audit_user_tenants(st: &AppState, uid: &str, action: &str, target: &str, detail: Value) {
    let u = uid.to_string();
    let tids: Vec<String> = match st
        .store
        .control
        .read(move |c| {
            let mut s = c.prepare("SELECT tenant_id FROM memberships WHERE user_id = ?1 ORDER BY created_at")?;
            let rows = s.query_map([&u], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .await
    {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!("auth audit tenant lookup failed: {e:?}");
            return;
        }
    };
    for tid in tids {
        match st.store.tenant(&tid) {
            Ok(db) => {
                let (t2, u2, a2, tg2, d2) = (tid.clone(), uid.to_string(), action.to_string(), target.to_string(), detail.clone());
                if let Err(e) = db.call(move |c| crate::db::audit(c, &t2, &u2, &a2, &tg2, d2)).await {
                    tracing::warn!("auth audit failed for tenant {tid}: {e:?}");
                }
            }
            Err(e) => tracing::warn!("auth audit skipped for tenant {tid}: {e:?}"),
        }
    }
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

pub async fn signup(State(st): State<AppState>, peer: ConnectInfo<SocketAddr>, headers: HeaderMap, Json(r): Json<SignupReq>) -> AppResult<Response> {
    require_password_mode(&st)?;
    st.rate.check(
        &format!("signup:ip:{}", crate::rate_limit::client_ip(peer.0.ip(), &headers, st.config.trust_proxy)),
        10,
        Duration::from_secs(3600),
    )?;
    let invite = r.invite.filter(|s| !s.is_empty());
    if !st.config.allow_signup && invite.is_none() {
        return Err(AppError::Forbidden("現在、新規登録は招待制です".into()));
    }
    // 初回設定より先に招待で登録されると、ログインなし時代のデータを引き継げなくなる
    if setup_required(&st).await? {
        return Err(AppError::Forbidden("先に管理者の初回設定を完了してください".into()));
    }
    let email = validate_email(&r.email)?;
    validate_password(&r.password)?;
    let name = validate_name(&r.name, "表示名")?;
    let tenant_name = match r.tenant_name.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(t) => validate_name(t, "組織名")?,
        None => format!("{name}の組織"),
    };
    // 重複チェックはパスワードのハッシュ化より前に行う（無駄な高コスト計算と列挙対策）
    {
        let e = email.clone();
        let exists: Option<String> = st.store.control.read(move |c| Ok(c.query_row("SELECT id FROM users WHERE email = ?1", [&e], |r| r.get(0)).optional()?)).await?;
        if exists.is_some() {
            return Err(AppError::Conflict("このメールアドレスは既に登録されています".into()));
        }
    }
    let hash = hash_password(r.password).await?;
    let ua = ua_from(&headers);
    let verify_required = st.config.verify_email;
    let email_for_verify = email.clone();
    let uid = new_id();
    let u2 = uid.clone();
    let (session_token, created_tid, verify_token) = st
        .store
        .control
        .call(move |c| {
            let tx = c.transaction()?;
            let exists: Option<String> =
                tx.query_row("SELECT id FROM users WHERE email = ?1", [&email], |r| r.get(0)).optional()?;
            if exists.is_some() {
                return Err(AppError::Conflict("このメールアドレスは既に登録されています".into()));
            }
            if verify_required {
                tx.execute(
                    "INSERT INTO users (id, email, name, password_hash, created_at, email_verified) VALUES (?1, ?2, ?3, ?4, ?5, 0)",
                    params![u2, email, name, hash, now()],
                )?;
            } else {
                tx.execute(
                    "INSERT INTO users (id, email, name, password_hash, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![u2, email, name, hash, now()],
                )?;
            }
            let mut created_tid: Option<String> = None;
            if let Some(inv) = invite {
                accept_invite_tx(&tx, &inv, &u2)?;
            } else {
                let tid = new_id();
                created_tid = Some(tid.clone());
                tx.execute("INSERT INTO tenants (id, name, created_at) VALUES (?1, ?2, ?3)", params![tid, tenant_name, now()])?;
                tx.execute(
                    "INSERT INTO memberships (tenant_id, user_id, role, created_at) VALUES (?1, ?2, 'owner', ?3)",
                    params![tid, u2, now()],
                )?;
            }
            // メール確認が必要な間はセッションを作らず、確認トークンだけ発行する（招待経由の登録もメール所有を証明しないため同じ扱い）
            let verify_token = if verify_required {
                Some(issue_verification_token(&tx, &u2)?)
            } else {
                None
            };
            let session_token = if verify_required {
                None
            } else {
                Some(create_session(&tx, &u2, ua.as_deref())?)
            };
            tx.commit()?;
            Ok((session_token, created_tid, verify_token))
        })
        .await?;
    if let Some(tid) = created_tid {
        if let Err(e) = st.store.create_tenant_db(&tid) {
            tracing::error!("failed to create tenant db for {tid}: {e:?}");
        }
    }
    note_new_account(&st).await;
    if let Some(vt) = verify_token {
        spawn_verification_mail(&st, email_for_verify, vt);
        return Ok(Json(json!({"verify_required": true})).into_response());
    }
    session_response(&st, uid, session_token.expect("non-verification signup must create a session")).await
}

/// ログインなしモードのローカルユーザーを除いたアカウント数
pub async fn count_accounts(store: &crate::db::Store) -> AppResult<i64> {
    store.control.read(|c| Ok(c.query_row("SELECT COUNT(*) FROM users WHERE email <> ?1", [LOCAL_USER_EMAIL], |r| r.get(0))?)).await
}

/// アカウントを作った後に呼ぶ（2人目からは「このPCを1人で使う構成」の緩和をやめる）
async fn note_new_account(st: &AppState) {
    if !matches!(count_accounts(&st.store).await, Ok(n) if n <= 1) {
        st.multi_user.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// 初回設定（管理者アカウントの作成）がまだか。自由登録を許可した構成では使わない
async fn setup_required(st: &AppState) -> AppResult<bool> {
    Ok(st.config.auth_mode == "password" && !st.config.allow_signup && count_accounts(&st.store).await? == 0)
}

#[derive(Deserialize)]
pub struct SetupReq {
    code: String,
    email: String,
    password: String,
    name: String,
    #[serde(default)]
    tenant_name: String,
}

/// 初回設定: 最初の管理者アカウントを作る。ログインなしモードのデータがあれば、そのユーザーをこのアカウントに変えて引き継ぐ
pub async fn setup(State(st): State<AppState>, peer: ConnectInfo<SocketAddr>, headers: HeaderMap, Json(r): Json<SetupReq>) -> AppResult<Response> {
    st.rate.check(
        &format!("setup:ip:{}", crate::rate_limit::client_ip(peer.0.ip(), &headers, st.config.trust_proxy)),
        20,
        Duration::from_secs(600),
    )?;
    if !setup_required(&st).await? {
        return Err(AppError::Conflict("初回設定は完了しています。ログインしてください".into()));
    }
    if st.setup_code.is_empty() || sha256_hex(r.code.trim()) != sha256_hex(&st.setup_code) {
        return Err(AppError::Forbidden("セットアップコードが違います。現場OSの黒いウィンドウ（サーバーのログ）に表示されたコードを入力してください".into()));
    }
    let email = validate_email(&r.email)?;
    validate_password(&r.password)?;
    if r.password.chars().count() < 12 {
        return Err(bad("管理者のパスワードは12文字以上にしてください"));
    }
    let local_part = email.split('@').next().unwrap_or_default();
    if local_part.len() >= 4 && r.password.to_lowercase().contains(local_part) {
        return Err(bad("パスワードにメールアドレスの一部を含めないでください"));
    }
    let name = validate_name(&r.name, "表示名")?;
    let tenant_name = match r.tenant_name.trim() {
        "" => format!("{name}の組織"),
        t => validate_name(t, "組織名")?,
    };
    let hash = hash_password(r.password).await?;
    let ua = ua_from(&headers);
    let (uid, token, created_tid) = st
        .store
        .control
        .call(move |c| {
            let tx = c.transaction()?;
            // 同時に2つ送られても、作れる管理者は1人だけ
            if tx.query_row("SELECT COUNT(*) FROM users WHERE email <> ?1", [LOCAL_USER_EMAIL], |r| r.get::<_, i64>(0))? > 0 {
                return Err(AppError::Conflict("初回設定は完了しています。ログインしてください".into()));
            }
            let local: Option<String> = tx.query_row("SELECT id FROM users WHERE email = ?1", [LOCAL_USER_EMAIL], |r| r.get(0)).optional()?;
            let uid = match local {
                Some(u) => {
                    tx.execute("UPDATE users SET email = ?1, name = ?2, password_hash = ?3 WHERE id = ?4", params![email, name, hash, u])?;
                    tx.execute("DELETE FROM sessions WHERE user_id = ?1", [&u])?;
                    u
                }
                None => {
                    let u = new_id();
                    tx.execute(
                        "INSERT INTO users (id, email, name, password_hash, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
                        params![u, email, name, hash, now()],
                    )?;
                    u
                }
            };
            let created_tid = ensure_tenant_tx(&tx, &uid, &tenant_name)?;
            let token = create_session(&tx, &uid, ua.as_deref())?;
            tx.commit()?;
            Ok((uid, token, created_tid))
        })
        .await?;
    if let Some(tid) = created_tid {
        if let Err(e) = st.store.create_tenant_db(&tid) {
            tracing::error!("failed to create tenant db for {tid}: {e:?}");
        }
    }
    audit_user_tenants(&st, &uid, "auth.setup", "", json!({})).await;
    session_response(&st, uid, token).await
}

/// どの組織にも入っていなければ、本人がオーナーの組織を作ってその ID を返す
fn ensure_tenant_tx(c: &Connection, uid: &str, name: &str) -> AppResult<Option<String>> {
    if c.query_row("SELECT COUNT(*) FROM memberships WHERE user_id = ?1", [uid], |r| r.get::<_, i64>(0))? > 0 {
        return Ok(None);
    }
    let tid = new_id();
    c.execute("INSERT INTO tenants (id, name, created_at) VALUES (?1, ?2, ?3)", params![tid, name, now()])?;
    c.execute("INSERT INTO memberships (tenant_id, user_id, role, created_at) VALUES (?1, ?2, 'owner', ?3)", params![tid, uid, now()])?;
    Ok(Some(tid))
}

/// `genba-os reset-password` の本体: 仮パスワードを設定し、2段階認証・セッション・未使用の再設定リンクを無効にする
pub async fn issue_temporary_password(store: &crate::db::Store, email: &str) -> AppResult<String> {
    let email = validate_email(email)?;
    let pw = random_token()[..20].to_string();
    let hash = hash_password(pw.clone()).await?;
    store
        .control
        .call(move |c| {
            let tx = c.transaction()?;
            let uid: String = tx
                .query_row("SELECT id FROM users WHERE email = ?1 AND email <> ?2", [email.as_str(), LOCAL_USER_EMAIL], |r| r.get(0))
                .optional()?
                .ok_or_else(|| bad("このメールアドレスのアカウントはありません"))?;
            tx.execute(
                "UPDATE users SET password_hash = ?1, totp_enabled = 0, totp_secret = NULL, totp_last_step = NULL WHERE id = ?2",
                params![hash, uid],
            )?;
            for t in ["totp_recovery_codes", "sessions", "password_resets"] {
                tx.execute(&format!("DELETE FROM {t} WHERE user_id = ?1"), [&uid])?;
            }
            tx.commit()?;
            Ok(())
        })
        .await?;
    Ok(pw)
}

#[derive(Deserialize)]
pub struct LoginReq {
    email: String,
    password: String,
    #[serde(default)]
    totp: Option<String>,
}

pub async fn login(State(st): State<AppState>, peer: ConnectInfo<SocketAddr>, headers: HeaderMap, Json(r): Json<LoginReq>) -> AppResult<Response> {
    require_password_mode(&st)?;
    st.rate.check(
        &format!("login:ip:{}", crate::rate_limit::client_ip(peer.0.ip(), &headers, st.config.trust_proxy)),
        30,
        Duration::from_secs(600),
    )?;
    let email = r.email.trim().to_lowercase();
    {
        let mut m = st.login_attempts.lock().unwrap_or_else(|p| p.into_inner());
        m.retain(|_, (_, t)| t.elapsed() < LOGIN_WINDOW);
        if let Some((n, _)) = m.get(&email) {
            if *n >= MAX_LOGIN_FAILURES {
                tracing::warn!(email_hash = %sha256_hex(&email), "login failed (rate limited)");
                return Err(AppError::TooManyRequests);
            }
        }
    }
    let e2 = email.clone();
    let user: Option<(String, String, i64, Option<String>, Option<i64>, i64)> = st
        .store
        .control
        .call(move |c| {
            Ok(c.query_row(
                "SELECT id, password_hash, totp_enabled, totp_secret, totp_last_step, email_verified FROM users WHERE email = ?1",
                [&e2],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
            )
            .optional()?)
        })
        .await?;
    let ok = match &user {
        Some((_, hash, _, _, _, _)) => verify_password(r.password.clone(), hash.clone()).await,
        None => {
            // ユーザー列挙を防ぐため、存在しない場合もハッシュ計算相当の時間をかける
            let _ = hash_password(r.password.clone()).await;
            false
        }
    };
    if !ok {
        tracing::warn!(email_hash = %sha256_hex(&email), "login failed");
        record_login_failure(&st, &email);
        return Err(AppError::BadRequest("メールアドレスまたはパスワードが正しくありません".into()));
    }
    let (uid, _, totp_enabled, totp_secret, totp_last_step, email_verified) = user.clone().unwrap();
    if st.config.verify_email && email_verified == 0 {
        // 確認メールは10分に1回まで再送する
        let u2 = uid.clone();
        let last_sent: Option<String> = st
            .store
            .control
            .read(move |c| Ok(c.query_row("SELECT MAX(created_at) FROM email_verifications WHERE user_id = ?1", [&u2], |r| r.get::<_, Option<String>>(0))?))
            .await?;
        if should_resend_verification(last_sent.as_deref(), chrono::Utc::now()) {
            let u3 = uid.clone();
            let token = st.store.control.call(move |c| issue_verification_token(c, &u3)).await?;
            spawn_verification_mail(&st, email.clone(), token);
        }
        return Ok((StatusCode::FORBIDDEN, Json(json!({"error": "email_unverified", "message": "メールアドレスの確認が完了していません。確認メール内のリンクを開いて登録を完了してください"}))).into_response());
    }
    if totp_enabled != 0 {
        let code = r.totp.as_deref().map(str::trim).filter(|s| !s.is_empty());
        let Some(code) = code else {
            return Ok((StatusCode::UNAUTHORIZED, Json(json!({"error": "totp_required"}))).into_response());
        };
        let secret = totp_secret_bytes(totp_secret.as_deref().unwrap_or_default());
        let matched = crate::totp::verify(&secret, code, crate::totp::current_step(), totp_last_step);
        if let Some(step) = matched {
            // ステップ消費が競合で負けた場合は再利用として失敗にする
            if !consume_totp_step(&st, &uid, step).await? {
                tracing::warn!(email_hash = %sha256_hex(&email), "totp replay refused");
                record_login_failure(&st, &email);
                return Err(AppError::BadRequest("認証コードが正しくありません".into()));
            }
        } else {
            // リカバリコード（1回限り）
            let hash = sha256_hex(&normalize_recovery(code));
            let u2 = uid.clone();
            let used = st
                .store
                .control
                .call(move |c| Ok(c.execute("DELETE FROM totp_recovery_codes WHERE user_id = ?1 AND code_hash = ?2", params![u2, hash])?))
                .await?;
            if used == 0 {
                tracing::warn!(email_hash = %sha256_hex(&email), "totp failed");
                record_login_failure(&st, &email);
                return Err(AppError::BadRequest("認証コードが正しくありません".into()));
            }
        }
    }
    st.login_attempts.lock().unwrap_or_else(|p| p.into_inner()).remove(&email);
    let ua = ua_from(&headers);
    let u2 = uid.clone();
    let token = st.store.control.call(move |c| create_session(c, &u2, ua.as_deref())).await?;
    audit_user_tenants(&st, &uid, "auth.login", "", json!({})).await;
    session_response(&st, uid, token).await
}

pub async fn logout(State(st): State<AppState>, user: CurrentUser) -> AppResult<Response> {
    if let Some(h) = user.session_hash.clone() {
        st.store.control.call(move |c| Ok(c.execute("DELETE FROM sessions WHERE token_hash = ?1", [&h])?)).await?;
        audit_user_tenants(&st, &user.id, "auth.logout", "", json!({})).await;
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
async fn local_session(st: &AppState, user_agent: Option<String>) -> AppResult<(String, String)> {
    let (uid, token, created_tid) = st
        .store
        .control
        .call(move |c| {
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
            let created_tid = ensure_tenant_tx(&tx, &uid, "マイ組織")?;
            let token = create_session(&tx, &uid, user_agent.as_deref())?;
            tx.commit()?;
            Ok((uid, token, created_tid))
        })
        .await?;
    if let Some(tid) = created_tid {
        if let Err(e) = st.store.create_tenant_db(&tid) {
            tracing::error!("failed to create tenant db for {tid}: {e:?}");
        }
    }
    Ok((uid, token))
}

/// GET /api/me — ログインなしモードでは、未ログインでも自動的にローカルユーザーとして入る
pub async fn me(State(st): State<AppState>, headers: HeaderMap, user: Result<CurrentUser, AppError>) -> AppResult<Response> {
    match user {
        Ok(u) => Ok(me_for(&st, u).await?.into_response()),
        Err(AppError::Unauthorized) if st.config.auth_mode == "none" => {
            let (uid, token) = local_session(&st, ua_from(&headers)).await?;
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
    require_session(&user)?;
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
        // SSO専用ユーザー（パスワード未設定）は現在のパスワード無しで設定できる
        if !password_hash_unusable(&hash) && !verify_password(r.current_password.unwrap_or_default(), hash).await {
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
    if let Err(e) = st.store.create_tenant_db(&tid) {
        tracing::error!("failed to create tenant db for {tid}: {e:?}");
    }
    Ok(Json(json!({"id": tid})))
}

pub async fn invite_info(State(st): State<AppState>, Path(token): Path<String>) -> AppResult<Json<Value>> {
    let hash = sha256_hex(&token);
    let v = st
        .store
        .control
        .read(move |c| {
            Ok(c.query_row(
                "SELECT t.name, i.role FROM invites i JOIN tenants t ON t.id = i.tenant_id WHERE i.token_hash = ?1 AND i.expires_at > ?2 AND i.uses < i.max_uses",
                params![hash, now()],
                |r| Ok(json!({"tenant_name": r.get::<_, String>(0)?, "role": r.get::<_, String>(1)?})),
            )
            .optional()?)
        })
        .await?;
    v.map(Json).ok_or_else(|| bad("招待リンクが無効か、有効期限が切れています"))
}

pub async fn accept_invite(State(st): State<AppState>, user: CurrentUser, Path(token): Path<String>) -> AppResult<Json<Value>> {
    require_session(&user)?;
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
pub async fn public_config(State(st): State<AppState>) -> AppResult<Json<Value>> {
    let setup = setup_required(&st).await?;
    // 初回設定の画面で「これまでのデータを引き継ぐ」と案内するため
    let has_data = setup
        && st.store.control.read(|c| Ok(c.query_row("SELECT COUNT(*) FROM memberships", [], |r| r.get::<_, i64>(0))?)).await? > 0;
    Ok(Json(json!({"setup_required": setup, "setup_has_data": has_data, "allow_signup": st.config.allow_signup, "mail_enabled": st.config.mail_mode != "off", "auth_mode": st.config.auth_mode, "oidc": {"enabled": st.config.oidc_enabled(), "name": st.config.oidc_name}})))
}

#[derive(Deserialize)]
pub struct ForgotReq {
    email: String,
}

/// パスワード再設定メールを送る。ユーザーの存在有無は応答から分からないようにする
pub async fn forgot_password(State(st): State<AppState>, peer: ConnectInfo<SocketAddr>, headers: HeaderMap, Json(r): Json<ForgotReq>) -> AppResult<Json<Value>> {
    require_password_mode(&st)?;
    if st.config.mail_mode == "off" {
        return Err(bad("メール送信が設定されていないため、パスワードを再設定できません。サーバーを管理している人が「genba-os reset-password メールアドレス」で仮パスワードを発行できます"));
    }
    st.rate.check(
        &format!("forgot:ip:{}", crate::rate_limit::client_ip(peer.0.ip(), &headers, st.config.trust_proxy)),
        30,
        Duration::from_secs(600),
    )?;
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

#[derive(Deserialize)]
pub struct VerifyQuery {
    token: String,
}

/// メール内の確認リンク: ユーザーを確認済みにし、ログインと同じ応答（セッション付き）を返す
pub async fn verify_email(State(st): State<AppState>, headers: HeaderMap, Query(q): Query<VerifyQuery>) -> AppResult<Response> {
    require_password_mode(&st)?;
    let hash = hash_verify_token(&q.token);
    let ua = ua_from(&headers);
    let (uid, token) = st
        .store
        .control
        .call(move |c| {
            let tx = c.transaction()?;
            let row: Option<(String, String, i64)> = tx
                .query_row("SELECT user_id, expires_at, used FROM email_verifications WHERE token_hash = ?1", [&hash], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })
                .optional()?;
            let (uid, expires_at, used) = row.ok_or_else(|| bad("リンクが無効か、有効期限が切れています"))?;
            if !verify_token_active(&expires_at, used, &now()) {
                return Err(bad("リンクが無効か、有効期限が切れています。ログインすると確認メールを再送できます"));
            }
            tx.execute("UPDATE users SET email_verified = 1 WHERE id = ?1", [&uid])?;
            tx.execute("UPDATE email_verifications SET used = 1 WHERE token_hash = ?1", [&hash])?;
            let token = create_session(&tx, &uid, ua.as_deref())?;
            tx.commit()?;
            Ok((uid, token))
        })
        .await?;
    audit_user_tenants(&st, &uid, "auth.login", "", json!({})).await;
    session_response(&st, uid, token).await
}

// ---------- OIDC SSO（GENBA_OIDC_* 設定時。認可コード + PKCE S256） ----------

fn b64url_encode(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len() * 4 / 3 + 4);
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(ALPHABET[(n >> 18) as usize & 63] as char);
        out.push(ALPHABET[(n >> 12) as usize & 63] as char);
        if chunk.len() > 1 {
            out.push(ALPHABET[(n >> 6) as usize & 63] as char);
        }
        if chunk.len() > 2 {
            out.push(ALPHABET[n as usize & 63] as char);
        }
    }
    out
}

fn b64url_decode(s: &str) -> Option<Vec<u8>> {
    let s = s.trim_end_matches('=');
    let mut out = Vec::with_capacity(s.len() * 3 / 4 + 4);
    let mut buf: u32 = 0;
    let mut bits: u32 = 0;
    for c in s.chars() {
        let v = match c {
            'A'..='Z' => c as u32 - 'A' as u32,
            'a'..='z' => c as u32 - 'a' as u32 + 26,
            '0'..='9' => c as u32 - '0' as u32 + 52,
            '-' => 62,
            '_' => 63,
            _ => return None,
        };
        buf = (buf << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xff) as u8);
        }
    }
    Some(out)
}

fn pkce_challenge(verifier: &str) -> String {
    b64url_encode(&Sha256::digest(verifier.as_bytes()))
}

#[allow(dead_code)] // テストで使用（本番は verify_id_token_signature が署名検証付きでデコードする）
fn decode_jwt_payload(token: &str) -> Option<Value> {
    let mut parts = token.split('.');
    let _header = parts.next()?;
    let payload = parts.next()?;
    serde_json::from_slice(&b64url_decode(payload)?).ok()
}

/// id_token のクレーム検証（iss / aud / exp / nonce）。署名は verify_id_token_signature で検証する。
fn validate_id_token_claims(claims: &Value, issuer: &str, client_id: &str, nonce: &str, now_ts: i64) -> Result<(), &'static str> {
    let iss = claims["iss"].as_str().unwrap_or_default().trim_end_matches('/');
    if iss.is_empty() || iss != issuer.trim_end_matches('/') {
        return Err("invalid_token");
    }
    let aud_ok = match &claims["aud"] {
        Value::String(a) => a == client_id,
        Value::Array(a) => a.iter().any(|v| v.as_str() == Some(client_id)),
        _ => false,
    };
    if !aud_ok {
        return Err("invalid_token");
    }
    let exp = claims["exp"].as_i64().or_else(|| claims["exp"].as_f64().map(|f| f as i64)).ok_or("invalid_token")?;
    if exp <= now_ts {
        return Err("invalid_token");
    }
    if claims["nonce"].as_str() != Some(nonce) {
        return Err("invalid_token");
    }
    Ok(())
}

fn sso_redirect(location: String) -> Response {
    (StatusCode::FOUND, [(header::LOCATION, location)]).into_response()
}

fn sso_error(code: &str) -> Response {
    sso_redirect(format!("/#/login?sso_error={code}"))
}

/// IdP への接続クライアント。Webhook と同じ SSRF 対策（名前解決した IP を検査して固定し、リダイレクトは追わない）。
/// ただし issuer は運用者が環境変数で指定するサーバー側設定であり、http が許されるのはループバック（127.0.0.1/localhost）のときだけ（テスト用）。
async fn oidc_http_client(url_str: &str) -> Result<reqwest::Client, String> {
    let url = reqwest::Url::parse(url_str).map_err(|e| e.to_string())?;
    let host = url.host_str().ok_or_else(|| "OIDC 接続先にホストがありません".to_string())?.to_string();
    let local = host.eq_ignore_ascii_case("localhost") || host.parse::<IpAddr>().map(|ip| ip.is_loopback()).unwrap_or(false);
    if url.scheme() != "https" && !(url.scheme() == "http" && local) {
        return Err("OIDC 接続先は https（http はループバックのみ）が必須です".into());
    }
    let addr = crate::outbox::resolve_safe(&url, local).await.map_err(|e| e.replace("Webhook", "OIDC"))?;
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .resolve(&host, addr)
        .build()
        .map_err(|e| e.to_string())
}

async fn oidc_discovery(st: &AppState) -> Result<Value, &'static str> {
    let issuer = st.config.oidc_issuer.clone().ok_or("disabled")?;
    {
        let cache = st.oidc_discovery.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((doc, at)) = cache.as_ref() {
            if at.elapsed() < Duration::from_secs(3600) {
                return Ok(doc.clone());
            }
        }
    }
    let url = format!("{issuer}/.well-known/openid-configuration");
    let client = oidc_http_client(&url).await.map_err(|_| "discovery")?;
    let resp = client.get(&url).send().await.map_err(|_| "discovery")?;
    if !resp.status().is_success() {
        return Err("discovery");
    }
    let doc: Value = serde_json::from_str(&resp.text().await.map_err(|_| "discovery")?).map_err(|_| "discovery")?;
    let doc_issuer = doc["issuer"].as_str().unwrap_or_default().trim_end_matches('/');
    if doc_issuer.is_empty() || doc_issuer != issuer.trim_end_matches('/') {
        tracing::warn!("oidc discovery issuer mismatch");
        return Err("discovery");
    }
    *st.oidc_discovery.lock().unwrap_or_else(|p| p.into_inner()) = Some((doc.clone(), Instant::now()));
    Ok(doc)
}

/// JWKS を取得する（discovery の jwks_uri。1時間キャッシュ、force で再取得）
async fn oidc_jwks(st: &AppState, force: bool) -> Result<Value, &'static str> {
    if !force {
        let cache = st.oidc_jwks.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((doc, at)) = cache.as_ref() {
            if at.elapsed() < Duration::from_secs(3600) {
                return Ok(doc.clone());
            }
        }
    }
    let doc = oidc_discovery(st).await?;
    let jwks_uri = doc["jwks_uri"].as_str().ok_or("discovery")?.to_string();
    let client = oidc_http_client(&jwks_uri).await.map_err(|_| "discovery")?;
    let resp = client.get(&jwks_uri).send().await.map_err(|_| "discovery")?;
    if !resp.status().is_success() {
        return Err("discovery");
    }
    let jwks: Value = serde_json::from_str(&resp.text().await.map_err(|_| "discovery")?).map_err(|_| "discovery")?;
    if !jwks["keys"].is_array() {
        return Err("discovery");
    }
    *st.oidc_jwks.lock().unwrap_or_else(|p| p.into_inner()) = Some((jwks.clone(), Instant::now()));
    Ok(jwks)
}

fn jwt_kid(token: &str) -> Option<String> {
    jsonwebtoken::decode_header(token).ok().and_then(|h| h.kid)
}

fn jwks_has_kid(jwks: &Value, kid: &str) -> bool {
    jwks["keys"].as_array().map(|ks| ks.iter().any(|k| k["kid"].as_str() == Some(kid))).unwrap_or(false)
}

fn decoding_key_for(jwk: &Value, alg: jsonwebtoken::Algorithm) -> Result<jsonwebtoken::DecodingKey, &'static str> {
    use jsonwebtoken::Algorithm;
    match (alg, jwk["kty"].as_str().unwrap_or_default()) {
        (Algorithm::RS256, "RSA") => {
            let n = jwk["n"].as_str().ok_or("invalid_token")?;
            let e = jwk["e"].as_str().ok_or("invalid_token")?;
            jsonwebtoken::DecodingKey::from_rsa_components(n, e).map_err(|_| "invalid_token")
        }
        (Algorithm::ES256, "EC") => {
            if jwk["crv"].as_str() != Some("P-256") {
                return Err("invalid_token");
            }
            let x = jwk["x"].as_str().ok_or("invalid_token")?;
            let y = jwk["y"].as_str().ok_or("invalid_token")?;
            jsonwebtoken::DecodingKey::from_ec_components(x, y).map_err(|_| "invalid_token")
        }
        _ => Err("invalid_token"),
    }
}

/// id_token の署名を JWKS で検証する。許可アルゴリズムは RS256 / ES256 のみ（none・HS* は拒否）。
fn verify_id_token_signature(token: &str, jwks: &Value) -> Result<Value, &'static str> {
    use jsonwebtoken::Algorithm;
    let header = jsonwebtoken::decode_header(token).map_err(|_| "invalid_token")?;
    let alg = match header.alg {
        Algorithm::RS256 | Algorithm::ES256 => header.alg,
        _ => return Err("invalid_token"),
    };
    let keys = jwks["keys"].as_array().ok_or("invalid_token")?;
    let candidates: Vec<&Value> = match &header.kid {
        Some(kid) => keys.iter().filter(|k| k["kid"].as_str() == Some(kid.as_str())).collect(),
        None => keys.iter().collect(),
    };
    if candidates.is_empty() {
        return Err("invalid_token");
    }
    let mut validation = jsonwebtoken::Validation::new(alg);
    validation.required_spec_claims.clear();
    validation.validate_exp = false;
    validation.validate_aud = false;
    for jwk in candidates {
        let key = decoding_key_for(jwk, alg)?;
        if let Ok(data) = jsonwebtoken::decode::<Value>(token, &key, &validation) {
            return Ok(data.claims);
        }
    }
    Err("invalid_token")
}

async fn create_login_session_token(st: &AppState, uid: &str, headers: &HeaderMap) -> Result<String, &'static str> {
    let ua = ua_from(headers);
    let u = uid.to_string();
    st.store
        .control
        .call(move |c| create_session(c, &u, ua.as_deref()))
        .await
        .map_err(|_| "internal")
}

/// パスワードログインと同じセッションを作り、`/` へ Cookie 付きでリダイレクトする
async fn finish_oidc_login(st: &AppState, uid: &str, headers: &HeaderMap) -> Result<Response, &'static str> {
    let token = create_login_session_token(st, uid, headers).await?;
    audit_user_tenants(st, uid, "auth.login", "", json!({"method": "oidc"})).await;
    let cookie = session_cookie(&token, st.config.secure_cookie);
    Ok((StatusCode::FOUND, [(header::LOCATION, "/".to_string()), (header::SET_COOKIE, cookie)]).into_response())
}

#[derive(Debug, Default, Deserialize)]
pub struct OidcStartQuery {
    #[serde(default)]
    login_hint: Option<String>,
}

pub async fn oidc_start(State(st): State<AppState>, peer: ConnectInfo<SocketAddr>, headers: HeaderMap, Query(q): Query<OidcStartQuery>) -> Response {
    if !st.config.oidc_enabled() {
        return sso_error("disabled");
    }
    // 未認証で叩ける開始エンドポイントなので、他と同様にIP単位でレート制限する
    if st
        .rate
        .check(
            &format!("oidc_start:ip:{}", crate::rate_limit::client_ip(peer.0.ip(), &headers, st.config.trust_proxy)),
            30,
            Duration::from_secs(600),
        )
        .is_err()
    {
        return sso_error("rate_limited");
    }
    match oidc_start_inner(&st, &q).await {
        Ok(r) => r,
        Err(code) => sso_error(code),
    }
}

async fn oidc_start_inner(st: &AppState, q: &OidcStartQuery) -> Result<Response, &'static str> {
    let doc = oidc_discovery(st).await?;
    let authorization_endpoint = doc["authorization_endpoint"].as_str().ok_or("discovery")?;
    let state = random_token();
    let nonce = random_token();
    let verifier = random_token();
    let challenge = pkce_challenge(&verifier);
    {
        let mut m = st.oidc_flows.lock().unwrap_or_else(|p| p.into_inner());
        let now_i = Instant::now();
        m.retain(|_, f| f.expires > now_i);
        if m.len() >= 10_000 {
            return Err("rate_limited");
        }
        m.insert(
            state.clone(),
            crate::OidcFlow { nonce: nonce.clone(), verifier, expires: now_i + Duration::from_secs(600) },
        );
    }
    let redirect_uri = format!("{}/api/auth/oidc/callback", st.config.public_url);
    let mut url = reqwest::Url::parse(authorization_endpoint).map_err(|_| "discovery")?;
    {
        let client_id = st.config.oidc_client_id.as_deref().unwrap_or_default();
        let mut qp = url.query_pairs_mut();
        qp.append_pair("response_type", "code");
        qp.append_pair("client_id", client_id);
        qp.append_pair("redirect_uri", &redirect_uri);
        qp.append_pair("scope", "openid email profile");
        qp.append_pair("state", &state);
        qp.append_pair("nonce", &nonce);
        qp.append_pair("code_challenge", &challenge);
        qp.append_pair("code_challenge_method", "S256");
        if let Some(h) = q.login_hint.as_deref().map(str::trim).filter(|s| !s.is_empty() && s.len() <= 254) {
            qp.append_pair("login_hint", h);
        }
    }
    Ok(sso_redirect(url.to_string()))
}

#[derive(Debug, Default, Deserialize)]
pub struct OidcCallbackQuery {
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    error: Option<String>,
}

pub async fn oidc_callback(State(st): State<AppState>, headers: HeaderMap, Query(q): Query<OidcCallbackQuery>) -> Response {
    if !st.config.oidc_enabled() {
        return sso_error("disabled");
    }
    match oidc_callback_inner(&st, &headers, &q).await {
        Ok(r) => r,
        Err(code) => sso_error(code),
    }
}

async fn oidc_callback_inner(st: &AppState, headers: &HeaderMap, q: &OidcCallbackQuery) -> Result<Response, &'static str> {
    if q.error.is_some() {
        return Err("provider");
    }
    let code = q.code.as_deref().map(str::trim).filter(|s| !s.is_empty()).ok_or("invalid_request")?;
    let state = q.state.as_deref().map(str::trim).filter(|s| !s.is_empty()).ok_or("state")?;
    // state は1回限りで消費する（10分で失効）
    let flow = {
        let mut m = st.oidc_flows.lock().unwrap_or_else(|p| p.into_inner());
        let f = m.remove(state);
        match f {
            Some(f) if f.expires > Instant::now() => Some(f),
            _ => None,
        }
    }
    .ok_or("state")?;

    let doc = oidc_discovery(st).await?;
    let token_endpoint = doc["token_endpoint"].as_str().ok_or("discovery")?;
    let issuer = st.config.oidc_issuer.clone().ok_or("disabled")?;
    let client_id = st.config.oidc_client_id.clone().ok_or("disabled")?;
    let client_secret = st.config.oidc_client_secret.clone().ok_or("disabled")?;
    let redirect_uri = format!("{}/api/auth/oidc/callback", st.config.public_url);
    let client = oidc_http_client(token_endpoint).await.map_err(|_| "token")?;
    let resp = client
        .post(token_endpoint)
        .form(&[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", redirect_uri.as_str()),
            ("code_verifier", flow.verifier.as_str()),
            ("client_id", client_id.as_str()),
            ("client_secret", client_secret.as_str()),
        ])
        .send()
        .await
        .map_err(|_| "token")?;
    if !resp.status().is_success() {
        return Err("token");
    }
    let token_resp: Value = serde_json::from_str(&resp.text().await.map_err(|_| "token")?).map_err(|_| "token")?;
    let id_token = token_resp["id_token"].as_str().ok_or("token")?;
    // id_token の署名を JWKS（discovery の jwks_uri）で検証する（RS256 / ES256 のみ許可）。
    // 未知の kid の場合は鍵ローテーションに備えて1回だけ再取得して再検証する。
    let jwks = oidc_jwks(st, false).await?;
    let claims = match verify_id_token_signature(id_token, &jwks) {
        Ok(c) => c,
        Err(e) => {
            let kid_known = jwt_kid(id_token).map(|kid| jwks_has_kid(&jwks, &kid)).unwrap_or(false);
            if kid_known {
                return Err(e);
            }
            let fresh = oidc_jwks(st, true).await?;
            verify_id_token_signature(id_token, &fresh)?
        }
    };
    validate_id_token_claims(&claims, &issuer, &client_id, &flow.nonce, chrono::Utc::now().timestamp())?;
    let email_raw = claims["email"].as_str().ok_or("no_email")?;
    let email = validate_email(email_raw).map_err(|_| "no_email")?;
    // メール所有の証明として、email_verified が boolean true / "true" のときだけ許可する（不在・その他は拒否）
    let email_verified = match claims.get("email_verified") {
        Some(Value::Bool(true)) => true,
        Some(Value::String(s)) => s.eq_ignore_ascii_case("true"),
        // Claim absent (Entra ID omits it): allowed only when the operator opted in and restricted domains.
        None => st.config.oidc_trust_email,
        _ => false,
    };
    if !email_verified {
        return Err("unverified");
    }
    if !st.config.oidc_allowed_domains.is_empty() {
        let domain = email.rsplit('@').next().unwrap_or_default();
        if !st.config.oidc_allowed_domains.iter().any(|d| d == domain) {
            return Err("domain");
        }
    }

    // メールアドレスでユーザー検索（users.email は COLLATE NOCASE のため大文字小文字を区別しない）
    let e2 = email.clone();
    let existing: Option<(String, i64)> = st
        .store
        .control
        .read(move |c| {
            Ok(c.query_row(
                "SELECT id, totp_enabled FROM users WHERE email = ?1",
                [&e2],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)),
            )
            .optional()?)
        })
        .await
        .map_err(|_| "internal")?;

    let (uid, totp_enabled) = match existing {
        Some((uid, totp_enabled)) => (uid, totp_enabled),
        None => {
            if !st.config.oidc_auto_create {
                return Err("not_found");
            }
            // 初回設定より先に作ると、ログインなし時代のデータを引き継げなくなる
            if setup_required(st).await.map_err(|_| "internal")? {
                return Err("setup");
            }
            // 自動作成: サインアップと同じく本人専用の組織を作る（パスワードは使えない値にし、SSO 専用にする）
            let display_name = claims["name"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .map(str::to_string)
                .or_else(|| {
                    let given = claims["given_name"].as_str().unwrap_or_default().trim();
                    let family = claims["family_name"].as_str().unwrap_or_default().trim();
                    let full = format!("{given} {family}").trim().to_string();
                    (!full.is_empty()).then_some(full)
                })
                .unwrap_or_else(|| email.split('@').next().unwrap_or("ユーザー").to_string());
            let name = validate_name(&display_name, "表示名").unwrap_or_else(|_| email.split('@').next().unwrap_or("ユーザー").chars().take(100).collect());
            let tenant_name = format!("{name}の組織");
            let uid = new_id();
            let (uid2, email2, name2, tenant2) = (uid.clone(), email.clone(), name.clone(), tenant_name.clone());
            let (resolved_uid, created_tid, totp_enabled) = st
                .store
                .control
                .call(move |c| {
                    let tx = c.transaction()?;
                    let found: Option<(String, i64)> = tx
                        .query_row(
                            "SELECT id, totp_enabled FROM users WHERE email = ?1",
                            [&email2],
                            |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)),
                        )
                        .optional()?;
                    if let Some((id, totp_enabled)) = found {
                        return Ok((id, None, totp_enabled));
                    }
                    tx.execute(
                        "INSERT INTO users (id, email, name, password_hash, created_at, email_verified) VALUES (?1, ?2, ?3, '!', ?4, 1)",
                        params![uid2, email2, name2, now()],
                    )?;
                    let tid = new_id();
                    tx.execute("INSERT INTO tenants (id, name, created_at) VALUES (?1, ?2, ?3)", params![tid, tenant2, now()])?;
                    tx.execute(
                        "INSERT INTO memberships (tenant_id, user_id, role, created_at) VALUES (?1, ?2, 'owner', ?3)",
                        params![tid, uid2, now()],
                    )?;
                    tx.commit()?;
                    Ok((uid2, Some(tid), 0))
                })
                .await
                .map_err(|_| "internal")?;
            if let Some(tid) = created_tid {
                if let Err(e) = st.store.create_tenant_db(&tid) {
                    tracing::error!("failed to create tenant db for {tid}: {e:?}");
                }
            }
            note_new_account(st).await;
            (resolved_uid, totp_enabled)
        }
    };

    if totp_enabled != 0 {
        // TOTP でも保護する: 保留トークン（5分・ハッシュで保持）をログイン画面に渡し、コード入力後に完了させる
        let pending = random_token();
        {
            let mut m = st.oidc_pending.lock().unwrap_or_else(|p| p.into_inner());
            let now_i = Instant::now();
            m.retain(|_, p| p.expires > now_i);
            m.insert(
                sha256_hex(&pending),
                crate::OidcPending { user_id: uid, expires: now_i + Duration::from_secs(300), attempts: 0 },
            );
        }
        return Ok(sso_redirect(format!("/#/login?sso_pending={pending}")));
    }
    finish_oidc_login(st, &uid, headers).await
}

#[derive(Deserialize)]
pub struct OidcTotpReq {
    pending: String,
    totp: String,
}

/// SSO ログイン後の TOTP 確認を完了させ、パスワードログインと同じセッションを返す
pub async fn oidc_totp(State(st): State<AppState>, headers: HeaderMap, Json(r): Json<OidcTotpReq>) -> AppResult<Response> {
    require_password_mode(&st)?;
    if !st.config.oidc_enabled() {
        return Err(AppError::NotFound);
    }
    let pending_hash = sha256_hex(r.pending.trim());
    let uid = {
        let mut m = st.oidc_pending.lock().unwrap_or_else(|p| p.into_inner());
        let now_i = Instant::now();
        m.retain(|_, p| p.expires > now_i);
        m.get(&pending_hash).map(|p| p.user_id.clone())
    }
    .ok_or_else(|| bad("SSO ログインの有効期限が切れています。もう一度 SSO でログインしてください"))?;
    let u2 = uid.clone();
    let row: Option<(String, Option<String>, i64, Option<i64>)> = st
        .store
        .control
        .read(move |c| {
            Ok(c.query_row(
                "SELECT email, totp_secret, totp_enabled, totp_last_step FROM users WHERE id = ?1",
                [&u2],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?)
        })
        .await?;
    let (email, totp_secret, totp_enabled, totp_last_step) = row.ok_or_else(|| bad("SSO ログインの有効期限が切れています。もう一度 SSO でログインしてください"))?;
    if totp_enabled == 0 {
        return Err(bad("SSO ログインの有効期限が切れています。もう一度 SSO でログインしてください"));
    }
    let code = r.totp.trim();
    let secret = totp_secret_bytes(totp_secret.as_deref().unwrap_or_default());
    let matched = crate::totp::verify(&secret, code, crate::totp::current_step(), totp_last_step);
    let ok = if let Some(step) = matched {
        // ステップ消費が競合で負けた場合は再利用として失敗にする
        consume_totp_step(&st, &uid, step).await?
    } else {
        // リカバリコード（1回限り）
        let hash = sha256_hex(&normalize_recovery(code));
        let u3 = uid.clone();
        let used = st
            .store
            .control
            .call(move |c| Ok(c.execute("DELETE FROM totp_recovery_codes WHERE user_id = ?1 AND code_hash = ?2", params![u3, hash])?))
            .await?;
        used > 0
    };
    if !ok {
        record_login_failure(&st, &email);
        // 保留トークンへの試行回数を制限する（5回で失効。再度 SSO ログインが必要）
        let mut m = st.oidc_pending.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(p) = m.get_mut(&pending_hash) {
            p.attempts += 1;
            if p.attempts >= 5 {
                m.remove(&pending_hash);
            }
        }
        return Err(bad("認証コードが正しくありません"));
    }
    st.oidc_pending.lock().unwrap_or_else(|p| p.into_inner()).remove(&pending_hash);
    let token = create_login_session_token(&st, &uid, &headers).await.map_err(|code| match code {
        "internal" => AppError::Internal("session".into()),
        other => bad(other),
    })?;
    audit_user_tenants(&st, &uid, "auth.login", "", json!({"method": "oidc"})).await;
    session_response(&st, uid, token).await
}

// ---------- 2段階認証（TOTP） ----------

pub async fn totp_setup(State(st): State<AppState>, user: CurrentUser) -> AppResult<Json<Value>> {
    require_password_mode(&st)?;
    require_session(&user)?;
    let uid = user.id.clone();
    let enabled: i64 = st
        .store
        .control
        .call(move |c| Ok(c.query_row("SELECT totp_enabled FROM users WHERE id = ?1", [&uid], |r| r.get(0))?))
        .await?;
    if enabled != 0 {
        return Err(bad("2段階認証はすでに有効です"));
    }
    let mut raw = [0u8; 20];
    rand::RngCore::fill_bytes(&mut rand::thread_rng(), &mut raw);
    let secret = crate::totp::base32_encode(&raw);
    let stored_secret = crate::secrets::encrypt_str(&secret)?;
    let uid = user.id.clone();
    let s2 = stored_secret;
    st.store
        .control
        .call(move |c| {
            c.execute(
                "UPDATE users SET totp_secret = ?1, totp_enabled = 0, totp_last_step = NULL WHERE id = ?2",
                params![s2, uid],
            )?;
            c.execute("DELETE FROM totp_recovery_codes WHERE user_id = ?1", [&uid])?;
            Ok(())
        })
        .await?;
    let enc = |s: &str| percent_encoding::utf8_percent_encode(s, percent_encoding::NON_ALPHANUMERIC).to_string();
    let label = format!("{}:{}", enc("現場OS"), enc(&user.email));
    let uri = format!("otpauth://totp/{label}?secret={secret}&issuer={}&digits=6&period=30", enc("現場OS"));
    // 認証アプリで読み取る QR コード（SVG の path。1マス = 1単位）
    let qr = qrcodegen::QrCode::encode_text(&uri, qrcodegen::QrCodeEcc::Medium).map_err(|e| AppError::Internal(format!("qr: {e}")))?;
    let mut path = String::new();
    for y in 0..qr.size() {
        for x in 0..qr.size() {
            if qr.get_module(x, y) {
                path.push_str(&format!("M{x} {y}h1v1h-1z"));
            }
        }
    }
    Ok(Json(json!({"secret": secret, "otpauth_uri": uri, "uri": uri, "qr": {"size": qr.size(), "path": path}})))
}

#[derive(Deserialize)]
pub struct TotpCodeReq {
    code: String,
}

pub async fn totp_enable(State(st): State<AppState>, user: CurrentUser, Json(r): Json<TotpCodeReq>) -> AppResult<Json<Value>> {
    require_password_mode(&st)?;
    require_session(&user)?;
    let uid = user.id.clone();
    let row: Option<(Option<String>, i64)> = st
        .store
        .control
        .call(move |c| {
            Ok(c.query_row("SELECT totp_secret, totp_enabled FROM users WHERE id = ?1", [&uid], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?)
        })
        .await?;
    let (secret_b32, enabled) = row.ok_or(AppError::Unauthorized)?;
    if enabled != 0 {
        return Err(bad("2段階認証はすでに有効です"));
    }
    let secret_b32 = secret_b32.ok_or_else(|| bad("先にセットアップしてください"))?;
    let secret = totp_secret_bytes(&secret_b32);
    let Some(step) = crate::totp::verify(&secret, &r.code, crate::totp::current_step(), None) else {
        record_login_failure(&st, &user.email);
        return Err(bad("認証コードが正しくありません"));
    };
    let codes = gen_recovery_codes();
    let hashes: Vec<String> = codes.iter().map(|c| sha256_hex(&normalize_recovery(c))).collect();
    let uid = user.id.clone();
    st.store
        .control
        .call(move |c| {
            let tx = c.transaction()?;
            // 有効化もステップ消費と合わせてアトミックに行う（並行した同一コードの二重有効化を防ぐ）
            let n = tx.execute(
                "UPDATE users SET totp_enabled = 1, totp_last_step = ?1 WHERE id = ?2 AND totp_enabled = 0 AND (totp_last_step IS NULL OR totp_last_step < ?1)",
                params![step, uid],
            )?;
            if n != 1 {
                return Err(bad("認証コードが正しくありません"));
            }
            tx.execute("DELETE FROM totp_recovery_codes WHERE user_id = ?1", [&uid])?;
            for h in &hashes {
                tx.execute(
                    "INSERT INTO totp_recovery_codes (user_id, code_hash, created_at) VALUES (?1, ?2, ?3)",
                    params![uid, h, now()],
                )?;
            }
            tx.commit()?;
            Ok(())
        })
        .await?;
    audit_user_tenants(&st, &user.id, "auth.totp_enable", "", json!({})).await;
    Ok(Json(json!({"ok": true, "recovery_codes": codes})))
}

#[derive(Deserialize)]
pub struct TotpDisableReq {
    #[serde(default)]
    password: String,
    code: String,
}

pub async fn totp_disable(State(st): State<AppState>, user: CurrentUser, Json(r): Json<TotpDisableReq>) -> AppResult<Json<Value>> {
    require_password_mode(&st)?;
    require_session(&user)?;
    let uid = user.id.clone();
    let row: (String, Option<String>, i64, Option<i64>) = st
        .store
        .control
        .call(move |c| {
            Ok(c.query_row(
                "SELECT password_hash, totp_secret, totp_enabled, totp_last_step FROM users WHERE id = ?1",
                [&uid],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )?)
        })
        .await?;
    // SSO専用ユーザー（パスワード未設定）はセッション＋認証コードで代用する
    if !password_hash_unusable(&row.0) && !verify_password(r.password.clone(), row.0).await {
        return Err(bad("パスワードが正しくありません"));
    }
    if row.2 == 0 {
        return Err(bad("2段階認証は有効ではありません"));
    }
    let secret = totp_secret_bytes(row.1.as_deref().unwrap_or_default());
    let step = crate::totp::verify(&secret, &r.code, crate::totp::current_step(), row.3);
    if step.is_none() {
        let hash = sha256_hex(&normalize_recovery(&r.code));
        let u2 = user.id.clone();
        let h2 = hash.clone();
        let used = st
            .store
            .control
            .call(move |c| Ok(c.execute("DELETE FROM totp_recovery_codes WHERE user_id = ?1 AND code_hash = ?2", params![u2, h2])?))
            .await?;
        if used == 0 {
            record_login_failure(&st, &user.email);
            return Err(bad("認証コードが正しくありません"));
        }
    }
    let uid = user.id.clone();
    st.store
        .control
        .call(move |c| {
            c.execute("UPDATE users SET totp_secret = NULL, totp_enabled = 0, totp_last_step = NULL WHERE id = ?1", [&uid])?;
            c.execute("DELETE FROM totp_recovery_codes WHERE user_id = ?1", [&uid])?;
            Ok(())
        })
        .await?;
    audit_user_tenants(&st, &user.id, "auth.totp_disable", "", json!({})).await;
    Ok(Json(json!({"ok": true})))
}

// ---------- セッション管理 ----------

pub async fn list_sessions(State(st): State<AppState>, user: CurrentUser) -> AppResult<Json<Value>> {
    require_session(&user)?;
    let uid = user.id.clone();
    let cur = user.session_hash.clone();
    let rows = st
        .store
        .control
        .read(move |c| {
            let mut s = c.prepare(
                "SELECT rowid, created_at, last_seen_at, user_agent, token_hash FROM sessions WHERE user_id = ?1 AND expires_at > ?2 ORDER BY created_at DESC",
            )?;
            let rows = s
                .query_map(params![uid, now()], |r| {
                    Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, Option<String>>(3)?, r.get::<_, String>(4)?))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .await?;
    let sessions: Vec<Value> = rows
        .into_iter()
        .map(|(id, created_at, last_seen_at, user_agent, hash)| {
            json!({"id": id, "created_at": created_at, "last_seen_at": last_seen_at, "user_agent": user_agent, "is_current": cur.as_deref() == Some(hash.as_str())})
        })
        .collect();
    Ok(Json(json!({"sessions": sessions})))
}

pub async fn delete_session(State(st): State<AppState>, user: CurrentUser, Path(id): Path<i64>) -> AppResult<Json<Value>> {
    require_session(&user)?;
    let uid = user.id.clone();
    let n = st
        .store
        .control
        .call(move |c| Ok(c.execute("DELETE FROM sessions WHERE rowid = ?1 AND user_id = ?2", params![id, uid])?))
        .await?;
    if n == 0 {
        return Err(AppError::NotFound);
    }
    Ok(Json(json!({"ok": true})))
}

pub async fn revoke_other_sessions(State(st): State<AppState>, user: CurrentUser) -> AppResult<Json<Value>> {
    require_session(&user)?;
    let uid = user.id.clone();
    let cur = user.session_hash.clone().unwrap_or_default();
    let n = st
        .store
        .control
        .call(move |c| Ok(c.execute("DELETE FROM sessions WHERE user_id = ?1 AND token_hash <> ?2", params![uid, cur])?))
        .await?;
    Ok(Json(json!({"ok": true, "revoked": n})))
}

// ---------- アカウント削除 ----------

#[derive(Deserialize)]
pub struct DeleteMeReq {
    #[serde(default)]
    password: String,
}

pub async fn delete_me(State(st): State<AppState>, user: CurrentUser, Json(r): Json<DeleteMeReq>) -> AppResult<Response> {
    require_password_mode(&st)?;
    require_session(&user)?;
    let uid = user.id.clone();
    let hash: String = st
        .store
        .control
        .call(move |c| Ok(c.query_row("SELECT password_hash FROM users WHERE id = ?1", [&uid], |r| r.get(0))?))
        .await?;
    // SSO専用ユーザー（パスワード未設定）はセッションのみで代用する
    if !password_hash_unusable(&hash) && !verify_password(r.password.clone(), hash).await {
        return Err(bad("パスワードが正しくありません"));
    }
    let uid = user.id.clone();
    let tids: Vec<String> = st
        .store
        .control
        .call(move |c| {
            let tx = c.transaction()?;
            // 唯一オーナーチェックは削除トランザクション内で再確認する（直前の確認とは別に競合を防ぐ）
            let sole: Vec<String> = {
                let mut s = tx.prepare(
                    "SELECT t.name FROM memberships m JOIN tenants t ON t.id = m.tenant_id WHERE m.user_id = ?1 AND m.role = 'owner' AND (SELECT COUNT(*) FROM memberships WHERE tenant_id = m.tenant_id AND role = 'owner') = 1 ORDER BY t.name",
                )?;
                let rows = s.query_map([&uid], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
                rows
            };
            if !sole.is_empty() {
                return Err(AppError::Conflict(format!("次の組織の唯一のオーナーのため、アカウントを削除できません: {}", sole.join("、"))));
            }
            // テナントDB側の後片付け用に所属テナントを控える
            let tids: Vec<String> = {
                let mut s = tx.prepare("SELECT tenant_id FROM memberships WHERE user_id = ?1")?;
                let rows = s.query_map([&uid], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
                rows
            };
            tx.execute("DELETE FROM memberships WHERE user_id = ?1", [&uid])?;
            tx.execute("DELETE FROM sessions WHERE user_id = ?1", [&uid])?;
            tx.execute("DELETE FROM api_tokens WHERE user_id = ?1", [&uid])?;
            tx.execute("DELETE FROM totp_recovery_codes WHERE user_id = ?1", [&uid])?;
            tx.execute("DELETE FROM password_resets WHERE user_id = ?1", [&uid])?;
            tx.execute("DELETE FROM email_verifications WHERE user_id = ?1", [&uid])?;
            tx.execute(
                "UPDATE users SET name = '削除されたユーザー', email = ?1, password_hash = '', totp_secret = NULL, totp_enabled = 0, totp_last_step = NULL WHERE id = ?2",
                params![format!("deleted-{uid}@invalid"), uid],
            )?;
            tx.commit()?;
            Ok(tids)
        })
        .await?;
    // 各テナントDBのグループ所属・通知設定も片付ける（失敗してもアカウント削除自体は完了として扱う）
    for tid in tids {
        match st.store.tenant(&tid) {
            Ok(db) => {
                let (t2, u2) = (tid.clone(), user.id.clone());
                if let Err(e) = db
                    .call(move |c| {
                        c.execute("DELETE FROM group_members WHERE tenant_id = ?1 AND user_id = ?2", params![t2, u2])?;
                        c.execute("DELETE FROM notification_prefs WHERE tenant_id = ?1 AND user_id = ?2", params![t2, u2])?;
                        Ok(())
                    })
                    .await
                {
                    tracing::warn!("delete_me: tenant cleanup failed for {tid}: {e:?}");
                }
            }
            Err(e) => tracing::warn!("delete_me: tenant db unavailable for {tid}: {e:?}"),
        }
    }
    Ok(([(header::SET_COOKIE, clear_cookie(st.config.secure_cookie))], Json(json!({"ok": true}))).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fmt(dt: chrono::DateTime<chrono::Utc>) -> String {
        dt.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
    }

    #[test]
    fn verify_token_hashing() {
        let hash = hash_verify_token("token-abc");
        assert_eq!(hash, sha256_hex("token-abc"));
        assert_ne!(hash, "token-abc");
        assert_eq!(hash.len(), 64);
        assert!(hash.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(hash_verify_token("token-abc"), hash_verify_token("token-abd"));
    }

    #[test]
    fn verify_token_expiry() {
        let start = chrono::DateTime::parse_from_rfc3339("2026-01-01T00:00:00+00:00").unwrap().with_timezone(&chrono::Utc);
        let exp = verification_expires_at(start);
        let parsed = chrono::DateTime::parse_from_rfc3339(&exp).unwrap().with_timezone(&chrono::Utc);
        assert_eq!(parsed.signed_duration_since(start), chrono::Duration::hours(24));
        // 期限内・未使用なら有効、期限後と使用済みは無効
        assert!(verify_token_active(&exp, 0, &fmt(start + chrono::Duration::hours(23))));
        assert!(!verify_token_active(&exp, 0, &fmt(start + chrono::Duration::hours(25))));
        assert!(!verify_token_active(&exp, 1, &fmt(start)));
    }

    fn oidc_claims(mutate: impl FnOnce(&mut serde_json::Map<String, Value>)) -> Value {
        let mut m = json!({
            "iss": "https://idp.example.test",
            "aud": "genba-client",
            "exp": 1_700_003_600i64,
            "nonce": "nonce-xyz",
            "email": "alice@example.test",
            "email_verified": true,
        })
        .as_object()
        .unwrap()
        .clone();
        mutate(&mut m);
        Value::Object(m)
    }

    fn oidc_jwt(claims: &Value) -> String {
        let header = b64url_encode(br#"{"alg":"none","typ":"JWT"}"#);
        let payload = b64url_encode(claims.to_string().as_bytes());
        format!("{header}.{payload}.")
    }

    #[test]
    fn oidc_id_token_valid() {
        let claims = decode_jwt_payload(&oidc_jwt(&oidc_claims(|_| {}))).unwrap();
        assert!(validate_id_token_claims(&claims, "https://idp.example.test", "genba-client", "nonce-xyz", 1_700_000_000).is_ok());
        // aud が配列で client_id を含む場合も有効
        let claims = oidc_claims(|m| {
            m.insert("aud".into(), json!(["other", "genba-client"]));
        });
        assert!(validate_id_token_claims(&claims, "https://idp.example.test", "genba-client", "nonce-xyz", 1_700_000_000).is_ok());
    }

    #[test]
    fn oidc_id_token_wrong_aud() {
        let claims = oidc_claims(|m| {
            m.insert("aud".into(), json!("someone-else"));
        });
        assert!(validate_id_token_claims(&claims, "https://idp.example.test", "genba-client", "nonce-xyz", 1_700_000_000).is_err());
    }

    #[test]
    fn oidc_id_token_expired() {
        let claims = oidc_claims(|m| {
            m.insert("exp".into(), json!(1_700_000_000i64));
        });
        // exp == now はすでに期限切れとして扱う
        assert!(validate_id_token_claims(&claims, "https://idp.example.test", "genba-client", "nonce-xyz", 1_700_000_000).is_err());
    }

    #[test]
    fn oidc_id_token_nonce_mismatch() {
        let claims = oidc_claims(|_| {});
        assert!(validate_id_token_claims(&claims, "https://idp.example.test", "genba-client", "other-nonce", 1_700_000_000).is_err());
    }

    #[test]
    fn oidc_id_token_wrong_iss() {
        let claims = oidc_claims(|m| {
            m.insert("iss".into(), json!("https://evil.example.test"));
        });
        assert!(validate_id_token_claims(&claims, "https://idp.example.test", "genba-client", "nonce-xyz", 1_700_000_000).is_err());
    }

    #[test]
    fn oidc_signature_valid_and_forged_rejected() {
        let jwks_a: Value = serde_json::from_str(include_str!("testkeys/jwks-a.json")).unwrap();
        let mut jwks_b: Value = serde_json::from_str(include_str!("testkeys/jwks-b.json")).unwrap();
        // 別鍵でも kid だけ合わせた JWKS（署名不一致を検証するため）
        jwks_b["keys"][0]["kid"] = json!("test-key-a");
        let pem = include_str!("testkeys/key-a.pem");
        let mut header = jsonwebtoken::Header::new(jsonwebtoken::Algorithm::RS256);
        header.kid = Some("test-key-a".into());
        let key = jsonwebtoken::EncodingKey::from_rsa_pem(pem.as_bytes()).unwrap();
        let token = jsonwebtoken::encode(&header, &oidc_claims(|_| {}), &key).unwrap();
        // 正しい鍵では署名検証が通る
        assert!(verify_id_token_signature(&token, &jwks_a).is_ok());
        // 別鍵で署名された（／別鍵のJWKSで検証する）トークンは拒否される
        assert!(verify_id_token_signature(&token, &jwks_b).is_err());
        // alg=none は許可外として拒否される
        assert!(verify_id_token_signature(&oidc_jwt(&oidc_claims(|_| {})), &jwks_a).is_err());
    }

    #[test]
    fn oidc_pkce_challenge_rfc7636() {
        // RFC 7636 Appendix B のテストベクタ
        assert_eq!(
            pkce_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn verify_resend_throttle() {
        let start = chrono::DateTime::parse_from_rfc3339("2026-01-01T00:00:00+00:00").unwrap().with_timezone(&chrono::Utc);
        let last = fmt(start);
        assert!(should_resend_verification(None, start));
        assert!(!should_resend_verification(Some(&last), start + chrono::Duration::minutes(9)));
        assert!(should_resend_verification(Some(&last), start + chrono::Duration::minutes(10)));
        assert!(should_resend_verification(Some(&last), start + chrono::Duration::minutes(11)));
    }
}

//! トランザクショナル・アウトボックス: Webhook とメール通知の非同期配信。
//!
//! 業務データと同じトランザクションで `outbox` 表にイベントを書き込み、コミット後にワーカーが配信する。
//! これにより「レコードは保存されたのに通知が飛ばない／保存失敗なのに通知が飛ぶ」が起きない。
//! 配信失敗は指数バックオフで再試行（最大6回）。

use std::{
    collections::HashSet,
    net::{IpAddr, SocketAddr},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::sync::mpsc;

use crate::{
    error::AppResult,
    model::AppRow,
    util::{now, random_token},
    AppState,
};

/// メール配信が有効か（起動時に設定から決まる）。無効ならメール用アウトボックスは積まない
pub static MAIL_ENABLED: AtomicBool = AtomicBool::new(false);

pub const WEBHOOK_EVENTS: &[&str] = &["record.created", "record.updated", "record.deleted", "record.status"];
const MAX_ATTEMPTS: i64 = 6;
const BACKOFF_SECS: [i64; 6] = [10, 60, 300, 1800, 7200, 21600];

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Webhook {
    pub id: String,
    pub url: String,
    #[serde(default)]
    pub events: Vec<String>,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// 署名用シークレット（空なら保存時にサーバーが生成）
    #[serde(default)]
    pub secret: String,
}

fn yes() -> bool {
    true
}

pub fn validate_webhooks(hooks: &mut [Webhook], allow_private: bool) -> Result<(), String> {
    if hooks.len() > 10 {
        return Err("Webhook は1アプリ10件までです".into());
    }
    let mut ids = HashSet::new();
    for h in hooks.iter_mut() {
        if h.id.is_empty() || h.id.len() > 64 || !ids.insert(h.id.clone()) {
            return Err("Webhook の ID が不正です".into());
        }
        let u = h.url.trim();
        let ok_scheme = u.starts_with("https://") || (allow_private && u.starts_with("http://"));
        if !ok_scheme || u.len() > 2000 || u.contains(char::is_whitespace) {
            return Err(format!("Webhook の URL は https:// で始まる必要があります: {u}"));
        }
        h.url = u.to_string();
        if h.events.is_empty() || h.events.iter().any(|e| !WEBHOOK_EVENTS.contains(&e.as_str())) {
            return Err("Webhook のイベント指定が不正です".into());
        }
        if h.secret.is_empty() {
            h.secret = random_token();
        }
    }
    Ok(())
}

/// レコードのイベントを（購読している Webhook があれば）アウトボックスに積む
pub fn webhook_event(c: &Connection, tid: &str, app: &AppRow, event: &str, record: &Value) -> AppResult<()> {
    for h in app.settings.webhooks.iter().filter(|h| h.enabled && h.events.iter().any(|e| e == event)) {
        let body = json!({
            "event": event,
            "tenant_id": tid,
            "app": {"id": app.id, "name": app.name},
            "record": record,
            "timestamp": now(),
        });
        let secret = if h.secret.is_empty() { String::new() } else { crate::secrets::encrypt_str(&h.secret)? };
        let payload = json!({"app_id": app.id, "webhook_id": h.id, "url": h.url, "secret": secret, "event": event, "body": body});
        enqueue(c, tid, "webhook", &payload)?;
    }
    Ok(())
}

/// メール通知を積む（通知設定でオフのユーザーには送らない）
pub fn mail_notification(c: &Connection, tid: &str, user: &str, kind: &str, subject: &str, body: &str, link: &Value) -> AppResult<()> {
    if !MAIL_ENABLED.load(Ordering::Relaxed) {
        return Ok(());
    }
    let col = match kind {
        "assigned" => "email_assigned",
        "mention" => "email_mention",
        "comment" => "email_comment",
        "status" => "email_status",
        _ => return Ok(()),
    };
    let pref: Option<i64> = c
        .query_row(&format!("SELECT {col} FROM notification_prefs WHERE tenant_id = ?1 AND user_id = ?2"), [tid, user], |r| r.get(0))
        .ok();
    let on = pref.map(|p| p != 0).unwrap_or(kind != "comment");
    if on {
        enqueue(c, tid, "mail", &json!({"tenant_id": tid, "user_id": user, "subject": subject, "body": body, "link": link}))?;
    }
    Ok(())
}

pub(crate) fn enqueue(c: &Connection, tid: &str, kind: &str, payload: &Value) -> AppResult<()> {
    let ts = now();
    c.execute(
        "INSERT INTO outbox (tenant_id, kind, payload, next_at, created_at) VALUES (?1, ?2, ?3, ?4, ?4)",
        params![tid, kind, payload.to_string(), ts],
    )?;
    Ok(())
}

// ============================================================
// ワーカー
// ============================================================

#[derive(Clone)]
pub struct Kicker(mpsc::UnboundedSender<String>);

impl Kicker {
    pub fn kick(&self, tid: &str) {
        let _ = self.0.send(tid.to_string());
    }
}

pub fn channel() -> (Kicker, mpsc::UnboundedReceiver<String>) {
    let (tx, rx) = mpsc::unbounded_channel();
    (Kicker(tx), rx)
}

pub fn spawn_worker(st: AppState, mut rx: mpsc::UnboundedReceiver<String>) {
    tokio::spawn(async move {
        let mut retry: HashSet<String> = HashSet::new();
        let mut tick = tokio::time::interval(Duration::from_secs(15));
        loop {
            let mut batch: HashSet<String> = HashSet::new();
            tokio::select! {
                Some(t) = rx.recv() => { batch.insert(t); }
                _ = tick.tick() => { batch.extend(retry.iter().cloned()); }
            }
            while let Ok(t) = rx.try_recv() {
                batch.insert(t);
            }
            for tid in batch {
                match process_tenant(&st, &tid).await {
                    Ok(true) => {
                        retry.insert(tid);
                    }
                    Ok(false) => {
                        retry.remove(&tid);
                    }
                    Err(e) => {
                        tracing::warn!("outbox {tid}: {e:?}");
                        retry.insert(tid);
                    }
                }
            }
        }
    });
}

struct Item {
    id: i64,
    kind: String,
    payload: Value,
    attempts: i64,
}

/// 期限が来た配信を処理する。未配信（再試行待ち）が残っていれば true
async fn process_tenant(st: &AppState, tid: &str) -> AppResult<bool> {
    let db = st.store.tenant(tid)?;
    let items: Vec<Item> = db
        .call(|c| {
            let mut s = c.prepare("SELECT id, kind, payload, attempts FROM outbox WHERE next_at <= ?1 ORDER BY id LIMIT 50")?;
            let rows = s
                .query_map([now()], |r| {
                    let p: String = r.get(2)?;
                    Ok(Item { id: r.get(0)?, kind: r.get(1)?, payload: serde_json::from_str(&p).unwrap_or(Value::Null), attempts: r.get(3)? })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .await?;
    for it in items {
        let res = match it.kind.as_str() {
            "webhook" => deliver_webhook(st, &it.payload).await,
            "automation" => crate::automation::deliver(st, tid, &it.payload).await,
            "mail" => deliver_mail(st, &it.payload).await,
            _ => Ok(0),
        };
        let tid2 = tid.to_string();
        db.call(move |c| finish(c, &tid2, &it, res)).await?;
    }
    let remaining: i64 = db.read(|c| Ok(c.query_row("SELECT COUNT(*) FROM outbox", [], |r| r.get(0))?)).await?;
    Ok(remaining > 0)
}

fn finish(c: &Connection, tid: &str, it: &Item, res: Result<u16, String>) -> AppResult<()> {
    let attempts = it.attempts + 1;
    let done = res.is_ok() || attempts >= MAX_ATTEMPTS;
    if it.kind == "webhook" && done {
        let p = &it.payload;
        let (status, err) = match &res {
            Ok(s) => (Some(*s as i64), None),
            Err(e) => (None, Some(e.clone())),
        };
        c.execute(
            "INSERT INTO webhook_deliveries (tenant_id, app_id, webhook_id, event, url, status, error, attempts, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![tid, p["app_id"].as_i64(), p["webhook_id"].as_str(), p["event"].as_str(), p["url"].as_str(), status, err, attempts, now()],
        )?;
        c.execute(
            "DELETE FROM webhook_deliveries WHERE app_id = ?1 AND id NOT IN (SELECT id FROM webhook_deliveries WHERE app_id = ?1 ORDER BY id DESC LIMIT 200)",
            params![p["app_id"].as_i64()],
        )?;
    }
    if done {
        if let Err(e) = &res {
            tracing::warn!("{} delivery gave up after {attempts} attempts: {e}", it.kind);
        }
        c.execute("DELETE FROM outbox WHERE id = ?1", [it.id])?;
    } else {
        let wait = BACKOFF_SECS[(attempts as usize - 1).min(BACKOFF_SECS.len() - 1)];
        let next = (chrono::Utc::now() + chrono::Duration::seconds(wait)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        c.execute(
            "UPDATE outbox SET attempts = ?1, next_at = ?2, last_error = ?3 WHERE id = ?4",
            params![attempts, next, res.err(), it.id],
        )?;
    }
    Ok(())
}

// ---------- Webhook 送信（SSRF 対策付き） ----------

pub fn hmac_sha256(key: &[u8], msg: &[u8]) -> String {
    let mut k = [0u8; 64];
    if key.len() > 64 {
        k[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0x36u8; 64];
    let mut opad = [0x5cu8; 64];
    for i in 0..64 {
        ipad[i] ^= k[i];
        opad[i] ^= k[i];
    }
    let inner = Sha256::new().chain_update(ipad).chain_update(msg).finalize();
    hex::encode(Sha256::new().chain_update(opad).chain_update(inner).finalize())
}

/// 送信先として許可しない IP（ループバック・プライベート・リンクローカル・メタデータ等）
pub fn is_forbidden_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            let o = v.octets();
            v.is_loopback()
                || v.is_private()
                || v.is_link_local()
                || v.is_unspecified()
                || v.is_broadcast()
                || v.is_multicast()
                || v.is_documentation()
                || o[0] == 0
                || (o[0] == 100 && (64..128).contains(&o[1])) // CGNAT
                || (o[0] == 198 && (o[1] == 18 || o[1] == 19)) // ベンチマーク用
                || o[0] >= 240
        }
        IpAddr::V6(v) => {
            if let Some(m) = v.to_ipv4_mapped() {
                return is_forbidden_ip(IpAddr::V4(m));
            }
            let s = v.segments();
            v.is_loopback()
                || v.is_unspecified()
                || v.is_multicast()
                || (s[0] & 0xfe00) == 0xfc00 // ULA
                || (s[0] & 0xffc0) == 0xfe80 // link-local
        }
    }
}

pub(crate) async fn resolve_safe(url: &reqwest::Url, allow_private: bool) -> Result<SocketAddr, String> {
    let host = url.host_str().ok_or("URL にホストがありません")?;
    let port = url.port_or_known_default().ok_or("ポートが不明です")?;
    let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host, port))
        .await
        .map_err(|e| format!("名前解決に失敗しました: {e}"))?
        .collect();
    let first = *addrs.first().ok_or("名前解決の結果が空です")?;
    if !allow_private && addrs.iter().any(|a| is_forbidden_ip(a.ip())) {
        return Err("内部ネットワーク宛ての Webhook は送信できません".into());
    }
    Ok(first)
}

pub async fn deliver_webhook(st: &AppState, p: &Value) -> Result<u16, String> {
    let url = reqwest::Url::parse(p["url"].as_str().unwrap_or("")).map_err(|e| format!("URL が不正です: {e}"))?;
    let allow_private = st.config.webhook_allow_private;
    if url.scheme() != "https" && !(allow_private && url.scheme() == "http") {
        return Err("https 以外の URL には送信できません".into());
    }
    // DNS リバインディング対策: 検査した IP に固定して接続する
    let addr = resolve_safe(&url, allow_private).await?;
    let host = url.host_str().unwrap_or_default().to_string();
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .user_agent("GenbaOS-Webhook/1.0")
        .resolve(&host, addr)
        .build()
        .map_err(|e| e.to_string())?;
    let body = p["body"].to_string();
    let ts = chrono::Utc::now().timestamp().to_string();
    let secret = crate::secrets::decrypt_str(p["secret"].as_str().unwrap_or("")).map_err(|e| format!("{e:?}"))?;
    let sig = hmac_sha256(secret.as_bytes(), format!("{ts}.{body}").as_bytes());
    let res = client
        .post(url)
        .header("content-type", "application/json")
        .header("x-genba-event", p["event"].as_str().unwrap_or(""))
        .header("x-genba-timestamp", &ts)
        .header("x-genba-signature", format!("sha256={sig}"))
        .body(body)
        .send()
        .await
        .map_err(|e| format!("送信に失敗しました: {e}"))?;
    let status = res.status().as_u16();
    if res.status().is_success() {
        Ok(status)
    } else {
        Err(format!("HTTP {status}"))
    }
}

// ---------- メール送信 ----------

pub async fn deliver_mail(st: &AppState, p: &Value) -> Result<u16, String> {
    let uid = p["user_id"].as_str().unwrap_or("").to_string();
    let email: Option<String> = st
        .store
        .control
        .read(move |c| Ok(c.query_row("SELECT email FROM users WHERE id = ?1", [&uid], |r| r.get(0)).ok()))
        .await
        .map_err(|e| format!("{e:?}"))?;
    let Some(email) = email else { return Ok(0) }; // 退会済みユーザー
    let link = match (p["link"]["app_id"].as_i64(), p["link"]["record_id"].as_i64()) {
        (Some(a), Some(r)) => format!("\n\n{}/#/t/{}/apps/{a}/records/{r}", st.config.public_url, p["tenant_id"].as_str().unwrap_or("")),
        _ => String::new(),
    };
    send_mail(st, &email, p["subject"].as_str().unwrap_or("現場OS"), &format!("{}{link}", p["body"].as_str().unwrap_or(""))).await
}

/// 設定されたメール API（Resend 互換）で送る。`log` モードではログに出すだけ
pub async fn send_mail(st: &AppState, to: &str, subject: &str, text: &str) -> Result<u16, String> {
    let cfg = &st.config;
    match cfg.mail_mode.as_str() {
        "log" => {
            tracing::info!("[mail] to={to} subject={subject}\n{text}");
            Ok(200)
        }
        "api" => {
            let client = reqwest::Client::builder().timeout(Duration::from_secs(15)).build().map_err(|e| e.to_string())?;
            let body = json!({"from": cfg.mail_from, "to": [to], "subject": subject, "text": text});
            let res = client
                .post(&cfg.mail_api_url)
                .bearer_auth(&cfg.mail_api_key)
                .header("content-type", "application/json")
                .body(body.to_string())
                .send()
                .await
                .map_err(|e| format!("メール送信に失敗しました: {e}"))?;
            let s = res.status().as_u16();
            if res.status().is_success() {
                Ok(s)
            } else {
                Err(format!("メールAPI HTTP {s}"))
            }
        }
        _ => Ok(0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmac_rfc4231_case2() {
        assert_eq!(
            hmac_sha256(b"Jefe", b"what do ya want for nothing?"),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn forbidden_ips() {
        for ip in ["127.0.0.1", "10.1.2.3", "192.168.0.1", "169.254.169.254", "100.64.0.1", "::1", "fd00::1", "::ffff:10.0.0.1", "0.0.0.0"] {
            assert!(is_forbidden_ip(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["8.8.8.8", "1.1.1.1", "2606:4700::1111"] {
            assert!(!is_forbidden_ip(ip.parse().unwrap()), "{ip}");
        }
    }
}

/// 自動化の「HTTP リクエスト」ステップ。Webhook と同じ SSRF 対策（内部ネットワーク宛ては拒否、リダイレクトは追わない）
pub async fn http_call(st: &AppState, method: &str, url: &str, headers: &Value, body: Option<&Value>) -> Result<Value, String> {
    let url = reqwest::Url::parse(url.trim()).map_err(|e| format!("URL が不正です: {e}"))?;
    let allow_private = st.config.webhook_allow_private;
    if url.scheme() != "https" && !(allow_private && url.scheme() == "http") {
        return Err("https 以外の URL には送信できません（社内向けは GENBA_WEBHOOK_ALLOW_PRIVATE=true）".into());
    }
    let addr = resolve_safe(&url, allow_private).await?;
    let host = url.host_str().unwrap_or_default().to_string();
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(30))
        .user_agent("GenbaOS-Automation/1.0")
        .resolve(&host, addr)
        .build()
        .map_err(|e| e.to_string())?;
    let m = reqwest::Method::from_bytes(method.as_bytes()).map_err(|_| "HTTP メソッドが不正です".to_string())?;
    let mut rb = client.request(m, url);
    let mut has_ct = false;
    if let Some(h) = headers.as_object() {
        for (k, v) in h {
            let v = crate::model::value_text(v);
            has_ct |= k.eq_ignore_ascii_case("content-type");
            rb = rb.header(k.as_str(), v);
        }
    }
    if let Some(b) = body {
        match b {
            Value::String(s) => {
                if !has_ct {
                    rb = rb.header("content-type", "text/plain; charset=utf-8");
                }
                rb = rb.body(s.clone());
            }
            Value::Null => {}
            other => {
                if !has_ct {
                    rb = rb.header("content-type", "application/json");
                }
                rb = rb.body(other.to_string());
            }
        }
    }
    let res = rb.send().await.map_err(|e| format!("送信に失敗しました: {e}"))?;
    let status = res.status().as_u16();
    let text = res.text().await.unwrap_or_default();
    let parsed = serde_json::from_str::<Value>(&text).unwrap_or_else(|_| Value::String(text.chars().take(20_000).collect()));
    if !(200..300).contains(&status) {
        return Err(format!("HTTP {status}: {}", crate::model::value_text(&parsed).chars().take(300).collect::<String>()));
    }
    Ok(json!({"status": status, "body": parsed}))
}

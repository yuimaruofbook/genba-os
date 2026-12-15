//! AES-256-GCM encryption for secret fields at rest.
//! Stored form: "enc:v1:" + base64(nonce || ciphertext+tag). Values without the
//! prefix are legacy plaintext and are still readable (re-encrypted on next write).

use std::{
    io::Write,
    path::Path,
    sync::OnceLock,
};

use aes_gcm::{
    aead::{Aead, KeyInit},
    Aes256Gcm, Nonce,
};
use rand::RngCore;
use rusqlite::{params, Connection};
use serde_json::{Map, Value};

use crate::error::{AppError, AppResult};

pub const PREFIX: &str = "enc:v1:";
const KEY_ERR: &str = "保存されたシークレットを復号できませんでした（GENBA_SECRET_KEY または secret.key を確認してください）";
const KEY_PARSE_ERR: &str = "暗号化キーは base64 または hex の 32 バイト（hex は64文字）で指定してください";

static KEY: OnceLock<[u8; 32]> = OnceLock::new();

pub fn is_encrypted(s: &str) -> bool {
    s.starts_with(PREFIX)
}

/// Load the key from GENBA_SECRET_KEY (base64 or hex), else {data_dir}/secret.key
/// (created with OS randomness on first start). Never logs the key/value.
pub fn init(data_dir: &Path) -> Result<(), String> {
    if KEY.get().is_some() {
        return Ok(());
    }
    let key = match std::env::var("GENBA_SECRET_KEY") {
        Ok(v) if !v.trim().is_empty() => parse_key(&v)?,
        _ => load_or_create_file(data_dir)?,
    };
    let _ = KEY.set(key);
    Ok(())
}

fn global_key() -> AppResult<&'static [u8; 32]> {
    KEY.get().ok_or_else(|| AppError::Internal("secret key is not initialized".into()))
}

fn load_or_create_file(data_dir: &Path) -> Result<[u8; 32], String> {
    std::fs::create_dir_all(data_dir).map_err(|_| "データディレクトリを作成できませんでした".to_string())?;
    let path = data_dir.join("secret.key");
    if path.exists() {
        let content = std::fs::read_to_string(&path).map_err(|_| "secret.key を読み込めませんでした".to_string())?;
        return parse_key(&content);
    }
    let mut key = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut key);
    let text = format!("{}\n", hex::encode(key));
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    match opts.open(&path) {
        Ok(mut f) => {
            f.write_all(text.as_bytes()).map_err(|_| "secret.key を作成できませんでした".to_string())?;
            Ok(key)
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            let content = std::fs::read_to_string(&path).map_err(|_| "secret.key を読み込めませんでした".to_string())?;
            parse_key(&content)
        }
        Err(_) => Err("secret.key を作成できませんでした".to_string()),
    }
}

pub fn parse_key(s: &str) -> Result<[u8; 32], String> {
    let t = s.trim();
    let t = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")).unwrap_or(t);
    if t.len() == 64 {
        if let Ok(b) = hex::decode(t) {
            if let Ok(k) = <[u8; 32]>::try_from(b.as_slice()) {
                return Ok(k);
            }
        }
    }
    let decoded = base64_decode(t).ok_or_else(|| KEY_PARSE_ERR.to_string())?;
    <[u8; 32]>::try_from(decoded.as_slice()).map_err(|_| KEY_PARSE_ERR.to_string())
}

pub fn encrypt_with(key: &[u8; 32], plaintext: &str) -> Result<String, String> {
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|_| KEY_ERR.to_string())?;
    let mut nonce = [0u8; 12];
    rand::thread_rng().fill_bytes(&mut nonce);
    let ct = cipher
        .encrypt(Nonce::from_slice(&nonce), plaintext.as_bytes())
        .map_err(|_| KEY_ERR.to_string())?;
    let mut buf = Vec::with_capacity(12 + ct.len());
    buf.extend_from_slice(&nonce);
    buf.extend_from_slice(&ct);
    Ok(format!("{}{}", PREFIX, base64_encode(&buf)))
}

pub fn decrypt_with(key: &[u8; 32], stored: &str) -> Result<String, String> {
    if !is_encrypted(stored) {
        return Ok(stored.to_string()); // legacy plaintext
    }
    let data = base64_decode(&stored[PREFIX.len()..]).ok_or_else(|| KEY_ERR.to_string())?;
    if data.len() < 12 + 16 {
        return Err(KEY_ERR.to_string());
    }
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|_| KEY_ERR.to_string())?;
    let pt = cipher
        .decrypt(Nonce::from_slice(&data[..12]), &data[12..])
        .map_err(|_| KEY_ERR.to_string())?;
    String::from_utf8(pt).map_err(|_| KEY_ERR.to_string())
}

pub fn encrypt_str(plaintext: &str) -> AppResult<String> {
    if plaintext.is_empty() {
        return Ok(String::new());
    }
    encrypt_with(global_key()?, plaintext).map_err(AppError::Internal)
}

pub fn decrypt_str(stored: &str) -> AppResult<String> {
    if stored.is_empty() || !is_encrypted(stored) {
        return Ok(stored.to_string());
    }
    decrypt_with(global_key()?, stored).map_err(AppError::Internal)
}

/// Encrypt every (stringified) value of a secrets map. Source values are plaintext.
pub fn encrypt_secrets_map(m: &Map<String, Value>) -> AppResult<Map<String, Value>> {
    let mut out = Map::new();
    for (k, v) in m {
        out.insert(k.clone(), encrypt_value(v)?);
    }
    Ok(out)
}

pub fn decrypt_secrets_map(m: &Map<String, Value>) -> AppResult<Map<String, Value>> {
    let mut out = Map::new();
    for (k, v) in m {
        out.insert(k.clone(), decrypt_value(v)?);
    }
    Ok(out)
}

pub fn encrypt_value(v: &Value) -> AppResult<Value> {
    match v {
        Value::String(s) => Ok(Value::String(encrypt_str(s)?)),
        Value::Null => Ok(Value::Null),
        other => {
            let t = crate::model::value_text(other);
            if t.is_empty() {
                Ok(other.clone())
            } else {
                Ok(Value::String(encrypt_str(&t)?))
            }
        }
    }
}

pub fn decrypt_value(v: &Value) -> AppResult<Value> {
    match v {
        Value::String(s) => Ok(Value::String(decrypt_str(s)?)),
        other => Ok(other.clone()),
    }
}

fn encrypt_plain(s: &str) -> AppResult<Option<String>> {
    if s.is_empty() || is_encrypted(s) {
        Ok(None)
    } else {
        Ok(Some(encrypt_str(s)?))
    }
}

fn table_exists(c: &Connection, name: &str) -> bool {
    c.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
        [name],
        |r| r.get::<_, i64>(0),
    )
    .unwrap_or(0)
        != 0
}

/// One-time, idempotent migration run when a tenant DB is opened: encrypt legacy
/// plaintext secret fields in place (secrets, connections.secrets, ai_settings
/// api_key, app webhook secrets, and webhook secrets already copied to outbox).
pub fn encrypt_legacy_in_place(c: &Connection, tid: &str) -> AppResult<()> {
    if table_exists(c, "secrets") {
        let rows: Vec<(String, String)> = {
            let mut s = c.prepare("SELECT name, value FROM secrets WHERE tenant_id = ?1")?;
            let x = s.query_map([tid], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<Vec<_>, _>>()?; x
        };
        for (name, value) in rows {
            if let Some(enc) = encrypt_plain(&value)? {
                c.execute("UPDATE secrets SET value = ?1 WHERE tenant_id = ?2 AND name = ?3", params![enc, tid, name])?;
            }
        }
    }
    if table_exists(c, "connections") {
        let rows: Vec<(i64, String)> = {
            let mut s = c.prepare("SELECT id, secrets FROM connections WHERE tenant_id = ?1")?;
            let x = s.query_map([tid], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<Vec<_>, _>>()?; x
        };
        for (id, raw) in rows {
            let mut obj: Map<String, Value> = match serde_json::from_str::<Value>(&raw).ok().and_then(|v| v.as_object().cloned()) {
                Some(o) => o,
                None => continue,
            };
            let mut changed = false;
            for v in obj.values_mut() {
                if matches!(v, Value::Null) {
                    continue;
                }
                let plain = match &*v {
                    Value::String(s) => s.clone(),
                    other => crate::model::value_text(other),
                };
                if let Some(enc) = encrypt_plain(&plain)? {
                    *v = Value::String(enc);
                    changed = true;
                }
            }
            if changed {
                c.execute("UPDATE connections SET secrets = ?1 WHERE tenant_id = ?2 AND id = ?3", params![Value::Object(obj).to_string(), tid, id])?;
            }
        }
    }
    if table_exists(c, "ai_settings") {
        use rusqlite::OptionalExtension;
        let raw: Option<String> = c
            .query_row("SELECT settings FROM ai_settings WHERE tenant_id = ?1", [tid], |r| r.get(0))
            .optional()?;
        if let Some(raw) = raw {
            if let Ok(mut v) = serde_json::from_str::<Value>(&raw) {
                if let Some(key) = v["api_key"].as_str().map(String::from) {
                    if let Some(enc) = encrypt_plain(&key)? {
                        v["api_key"] = Value::String(enc);
                        c.execute("UPDATE ai_settings SET settings = ?1 WHERE tenant_id = ?2", params![v.to_string(), tid])?;
                    }
                }
            }
        }
    }
    if table_exists(c, "apps") {
        let rows: Vec<(i64, String)> = {
            let mut s = c.prepare("SELECT id, settings FROM apps WHERE tenant_id = ?1")?;
            let x = s.query_map([tid], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<Vec<_>, _>>()?; x
        };
        for (id, raw) in rows {
            let Ok(mut v) = serde_json::from_str::<Value>(&raw) else { continue };
            let mut changed = false;
            // apps.settings 列の内容そのものが AppSettings なので webhooks はトップレベルにある
            // （旧形式で settings.webhooks に入っているものもついでに直す）
            for nested in [false, true] {
                let hooks = if nested {
                    v.get_mut("settings").and_then(|s| s.get_mut("webhooks")).and_then(|w| w.as_array_mut())
                } else {
                    v.get_mut("webhooks").and_then(|w| w.as_array_mut())
                };
                if let Some(hooks) = hooks {
                    for h in hooks.iter_mut() {
                        if let Some(sec) = h["secret"].as_str().map(String::from) {
                            if let Some(enc) = encrypt_plain(&sec)? {
                                h["secret"] = Value::String(enc);
                                changed = true;
                            }
                        }
                    }
                }
            }
            if changed {
                c.execute("UPDATE apps SET settings = ?1 WHERE tenant_id = ?2 AND id = ?3", params![v.to_string(), tid, id])?;
            }
        }
    }
    if table_exists(c, "outbox") {
        let rows: Vec<(i64, String)> = {
            let mut s = c.prepare("SELECT id, payload FROM outbox WHERE tenant_id = ?1 AND kind = 'webhook'")?;
            let x = s.query_map([tid], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<Vec<_>, _>>()?; x
        };
        for (id, raw) in rows {
            let Ok(mut v) = serde_json::from_str::<Value>(&raw) else { continue };
            if let Some(sec) = v["secret"].as_str().map(String::from) {
                if let Some(enc) = encrypt_plain(&sec)? {
                    v["secret"] = Value::String(enc);
                    c.execute("UPDATE outbox SET payload = ?1 WHERE tenant_id = ?2 AND id = ?3", params![v.to_string(), tid, id])?;
                }
            }
        }
    }
    Ok(())
}

/// One-time, idempotent migration for the control DB: encrypt legacy plaintext
/// TOTP secrets in users.totp_secret (legacy plaintext remains readable via decrypt_str).
pub fn encrypt_legacy_totp_in_place(c: &Connection) -> AppResult<()> {
    if !table_exists(c, "users") {
        return Ok(());
    }
    let rows: Vec<(String, String)> = {
        let mut s = c.prepare("SELECT id, totp_secret FROM users WHERE totp_secret IS NOT NULL AND totp_secret <> ''")?;
        let x = s.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<Vec<_>, _>>()?;
        x
    };
    for (id, secret) in rows {
        if let Some(enc) = encrypt_plain(&secret)? {
            c.execute("UPDATE users SET totp_secret = ?1 WHERE id = ?2", params![enc, id])?;
        }
    }
    Ok(())
}

// Minimal standard base64 (no extra dependency).
const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn base64_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity((data.len() + 2) / 3 * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(B64[(n >> 18) as usize & 63] as char);
        out.push(B64[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { B64[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { B64[n as usize & 63] as char } else { '=' });
    }
    out
}

pub fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let clean: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    if clean.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(clean.len() / 4 * 3);
    let mut acc: u32 = 0;
    let mut nbits: u32 = 0;
    for c in clean.chars() {
        if c == '=' {
            break;
        }
        let v = match c {
            'A'..='Z' => c as u32 - 'A' as u32,
            'a'..='z' => c as u32 - 'a' as u32 + 26,
            '0'..='9' => c as u32 - '0' as u32 + 52,
            '+' => 62,
            '/' => 63,
            _ => return None,
        };
        acc = (acc << 6) | v;
        nbits += 6;
        if nbits >= 8 {
            nbits -= 8;
            out.push((acc >> nbits) as u8);
            if nbits > 0 {
                acc &= (1u32 << nbits) - 1;
            } else {
                acc = 0;
            }
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_legacy_and_tamper() {
        let key = [7u8; 32];
        let enc = encrypt_with(&key, "ひみつ secret").unwrap();
        assert!(enc.starts_with("enc:v1:"));
        assert_eq!(decrypt_with(&key, &enc).unwrap(), "ひみつ secret");
        // legacy plaintext passthrough
        assert_eq!(decrypt_with(&key, "plain-value").unwrap(), "plain-value");
        assert_eq!(decrypt_with(&key, "").unwrap(), "");
        // tampered ciphertext is rejected
        let mut chars: Vec<char> = enc.chars().collect();
        let i = PREFIX.len() + 3;
        chars[i] = if chars[i] == 'A' { 'B' } else { 'A' };
        let bad: String = chars.into_iter().collect();
        assert!(decrypt_with(&key, &bad).is_err());
        // wrong key is rejected
        assert!(decrypt_with(&[9u8; 32], &enc).is_err());
    }

    #[test]
    fn key_parsing() {
        let key = [3u8; 32];
        assert_eq!(parse_key(&hex::encode(key)).unwrap(), key);
        assert_eq!(parse_key(&base64_encode(&key)).unwrap(), key);
        assert!(parse_key("short").is_err());
    }
}

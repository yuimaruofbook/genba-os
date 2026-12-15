//! Small in-process fixed-window rate limiter (per key).

use std::{
    collections::HashMap,
    net::IpAddr,
    sync::Mutex,
    time::{Duration, Instant},
};

use axum::http::HeaderMap;

use crate::error::{AppError, AppResult};

pub struct RateLimiter {
    enabled: bool,
    map: Mutex<HashMap<String, (u32, Instant)>>,
}

impl RateLimiter {
    pub fn new(enabled: bool) -> Self {
        Self { enabled, map: Mutex::new(HashMap::new()) }
    }

    pub fn allow(&self, key: &str, limit: u32, window: Duration) -> bool {
        if !self.enabled {
            return true;
        }
        let mut m = self.map.lock().unwrap_or_else(|p| p.into_inner());
        if m.len() > 4096 {
            m.retain(|_, (_, t)| t.elapsed() < Duration::from_secs(3600));
        }
        let now = Instant::now();
        let e = m.entry(key.to_string()).or_insert((0, now));
        if now.duration_since(e.1) >= window {
            *e = (0, now);
        }
        e.0 += 1;
        e.0 <= limit
    }

    pub fn check(&self, key: &str, limit: u32, window: Duration) -> AppResult<()> {
        if self.allow(key, limit, window) {
            Ok(())
        } else {
            Err(AppError::TooManyRequests)
        }
    }
}

/// Client IP from the socket peer. X-Forwarded-For's last hop is trusted only
/// when GENBA_TRUST_PROXY is on.
pub fn client_ip(peer: IpAddr, headers: &HeaderMap, trust_proxy: bool) -> String {
    if trust_proxy {
        if let Some(xff) = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()) {
            if let Some(last) = xff.rsplit(',').next().map(str::trim).filter(|s| !s.is_empty() && s.len() <= 64) {
                return last.to_string();
            }
        }
    }
    peer.to_string()
}

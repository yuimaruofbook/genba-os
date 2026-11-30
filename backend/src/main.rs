mod auth;
mod calc;
mod db;
mod error;
mod model;
mod outbox;
mod perm;
mod routes;
mod search;
mod util;

use std::{
    collections::HashMap,
    net::SocketAddr,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Instant,
};

use axum::{
    extract::DefaultBodyLimit,
    http::{header, HeaderName, HeaderValue},
    Router,
};
use tower_http::{
    services::{ServeDir, ServeFile},
    set_header::SetResponseHeaderLayer,
};
use tracing_subscriber::EnvFilter;

#[derive(Clone, Debug)]
pub struct Config {
    pub data_dir: PathBuf,
    pub bind: SocketAddr,
    pub secure_cookie: bool,
    pub static_dir: PathBuf,
    pub allow_signup: bool,
    pub max_upload_bytes: usize,
    pub db_readers: usize,
    pub max_open_tenants: usize,
    /// メール・リンクに使う公開URL（例: https://genba.example.com）
    pub public_url: String,
    /// off | log | api
    pub mail_mode: String,
    pub mail_api_url: String,
    pub mail_api_key: String,
    pub mail_from: String,
    /// 自己ホスト時に社内ネットワーク宛ての Webhook を許可する
    pub webhook_allow_private: bool,
}

impl Config {
    fn from_env() -> Self {
        let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        let truthy = |v: Option<String>, d: bool| v.map(|v| matches!(v.as_str(), "1" | "true" | "yes")).unwrap_or(d);
        Config {
            data_dir: env("GENBA_DATA_DIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("./data")),
            bind: env("GENBA_BIND")
                .and_then(|v| v.parse().ok())
                .unwrap_or_else(|| SocketAddr::from(([127, 0, 0, 1], 8080))),
            secure_cookie: truthy(env("GENBA_SECURE_COOKIE"), false),
            static_dir: env("GENBA_STATIC_DIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("../frontend/dist")),
            allow_signup: truthy(env("GENBA_ALLOW_SIGNUP"), true),
            max_upload_bytes: env("GENBA_MAX_UPLOAD_MB").and_then(|v| v.parse::<usize>().ok()).unwrap_or(10)
                * 1024
                * 1024,
            db_readers: env("GENBA_DB_READERS").and_then(|v| v.parse().ok()).unwrap_or_else(|| {
                std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(2, 8)
            }),
            max_open_tenants: env("GENBA_MAX_OPEN_TENANTS").and_then(|v| v.parse().ok()).unwrap_or(512),
            public_url: env("GENBA_PUBLIC_URL").unwrap_or_else(|| "http://127.0.0.1:8080".into()).trim_end_matches('/').to_string(),
            mail_mode: env("GENBA_MAIL").unwrap_or_else(|| "off".into()),
            mail_api_url: env("GENBA_MAIL_API_URL").unwrap_or_else(|| "https://api.resend.com/emails".into()),
            mail_api_key: env("GENBA_MAIL_API_KEY").unwrap_or_default(),
            mail_from: env("GENBA_MAIL_FROM").unwrap_or_else(|| "現場OS <noreply@example.com>".into()),
            webhook_allow_private: truthy(env("GENBA_WEBHOOK_ALLOW_PRIVATE"), false),
        }
    }
}

pub struct Inner {
    pub store: db::Store,
    pub config: Config,
    /// ログイン試行回数（メール単位の簡易レート制限）
    pub login_attempts: Mutex<HashMap<String, (u32, Instant)>>,
    pub kicker: outbox::Kicker,
}

#[derive(Clone)]
pub struct AppState(pub Arc<Inner>);

impl std::ops::Deref for AppState {
    type Target = Inner;
    fn deref(&self) -> &Inner {
        &self.0
    }
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("genba_os=info")))
        .init();

    let config = Config::from_env();
    let store = db::Store::open(&config.data_dir, config.db_readers, config.max_open_tenants).expect("データディレクトリを開けませんでした");
    outbox::MAIL_ENABLED.store(config.mail_mode != "off", std::sync::atomic::Ordering::Relaxed);
    let (kicker, rx) = outbox::channel();
    let state = AppState(Arc::new(Inner { store, config: config.clone(), login_attempts: Mutex::new(HashMap::new()), kicker }));
    outbox::spawn_worker(state.clone(), rx);

    let index = config.static_dir.join("index.html");
    let app = Router::new()
        .nest("/api", routes::router())
        // ハッシュ付きの静的アセットは1年キャッシュ、index.html 等は毎回検証させる
        .nest_service(
            "/assets",
            tower::ServiceBuilder::new()
                .layer(SetResponseHeaderLayer::overriding(
                    header::CACHE_CONTROL,
                    HeaderValue::from_static("public, max-age=31536000, immutable"),
                ))
                .service(ServeDir::new(config.static_dir.join("assets"))),
        )
        .fallback_service(
            tower::ServiceBuilder::new()
                .layer(SetResponseHeaderLayer::overriding(header::CACHE_CONTROL, HeaderValue::from_static("no-cache")))
                .service(ServeDir::new(&config.static_dir).fallback(ServeFile::new(index))),
        )
        // JSON・HTML・JS を gzip / brotli で圧縮（一覧APIの転送量を大幅に削減）
        .layer(tower_http::compression::CompressionLayer::new())
        .layer(DefaultBodyLimit::max(config.max_upload_bytes + 64 * 1024))
        .layer(SetResponseHeaderLayer::if_not_present(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        ))
        .layer(SetResponseHeaderLayer::if_not_present(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY")))
        .layer(SetResponseHeaderLayer::if_not_present(
            header::REFERRER_POLICY,
            HeaderValue::from_static("same-origin"),
        ))
        .layer(SetResponseHeaderLayer::if_not_present(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(
                "default-src 'self'; img-src 'self' data: blob:; style-src 'self' 'unsafe-inline'; script-src 'self'; connect-src 'self'; frame-ancestors 'none'; base-uri 'self'; form-action 'self'",
            ),
        ))
        .layer(SetResponseHeaderLayer::if_not_present(
            HeaderName::from_static("permissions-policy"),
            HeaderValue::from_static("camera=(), microphone=(), geolocation=()"),
        ))
        .with_state(state);

    let listener = tokio::net::TcpListener::bind(config.bind).await.expect("ポートをバインドできませんでした");
    tracing::info!("現場OS listening on http://{} (data: {})", config.bind, config.data_dir.display());
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await
        .expect("server error");
}

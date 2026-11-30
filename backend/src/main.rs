mod auth;
mod calc;
mod db;
mod error;
mod model;
mod perm;
mod routes;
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
        }
    }
}

pub struct Inner {
    pub store: db::Store,
    pub config: Config,
    /// ログイン試行回数（メール単位の簡易レート制限）
    pub login_attempts: Mutex<HashMap<String, (u32, Instant)>>,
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
    let store = db::Store::open(&config.data_dir).expect("データディレクトリを開けませんでした");
    let state = AppState(Arc::new(Inner { store, config: config.clone(), login_attempts: Mutex::new(HashMap::new()) }));

    let index = config.static_dir.join("index.html");
    let app = Router::new()
        .nest("/api", routes::router())
        .fallback_service(ServeDir::new(&config.static_dir).fallback(ServeFile::new(index)))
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

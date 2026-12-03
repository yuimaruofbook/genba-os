#![recursion_limit = "512"]
mod admin;
mod ai;
mod auth;
mod automation;
mod calc;
mod db;
mod error;
mod integrations;
mod mcp;
mod model;
mod openapi;
mod outbox;
mod perm;
mod routes;
mod search;
mod static_files;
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
    /// 画面をディスクから配信する場合のディレクトリ（未指定なら exe に埋め込んだ画面を使う）
    pub static_dir: Option<PathBuf>,
    /// GENBA_BIND が明示されたか（未指定なら使用中のポートを避けて自動で選ぶ）
    pub bind_explicit: bool,
    /// 起動時にブラウザを開く
    pub open_browser: bool,
    pub allow_signup: bool,
    /// none: ログインなし（ローカル利用。初回アクセスで自動的にローカルユーザーとして入る）
    /// password: メールアドレス＋パスワードでログイン
    pub auth_mode: String,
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
    /// 外部 MCP サーバーをこの PC のコマンドとして起動（stdio）してよいか。
    /// 既定はログインなしモード（このPC専用）のときだけ許可。サーバー運用では GENBA_MCP_ALLOW_STDIO=true で明示的に許可する
    pub mcp_allow_stdio: bool,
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
            bind_explicit: env("GENBA_BIND").is_some(),
            // CI やサーバー運用では開かない（GENBA_OPEN_BROWSER=0 で無効化）
            open_browser: truthy(env("GENBA_OPEN_BROWSER"), std::env::var("CI").is_err()),
            secure_cookie: truthy(env("GENBA_SECURE_COOKIE"), false),
            static_dir: env("GENBA_STATIC_DIR").map(PathBuf::from),
            allow_signup: truthy(env("GENBA_ALLOW_SIGNUP"), true),
            auth_mode: match env("GENBA_AUTH").as_deref() {
                Some("password") => "password".into(),
                _ => "none".into(),
            },
            max_upload_bytes: env("GENBA_MAX_UPLOAD_MB").and_then(|v| v.parse::<usize>().ok()).unwrap_or(10)
                * 1024
                * 1024,
            db_readers: env("GENBA_DB_READERS").and_then(|v| v.parse().ok()).unwrap_or_else(|| {
                std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(2, 8)
            }),
            max_open_tenants: env("GENBA_MAX_OPEN_TENANTS").and_then(|v| v.parse().ok()).unwrap_or(512),
            // 未指定なら起動後に実際のアドレスで埋める
            public_url: env("GENBA_PUBLIC_URL").unwrap_or_default().trim_end_matches('/').to_string(),
            mail_mode: env("GENBA_MAIL").unwrap_or_else(|| "off".into()),
            mail_api_url: env("GENBA_MAIL_API_URL").unwrap_or_else(|| "https://api.resend.com/emails".into()),
            mail_api_key: env("GENBA_MAIL_API_KEY").unwrap_or_default(),
            mail_from: env("GENBA_MAIL_FROM").unwrap_or_else(|| "現場OS <noreply@example.com>".into()),
            webhook_allow_private: truthy(env("GENBA_WEBHOOK_ALLOW_PRIVATE"), false),
            mcp_allow_stdio: truthy(env("GENBA_MCP_ALLOW_STDIO"), !matches!(env("GENBA_AUTH").as_deref(), Some("password"))),
        }
    }
}

pub struct Inner {
    pub store: db::Store,
    pub config: Config,
    /// ログイン試行回数（メール単位の簡易レート制限）
    pub login_attempts: Mutex<HashMap<String, (u32, Instant)>>,
    pub kicker: outbox::Kicker,
    /// 起動中の stdio MCP サーバー（コネクションごとに使い回す）
    pub mcp_pool: integrations::McpPool,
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

    let mut config = Config::from_env();

    // ログインなしのまま外部ネットワークに公開しない（誰でも全データを操作できてしまうため）
    if config.auth_mode == "none" && !config.bind.ip().is_loopback() && std::env::var("GENBA_ALLOW_INSECURE_NO_AUTH").as_deref() != Ok("true") {
        eprintln!(
            "ログインなしモード（GENBA_AUTH 未指定）では {} で公開できません。\n\
             このPCだけで使う場合は GENBA_BIND を 127.0.0.1 にしてください。\n\
             ネットワークに公開する場合は GENBA_AUTH=password を設定してください。",
            config.bind
        );
        std::process::exit(1);
    }

    // ---- 待ち受けポート: すでに現場OSが動いていればブラウザを開いて終了、他のアプリが使っていれば次のポートへ ----
    let listener = match tokio::net::TcpListener::bind(config.bind).await {
        Ok(l) => l,
        Err(e) => {
            if already_running(config.bind).await {
                let url = format!("http://{}", config.bind);
                println!("現場OS はすでに起動しています: {url}");
                if config.open_browser {
                    let _ = open::that(&url);
                }
                return;
            }
            if config.bind_explicit {
                eprintln!("ポート {} を使用できません: {e}", config.bind);
                std::process::exit(1);
            }
            let mut found = None;
            for port in config.bind.port() + 1..config.bind.port() + 20 {
                let addr = SocketAddr::new(config.bind.ip(), port);
                if let Ok(l) = tokio::net::TcpListener::bind(addr).await {
                    found = Some(l);
                    break;
                }
            }
            found.unwrap_or_else(|| {
                eprintln!("空いているポートが見つかりませんでした（{} 番から20個）", config.bind.port());
                std::process::exit(1);
            })
        }
    };
    let addr = listener.local_addr().expect("local addr");
    let local_url = format!("http://{}", if addr.ip().is_unspecified() { SocketAddr::new([127, 0, 0, 1].into(), addr.port()) } else { addr });
    if config.public_url.is_empty() {
        config.public_url = local_url.clone();
    }

    let store = db::Store::open(&config.data_dir, config.db_readers, config.max_open_tenants).expect("データディレクトリを開けませんでした");
    outbox::MAIL_ENABLED.store(config.mail_mode != "off", std::sync::atomic::Ordering::Relaxed);
    let (kicker, rx) = outbox::channel();
    let state = AppState(Arc::new(Inner { store, config: config.clone(), login_attempts: Mutex::new(HashMap::new()), kicker, mcp_pool: Default::default() }));
    outbox::spawn_worker(state.clone(), rx);
    automation::spawn_scheduler(state.clone());
    integrations::spawn_pool_sweeper(state.clone());

    let mut app = Router::new().nest("/api", routes::router(config.auth_mode == "password"));
    app = match &config.static_dir {
        // 開発用: ディスク上の dist から配信
        Some(dir) => app
            .nest_service(
                "/assets",
                tower::ServiceBuilder::new()
                    .layer(SetResponseHeaderLayer::overriding(
                        header::CACHE_CONTROL,
                        HeaderValue::from_static("public, max-age=31536000, immutable"),
                    ))
                    .service(ServeDir::new(dir.join("assets"))),
            )
            .fallback_service(
                tower::ServiceBuilder::new()
                    .layer(SetResponseHeaderLayer::overriding(header::CACHE_CONTROL, HeaderValue::from_static("no-cache")))
                    .service(ServeDir::new(dir).fallback(ServeFile::new(dir.join("index.html")))),
            ),
        // 通常: exe に埋め込んだ画面を配信（ハッシュ付きアセットは1年キャッシュ、index.html は毎回検証）
        None => app.fallback(static_files::serve),
    };
    let app = app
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

    let data_abs = std::fs::canonicalize(&config.data_dir).unwrap_or(config.data_dir.clone());
    println!();
    println!("  ============================================");
    println!("   現場OS が起動しました");
    println!("   ブラウザで開く:  {local_url}");
    println!("   データの保存先:  {}", data_abs.display());
    if config.auth_mode == "none" {
        println!("   ログイン:        なし（このPCからのアクセスのみ）");
    }
    println!("   終了するには、この画面を閉じるか Ctrl+C");
    println!("  ============================================");
    println!();
    tracing::info!("listening on {addr} (ui: {})", if config.static_dir.is_some() { "disk" } else { "embedded" });
    if config.open_browser {
        let url = local_url.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            if let Err(e) = open::that(&url) {
                tracing::warn!("ブラウザを開けませんでした: {e}");
            }
        });
    }
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await
        .expect("server error");
}

/// 指定アドレスで現場OSがすでに動いているか（/api/health が "ok" を返すか）
async fn already_running(addr: SocketAddr) -> bool {
    let host = if addr.ip().is_unspecified() { SocketAddr::new([127, 0, 0, 1].into(), addr.port()) } else { addr };
    let client = match reqwest::Client::builder().timeout(std::time::Duration::from_secs(2)).build() {
        Ok(c) => c,
        Err(_) => return false,
    };
    match client.get(format!("http://{host}/api/health")).send().await {
        Ok(r) => r.text().await.map(|t| t == "ok").unwrap_or(false),
        Err(_) => false,
    }
}

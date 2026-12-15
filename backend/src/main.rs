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
mod rate_limit;
mod routes;
mod secrets;
mod search;
mod static_files;
mod totp;
mod util;

use std::{
    collections::HashMap,
    net::SocketAddr,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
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
    /// このPCからしか使えない構成か（ループバック待ち受け・公開URLなし・自由登録なし）
    pub local_only: bool,
    /// password: メールアドレス＋パスワードでログイン（既定。初回は管理者アカウントを作る初回設定から始まる）
    /// none: ログインなし（ローカル利用。初回アクセスで自動的にローカルユーザーとして入る）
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
    /// GENBA_VERIFY_EMAIL: 新規登録時にメール確認を必須にするか（パスワード認証時のみ。既定は GENBA_MAIL=api のとき true）
    pub verify_email: bool,
    /// 自己ホスト時に社内ネットワーク宛ての Webhook を許可する
    pub webhook_allow_private: bool,
    /// 外部 MCP サーバーをこの PC のコマンドとして起動（stdio）してよいか。
    /// 未指定なら Inner::single_user_local のときだけ許可。サーバー運用では GENBA_MCP_ALLOW_STDIO=true で明示的に許可する
    pub mcp_allow_stdio: Option<bool>,
    /// パスワード認証時にテナントが自由なコマンドを指定するstdio MCPを許可するか（GENBA_MCP_ALLOW_CUSTOM_COMMAND）
    pub mcp_allow_custom_command: bool,
    /// GENBA_RATE_LIMIT=off でレート制限を無効化（既定は有効）
    pub rate_limit_enabled: bool,
    /// リバースプロキシ背後のとき X-Forwarded-For を信頼するか（GENBA_TRUST_PROXY）
    pub trust_proxy: bool,
    /// テナントあたりの添付容量上限（バイト、GENBA_TENANT_QUOTA_MB）
    pub tenant_quota_bytes: usize,
    /// OIDC SSO（GENBA_OIDC_*。issuer+client id+secret が揃ったときだけ有効）
    pub oidc_issuer: Option<String>,
    pub oidc_client_id: Option<String>,
    pub oidc_client_secret: Option<String>,
    pub oidc_name: String,
    pub oidc_allowed_domains: Vec<String>,
    pub oidc_auto_create: bool,
    /// GENBA_OIDC_TRUST_EMAIL: accept ID tokens without an email_verified claim (e.g. Microsoft Entra ID). Requires GENBA_OIDC_ALLOWED_DOMAINS.
    pub oidc_trust_email: bool,
}

impl Config {
    pub fn oidc_enabled(&self) -> bool {
        self.oidc_issuer.is_some()
    }
}

/// OIDC ログイン開始時に発行した state に対する一時情報（nonce・PKCE verifier、10分で失効）
pub struct OidcFlow {
    pub nonce: String,
    pub verifier: String,
    pub expires: Instant,
}

/// SSO ログイン後に TOTP が残っているユーザーの保留ログイン（5分で失効、キーはハッシュ）
pub struct OidcPending {
    pub user_id: String,
    pub expires: Instant,
    pub attempts: u32,
}

impl Config {
    fn from_env() -> Self {
        let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        let truthy = |v: Option<String>, d: bool| v.map(|v| matches!(v.as_str(), "1" | "true" | "yes")).unwrap_or(d);
        // 設定ミスを黙って既定値に落とさず、変数名を示して起動を止める
        let bad_env = |name: &str, val: &str, expected: &str| -> ! {
            eprintln!("環境変数 {name} の値が不正です: {val}\n（{expected} を指定してください）");
            std::process::exit(1);
        };
        let num_env = |name: &str, default: usize| -> usize {
            match env(name) {
                None => default,
                Some(v) => v.parse().unwrap_or_else(|_| bad_env(name, &v, "数値")),
            }
        };
        let auth_mode = match env("GENBA_AUTH").as_deref() {
            None | Some("password") => "password".to_string(),
            Some("none") => "none".to_string(),
            Some(other) => bad_env("GENBA_AUTH", other, "password または none"),
        };
        let mail_mode = match env("GENBA_MAIL").as_deref() {
            None => "off".to_string(),
            Some(m @ ("off" | "log" | "api")) => m.to_string(),
            Some(other) => bad_env("GENBA_MAIL", other, "off / log / api"),
        };
        let verify_email = match env("GENBA_VERIFY_EMAIL").as_deref() {
            None => mail_mode == "api",
            Some("1" | "true" | "yes" | "on") => true,
            Some("0" | "false" | "no" | "off") => false,
            Some(other) => bad_env("GENBA_VERIFY_EMAIL", other, "true または false"),
        };
        // With mail off, verification mails are never sent and every new signup would be stranded.
        if verify_email && mail_mode == "off" {
            bad_env("GENBA_VERIFY_EMAIL", "true", "GENBA_MAIL=off のときは false（確認メールを送れないため）");
        }
        let bind = match env("GENBA_BIND") {
            None => SocketAddr::from(([127, 0, 0, 1], 8080)),
            Some(v) => v.parse().unwrap_or_else(|_| bad_env("GENBA_BIND", &v, "IPアドレス:ポート（例: 127.0.0.1:8080）")),
        };
        let public_url = env("GENBA_PUBLIC_URL").unwrap_or_default().trim_end_matches('/').to_string();
        // OIDC SSO: issuer・client id・client secret が揃ったときだけ有効（どれか1つだけの設定ミスは起動を止める）
        let oidc_client_id = env("GENBA_OIDC_CLIENT_ID");
        let oidc_client_secret = env("GENBA_OIDC_CLIENT_SECRET");
        let oidc_issuer = match env("GENBA_OIDC_ISSUER") {
            None => None,
            Some(v) => {
                let v = v.trim().trim_end_matches('/').to_string();
                let u = reqwest::Url::parse(&v).unwrap_or_else(|_| bad_env("GENBA_OIDC_ISSUER", &v, "https URL（http は 127.0.0.1/localhost のみ）"));
                let host = u.host_str().unwrap_or_default();
                let local = host.eq_ignore_ascii_case("localhost")
                    || host.parse::<std::net::IpAddr>().map(|ip| ip.is_loopback()).unwrap_or(false);
                if !(u.scheme() == "https" || (u.scheme() == "http" && local)) || u.query().is_some() || u.fragment().is_some() {
                    bad_env("GENBA_OIDC_ISSUER", &v, "https URL（http は 127.0.0.1/localhost のみ。クエリ・フラグメントなし）");
                }
                Some(v)
            }
        };
        if oidc_issuer.is_some() && (oidc_client_id.is_none() || oidc_client_secret.is_none())
            || oidc_issuer.is_none() && (oidc_client_id.is_some() || oidc_client_secret.is_some())
        {
            bad_env(
                "GENBA_OIDC_ISSUER",
                oidc_issuer.as_deref().unwrap_or("（未指定）"),
                "SSO を使う場合は GENBA_OIDC_ISSUER・GENBA_OIDC_CLIENT_ID・GENBA_OIDC_CLIENT_SECRET をすべて指定してください",
            );
        }
        let oidc_name = match env("GENBA_OIDC_NAME") {
            Some(v) if !v.trim().is_empty() => {
                if v.trim().chars().count() > 100 {
                    bad_env("GENBA_OIDC_NAME", &v, "100文字以内のボタンラベル");
                }
                v.trim().to_string()
            }
            _ => "SSO".to_string(),
        };
        let oidc_allowed_domains: Vec<String> = env("GENBA_OIDC_ALLOWED_DOMAINS")
            .map(|v| {
                v.split(',')
                    .map(|d| d.trim().trim_start_matches('@').to_lowercase())
                    .filter(|d| !d.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        for d in &oidc_allowed_domains {
            if !d.contains('.') || d.chars().any(|c| c.is_whitespace() || c == '@' || c == '/' || c == ':') {
                bad_env("GENBA_OIDC_ALLOWED_DOMAINS", d, "メールアドレスのドメイン（例: example.co.jp）をカンマ区切りで指定してください");
            }
        }
        let oidc_auto_create = truthy(env("GENBA_OIDC_AUTO_CREATE"), false);
        let oidc_trust_email = truthy(env("GENBA_OIDC_TRUST_EMAIL"), false);
        // Trusting unverified emails is only safe when the domains are owned by the organisation's IdP tenant.
        if oidc_trust_email && oidc_allowed_domains.is_empty() {
            bad_env("GENBA_OIDC_TRUST_EMAIL", "true", "GENBA_OIDC_ALLOWED_DOMAINS も指定する（自組織のドメインに限定するため）");
        }
        let allow_signup = truthy(env("GENBA_ALLOW_SIGNUP"), false);
        Config {
            local_only: bind.ip().is_loopback() && !allow_signup && (public_url.is_empty() || is_loopback_url(&public_url)),
            data_dir: env("GENBA_DATA_DIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("./data")),
            bind,
            bind_explicit: env("GENBA_BIND").is_some(),
            // CI やサーバー運用では開かない（GENBA_OPEN_BROWSER=0 で無効化）
            open_browser: truthy(env("GENBA_OPEN_BROWSER"), std::env::var("CI").is_err()),
            // GENBA_SECURE_COOKIE 未指定時は、公開URLが https なら Secure を既定で付ける
            secure_cookie: truthy(env("GENBA_SECURE_COOKIE"), public_url.starts_with("https://")),
            static_dir: env("GENBA_STATIC_DIR").map(PathBuf::from),
            allow_signup,
            auth_mode: auth_mode.clone(),
            max_upload_bytes: num_env("GENBA_MAX_UPLOAD_MB", 10) * 1024 * 1024,
            db_readers: num_env(
                "GENBA_DB_READERS",
                std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(2, 8),
            ),
            max_open_tenants: num_env("GENBA_MAX_OPEN_TENANTS", 512),
            // 未指定なら起動後に実際のアドレスで埋める
            public_url,
            mail_mode,
            mail_api_url: env("GENBA_MAIL_API_URL").unwrap_or_else(|| "https://api.resend.com/emails".into()),
            mail_api_key: env("GENBA_MAIL_API_KEY").unwrap_or_default(),
            mail_from: env("GENBA_MAIL_FROM").unwrap_or_else(|| "現場OS <noreply@example.com>".into()),
            verify_email,
            webhook_allow_private: truthy(env("GENBA_WEBHOOK_ALLOW_PRIVATE"), false),
            mcp_allow_stdio: env("GENBA_MCP_ALLOW_STDIO").map(|v| truthy(Some(v), false)),
            mcp_allow_custom_command: truthy(env("GENBA_MCP_ALLOW_CUSTOM_COMMAND"), false),
            rate_limit_enabled: match env("GENBA_RATE_LIMIT").as_deref() {
                None | Some("on" | "true" | "1") => true,
                Some("off" | "false" | "0") => false,
                Some(other) => bad_env("GENBA_RATE_LIMIT", other, "on または off"),
            },
            trust_proxy: truthy(env("GENBA_TRUST_PROXY"), false),
            tenant_quota_bytes: num_env("GENBA_TENANT_QUOTA_MB", 5120) * 1024 * 1024,
            oidc_issuer,
            oidc_client_id,
            oidc_client_secret,
            oidc_name,
            oidc_allowed_domains,
            oidc_auto_create,
            oidc_trust_email,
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
    pub rate: rate_limit::RateLimiter,
    /// OIDC discovery 応答のキャッシュ（document, 取得時刻）
    pub oidc_discovery: Mutex<Option<(serde_json::Value, Instant)>>,
    /// OIDC JWKS（id_token 署名検証用公開鍵、取得時刻）
    pub oidc_jwks: Mutex<Option<(serde_json::Value, Instant)>>,
    /// OIDC ログイン開始中の一時情報（state -> nonce / PKCE verifier）
    pub oidc_flows: Mutex<HashMap<String, OidcFlow>>,
    /// SSO ログイン後の TOTP 保留（pending ハッシュ -> ユーザー）
    pub oidc_pending: Mutex<HashMap<String, OidcPending>>,
    /// 初回設定に必要なコード（起動ごとに生成。ブラウザを自動で開くときは URL に含める）
    pub setup_code: String,
    /// ローカルユーザー以外のアカウントが2つ以上あるか（起動時に数え、アカウント作成時に立てる）
    pub multi_user: AtomicBool,
}

impl Inner {
    /// 使う人がこのPCの持ち主だけの構成か。このときだけ、同じPCの Ollama や MCP コマンドを明示設定なしで許可する
    pub fn single_user_local(&self) -> bool {
        self.config.auth_mode == "none" || (self.config.local_only && !self.multi_user.load(Ordering::Relaxed))
    }
    pub fn stdio_allowed(&self) -> bool {
        self.config.mcp_allow_stdio.unwrap_or_else(|| self.single_user_local())
    }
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

    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => {}
        ["reset-password", email] => return reset_password(&config, email).await,
        _ => {
            eprintln!("使い方:\n  genba-os                              起動\n  genba-os reset-password <メールアドレス>  仮パスワードを発行し、2段階認証を解除する");
            std::process::exit(2);
        }
    }

    // ログインなしのまま外部ネットワークに公開しない（誰でも全データを操作できてしまうため）
    let allow_insecure_no_auth = std::env::var("GENBA_ALLOW_INSECURE_NO_AUTH").as_deref() == Ok("true");
    if config.auth_mode == "none" && !config.bind.ip().is_loopback() && !allow_insecure_no_auth {
        eprintln!(
            "ログインなしモード（GENBA_AUTH=none）では {} で公開できません。\n\
             このPCだけで使う場合は GENBA_BIND を 127.0.0.1 にしてください。\n\
             ネットワークに公開する場合は GENBA_AUTH=none を外してください。",
            config.bind
        );
        std::process::exit(1);
    }
    // リバースプロキシ等で GENBA_PUBLIC_URL が非ループバックの場合も、ログインなしでは公開しない
    if config.auth_mode == "none" && !config.public_url.is_empty() && !allow_insecure_no_auth {
        if !is_loopback_url(&config.public_url) {
            eprintln!(
                "ログインなしモード（GENBA_AUTH=none）では GENBA_PUBLIC_URL に非ループバックのホストを指定できません: {}\n\
                 このPCだけで使う場合は GENBA_PUBLIC_URL を 127.0.0.1 または localhost にしてください。\n\
                 ネットワークに公開する場合は GENBA_AUTH=none を外してください。",
                config.public_url
            );
            std::process::exit(1);
        }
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

    // 新しく作るデータフォルダは、本人だけが読めるようにする
    #[cfg(unix)]
    if !config.data_dir.exists() {
        use std::os::unix::fs::DirBuilderExt;
        let _ = std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&config.data_dir);
    }
    if let Err(e) = secrets::init(&config.data_dir) {
        eprintln!("シークレットの暗号化キーを読み込めませんでした: {e}\nGENBA_SECRET_KEY（base64 または hex の32バイト）を設定するか、{} の secret.key を確認してください。", config.data_dir.display());
        std::process::exit(1);
    }
    let store = match db::Store::open(&config.data_dir, config.db_readers, config.max_open_tenants) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("データディレクトリを開けませんでした: {e:?}");
            std::process::exit(1);
        }
    };
    outbox::MAIL_ENABLED.store(config.mail_mode != "off", std::sync::atomic::Ordering::Relaxed);
    let (kicker, rx) = outbox::channel();
    let accounts = match routes::account::count_accounts(&store).await {
        Ok(n) => n,
        Err(e) => {
            eprintln!("アカウント情報を読み込めませんでした: {e:?}");
            std::process::exit(1);
        }
    };
    let setup_code = (config.auth_mode == "password" && !config.allow_signup && accounts == 0).then(util::random_token).map(|t| t[..16].to_string());
    let state = AppState(Arc::new(Inner { setup_code: setup_code.clone().unwrap_or_default(), multi_user: AtomicBool::new(accounts > 1), store, config: config.clone(), login_attempts: Mutex::new(HashMap::new()), kicker, mcp_pool: Default::default(), rate: rate_limit::RateLimiter::new(config.rate_limit_enabled), oidc_discovery: Mutex::new(None), oidc_jwks: Mutex::new(None), oidc_flows: Mutex::new(HashMap::new()), oidc_pending: Mutex::new(HashMap::new()) }));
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
    // HSTS は Secure Cookie（HTTPS配信）時のみ付ける
    let app = if config.secure_cookie {
        app.layer(SetResponseHeaderLayer::if_not_present(
            HeaderName::from_static("strict-transport-security"),
            HeaderValue::from_static("max-age=31536000"),
        ))
    } else {
        app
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
        // HTTPリクエストログ（メソッド・パス・ステータス・所要時間のみ。クエリ文字列と本文は記録しない）
        .layer(
            tower_http::trace::TraceLayer::new_for_http()
                .make_span_with(|req: &axum::http::Request<axum::body::Body>| {
                    tracing::info_span!("http_request", method = %req.method(), path = %req.uri().path())
                })
                .on_response(|res: &axum::http::Response<axum::body::Body>, latency: std::time::Duration, span: &tracing::Span| {
                    tracing::info!(parent: span, status = %res.status(), latency_ms = latency.as_millis() as u64, "http request completed");
                }),
        )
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
    if let Some(code) = &setup_code {
        println!("   初回設定: ブラウザで管理者アカウントを作成してください");
        println!("   セットアップコード: {code}");
    }
    println!("   終了するには、この画面を閉じるか Ctrl+C");
    println!("  ============================================");
    println!();
    tracing::info!("listening on {addr} (ui: {})", if config.static_dir.is_some() { "disk" } else { "embedded" });
    if config.open_browser {
        // # より後ろはサーバーに送られないので、コードはアクセスログやプロキシに残らない
        let url = match &setup_code {
            Some(code) => format!("{local_url}/#/setup?code={code}"),
            None => local_url.clone(),
        };
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            if let Err(e) = open::that(&url) {
                tracing::warn!("ブラウザを開けませんでした: {e}");
            }
        });
    }
    axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).with_graceful_shutdown(shutdown_signal()).await.expect("server error");
}

fn is_loopback_url(url: &str) -> bool {
    reqwest::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.trim_matches(['[', ']']).to_string()))
        .map(|h| h == "localhost" || h.parse::<std::net::IpAddr>().map(|ip| ip.is_loopback()).unwrap_or(false))
        .unwrap_or(false)
}

/// `genba-os reset-password <email>`: メールを送れない環境で締め出されたときの復旧（データフォルダを読み書きできる人だけが使える）
async fn reset_password(config: &Config, email: &str) {
    let fail = |msg: String| -> ! {
        eprintln!("{msg}");
        std::process::exit(1);
    };
    let dir = std::fs::canonicalize(&config.data_dir).unwrap_or_else(|_| config.data_dir.clone());
    if !dir.join("control.sqlite3").exists() {
        fail(format!("{} に現場OSのデータがありません。data のあるフォルダで実行するか、GENBA_DATA_DIR を設定してください。", dir.display()));
    }
    if let Err(e) = secrets::init(&config.data_dir) {
        fail(format!("secret.key を読み込めませんでした: {e}"));
    }
    let store = db::Store::open(&config.data_dir, 2, 1).unwrap_or_else(|e| fail(format!("データを開けませんでした: {e:?}")));
    match routes::account::issue_temporary_password(&store, email).await {
        Ok(pw) => println!("仮パスワード: {pw}\n2段階認証を解除し、すべての端末をログアウトしました。ログイン後に「アカウント設定」で変更してください。"),
        Err(e) => fail(format!("パスワードを再設定できませんでした: {e:?}")),
    }
}

/// 終了シグナル（Ctrl+C に加えて Unix では SIGTERM）
#[cfg(unix)]
async fn shutdown_signal() {
    use tokio::signal::unix::{signal, SignalKind};
    match signal(SignalKind::terminate()) {
        Ok(mut sig) => {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {},
                _ = sig.recv() => {},
            }
        }
        Err(_) => {
            let _ = tokio::signal::ctrl_c().await;
        }
    }
}

#[cfg(not(unix))]
async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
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

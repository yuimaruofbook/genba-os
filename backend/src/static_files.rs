//! 実行ファイルに埋め込んだ画面（frontend/dist）を配信する。
//! `GENBA_STATIC_DIR` を指定した場合はそちらのディレクトリから配信する（開発用）。

use std::{collections::HashMap, sync::OnceLock};

use axum::{
    http::{header, StatusCode, Uri},
    response::{IntoResponse, Response},
};

include!(concat!(env!("OUT_DIR"), "/embedded.rs"));

fn table() -> &'static HashMap<&'static str, &'static [u8]> {
    static T: OnceLock<HashMap<&'static str, &'static [u8]>> = OnceLock::new();
    T.get_or_init(|| FILES.iter().copied().collect())
}

fn content_type(name: &str) -> &'static str {
    match name.rsplit('.').next().unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

pub async fn serve(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    let t = table();
    let (name, body) = match t.get_key_value(path) {
        Some((n, b)) => (*n, *b),
        // ハッシュルーターなので未知のパスは index.html（ただし存在しないアセットは 404）
        None if path.starts_with("assets/") => return StatusCode::NOT_FOUND.into_response(),
        None => match t.get_key_value("index.html") {
            Some((n, b)) => (*n, *b),
            None => return StatusCode::NOT_FOUND.into_response(),
        },
    };
    let cache = if name.starts_with("assets/") { "public, max-age=31536000, immutable" } else { "no-cache" };
    ([(header::CONTENT_TYPE, content_type(name)), (header::CACHE_CONTROL, cache)], body).into_response()
}


mod account;
mod apps;
mod csv_io;
mod files;
mod org;
mod records;
mod views;

use axum::{
    routing::{get, post, put},
    Router,
};

use crate::{error::AppError, AppState};

/// password_auth = false（ログインなしモード）のときは、登録・ログイン・パスワード再設定の API 自体を公開しない
pub fn router(password_auth: bool) -> Router<AppState> {
    let mut r = Router::new().route("/health", get(|| async { "ok" }));
    if password_auth {
        r = r
            .route("/auth/signup", post(account::signup))
            .route("/auth/login", post(account::login))
            .route("/auth/forgot", post(account::forgot_password))
            .route("/auth/reset", post(account::reset_password));
    }
    r
        // 認証・アカウント
        .route("/auth/logout", post(account::logout))
        .route("/config", get(account::public_config))
        .route("/me", get(account::me).patch(account::update_me))
        .route("/tenants", post(account::create_tenant))
        .route("/invites/{token}", get(account::invite_info))
        .route("/invites/{token}/accept", post(account::accept_invite))
        // テナント（組織）
        .route("/t/{tid}", get(org::tenant_info).patch(org::update_tenant))
        .route("/t/{tid}/members", get(org::list_members))
        .route("/t/{tid}/members/{uid}", axum::routing::patch(org::update_member).delete(org::remove_member))
        .route("/t/{tid}/groups", get(org::list_groups).post(org::create_group))
        .route("/t/{tid}/groups/{gid}", put(org::update_group).delete(org::delete_group))
        .route("/t/{tid}/invites", get(org::list_invites).post(org::create_invite))
        .route("/t/{tid}/invites/{token}", axum::routing::delete(org::delete_invite))
        .route("/t/{tid}/tokens", get(org::list_tokens).post(org::create_token))
        .route("/t/{tid}/tokens/{id}", axum::routing::delete(org::delete_token))
        .route("/t/{tid}/audit-logs", get(org::audit_logs))
        .route("/t/{tid}/notifications", get(org::list_notifications))
        .route("/t/{tid}/notifications/read", post(org::read_notifications))
        .route("/t/{tid}/stats", get(org::stats))
        .route("/t/{tid}/notification-settings", get(org::get_notification_prefs).put(org::put_notification_prefs))
        // アプリ
        .route("/t/{tid}/apps", get(apps::list).post(apps::create))
        .route("/t/{tid}/apps/{aid}", get(apps::get_one).put(apps::update).delete(apps::delete))
        .route("/t/{tid}/apps/{aid}/duplicate", post(apps::duplicate))
        .route("/t/{tid}/apps/{aid}/webhook-deliveries", get(apps::webhook_deliveries))
        .route("/t/{tid}/apps/{aid}/webhooks/{wid}/test", post(apps::webhook_test))
        // ビュー
        .route("/t/{tid}/apps/{aid}/views", get(views::list).post(views::create))
        .route("/t/{tid}/apps/{aid}/views/{vid}", put(views::update).delete(views::delete))
        // レコード
        .route("/t/{tid}/apps/{aid}/records", get(records::list).post(records::create))
        .route("/t/{tid}/apps/{aid}/records/bulk-update", post(records::bulk_update))
        .route("/t/{tid}/apps/{aid}/records/bulk-delete", post(records::bulk_delete))
        .route("/t/{tid}/apps/{aid}/records/{rid}", get(records::get_one).put(records::update).delete(records::delete))
        .route("/t/{tid}/apps/{aid}/records/{rid}/actions", post(records::run_action))
        .route("/t/{tid}/apps/{aid}/records/{rid}/comments", get(records::list_comments).post(records::add_comment))
        .route("/t/{tid}/apps/{aid}/records/{rid}/history", get(records::history))
        .route("/t/{tid}/apps/{aid}/aggregate", get(records::aggregate))
        .route("/t/{tid}/apps/{aid}/export.csv", get(csv_io::export))
        .route("/t/{tid}/apps/{aid}/import", post(csv_io::import))
        // ファイル
        .route("/t/{tid}/apps/{aid}/files", post(files::upload))
        .route("/t/{tid}/files/{fid}", get(files::download))
        .fallback(|| async { AppError::NotFound })
}

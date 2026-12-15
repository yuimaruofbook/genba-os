pub mod account;
pub mod apps;
mod csv_io;
mod files;
pub mod org;
pub mod records;
pub mod views;

use axum::{
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post, put},
    Router,
};

use crate::{error::AppError, AppState};

/// GET /api/ready — 制御DBへの SELECT 1 とデータディレクトリの書き込み可否を確認する（起動/監視用）
async fn ready(State(st): State<AppState>) -> Response {
    if let Err(e) = st.store.control.read(|c| Ok(c.query_row("SELECT 1", [], |r| r.get::<_, i64>(0))?)).await {
        return (StatusCode::SERVICE_UNAVAILABLE, format!("not ready: control db unavailable: {e:?}")).into_response();
    }
    let tmp = st.config.data_dir.join(format!(".ready-{}", crate::util::new_id()));
    if let Err(e) = tokio::fs::write(&tmp, b"ok").await {
        return (StatusCode::SERVICE_UNAVAILABLE, format!("not ready: data dir not writable: {e}")).into_response();
    }
    let _ = tokio::fs::remove_file(&tmp).await;
    (StatusCode::OK, "ready").into_response()
}

/// password_auth = false（ログインなしモード）のときは、登録・ログイン・パスワード再設定の API 自体を公開しない
pub fn router(password_auth: bool) -> Router<AppState> {
    let mut r = Router::new().route("/health", get(|| async { "ok" })).route("/ready", get(ready));
    if password_auth {
        r = r
            .route("/auth/setup", post(account::setup))
            .route("/auth/signup", post(account::signup))
            .route("/auth/login", post(account::login))
            .route("/auth/forgot", post(account::forgot_password))
            .route("/auth/reset", post(account::reset_password))
            .route("/auth/verify", get(account::verify_email).post(account::verify_email))
            .route("/auth/oidc/start", get(account::oidc_start))
            .route("/auth/oidc/callback", get(account::oidc_callback))
            .route("/auth/oidc/totp", post(account::oidc_totp));
    }
    r
        // 認証・アカウント
        .route("/auth/logout", post(account::logout))
        .route("/config", get(account::public_config))
        .route("/me", get(account::me).patch(account::update_me).delete(account::delete_me))
        .route("/me/totp/setup", post(account::totp_setup))
        .route("/me/totp/enable", post(account::totp_enable))
        .route("/me/totp/disable", post(account::totp_disable))
        .route("/me/sessions", get(account::list_sessions))
        .route("/me/sessions/revoke-others", post(account::revoke_other_sessions))
        .route("/me/sessions/{id}", axum::routing::delete(account::delete_session))
        .route("/tenants", post(account::create_tenant))
        .route("/invites/{token}", get(account::invite_info))
        .route("/invites/{token}/accept", post(account::accept_invite))
        // テナント（組織）
        .route("/t/{tid}", get(org::tenant_info).patch(org::update_tenant).delete(org::delete_tenant))
        .route("/t/{tid}/members", get(org::list_members))
        .route("/t/{tid}/members/{uid}", axum::routing::patch(org::update_member).delete(org::remove_member))
        .route("/t/{tid}/groups", get(org::list_groups).post(org::create_group))
        .route("/t/{tid}/groups/{gid}", put(org::update_group).delete(org::delete_group))
        .route("/t/{tid}/invites", get(org::list_invites).post(org::create_invite))
        .route("/t/{tid}/invites/{token}", axum::routing::delete(org::delete_invite))
        .route("/t/{tid}/tokens", get(org::list_tokens).post(org::create_token))
        .route("/t/{tid}/tokens/{id}", axum::routing::delete(org::delete_token))
        .route("/t/{tid}/audit-logs", get(org::audit_logs))
        .route("/t/{tid}/audit-logs.csv", get(org::audit_logs_csv))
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
        // 自動化（ワークフロー）
        .route("/t/{tid}/automations", get(crate::automation::list).post(crate::automation::create))
        .route("/t/{tid}/automations/{id}", get(crate::automation::get_one).put(crate::automation::update).delete(crate::automation::delete))
        .route("/t/{tid}/automations/{id}/run", post(crate::automation::run_now))
        .route("/t/{tid}/automation-runs", get(crate::automation::runs))
        .route("/t/{tid}/automation-runs/{run_id}", get(crate::automation::run_detail))
        .route("/t/{tid}/automation-runs/{run_id}/rerun", post(crate::automation::rerun))
        .route("/t/{tid}/secrets", get(crate::automation::secrets_list))
        .route("/t/{tid}/secrets/{name}", put(crate::automation::secrets_put).delete(crate::automation::secrets_delete))
        .route("/t/{tid}/apps/{aid}/manual-automations", get(crate::automation::manual_for_app))
        .route("/hooks/{token}", post(crate::automation::receive_hook))
        // 外部連携（コネクション: API コネクタ・外部 MCP サーバー）
        .route("/t/{tid}/integrations/catalog", get(crate::integrations::catalog_api))
        .route("/t/{tid}/connections", get(crate::integrations::list).post(crate::integrations::create))
        .route("/t/{tid}/connections/{id}", get(crate::integrations::get_one).put(crate::integrations::update).delete(crate::integrations::delete))
        .route("/t/{tid}/connections/{id}/test", post(crate::integrations::test))
        .route("/t/{tid}/connections/{id}/call", post(crate::integrations::call))
        // MCP・API 仕様・管理
        .route("/mcp", post(crate::mcp::handle).get(crate::mcp::get_stream))
        .route("/openapi.json", get(crate::openapi::openapi))
        .route("/llms.txt", get(crate::openapi::llms_txt))
        .route("/t/{tid}/admin/overview", get(crate::admin::overview))
        .route("/t/{tid}/admin/backup", post(crate::admin::create_backup))
        .route("/t/{tid}/admin/backups", get(crate::admin::list_backups))
        .route("/t/{tid}/admin/backups/{name}", get(crate::admin::download_backup))
        // AI
        .route("/t/{tid}/ai/settings", get(crate::ai::get_settings).put(crate::ai::put_settings))
        .route("/t/{tid}/ai/test", post(crate::ai::test))
        .route("/t/{tid}/ai/generate-app", post(crate::ai::generate_app))
        .route("/t/{tid}/ai/chat", post(crate::ai::chat))
        .route("/t/{tid}/ai/logs", get(crate::ai::logs))
        .route("/t/{tid}/apps/{aid}/ai/query", post(crate::ai::nl_query))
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
        .route("/t/{tid}/apps/{aid}/records/{rid}/history/{hid}/revert", post(records::revert))
        .route("/t/{tid}/apps/{aid}/aggregate", get(records::aggregate))
        .route("/t/{tid}/apps/{aid}/export.csv", get(csv_io::export))
        .route("/t/{tid}/apps/{aid}/import", post(csv_io::import))
        // ファイル
        .route("/t/{tid}/apps/{aid}/files", post(files::upload))
        .route("/t/{tid}/files/{fid}", get(files::download))
        .fallback(|| async { AppError::NotFound })
}

//! 外部連携（コネクション）。
//!
//! 組織ごとに外部サービスへの接続（認証情報込み）を一度だけ登録し、自動化のステップ・AI アシスタント・
//! MCP（現場OS を使う AI エージェント）から同じ接続を使えるようにする。n8n の Credentials + ノード、
//! Zapier のアプリ連携に相当する。
//!
//! * **API コネクタ**: Chatwork / LINE / Slack / Teams / Google Chat / Discord / Backlog / kintone / Notion /
//!   GitHub / Google スプレッドシート（GAS）/ 郵便番号 / 祝日 / インボイス登録番号 / 汎用 REST API
//! * **MCP コネクタ**: 現場OS が MCP クライアントになり、外部の MCP サーバーのツールを呼ぶ。
//!   Streamable HTTP（リモート）と stdio（この PC でコマンドを起動。kintone・freee・Backlog などの公式サーバー）に対応
//!
//! 安全のための決まり:
//! * 認証情報はテナントDBの `connections.secrets` にだけ保存し、API・画面・実行履歴には出さない（応答・エラー中も伏せ字）
//! * 登録・変更・削除・試し実行は組織の管理者のみ。AI エージェント（MCP / アシスタント）からは「AI からの利用を許可」したものだけ
//! * 送信先は Webhook と同じ SSRF 対策（名前解決した IP を検査して固定、リダイレクトを追わない）
//! * stdio はサーバー上でコマンドを起動するため、ログインなしモード（この PC 専用）か `GENBA_MCP_ALLOW_STDIO=true` のときだけ

use std::{
    collections::HashMap,
    process::Stdio,
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

use axum::{
    extract::{Path, State},
    Json,
};
use chrono::{Datelike, Local, NaiveDate, TimeZone};
use rusqlite::{params, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

use crate::{
    auth::TenantCtx,
    automation::render,
    db::{audit, Db},
    error::{bad, AppError, AppResult},
    model::value_text,
    util::{now, sha256_hex},
    AppState,
};

const MCP_PROTOCOL: &str = "2025-06-18";
const MAX_TEXT: usize = 100_000;

// ============================================================ カタログ

/// 項目の定義（画面の入力欄）
fn f(key: &str, label: &str, secret: bool, required: bool, kind: &str, placeholder: &str, help: &str) -> Value {
    json!({"key": key, "label": label, "secret": secret, "required": required, "kind": kind, "placeholder": placeholder, "help": help})
}

/// 操作のパラメーター
fn p(key: &str, label: &str, required: bool, kind: &str, placeholder: &str) -> Value {
    json!({"key": key, "label": label, "required": required, "type": kind, "placeholder": placeholder})
}

fn p_default(key: &str, label: &str, kind: &str, default: &str, placeholder: &str) -> Value {
    json!({"key": key, "label": label, "required": false, "type": kind, "default": default, "placeholder": placeholder})
}

fn p_select(key: &str, label: &str, options: &[&str], default: &str) -> Value {
    json!({"key": key, "label": label, "required": true, "type": "select", "options": options, "default": default})
}

const WEBHOOK_URL_HELP: &str = "URL そのものが鍵になるため、伏せ字で保存します";

fn build_catalog() -> Value {
    let webhook_field = |placeholder: &str| f("webhook_url", "Webhook URL", true, true, "url", placeholder, WEBHOOK_URL_HELP);
    let send_text = |body: Value| {
        json!({"id": "send_text", "label": "メッセージを送る", "method": "POST", "path": "", "body_type": "json", "body": body,
               "params": [p("text", "本文", true, "textarea", "【{{app.name}}】{{record.件名}} が登録されました")]})
    };
    let test_text = json!({"text": "現場OS からの接続テストです", "title": "現場OS", "content": "現場OS からの接続テストです"});
    json!([
        // ------------------------------------------------ チャット・通知
        {
            "id": "chatwork", "name": "Chatwork", "category": "chat", "kind": "api", "icon": "message",
            "desc": "国内利用の多いビジネスチャット。ルームへの投稿・タスク作成",
            "pricing": "フリープランでも API トークンを発行して利用可", "docs": "https://developer.chatwork.com/",
            "fields": [f("token", "API トークン", true, true, "text", "", "Chatwork の右上メニュー →「サービス連携」→「API トークン」")],
            "base_url": "https://api.chatwork.com/v2", "headers": {"X-ChatWorkToken": "{{secret.token}}"},
            "test": {"action": "me"},
            "actions": [
                {"id": "send_message", "label": "ルームに投稿", "method": "POST", "path": "/rooms/{{params.room_id}}/messages", "body_type": "form",
                 "body": {"body": "{{params.body}}", "self_unread": "0"},
                 "params": [p("room_id", "ルーム ID", true, "text", "ルーム URL の #!rid の後ろの数字"), p("body", "本文", true, "textarea", "[info][title]{{app.name}}[/title]{{record.件名}}[/info]")]},
                {"id": "create_task", "label": "タスクを作成", "method": "POST", "path": "/rooms/{{params.room_id}}/tasks", "body_type": "form",
                 "body": {"body": "{{params.body}}", "to_ids": "{{params.to_ids}}", "limit": "{{params.limit}}", "limit_type": "date"},
                 "params": [p("room_id", "ルーム ID", true, "text", ""), p("body", "タスク内容", true, "textarea", ""),
                            p("to_ids", "担当者のアカウント ID（カンマ区切り）", true, "text", "1234567,2345678"), p("limit", "期限", false, "date_unix", "{{record.期限}}")]},
                {"id": "list_rooms", "label": "ルーム一覧", "method": "GET", "path": "/rooms", "readonly": true, "params": []},
                {"id": "me", "label": "自分の情報（接続確認）", "method": "GET", "path": "/me", "readonly": true, "params": []}
            ]
        },
        {
            "id": "line", "name": "LINE 公式アカウント", "category": "chat", "kind": "api", "icon": "message",
            "desc": "Messaging API で友だち・グループにプッシュ送信（LINE Notify の後継）",
            "pricing": "コミュニケーションプランは月200通まで無料", "docs": "https://developers.line.biz/ja/docs/messaging-api/",
            "fields": [f("token", "チャネルアクセストークン（長期）", true, true, "text", "", "LINE Developers →チャネル →「Messaging API設定」の一番下")],
            "base_url": "https://api.line.me/v2/bot", "headers": {"Authorization": "Bearer {{secret.token}}"},
            "test": {"action": "bot_info"},
            "actions": [
                {"id": "push_text", "label": "メッセージを送る（プッシュ）", "method": "POST", "path": "/message/push", "body_type": "json",
                 "body": {"to": "{{params.to}}", "messages": [{"type": "text", "text": "{{params.text}}"}]},
                 "params": [p("to", "送信先（ユーザー ID / グループ ID）", true, "text", "U から始まる ID"), p("text", "本文", true, "textarea", "")]},
                {"id": "broadcast_text", "label": "友だち全員に送る（通数に注意）", "method": "POST", "path": "/message/broadcast", "body_type": "json",
                 "body": {"messages": [{"type": "text", "text": "{{params.text}}"}]}, "params": [p("text", "本文", true, "textarea", "")]},
                {"id": "quota", "label": "今月の送信数", "method": "GET", "path": "/message/quota/consumption", "readonly": true, "params": []},
                {"id": "bot_info", "label": "アカウント情報（接続確認）", "method": "GET", "path": "/info", "readonly": true, "params": []}
            ]
        },
        {
            "id": "slack_webhook", "name": "Slack（Incoming Webhook）", "category": "chat", "kind": "api", "icon": "send",
            "desc": "チャンネルにメッセージを投稿する一番簡単な方法",
            "pricing": "フリープランで利用可", "docs": "https://api.slack.com/messaging/webhooks",
            "fields": [webhook_field("https://hooks.slack.com/services/…")],
            "base_url": "{{secret.webhook_url}}", "test": {"action": "send_text", "params": test_text},
            "actions": [send_text(json!({"text": "{{params.text}}"}))]
        },
        {
            "id": "slack_bot", "name": "Slack（Bot）", "category": "chat", "kind": "api", "icon": "send",
            "desc": "Bot トークンで任意のチャンネルに投稿（チャンネルを選んで送り分けたいとき）",
            "pricing": "フリープランで利用可", "docs": "https://api.slack.com/methods/chat.postMessage",
            "fields": [f("token", "Bot User OAuth Token", true, true, "text", "xoxb-…", "Slack アプリの「OAuth & Permissions」。chat:write 権限が必要")],
            "base_url": "https://slack.com/api", "headers": {"Authorization": "Bearer {{secret.token}}"}, "ok_field": "ok",
            "test": {"action": "auth_test"},
            "actions": [
                {"id": "post_message", "label": "チャンネルに投稿", "method": "POST", "path": "/chat.postMessage", "body_type": "json",
                 "body": {"channel": "{{params.channel}}", "text": "{{params.text}}"},
                 "params": [p("channel", "チャンネル ID", true, "text", "C0123456789"), p("text", "本文", true, "textarea", "")]},
                {"id": "auth_test", "label": "接続確認", "method": "POST", "path": "/auth.test", "readonly": true, "params": []}
            ]
        },
        {
            "id": "teams", "name": "Microsoft Teams（ワークフロー）", "category": "chat", "kind": "api", "icon": "send",
            "desc": "Teams の「ワークフロー」で作った Webhook にカードを投稿（旧 Office 365 コネクタの後継）",
            "pricing": "Microsoft 365 の Teams で追加費用なし", "docs": "https://support.microsoft.com/ja-jp/office/teams-でワークフローを使用して-webhook-要求を受信したときにチャネルに投稿する",
            "fields": [webhook_field("https://….logic.azure.com/workflows/… または https://….powerplatform.com/…")],
            "base_url": "{{secret.webhook_url}}", "test": {"action": "send_card", "params": test_text},
            "actions": [
                {"id": "send_card", "label": "カードを投稿", "method": "POST", "path": "", "body_type": "json",
                 "body": {"type": "message", "attachments": [{"contentType": "application/vnd.microsoft.card.adaptive", "content": {
                     "$schema": "http://adaptivecards.io/schemas/adaptive-card.json", "type": "AdaptiveCard", "version": "1.4",
                     "body": [{"type": "TextBlock", "text": "{{params.title}}", "weight": "Bolder", "size": "Medium", "wrap": true},
                              {"type": "TextBlock", "text": "{{params.text}}", "wrap": true}]}}]},
                 "params": [p_default("title", "見出し", "text", "現場OS", "{{app.name}}"), p("text", "本文", true, "textarea", "")]}
            ]
        },
        {
            "id": "google_chat", "name": "Google Chat", "category": "chat", "kind": "api", "icon": "send",
            "desc": "スペースの Webhook にメッセージを投稿",
            "pricing": "Google Workspace で追加費用なし", "docs": "https://developers.google.com/workspace/chat/quickstart/webhooks?hl=ja",
            "fields": [webhook_field("https://chat.googleapis.com/v1/spaces/…")],
            "base_url": "{{secret.webhook_url}}", "test": {"action": "send_text", "params": test_text},
            "actions": [send_text(json!({"text": "{{params.text}}"}))]
        },
        {
            "id": "discord", "name": "Discord", "category": "chat", "kind": "api", "icon": "send",
            "desc": "チャンネルの Webhook にメッセージを投稿",
            "pricing": "無料", "docs": "https://support.discord.com/hc/ja/articles/228383668",
            "fields": [webhook_field("https://discord.com/api/webhooks/…")],
            "base_url": "{{secret.webhook_url}}", "test": {"action": "send_text", "params": test_text},
            "actions": [send_text(json!({"content": "{{params.text}}"}))]
        },
        // ------------------------------------------------ 業務・会計
        {
            "id": "kintone", "name": "kintone", "category": "biz", "kind": "api", "icon": "grid",
            "desc": "kintone アプリへのレコード登録・更新・取得（現場OS との並行運用・移行に）",
            "pricing": "有料サービス（開発者ライセンスは無料）", "docs": "https://cybozu.dev/ja/kintone/docs/rest-api/",
            "fields": [f("host", "ドメイン", false, true, "host", "example.cybozu.com", ""),
                       f("api_token", "API トークン", true, true, "text", "", "アプリの設定 →「API トークン」。複数アプリはカンマ区切り")],
            "base_url": "https://{{config.host}}/k/v1", "headers": {"X-Cybozu-API-Token": "{{secret.api_token}}"},
            "actions": [
                {"id": "add_record", "label": "レコードを登録", "method": "POST", "path": "/record.json", "body_type": "json", "pre": "kintone_record",
                 "body": {"app": "{{params.app}}", "record": "{{params.record}}"},
                 "params": [p("app", "アプリ ID", true, "text", "123"), p("record", "値（{\"フィールドコード\": 値}）", true, "json", "{\"件名\": \"{{record.件名}}\"}")]},
                {"id": "update_record", "label": "レコードを更新", "method": "PUT", "path": "/record.json", "body_type": "json", "pre": "kintone_record",
                 "body": {"app": "{{params.app}}", "id": "{{params.id}}", "record": "{{params.record}}"},
                 "params": [p("app", "アプリ ID", true, "text", ""), p("id", "レコード番号", true, "text", ""), p("record", "値（{\"フィールドコード\": 値}）", true, "json", "")]},
                {"id": "get_records", "label": "レコードを検索", "method": "GET", "path": "/records.json", "readonly": true,
                 "query": {"app": "{{params.app}}", "query": "{{params.query}}", "totalCount": "true"},
                 "params": [p("app", "アプリ ID", true, "text", ""), p("query", "クエリ", false, "text", "ステータス in (\"未対応\") limit 100")]}
            ]
        },
        {
            "id": "invoice", "name": "インボイス登録番号の確認（国税庁）", "category": "public", "kind": "api", "icon": "search",
            "desc": "適格請求書発行事業者の登録番号から、名称・所在地・登録日を照会。取引先マスタの確認に",
            "pricing": "無料（国税庁にアプリケーション ID を申請）", "docs": "https://www.invoice-kohyo.nta.go.jp/web-api/index.html",
            "fields": [f("app_id", "アプリケーション ID", true, true, "text", "", "国税庁「適格請求書発行事業者公表システム Web-API」で発行")],
            "base_url": "https://web-api.invoice-kohyo.nta.go.jp/1",
            "actions": [
                {"id": "lookup", "label": "登録番号を照会", "method": "GET", "path": "/num", "readonly": true, "pre": "invoice_number", "post": "invoice",
                 "query": {"id": "{{secret.app_id}}", "number": "{{params.number}}", "type": "21", "history": "0"},
                 "params": [p("number", "登録番号", true, "text", "T1234567890123")]}
            ]
        },
        {
            "id": "freee_mcp", "name": "freee（会計・人事労務・請求書）", "category": "biz", "kind": "mcp", "transport": "stdio", "icon": "building",
            "desc": "freee 公式 MCP サーバー。取引・請求書・従業員などの freee API を操作",
            "pricing": "MCP サーバーは無料（freee の契約プランの範囲で利用）", "docs": "https://www.npmjs.com/package/freee-mcp",
            "setup": "このPCのターミナルで一度だけ `npx freee-mcp configure` を実行し、freee のアプリ登録・ログイン・事業所選択を済ませてください（認証情報はこのPCに保存されます）。",
            "fields": [],
            "command": "npx", "args": ["-y", "freee-mcp"], "env": {}
        },
        {
            "id": "kintone_mcp", "name": "kintone（MCP）", "category": "biz", "kind": "mcp", "transport": "stdio", "icon": "grid",
            "desc": "サイボウズ公式 MCP サーバー。アプリ一覧・フィールド・レコードを AI から自由に扱う",
            "pricing": "MCP サーバーは無料", "docs": "https://github.com/kintone/mcp-server",
            "fields": [f("host", "ドメイン", false, true, "host", "example.cybozu.com", ""),
                       f("api_token", "API トークン", true, false, "text", "", "API トークンか、ユーザー名・パスワードのどちらか"),
                       f("username", "ログイン名", false, false, "text", "", ""),
                       f("password", "パスワード", true, false, "text", "", "")],
            "command": "npx", "args": ["-y", "@kintone/mcp-server"],
            "env": {"KINTONE_BASE_URL": "https://{{config.host}}", "KINTONE_API_TOKEN": "{{secret.api_token}}",
                    "KINTONE_USERNAME": "{{config.username}}", "KINTONE_PASSWORD": "{{secret.password}}"}
        },
        // ------------------------------------------------ プロジェクト・開発
        {
            "id": "backlog", "name": "Backlog", "category": "project", "kind": "api", "icon": "kanban",
            "desc": "ヌーラボの Backlog。課題の登録・コメント追加（不具合・依頼の起票を自動化）",
            "pricing": "フリープランあり", "docs": "https://developer.nulab.com/ja/docs/backlog/",
            "fields": [f("host", "スペースのホスト名", false, true, "host", "example.backlog.com / example.backlog.jp", ""),
                       f("api_key", "API キー", true, true, "text", "", "個人設定 →「API」で発行")],
            "base_url": "https://{{config.host}}/api/v2", "query": {"apiKey": "{{secret.api_key}}"},
            "test": {"action": "space"},
            "actions": [
                {"id": "add_issue", "label": "課題を追加", "method": "POST", "path": "/issues", "body_type": "form",
                 "body": {"projectId": "{{params.projectId}}", "summary": "{{params.summary}}", "issueTypeId": "{{params.issueTypeId}}",
                          "priorityId": "{{params.priorityId}}", "description": "{{params.description}}", "dueDate": "{{params.dueDate}}", "assigneeId": "{{params.assigneeId}}"},
                 "params": [p("projectId", "プロジェクト ID（数字）", true, "text", ""), p("issueTypeId", "種別 ID（数字）", true, "text", "「種別一覧」で確認"),
                            p("summary", "件名", true, "text", ""), p("description", "詳細", false, "textarea", ""),
                            p_select("priorityId", "優先度", &["2:高", "3:中", "4:低"], "3:中"), p("dueDate", "期限日", false, "date", "{{record.期限}}"), p("assigneeId", "担当者 ID", false, "text", "")]},
                {"id": "add_comment", "label": "課題にコメント", "method": "POST", "path": "/issues/{{params.issue}}/comments", "body_type": "form",
                 "body": {"content": "{{params.content}}"},
                 "params": [p("issue", "課題キー", true, "text", "PROJ-123"), p("content", "コメント", true, "textarea", "")]},
                {"id": "list_projects", "label": "プロジェクト一覧", "method": "GET", "path": "/projects", "readonly": true, "params": []},
                {"id": "issue_types", "label": "種別一覧", "method": "GET", "path": "/projects/{{params.project}}/issueTypes", "readonly": true,
                 "params": [p("project", "プロジェクトキー", true, "text", "PROJ")]},
                {"id": "space", "label": "スペース情報（接続確認）", "method": "GET", "path": "/space", "readonly": true, "params": []}
            ]
        },
        {
            "id": "backlog_mcp", "name": "Backlog（MCP）", "category": "project", "kind": "mcp", "transport": "stdio", "icon": "kanban",
            "desc": "ヌーラボ公式 MCP サーバー。課題・Wiki・Git などを AI から操作",
            "pricing": "MCP サーバーは無料", "docs": "https://github.com/nulab/backlog-mcp-server",
            "fields": [f("host", "スペースのホスト名", false, true, "host", "example.backlog.com", ""), f("api_key", "API キー", true, true, "text", "", "")],
            "command": "npx", "args": ["-y", "backlog-mcp-server"], "env": {"BACKLOG_DOMAIN": "{{config.host}}", "BACKLOG_API_KEY": "{{secret.api_key}}"}
        },
        {
            "id": "github", "name": "GitHub", "category": "project", "kind": "api", "icon": "list",
            "desc": "Issue の作成（社内システムの不具合報告・改善要望を開発チームへ）",
            "pricing": "無料", "docs": "https://docs.github.com/ja/rest/issues/issues",
            "fields": [f("token", "Personal access token", true, true, "text", "github_pat_…", "Fine-grained トークン（Issues: Read and write）")],
            "base_url": "https://api.github.com",
            "headers": {"Authorization": "Bearer {{secret.token}}", "Accept": "application/vnd.github+json", "X-GitHub-Api-Version": "2022-11-28"},
            "test": {"action": "me"},
            "actions": [
                {"id": "create_issue", "label": "Issue を作成", "method": "POST", "path": "/repos/{{params.owner}}/{{params.repo}}/issues", "body_type": "json",
                 "body": {"title": "{{params.title}}", "body": "{{params.body}}"},
                 "params": [p("owner", "オーナー", true, "text", "my-org"), p("repo", "リポジトリ", true, "text", "my-repo"), p("title", "タイトル", true, "text", ""), p("body", "本文", false, "textarea", "")]},
                {"id": "me", "label": "ユーザー情報（接続確認）", "method": "GET", "path": "/user", "readonly": true, "params": []}
            ]
        },
        {
            "id": "github_mcp", "name": "GitHub（MCP）", "category": "project", "kind": "mcp", "transport": "http", "icon": "list",
            "desc": "GitHub 公式のリモート MCP サーバー。リポジトリ・Issue・PR を AI から操作",
            "pricing": "無料", "docs": "https://github.com/github/github-mcp-server",
            "fields": [f("token", "Personal access token", true, true, "text", "github_pat_…", "")],
            "url": "https://api.githubcopilot.com/mcp/", "headers": {"Authorization": "Bearer {{secret.token}}"}
        },
        // ------------------------------------------------ チャット（MCP）
        {
            "id": "chatwork_mcp", "name": "Chatwork（MCP）", "category": "chat", "kind": "mcp", "transport": "stdio", "icon": "message",
            "desc": "Chatwork 公式 MCP サーバー。ルーム・メッセージ・タスクを AI から操作",
            "pricing": "MCP サーバーは無料", "docs": "https://github.com/chatwork/chatwork-mcp-server",
            "fields": [f("token", "API トークン", true, true, "text", "", "")],
            "command": "npx", "args": ["-y", "@chatwork/mcp-server"], "env": {"CHATWORK_API_TOKEN": "{{secret.token}}"}
        },
        {
            "id": "line_mcp", "name": "LINE 公式アカウント（MCP）", "category": "chat", "kind": "mcp", "transport": "stdio", "icon": "message",
            "desc": "LINE 公式 MCP サーバー。メッセージ送信・プロフィール取得など",
            "pricing": "MCP サーバーは無料（送信数は LINE のプランに従う）", "docs": "https://github.com/line/line-bot-mcp-server",
            "fields": [f("token", "チャネルアクセストークン", true, true, "text", "", ""), f("user_id", "既定の送信先ユーザー ID", false, false, "text", "U…", "")],
            "command": "npx", "args": ["-y", "@line/line-bot-mcp-server"],
            "env": {"CHANNEL_ACCESS_TOKEN": "{{secret.token}}", "DESTINATION_USER_ID": "{{config.user_id}}", "NPM_CONFIG_IGNORE_SCRIPTS": "true"}
        },
        // ------------------------------------------------ ドキュメント・表計算
        {
            "id": "gas_sheet", "name": "Google スプレッドシート（GAS）", "category": "docs", "kind": "api", "icon": "grid",
            "desc": "Apps Script のウェブアプリ経由でシートに行を追加（OAuth 設定なしで使える）",
            "pricing": "無料（Google アカウントのみ）", "docs": "https://developers.google.com/apps-script/guides/web?hl=ja",
            "setup": "スプレッドシート →「拡張機能」→「Apps Script」に次を貼り付け、「デプロイ」→「ウェブアプリ」（アクセス: 全員）で発行した URL を登録します。\n\nfunction doPost(e) {\n  const d = JSON.parse(e.postData.contents);\n  const sh = SpreadsheetApp.getActive().getSheetByName(d.sheet || 'シート1');\n  sh.appendRow(d.row);\n  return ContentService.createTextOutput(JSON.stringify({ ok: true })).setMimeType(ContentService.MimeType.JSON);\n}",
            "fields": [f("webhook_url", "ウェブアプリの URL", true, true, "url", "https://script.google.com/macros/s/…/exec", WEBHOOK_URL_HELP)],
            "base_url": "{{secret.webhook_url}}",
            "actions": [
                {"id": "append_row", "label": "行を追加", "method": "POST", "path": "", "body_type": "json", "accept_redirect": true,
                 "body": {"sheet": "{{params.sheet}}", "row": "{{params.row}}"},
                 "params": [p_default("sheet", "シート名", "text", "シート1", ""), p("row", "追加する行（配列）", true, "json", "[\"{{today}}\", \"{{record.件名}}\", \"{{record.金額}}\"]")]}
            ]
        },
        {
            "id": "notion", "name": "Notion", "category": "docs", "kind": "api", "icon": "card",
            "desc": "データベースにページを追加（議事録・ナレッジの自動登録）",
            "pricing": "フリープランで利用可", "docs": "https://developers.notion.com/",
            "fields": [f("token", "インテグレーションシークレット", true, true, "text", "ntn_…", "Notion の「インテグレーション」で作成し、対象のデータベースに接続を追加")],
            "base_url": "https://api.notion.com/v1", "headers": {"Authorization": "Bearer {{secret.token}}", "Notion-Version": "2022-06-28"},
            "test": {"action": "me"},
            "actions": [
                {"id": "create_page", "label": "データベースにページを追加", "method": "POST", "path": "/pages", "body_type": "json", "pre": "notion_page",
                 "body": {"parent": {"database_id": "{{params.database_id}}"}, "properties": "{{params.properties}}"},
                 "params": [p("database_id", "データベース ID", true, "text", "URL の 32 桁の英数字"), p_default("title_property", "タイトル列の名前", "text", "名前", ""),
                            p("title", "タイトル", true, "text", "{{record.件名}}"), p("properties", "その他のプロパティ（Notion 形式・任意）", false, "json", "")]},
                {"id": "search", "label": "検索", "method": "POST", "path": "/search", "body_type": "json", "readonly": true,
                 "body": {"query": "{{params.query}}"}, "params": [p("query", "キーワード", false, "text", "")]},
                {"id": "me", "label": "接続確認", "method": "GET", "path": "/users/me", "readonly": true, "params": []}
            ]
        },
        {
            "id": "notion_mcp", "name": "Notion（MCP）", "category": "docs", "kind": "mcp", "transport": "stdio", "icon": "card",
            "desc": "Notion 公式 MCP サーバー。ページ・データベースの検索・作成・更新",
            "pricing": "MCP サーバーは無料", "docs": "https://github.com/makenotion/notion-mcp-server",
            "fields": [f("token", "インテグレーションシークレット", true, true, "text", "ntn_…", "")],
            "command": "npx", "args": ["-y", "@notionhq/notion-mcp-server"], "env": {"NOTION_TOKEN": "{{secret.token}}"}
        },
        // ------------------------------------------------ 公的データ（無料・日本）
        {
            "id": "zipcode", "name": "郵便番号→住所", "category": "public", "kind": "api", "icon": "search",
            "desc": "郵便番号から都道府県・市区町村・町域を取得（zipcloud）。顧客・現場住所の自動入力に",
            "pricing": "無料・登録不要", "docs": "https://zipcloud.ibsnet.co.jp/doc/api",
            "fields": [], "base_url": "https://zipcloud.ibsnet.co.jp/api", "test": {"action": "lookup", "params": {"zipcode": "1000001"}},
            "actions": [
                {"id": "lookup", "label": "住所を調べる", "method": "GET", "path": "/search", "readonly": true, "pre": "zipcode", "post": "zipcode",
                 "query": {"zipcode": "{{params.zipcode}}"}, "params": [p("zipcode", "郵便番号", true, "text", "{{record.郵便番号}}")]}
            ]
        },
        {
            "id": "holidays", "name": "日本の祝日", "category": "public", "kind": "api", "icon": "calendar",
            "desc": "祝日かどうかを判定。「祝日は実行しない」定期実行や、営業日の計算に",
            "pricing": "無料・登録不要（内閣府の祝日データ）", "docs": "https://holidays-jp.github.io/",
            "fields": [], "base_url": "https://holidays-jp.github.io/api/v1", "test": {"action": "check", "params": {}},
            "actions": [
                {"id": "check", "label": "祝日か判定", "method": "GET", "path": "/date.json", "readonly": true, "post": "holiday",
                 "params": [p_default("date", "日付", "text", "{{today}}", "YYYY-MM-DD"),
                            p_select("weekend", "土日も休日として扱う", &["はい", "いいえ"], "はい"),
                            p_select("stop", "休日ならこの自動化を終了する", &["はい", "いいえ"], "いいえ")]}
            ]
        },
        // ------------------------------------------------ 汎用
        {
            "id": "rest", "name": "汎用 REST API", "category": "generic", "kind": "api", "icon": "link",
            "desc": "自社システム・基幹系・その他の SaaS。認証ヘッダーを一度登録すれば、URL と本文だけで呼び出せる",
            "pricing": "—", "docs": "",
            "fields": [f("base_url", "ベース URL", false, true, "url", "https://api.example.co.jp/v1", ""),
                       f("auth_header", "認証ヘッダー名", false, false, "text", "Authorization", "空なら認証ヘッダーを付けない"),
                       f("auth_value", "認証ヘッダーの値", true, false, "text", "Bearer xxxxx", "")],
            "base_url": "{{config.base_url}}", "auth_header_field": "auth_header", "auth_value_secret": "auth_value",
            "actions": [
                {"id": "request", "label": "リクエストを送る", "method": "{{params.method}}", "path": "{{params.path}}", "body_type": "json",
                 "body": "{{params.body}}", "query": "{{params.query}}", "raw_path": true,
                 "params": [p_select("method", "メソッド", &["GET", "POST", "PUT", "PATCH", "DELETE"], "POST"), p("path", "パス", false, "text", "/orders"),
                            p("query", "クエリ（JSON・任意）", false, "json", "{\"status\": \"open\"}"), p("body", "本文（JSON・任意）", false, "json", "{\"title\": \"{{record.件名}}\"}")]}
            ]
        },
        {
            "id": "mcp_http", "name": "MCP サーバー（URL 指定）", "category": "generic", "kind": "mcp", "transport": "http", "icon": "sparkles",
            "desc": "Streamable HTTP の MCP サーバーに接続（社内の MCP サーバー、別の現場OS など）",
            "pricing": "—", "docs": "https://modelcontextprotocol.io/",
            "fields": [f("url", "URL", false, true, "url", "https://example.com/mcp", ""),
                       f("authorization", "Authorization ヘッダー", true, false, "text", "Bearer xxxxx", "不要なら空欄")],
            "url": "{{config.url}}", "headers": {"Authorization": "{{secret.authorization}}"}
        },
        {
            "id": "mcp_stdio", "name": "MCP サーバー（コマンド起動）", "category": "generic", "kind": "mcp", "transport": "stdio", "icon": "sparkles",
            "desc": "npx / uvx / docker などで起動するローカルの MCP サーバー（Claude Desktop の設定と同じ形式）",
            "pricing": "—", "docs": "https://modelcontextprotocol.io/",
            "fields": [f("command", "コマンド", false, true, "text", "npx", ""),
                       f("args", "引数（1行に1つ）", false, false, "lines", "-y\n@example/mcp-server", ""),
                       f("env", "環境変数（1行に1つ KEY=値）", true, false, "lines", "API_KEY=xxxxx", "伏せ字で保存します")],
            "command": "{{config.command}}", "args": [], "args_field": "args", "env": {}, "env_field": "env"
        },
        {
            "id": "ms_learn_mcp", "name": "Microsoft Learn（MCP）", "category": "generic", "kind": "mcp", "transport": "http", "icon": "search",
            "desc": "Microsoft 公式ドキュメント検索（Microsoft 365・Azure の調べもの）。認証不要なので MCP 連携の動作確認にも",
            "pricing": "無料・登録不要", "docs": "https://learn.microsoft.com/ja-jp/training/support/mcp",
            "fields": [], "url": "https://learn.microsoft.com/api/mcp", "headers": {}
        }
    ])
}

const CATEGORIES: &[(&str, &str)] = &[
    ("chat", "チャット・通知"),
    ("biz", "業務・会計"),
    ("project", "プロジェクト・開発"),
    ("docs", "ドキュメント・表計算"),
    ("public", "公的データ（無料）"),
    ("generic", "汎用（自社システム・その他）"),
];

pub fn catalog() -> &'static Value {
    static C: OnceLock<Value> = OnceLock::new();
    C.get_or_init(build_catalog)
}

fn entry(id: &str) -> Option<&'static Value> {
    catalog().as_array()?.iter().find(|e| e["id"] == id)
}

// ============================================================ コネクション（保存）

#[derive(Clone, Debug)]
pub struct Conn {
    pub id: i64,
    pub name: String,
    pub connector: String,
    pub config: Map<String, Value>,
    pub secrets: Map<String, Value>,
    pub allow_agents: bool,
    pub tools: Value,
    pub last_test_at: Option<String>,
    pub last_test_ok: Option<bool>,
    pub last_error: Option<String>,
    pub created_by: String,
    pub created_at: String,
    pub updated_at: String,
}

const COLS: &str = "id, name, connector, config, secrets, allow_agents, tools, last_test_at, last_test_ok, last_error, created_by, created_at, updated_at";

fn map_conn(r: &rusqlite::Row) -> rusqlite::Result<Conn> {
    let obj = |s: String| serde_json::from_str::<Value>(&s).ok().and_then(|v| v.as_object().cloned()).unwrap_or_default();
    Ok(Conn {
        id: r.get(0)?,
        name: r.get(1)?,
        connector: r.get(2)?,
        config: obj(r.get(3)?),
        secrets: obj(r.get(4)?),
        allow_agents: r.get::<_, i64>(5)? != 0,
        tools: r.get::<_, Option<String>>(6)?.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(Value::Null),
        last_test_at: r.get(7)?,
        last_test_ok: r.get::<_, Option<i64>>(8)?.map(|v| v != 0),
        last_error: r.get(9)?,
        created_by: r.get(10)?,
        created_at: r.get(11)?,
        updated_at: r.get(12)?,
    })
}

impl Conn {
    fn kind(&self) -> &'static str {
        entry(&self.connector).and_then(|e| e["kind"].as_str()).unwrap_or("api")
    }

    /// 呼び出せる操作（API: カタログの操作 / MCP: 直近の tools/list）
    pub fn operations(&self) -> Vec<Value> {
        match self.kind() {
            "mcp" => self
                .tools
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .map(|t| {
                    json!({"id": t["name"], "label": t["title"].as_str().or(t["annotations"]["title"].as_str()).unwrap_or(t["name"].as_str().unwrap_or("")),
                           "desc": t["description"], "input_schema": t["inputSchema"], "readonly": t["annotations"]["readOnlyHint"].as_bool().unwrap_or(false)})
                })
                .collect(),
            _ => entry(&self.connector)
                .and_then(|e| e["actions"].as_array())
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .map(|a| json!({"id": a["id"], "label": a["label"], "params": a["params"], "readonly": a["readonly"].as_bool().unwrap_or(false)}))
                .collect(),
        }
    }

    fn to_json(&self) -> Value {
        let e = entry(&self.connector);
        json!({
            "id": self.id, "name": self.name, "connector": self.connector,
            "connector_name": e.map(|e| e["name"].clone()).unwrap_or(json!(self.connector)),
            "kind": self.kind(), "transport": e.map(|e| e["transport"].clone()).unwrap_or(Value::Null),
            "icon": e.map(|e| e["icon"].clone()).unwrap_or(json!("link")),
            "config": self.config,
            // 認証情報は「設定済みかどうか」だけを返す
            "secrets_set": self.secrets.iter().filter(|(_, v)| !value_text(v).is_empty()).map(|(k, _)| k.clone()).collect::<Vec<_>>(),
            "allow_agents": self.allow_agents,
            "operations": self.operations(),
            "last_test_at": self.last_test_at, "last_test_ok": self.last_test_ok, "last_error": self.last_error,
            "created_by": self.created_by, "created_at": self.created_at, "updated_at": self.updated_at,
        })
    }

    fn secret_values(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for v in self.secrets.values() {
            let s = value_text(v);
            // 「KEY=値」の複数行（stdio の環境変数）は値の部分も個別に伏せる
            for line in s.lines() {
                if let Some((_, val)) = line.split_once('=') {
                    out.push(val.trim().to_string());
                }
            }
            out.push(s);
        }
        out.retain(|s| s.chars().count() >= 4);
        out.sort_by_key(|s| std::cmp::Reverse(s.len()));
        out
    }

    fn mask(&self, s: String) -> String {
        self.secret_values().iter().fold(s, |acc, v| acc.replace(v.as_str(), "****"))
    }
}

fn decrypt_conn(mut conn: Conn) -> AppResult<Conn> {
    conn.secrets = crate::secrets::decrypt_secrets_map(&conn.secrets)?;
    Ok(conn)
}

fn conn_err_string(e: AppError, id: i64) -> String {
    match e {
        AppError::NotFound => format!("連携先（ID {id}）が見つかりません。外部連携の画面で登録されているか確認してください"),
        AppError::Internal(m) => m,
        _ => "連携先を読み込めませんでした".to_string(),
    }
}

pub async fn load_conn(db: &Db, tid: &str, id: i64) -> AppResult<Conn> {
    let tid = tid.to_string();
    let conn: Option<Conn> = db
        .read(move |c| Ok(c.query_row(&format!("SELECT {COLS} FROM connections WHERE tenant_id = ?1 AND id = ?2"), params![tid, id], map_conn).optional()?))
        .await?;
    let conn = conn.ok_or(AppError::NotFound)?;
    decrypt_conn(conn)
}

async fn load_all(db: &Db, tid: &str) -> AppResult<Vec<Conn>> {
    let tid = tid.to_string();
    let rows: Vec<Conn> = db
        .read(move |c| {
            let mut s = c.prepare(&format!("SELECT {COLS} FROM connections WHERE tenant_id = ?1 ORDER BY name, id"))?;
            let rows = s.query_map([&tid], map_conn)?.collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .await?;
    rows.into_iter().map(decrypt_conn).collect()
}

async fn record_test(db: &Db, tid: &str, id: i64, res: &Result<Value, String>, tools: Option<&Value>) {
    let (tid, ok, err, tools) = (tid.to_string(), res.is_ok(), res.as_ref().err().cloned(), tools.map(|t| t.to_string()));
    let _ = db
        .call(move |c| {
            c.execute(
                "UPDATE connections SET last_test_at = ?1, last_test_ok = ?2, last_error = ?3, tools = COALESCE(?4, tools) WHERE tenant_id = ?5 AND id = ?6",
                params![now(), ok as i64, err, tools, tid, id],
            )?;
            Ok(())
        })
        .await;
}

// ============================================================ 実行（共通入口）

/// 連携先の操作を実行する。`op` は API コネクタなら操作 ID、MCP ならツール名。
/// 返り値・エラーに認証情報が含まれていれば伏せ字にする。
pub async fn invoke(st: &AppState, db: &Db, tid: &str, conn_id: i64, op: &str, args: &Value) -> Result<Value, String> {
    let conn = load_conn(db, tid, conn_id).await.map_err(|e| conn_err_string(e, conn_id))?;
    invoke_conn(st, tid, &conn, op, args).await
}

async fn invoke_conn(st: &AppState, tid: &str, conn: &Conn, op: &str, args: &Value) -> Result<Value, String> {
    let e = entry(&conn.connector).ok_or_else(|| format!("未対応の連携先です: {}", conn.connector))?;
    let res = match e["kind"].as_str() {
        Some("mcp") => {
            let t = transport(st, e, conn)?;
            mcp_call_tool(st, tid, conn.id, &t, op, args).await
        }
        _ => call_api(st, e, conn, op, args).await,
    };
    match res {
        Ok(v) => Ok(serde_json::from_str(&conn.mask(v.to_string())).unwrap_or(v)),
        Err(m) => Err(conn.mask(m)),
    }
}

/// 接続テスト。MCP はツール一覧を取得して保存する
async fn test_conn(st: &AppState, tid: &str, conn: &Conn) -> (Result<Value, String>, Option<Value>) {
    let Some(e) = entry(&conn.connector) else { return (Err("未対応の連携先です".into()), None) };
    if e["kind"] == "mcp" {
        let r = match transport(st, e, conn) {
            Ok(t) => mcp_list_tools(st, tid, conn.id, &t).await,
            Err(m) => Err(m),
        };
        return match r {
            Ok((tools, info)) => (Ok(json!({"server": info, "tools": tools.as_array().map(|a| a.len()).unwrap_or(0)})), Some(tools)),
            Err(m) => (Err(conn.mask(m)), None),
        };
    }
    match e["test"]["action"].as_str() {
        Some(a) => {
            let params = e["test"]["params"].clone();
            (invoke_conn(st, tid, conn, a, if params.is_null() { &Value::Null } else { &params }).await, None)
        }
        None => (Ok(json!({"note": "この連携先には接続テスト用の操作がありません。「試しに実行」で確認してください"})), None),
    }
}

// ============================================================ API コネクタ

fn is_empty(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::String(s) => s.trim().is_empty(),
        _ => false,
    }
}

/// オブジェクトから空の値（null・空文字）を取り除く（配列の中は触らない）
fn prune(v: Value) -> Value {
    match v {
        Value::Object(o) => Value::Object(o.into_iter().filter(|(_, x)| !is_empty(x)).map(|(k, x)| (k, prune(x))).collect()),
        other => other,
    }
}

fn truthy_param(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::String(s) => matches!(s.as_str(), "はい" | "true" | "1" | "yes"),
        _ => false,
    }
}

/// パラメーターに既定値・型変換を適用する
fn prepare_params(action: &Value, args: &Value) -> Result<Map<String, Value>, String> {
    let mut out = args.as_object().cloned().unwrap_or_default();
    for spec in action["params"].as_array().into_iter().flatten() {
        let key = spec["key"].as_str().unwrap_or("");
        let label = spec["label"].as_str().unwrap_or(key);
        let mut v = out.get(key).cloned().unwrap_or(Value::Null);
        if is_empty(&v) {
            if let Some(d) = spec["default"].as_str() {
                v = Value::String(d.to_string());
            }
        }
        if is_empty(&v) {
            if spec["required"].as_bool().unwrap_or(false) {
                return Err(format!("「{label}」を指定してください"));
            }
            out.remove(key);
            continue;
        }
        match spec["type"].as_str().unwrap_or("text") {
            "json" => {
                if let Value::String(s) = &v {
                    v = serde_json::from_str(s).map_err(|e| format!("「{label}」は JSON で指定してください（{e}）"))?;
                }
            }
            // 選択肢「3:中」のように「値:表示名」のものは値だけを送る
            "select" => {
                let s = value_text(&v);
                if let Some((val, _)) = s.split_once(':') {
                    v = Value::String(val.to_string());
                }
            }
            "date_unix" => {
                let s = value_text(&v);
                let d = NaiveDate::parse_from_str(s.get(..10).unwrap_or(&s), "%Y-%m-%d").map_err(|_| format!("「{label}」は YYYY-MM-DD で指定してください"))?;
                let ts = Local.from_local_datetime(&d.and_hms_opt(0, 0, 0).unwrap()).earliest().map(|t| t.timestamp()).unwrap_or(0);
                v = Value::String(ts.to_string());
            }
            _ => {}
        }
        out.insert(key.to_string(), v);
    }
    Ok(out)
}

fn pre_transform(kind: &str, params: &mut Map<String, Value>) -> Result<(), String> {
    match kind {
        "kintone_record" => {
            let rec = params.get("record").and_then(|v| v.as_object()).cloned().ok_or("値は {\"フィールドコード\": 値} の形で指定してください")?;
            let wrapped: Map<String, Value> = rec
                .into_iter()
                .map(|(k, v)| {
                    let already = v.as_object().map(|o| o.contains_key("value")).unwrap_or(false);
                    (k, if already { v } else { json!({"value": v}) })
                })
                .collect();
            params.insert("record".into(), Value::Object(wrapped));
        }
        "notion_page" => {
            let mut props = params.get("properties").and_then(|v| v.as_object()).cloned().unwrap_or_default();
            let col = params.get("title_property").map(value_text).filter(|s| !s.is_empty()).unwrap_or_else(|| "名前".into());
            let title = params.get("title").map(value_text).unwrap_or_default();
            props.insert(col, json!({"title": [{"text": {"content": title}}]}));
            params.insert("properties".into(), Value::Object(props));
        }
        "invoice_number" => {
            let digits: String = params.get("number").map(value_text).unwrap_or_default().chars().filter(|c| c.is_ascii_digit()).collect();
            if digits.len() != 13 {
                return Err("登録番号は T と 13 桁の数字で指定してください".into());
            }
            params.insert("number".into(), Value::String(format!("T{digits}")));
        }
        "zipcode" => {
            let digits: String = params.get("zipcode").map(value_text).unwrap_or_default().chars().filter(|c| c.is_ascii_digit()).collect();
            if digits.len() != 7 {
                return Err("郵便番号は 7 桁で指定してください".into());
            }
            params.insert("zipcode".into(), Value::String(digits));
        }
        _ => {}
    }
    Ok(())
}

fn post_transform(kind: &str, params: &Map<String, Value>, body: &Value) -> Result<Map<String, Value>, String> {
    let mut out = Map::new();
    match kind {
        "zipcode" => {
            if body["status"].as_i64().unwrap_or(200) != 200 {
                return Err(body["message"].as_str().unwrap_or("郵便番号を検索できませんでした").to_string());
            }
            let r = &body["results"][0];
            let found = r.is_object();
            out.insert("found".into(), json!(found));
            if found {
                let s = |k: &str| r[k].as_str().unwrap_or("").to_string();
                out.insert("zipcode".into(), json!(s("zipcode")));
                out.insert("prefecture".into(), json!(s("address1")));
                out.insert("city".into(), json!(s("address2")));
                out.insert("town".into(), json!(s("address3")));
                out.insert("address".into(), json!(format!("{}{}{}", s("address1"), s("address2"), s("address3"))));
                out.insert("kana".into(), json!(format!("{}{}{}", s("kana1"), s("kana2"), s("kana3"))));
            }
        }
        "holiday" => {
            let date_s = params.get("date").map(value_text).unwrap_or_default();
            let date = NaiveDate::parse_from_str(date_s.get(..10).unwrap_or(""), "%Y-%m-%d").unwrap_or_else(|_| Local::now().date_naive());
            let key = date.format("%Y-%m-%d").to_string();
            let name = body[&key].as_str().map(String::from);
            let wd = date.weekday().number_from_monday();
            let weekend = wd >= 6 && params.get("weekend").map(truthy_param).unwrap_or(true);
            let is_holiday = name.is_some() || weekend;
            let label = name.clone().unwrap_or_else(|| if weekend { ["土曜日", "日曜日"][(wd - 6) as usize].to_string() } else { String::new() });
            out.insert("date".into(), json!(key));
            out.insert("weekday".into(), json!(["月", "火", "水", "木", "金", "土", "日"][(wd - 1) as usize]));
            out.insert("is_holiday".into(), json!(is_holiday));
            out.insert("is_national_holiday".into(), json!(name.is_some()));
            out.insert("name".into(), json!(label));
            if is_holiday && params.get("stop").map(truthy_param).unwrap_or(false) {
                out.insert("_stop".into(), json!(format!("{key} は休日（{label}）のため、ここで終了しました")));
            }
        }
        "invoice" => {
            let a = &body["announcement"][0];
            out.insert("found".into(), json!(a.is_object()));
            if a.is_object() {
                out.insert("number".into(), a["registratedNumber"].clone());
                out.insert("name".into(), a["name"].clone());
                out.insert("address".into(), a["address"].clone());
                out.insert("registration_date".into(), a["registrationDate"].clone());
                out.insert("disposal_date".into(), a["disposalDate"].clone());
                out.insert("expire_date".into(), a["expireDate"].clone());
            }
        }
        _ => {}
    }
    Ok(out)
}

fn allow_private(st: &AppState) -> bool {
    // ログインなしモード（このPC専用）では、社内システムや同じ PC の MCP サーバーにも接続できる
    st.config.webhook_allow_private || st.config.auth_mode == "none"
}

/// テナントが起動コマンドを自由に指定できる汎用 stdio MCP か（カタログ定義のコマンドは対象外）
fn is_custom_stdio(e: &Value) -> bool {
    !e["args_field"].is_null() || e["command"].as_str().map(|c| c.contains("{{config.")).unwrap_or(false)
}

fn custom_stdio_allowed(st: &AppState) -> bool {
    // ログインなしモードでは従来どおり許可。パスワード認証時は管理者が両方の明示許可を設定した場合のみ
    st.config.auth_mode != "password" || (st.config.mcp_allow_stdio && st.config.mcp_allow_custom_command)
}

/// SSRF 対策済みの HTTP クライアント（名前解決した IP を検査して固定し、リダイレクトは追わない）
async fn safe_client(st: &AppState, url: &reqwest::Url, timeout: Duration) -> Result<reqwest::Client, String> {
    let private = allow_private(st);
    if url.scheme() != "https" && !(private && url.scheme() == "http") {
        return Err("https 以外の URL には接続できません（社内向けは GENBA_WEBHOOK_ALLOW_PRIVATE=true）".into());
    }
    let addr = crate::outbox::resolve_safe(url, private).await.map_err(|e| e.replace("Webhook", "外部連携"))?;
    let host = url.host_str().unwrap_or_default().to_string();
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(timeout)
        .user_agent(concat!("GenbaOS-Connector/", env!("CARGO_PKG_VERSION")))
        .resolve(&host, addr)
        .build()
        .map_err(|e| e.to_string())
}

fn form_encode(o: &Map<String, Value>) -> String {
    let mut u = reqwest::Url::parse("http://x/").unwrap();
    {
        let mut q = u.query_pairs_mut();
        for (k, v) in o {
            q.append_pair(k, &value_text(v));
        }
    }
    u.query().unwrap_or("").to_string()
}

fn encode_segment(s: &str) -> String {
    percent_encoding::utf8_percent_encode(s, percent_encoding::NON_ALPHANUMERIC).to_string()
}

async fn call_api(st: &AppState, e: &Value, conn: &Conn, op: &str, args: &Value) -> Result<Value, String> {
    let action = e["actions"]
        .as_array()
        .and_then(|a| a.iter().find(|x| x["id"] == op))
        .ok_or_else(|| format!("「{}」に操作「{op}」はありません", e["name"].as_str().unwrap_or("")))?;
    let mut params = prepare_params(action, args)?;
    if let Some(pre) = action["pre"].as_str() {
        pre_transform(pre, &mut params)?;
    }
    let cx = json!({"config": conn.config, "secret": conn.secrets, "params": params});
    // パスに埋め込む値は URL エンコードする（../ や ? で別の API を呼ばれないように）
    let raw_path = action["raw_path"].as_bool().unwrap_or(false);
    let path_cx = if raw_path {
        cx.clone()
    } else {
        json!({"config": conn.config, "params": params.iter().map(|(k, v)| (k.clone(), Value::String(encode_segment(&value_text(v))))).collect::<Map<_, _>>()})
    };

    let base = value_text(&render(&e["base_url"], &cx));
    if base.is_empty() {
        return Err("接続先の URL が設定されていません".into());
    }
    let base_url = reqwest::Url::parse(base.trim()).map_err(|_| "接続先の URL が不正です".to_string())?;
    let path = value_text(&render(&action["path"], &path_cx));
    if raw_path && !(path.is_empty() || path.starts_with('/')) {
        return Err("パスは / から始めてください".into());
    }
    let mut url = reqwest::Url::parse(&format!("{}{}", base.trim().trim_end_matches(if path.is_empty() { "" } else { "/" }), path)).map_err(|_| "URL が不正です".to_string())?;
    if url.host_str() != base_url.host_str() || url.port_or_known_default() != base_url.port_or_known_default() {
        return Err("登録した接続先以外には送信できません".into());
    }

    // クエリ: コネクタ共通（API キーなど）＋操作ごと
    let mut query = Map::new();
    for q in [&e["query"], &action["query"]] {
        if let Value::Object(o) = prune(render(q, &cx)) {
            query.extend(o);
        }
    }
    if !query.is_empty() {
        let mut qp = url.query_pairs_mut();
        for (k, v) in &query {
            qp.append_pair(k, &value_text(v));
        }
    }

    let method = value_text(&render(&action["method"], &cx)).to_uppercase();
    let method = reqwest::Method::from_bytes(method.as_bytes()).ok().filter(|m| ["GET", "POST", "PUT", "PATCH", "DELETE"].contains(&m.as_str())).ok_or("HTTP メソッドが不正です")?;
    let client = safe_client(st, &url, Duration::from_secs(30)).await?;
    let mut rb = client.request(method.clone(), url);
    if let Value::Object(h) = render(&e["headers"], &cx) {
        for (k, v) in h {
            let v = value_text(&v);
            if !v.trim().is_empty() && !v.trim_end().ends_with("Bearer") {
                rb = rb.header(k.as_str(), v);
            }
        }
    }
    if let (Some(hf), Some(vs)) = (e["auth_header_field"].as_str(), e["auth_value_secret"].as_str()) {
        let name = conn.config.get(hf).map(value_text).filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "Authorization".into());
        let val = conn.secrets.get(vs).map(value_text).unwrap_or_default();
        if !val.is_empty() {
            rb = rb.header(name.trim(), val);
        }
    }
    if method != reqwest::Method::GET {
        let body = prune(render(&action["body"], &cx));
        match action["body_type"].as_str().unwrap_or("json") {
            "form" => {
                rb = rb.header("content-type", "application/x-www-form-urlencoded").body(form_encode(body.as_object().unwrap_or(&Map::new())));
            }
            _ if !body.is_null() && body != json!({}) => {
                rb = rb.header("content-type", "application/json; charset=utf-8").body(body.to_string());
            }
            _ if method == reqwest::Method::POST => {
                rb = rb.header("content-type", "application/json").body("{}");
            }
            _ => {}
        }
    }

    let res = rb.send().await.map_err(|e| format!("接続できませんでした: {e}"))?;
    let status = res.status().as_u16();
    let bytes = res.bytes().await.unwrap_or_default();
    let text = String::from_utf8_lossy(&bytes);
    let parsed = serde_json::from_str::<Value>(&text).unwrap_or_else(|_| Value::String(text.chars().take(20_000).collect()));
    let redirect_ok = action["accept_redirect"].as_bool().unwrap_or(false) && (300..400).contains(&status);
    if !(200..300).contains(&status) && !redirect_ok {
        let hint = match status {
            401 | 403 => "（認証情報か権限を確認してください）",
            404 => "（ID・URL を確認してください）",
            429 => "（送信回数の上限に達しました。しばらく待ってから再実行してください）",
            _ => "",
        };
        return Err(format!("HTTP {status}{hint}: {}", value_text(&parsed).chars().take(400).collect::<String>()));
    }
    if let Some(k) = e["ok_field"].as_str() {
        if parsed[k] == json!(false) {
            return Err(format!("失敗しました: {}", value_text(&parsed["error"])));
        }
    }
    let mut out = Map::new();
    out.insert("status".into(), json!(status));
    if let Some(post) = action["post"].as_str() {
        out.extend(post_transform(post, &params, &parsed)?);
    }
    out.insert("body".into(), parsed);
    Ok(Value::Object(out))
}

// ============================================================ MCP クライアント

#[derive(Clone, Debug)]
enum Transport {
    Http { url: String, headers: Vec<(String, String)> },
    Stdio { command: String, args: Vec<String>, env: Vec<(String, String)> },
}

impl Transport {
    fn key(&self) -> String {
        sha256_hex(&format!("{self:?}"))
    }
}

fn transport(st: &AppState, e: &Value, conn: &Conn) -> Result<Transport, String> {
    let cx = json!({"config": conn.config, "secret": conn.secrets});
    match e["transport"].as_str() {
        Some("http") => {
            let url = value_text(&render(&e["url"], &cx)).trim().to_string();
            if url.is_empty() {
                return Err("MCP サーバーの URL が設定されていません".into());
            }
            let headers = match render(&e["headers"], &cx) {
                Value::Object(h) => h.into_iter().map(|(k, v)| (k, value_text(&v))).filter(|(_, v)| !v.trim().is_empty() && !v.trim_end().ends_with("Bearer")).collect(),
                _ => vec![],
            };
            Ok(Transport::Http { url, headers })
        }
        Some("stdio") => {
            if !st.config.mcp_allow_stdio {
                return Err("このサーバーではコマンド起動型（stdio）の MCP は無効です。管理者が GENBA_MCP_ALLOW_STDIO=true を設定すると使えます".into());
            }
            if is_custom_stdio(e) && !custom_stdio_allowed(st) {
                return Err("自由なコマンドを指定する stdio MCP は使えません。管理者が GENBA_MCP_ALLOW_STDIO=true と GENBA_MCP_ALLOW_CUSTOM_COMMAND=true を設定した場合のみ利用できます（カタログ定義の MCP サーバーは利用できます）".into());
            }
            let command = value_text(&render(&e["command"], &cx)).trim().to_string();
            if command.is_empty() {
                return Err("起動するコマンドが設定されていません".into());
            }
            let mut args: Vec<String> = e["args"].as_array().into_iter().flatten().map(|a| value_text(&render(a, &cx))).collect();
            if let Some(fk) = e["args_field"].as_str() {
                args.extend(conn.config.get(fk).map(value_text).unwrap_or_default().lines().map(str::trim).filter(|s| !s.is_empty()).map(String::from));
            }
            let mut env: Vec<(String, String)> = match render(&e["env"], &cx) {
                Value::Object(m) => m.into_iter().map(|(k, v)| (k, value_text(&v))).filter(|(_, v)| !v.is_empty()).collect(),
                _ => vec![],
            };
            if let Some(fk) = e["env_field"].as_str() {
                for line in conn.secrets.get(fk).map(value_text).unwrap_or_default().lines() {
                    if let Some((k, v)) = line.split_once('=') {
                        if !k.trim().is_empty() {
                            env.push((k.trim().to_string(), v.trim().to_string()));
                        }
                    }
                }
            }
            Ok(Transport::Stdio { command, args, env })
        }
        _ => Err("MCP の接続方式が不正です".into()),
    }
}

fn init_params() -> Value {
    json!({"protocolVersion": MCP_PROTOCOL, "capabilities": {}, "clientInfo": {"name": "genba-os", "title": "現場OS", "version": env!("CARGO_PKG_VERSION")}})
}

fn rpc_result(resp: Value) -> Result<Value, String> {
    if let Some(err) = resp.get("error") {
        return Err(format!("MCP エラー: {}", err["message"].as_str().unwrap_or(&err.to_string())));
    }
    Ok(resp.get("result").cloned().unwrap_or(Value::Null))
}

/// SSE（text/event-stream）の応答から、指定 id の JSON-RPC 応答を取り出す
fn parse_sse(text: &str, id: i64) -> Option<Value> {
    for ev in text.replace("\r\n", "\n").split("\n\n") {
        let data: Vec<&str> = ev.lines().filter_map(|l| l.strip_prefix("data:")).map(|l| l.strip_prefix(' ').unwrap_or(l)).collect();
        if data.is_empty() {
            continue;
        }
        if let Ok(v) = serde_json::from_str::<Value>(&data.join("\n")) {
            if v["id"] == json!(id) && (v.get("result").is_some() || v.get("error").is_some()) {
                return Some(v);
            }
        }
    }
    None
}

struct HttpMcp {
    client: reqwest::Client,
    url: reqwest::Url,
    headers: Vec<(String, String)>,
    session: Option<String>,
    protocol: Option<String>,
    next: i64,
}

impl HttpMcp {
    async fn connect(st: &AppState, url: &str, headers: &[(String, String)]) -> Result<(Self, Value), String> {
        let u = reqwest::Url::parse(url).map_err(|_| "MCP サーバーの URL が不正です".to_string())?;
        let client = safe_client(st, &u, Duration::from_secs(60)).await?;
        let mut s = HttpMcp { client, url: u, headers: headers.to_vec(), session: None, protocol: None, next: 1 };
        let init = s.rpc("initialize", init_params()).await?;
        s.protocol = init["protocolVersion"].as_str().map(String::from);
        s.post(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}), None).await?;
        Ok((s, init))
    }

    async fn post(&mut self, msg: &Value, id: Option<i64>) -> Result<Option<Value>, String> {
        let mut rb = self
            .client
            .post(self.url.clone())
            .header("content-type", "application/json")
            .header("accept", "application/json, text/event-stream")
            .body(msg.to_string());
        if let Some(sid) = &self.session {
            rb = rb.header("mcp-session-id", sid);
        }
        if let Some(pv) = &self.protocol {
            rb = rb.header("mcp-protocol-version", pv);
        }
        for (k, v) in &self.headers {
            rb = rb.header(k.as_str(), v.as_str());
        }
        let res = rb.send().await.map_err(|e| format!("MCP サーバーに接続できませんでした: {e}"))?;
        let status = res.status().as_u16();
        if let Some(sid) = res.headers().get("mcp-session-id").and_then(|v| v.to_str().ok()) {
            self.session = Some(sid.to_string());
        }
        let ct = res.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
        let text = res.text().await.unwrap_or_default();
        if status == 401 || status == 403 {
            return Err(format!("MCP サーバーの認証に失敗しました（HTTP {status}）。トークンを確認してください"));
        }
        if !(200..300).contains(&status) {
            return Err(format!("MCP サーバーがエラーを返しました（HTTP {status}）: {}", text.chars().take(300).collect::<String>()));
        }
        let Some(id) = id else { return Ok(None) };
        let v = if ct.starts_with("text/event-stream") {
            parse_sse(&text, id)
        } else {
            match serde_json::from_str::<Value>(&text).ok() {
                Some(Value::Array(a)) => a.into_iter().find(|x| x["id"] == json!(id)),
                other => other,
            }
        };
        v.map(Some).ok_or_else(|| "MCP サーバーの応答を読み取れませんでした".to_string())
    }

    async fn rpc(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next;
        self.next += 1;
        let resp = self.post(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}), Some(id)).await?.unwrap_or(Value::Null);
        rpc_result(resp)
    }
}

/// stdio で起動した MCP サーバー（1プロセス = 1セッション。要求は直列に送る）
pub struct StdioMcp {
    _child: tokio::process::Child,
    stdin: tokio::process::ChildStdin,
    out: tokio::io::Lines<BufReader<tokio::process::ChildStdout>>,
    stderr: Arc<Mutex<String>>,
    next: i64,
    info: Value,
    last_used: Instant,
}

/// 子プロセスに引き継ぐ環境変数（npx / uvx / docker が動くのに必要なものだけ。サーバー自身の設定値は渡さない）
const PASS_ENV: &[&str] = &[
    "PATH", "PATHEXT", "SYSTEMROOT", "SystemRoot", "WINDIR", "COMSPEC", "TEMP", "TMP", "TMPDIR", "HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA",
    "PROGRAMDATA", "ProgramFiles", "ProgramFiles(x86)", "CommonProgramFiles", "HOMEDRIVE", "HOMEPATH", "USERNAME", "USER", "LANG", "LC_ALL",
    "NVM_DIR", "NVM_HOME", "NVM_SYMLINK", "VOLTA_HOME", "NODE_PATH", "XDG_CONFIG_HOME", "XDG_CACHE_HOME", "XDG_DATA_HOME", "HTTPS_PROXY", "HTTP_PROXY",
    "NO_PROXY", "https_proxy", "http_proxy", "no_proxy", "NODE_EXTRA_CA_CERTS", "DOCKER_HOST",
];

impl StdioMcp {
    async fn spawn(command: &str, args: &[String], env: &[(String, String)]) -> Result<Self, String> {
        #[cfg(windows)]
        let mut cmd = {
            // npx などは .cmd なので cmd.exe 経由で起動する
            let mut c = tokio::process::Command::new("cmd");
            c.arg("/D").arg("/C").arg(command).args(args);
            c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
            c
        };
        #[cfg(not(windows))]
        let mut cmd = {
            let mut c = tokio::process::Command::new(command);
            c.args(args);
            c
        };
        cmd.env_clear();
        for k in PASS_ENV {
            if let Ok(v) = std::env::var(k) {
                cmd.env(k, v);
            }
        }
        for (k, v) in env {
            cmd.env(k, v);
        }
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
        let mut child = cmd.spawn().map_err(|e| format!("コマンド「{command}」を起動できませんでした: {e}（Node.js などがインストールされているか確認してください）"))?;
        let stdin = child.stdin.take().ok_or("stdin を開けませんでした")?;
        let stdout = child.stdout.take().ok_or("stdout を開けませんでした")?;
        let stderr_buf = Arc::new(Mutex::new(String::new()));
        if let Some(mut se) = child.stderr.take() {
            let buf = stderr_buf.clone();
            tokio::spawn(async move {
                let mut chunk = vec![0u8; 4096];
                while let Ok(n) = se.read(&mut chunk).await {
                    if n == 0 {
                        break;
                    }
                    let mut b = buf.lock().unwrap();
                    b.push_str(&String::from_utf8_lossy(&chunk[..n]));
                    if b.len() > 4000 {
                        let cut = b.len() - 2000;
                        let cut = (cut..b.len()).find(|i| b.is_char_boundary(*i)).unwrap_or(b.len());
                        b.drain(..cut);
                    }
                }
            });
        }
        let mut s = StdioMcp { _child: child, stdin, out: BufReader::new(stdout).lines(), stderr: stderr_buf, next: 1, info: Value::Null, last_used: Instant::now() };
        // 初回は npx がパッケージを取得するため長めに待つ
        let init = s.rpc_timeout("initialize", init_params(), Duration::from_secs(180)).await?;
        s.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).await?;
        s.info = init["serverInfo"].clone();
        Ok(s)
    }

    fn stderr_tail(&self) -> String {
        let b = self.stderr.lock().unwrap();
        let t: String = b.trim().chars().rev().take(500).collect::<Vec<_>>().into_iter().rev().collect();
        if t.is_empty() {
            String::new()
        } else {
            format!("\n--- サーバーの出力 ---\n{t}")
        }
    }

    async fn send(&mut self, v: &Value) -> Result<(), String> {
        let mut line = v.to_string();
        line.push('\n');
        self.stdin.write_all(line.as_bytes()).await.map_err(|e| format!("MCP サーバーへの送信に失敗しました: {e}{}", self.stderr_tail()))?;
        self.stdin.flush().await.map_err(|e| e.to_string())
    }

    async fn rpc_timeout(&mut self, method: &str, params: Value, timeout: Duration) -> Result<Value, String> {
        let id = self.next;
        self.next += 1;
        self.last_used = Instant::now();
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})).await?;
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let line = match tokio::time::timeout(left, self.out.next_line()).await {
                Err(_) => return Err(format!("MCP サーバーが {} 秒以内に応答しませんでした{}", timeout.as_secs(), self.stderr_tail())),
                Ok(Err(e)) => return Err(format!("MCP サーバーの応答を読めませんでした: {e}")),
                Ok(Ok(None)) => return Err(format!("MCP サーバーが終了しました{}", self.stderr_tail())),
                Ok(Ok(Some(l))) => l,
            };
            let Ok(msg) = serde_json::from_str::<Value>(line.trim()) else { continue }; // ログ行などは読み飛ばす
            // サーバーからの要求（ping など）には最小限で応じる
            if msg.get("method").is_some() {
                if let Some(rid) = msg.get("id") {
                    let reply = if msg["method"] == "ping" {
                        json!({"jsonrpc": "2.0", "id": rid, "result": {}})
                    } else {
                        json!({"jsonrpc": "2.0", "id": rid, "error": {"code": -32601, "message": "Method not found"}})
                    };
                    self.send(&reply).await?;
                }
                continue;
            }
            if msg["id"] == json!(id) {
                self.last_used = Instant::now();
                return rpc_result(msg);
            }
        }
    }
}

/// stdio MCP サーバーのプロセスを使い回す（npx の起動に数秒かかるため）。10分使われなければ終了する
#[derive(Default)]
pub struct McpPool {
    sessions: Mutex<HashMap<String, Arc<tokio::sync::Mutex<StdioMcp>>>>,
}

const POOL_MAX: usize = 16;
const POOL_IDLE: Duration = Duration::from_secs(600);

impl McpPool {
    async fn get(&self, key: &str, t: &Transport) -> Result<Arc<tokio::sync::Mutex<StdioMcp>>, String> {
        if let Some(s) = self.sessions.lock().unwrap().get(key).cloned() {
            return Ok(s);
        }
        let Transport::Stdio { command, args, env } = t else { return Err("stdio ではありません".into()) };
        let s = Arc::new(tokio::sync::Mutex::new(StdioMcp::spawn(command, args, env).await?));
        let mut m = self.sessions.lock().unwrap();
        if m.len() >= POOL_MAX {
            // いちばん長く使われていないものを止める
            let oldest = m.iter().filter_map(|(k, v)| v.try_lock().ok().map(|g| (k.clone(), g.last_used))).min_by_key(|(_, t)| *t).map(|(k, _)| k);
            if let Some(k) = oldest {
                m.remove(&k);
            }
        }
        Ok(m.entry(key.to_string()).or_insert(s).clone())
    }

    fn remove(&self, key: &str) {
        self.sessions.lock().unwrap().remove(key);
    }

    /// コネクションの変更・削除時に、起動中のプロセスを止める
    fn remove_conn(&self, tid: &str, id: i64) {
        let prefix = format!("{tid}/{id}/");
        self.sessions.lock().unwrap().retain(|k, _| !k.starts_with(&prefix));
    }

    fn sweep(&self) {
        self.sessions.lock().unwrap().retain(|_, v| v.try_lock().map(|g| g.last_used.elapsed() < POOL_IDLE).unwrap_or(true));
    }
}

pub fn spawn_pool_sweeper(st: AppState) {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(60)).await;
            st.mcp_pool.sweep();
        }
    });
}

async fn mcp_rpc(st: &AppState, tid: &str, conn_id: i64, t: &Transport, method: &str, params: Value) -> Result<(Value, Value), String> {
    match t {
        Transport::Http { url, headers } => {
            let (mut s, init) = HttpMcp::connect(st, url, headers).await?;
            let r = s.rpc(method, params).await?;
            Ok((r, init["serverInfo"].clone()))
        }
        Transport::Stdio { .. } => {
            let key = format!("{tid}/{conn_id}/{}", t.key());
            for attempt in 0..2 {
                let sess = st.mcp_pool.get(&key, t).await?;
                let mut g = sess.lock().await;
                let info = g.info.clone();
                match g.rpc_timeout(method, params.clone(), Duration::from_secs(120)).await {
                    Ok(r) => return Ok((r, info)),
                    // プロセスが落ちていたら1度だけ起動し直す（ツールのエラーはそのまま返す）
                    Err(e) if attempt == 0 && !e.starts_with("MCP エラー") => {
                        drop(g);
                        st.mcp_pool.remove(&key);
                        tracing::warn!("stdio MCP を再起動します: {e}");
                    }
                    Err(e) => {
                        if !e.starts_with("MCP エラー") {
                            st.mcp_pool.remove(&key);
                        }
                        return Err(e);
                    }
                }
            }
            Err("MCP サーバーを起動できませんでした".into())
        }
    }
}

async fn mcp_list_tools(st: &AppState, tid: &str, conn_id: i64, t: &Transport) -> Result<(Value, Value), String> {
    let mut tools: Vec<Value> = Vec::new();
    let mut cursor: Option<String> = None;
    let mut info = Value::Null;
    for _ in 0..10 {
        let params = match &cursor {
            Some(c) => json!({"cursor": c}),
            None => json!({}),
        };
        let (r, i) = mcp_rpc(st, tid, conn_id, t, "tools/list", params).await?;
        info = i;
        tools.extend(r["tools"].as_array().cloned().unwrap_or_default().into_iter().map(|t| {
            json!({"name": t["name"], "title": t["title"], "description": t["description"].as_str().map(|d| d.chars().take(1000).collect::<String>()),
                   "inputSchema": t["inputSchema"], "annotations": t["annotations"]})
        }));
        cursor = r["nextCursor"].as_str().map(String::from);
        if cursor.is_none() {
            break;
        }
    }
    Ok((Value::Array(tools), info))
}

async fn mcp_call_tool(st: &AppState, tid: &str, conn_id: i64, t: &Transport, tool: &str, args: &Value) -> Result<Value, String> {
    if tool.is_empty() {
        return Err("呼び出すツールを選んでください".into());
    }
    let arguments = match args {
        Value::Object(_) => prune(args.clone()),
        Value::Null => json!({}),
        Value::String(s) if s.trim().is_empty() => json!({}),
        Value::String(s) => serde_json::from_str(s).map_err(|e| format!("ツールの引数は JSON で指定してください（{e}）"))?,
        _ => return Err("ツールの引数はオブジェクトで指定してください".into()),
    };
    let (r, _) = mcp_rpc(st, tid, conn_id, t, "tools/call", json!({"name": tool, "arguments": arguments})).await?;
    let text: String = r["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| match c["type"].as_str() {
            Some("text") => c["text"].as_str().map(String::from),
            Some("resource") => c["resource"]["text"].as_str().map(String::from),
            Some(other) => Some(format!("[{other}]")),
            None => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    let text = if text.chars().count() > MAX_TEXT { format!("{}…（省略）", text.chars().take(MAX_TEXT).collect::<String>()) } else { text };
    if r["isError"].as_bool().unwrap_or(false) {
        return Err(format!("ツールがエラーを返しました: {}", text.chars().take(1000).collect::<String>()));
    }
    let structured = r.get("structuredContent").cloned().filter(|v| !v.is_null()).or_else(|| serde_json::from_str::<Value>(text.trim()).ok().filter(|v| v.is_object() || v.is_array()));
    Ok(json!({"text": text, "json": structured}))
}

// ============================================================ API（画面）

pub async fn catalog_api(State(st): State<AppState>, _ctx: TenantCtx) -> AppResult<Json<Value>> {
    Ok(Json(json!({
        "categories": CATEGORIES.iter().map(|(id, label)| json!({"id": id, "label": label})).collect::<Vec<_>>(),
        "connectors": catalog(),
        "stdio_allowed": st.config.mcp_allow_stdio,
        "private_allowed": allow_private(&st),
    })))
}

pub async fn list(ctx: TenantCtx) -> AppResult<Json<Value>> {
    let rows = load_all(&ctx.db, &ctx.tid).await?;
    Ok(Json(json!({"connections": rows.iter().map(Conn::to_json).collect::<Vec<_>>()})))
}

pub async fn get_one(ctx: TenantCtx, Path((_, id)): Path<(String, i64)>) -> AppResult<Json<Value>> {
    let c = load_conn(&ctx.db, &ctx.tid, id).await?;
    Ok(Json(c.to_json()))
}

#[derive(Deserialize)]
pub struct ConnInput {
    name: String,
    connector: String,
    #[serde(default)]
    config: Map<String, Value>,
    /// 空文字は「変更しない」。消すときは clear_secrets に名前を入れる
    #[serde(default)]
    secrets: Map<String, Value>,
    #[serde(default)]
    clear_secrets: Vec<String>,
    #[serde(default)]
    allow_agents: bool,
}

fn validate_input(st: &AppState, r: &ConnInput, secrets: &Map<String, Value>) -> Result<Map<String, Value>, String> {
    let name = r.name.trim();
    if name.is_empty() || name.chars().count() > 100 {
        return Err("名前を1〜100文字で入力してください".into());
    }
    let e = entry(&r.connector).ok_or("連携先の種類が不正です")?;
    if e["transport"] == "stdio" && !st.config.mcp_allow_stdio {
        return Err("このサーバーではコマンド起動型（stdio）の MCP は無効です（GENBA_MCP_ALLOW_STDIO=true で有効化）".into());
    }
    if e["transport"] == "stdio" && is_custom_stdio(e) && !custom_stdio_allowed(st) {
        return Err("自由なコマンドを指定する stdio MCP は登録できません。管理者が GENBA_MCP_ALLOW_STDIO=true と GENBA_MCP_ALLOW_CUSTOM_COMMAND=true を設定した場合のみ利用できます（カタログ定義の MCP サーバーは利用できます）".into());
    }
    let mut config = Map::new();
    for fd in e["fields"].as_array().into_iter().flatten() {
        let key = fd["key"].as_str().unwrap_or("");
        let label = fd["label"].as_str().unwrap_or(key);
        let secret = fd["secret"].as_bool().unwrap_or(false);
        let v = if secret { secrets.get(key).map(value_text).unwrap_or_default() } else { r.config.get(key).map(value_text).unwrap_or_default() };
        let v = v.trim().to_string();
        if v.is_empty() {
            if fd["required"].as_bool().unwrap_or(false) {
                return Err(format!("「{label}」を入力してください"));
            }
            continue;
        }
        if v.chars().count() > 8000 {
            return Err(format!("「{label}」が長すぎます"));
        }
        match fd["kind"].as_str().unwrap_or("text") {
            "host" => {
                let h = v.trim_start_matches("https://").trim_end_matches('/');
                if h.is_empty() || !h.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.') || !h.contains('.') {
                    return Err(format!("「{label}」はホスト名（例: example.cybozu.com）で入力してください"));
                }
                if !secret {
                    config.insert(key.into(), json!(h));
                    continue;
                }
            }
            "url" => {
                let ok = v.starts_with("https://") || (v.starts_with("http://") && allow_private(st));
                if !ok || reqwest::Url::parse(&v).is_err() {
                    return Err(format!("「{label}」は https:// から始まる URL で入力してください"));
                }
            }
            _ => {}
        }
        if !secret {
            config.insert(key.into(), json!(v));
        }
    }
    Ok(config)
}

async fn save(st: &AppState, ctx: &TenantCtx, id: Option<i64>, r: ConnInput) -> AppResult<Value> {
    ctx.require_admin()?;
    let mut secrets = match id {
        Some(id) => load_conn(&ctx.db, &ctx.tid, id).await?.secrets,
        None => Map::new(),
    };
    for (k, v) in &r.secrets {
        let s = value_text(v);
        if !s.trim().is_empty() {
            secrets.insert(k.clone(), json!(s.trim()));
        }
    }
    for k in &r.clear_secrets {
        secrets.remove(k);
    }
    // カタログにない秘密の項目は保存しない
    if let Some(e) = entry(&r.connector) {
        let keys: Vec<&str> = e["fields"].as_array().into_iter().flatten().filter(|f| f["secret"] == true).filter_map(|f| f["key"].as_str()).collect();
        secrets.retain(|k, _| keys.contains(&k.as_str()));
    }
    let config = validate_input(st, &r, &secrets).map_err(|m| bad(&m))?;
    let (tid, uid, name, connector, allow) = (ctx.tid.clone(), ctx.user.id.clone(), r.name.trim().to_string(), r.connector.clone(), r.allow_agents);
    let (cfg_s, sec_s) = (Value::Object(config).to_string(), Value::Object(crate::secrets::encrypt_secrets_map(&secrets)?).to_string());
    let is_new = id.is_none();
    let new_id = ctx
        .db
        .call(move |c| {
            let t = now();
            let id = match id {
                Some(id) => {
                    let n = c.execute(
                        "UPDATE connections SET name = ?1, connector = ?2, config = ?3, secrets = ?4, allow_agents = ?5, updated_at = ?6, tools = NULL, last_test_at = NULL, last_test_ok = NULL, last_error = NULL WHERE tenant_id = ?7 AND id = ?8",
                        params![name, connector, cfg_s, sec_s, allow as i64, t, tid, id],
                    )?;
                    if n == 0 {
                        return Err(AppError::NotFound);
                    }
                    id
                }
                None => {
                    c.execute(
                        "INSERT INTO connections (tenant_id, name, connector, config, secrets, allow_agents, created_by, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)",
                        params![tid, name, connector, cfg_s, sec_s, allow as i64, uid, t],
                    )?;
                    c.last_insert_rowid()
                }
            };
            audit(c, &tid, &uid, if is_new { "connection.create" } else { "connection.update" }, &name, json!({"id": id, "connector": connector}))?;
            Ok(id)
        })
        .await?;
    st.mcp_pool.remove_conn(&ctx.tid, new_id);
    let conn = load_conn(&ctx.db, &ctx.tid, new_id).await?;
    Ok(conn.to_json())
}

pub async fn create(State(st): State<AppState>, ctx: TenantCtx, Json(r): Json<ConnInput>) -> AppResult<Json<Value>> {
    Ok(Json(save(&st, &ctx, None, r).await?))
}

pub async fn update(State(st): State<AppState>, ctx: TenantCtx, Path((_, id)): Path<(String, i64)>, Json(r): Json<ConnInput>) -> AppResult<Json<Value>> {
    Ok(Json(save(&st, &ctx, Some(id), r).await?))
}

pub async fn delete(State(st): State<AppState>, ctx: TenantCtx, Path((_, id)): Path<(String, i64)>) -> AppResult<Json<Value>> {
    ctx.require_admin()?;
    let (tid, uid) = (ctx.tid.clone(), ctx.user.id.clone());
    ctx.db
        .call(move |c| {
            let name: String = c
                .query_row("SELECT name FROM connections WHERE tenant_id = ?1 AND id = ?2", params![tid, id], |r| r.get(0))
                .optional()?
                .ok_or(AppError::NotFound)?;
            c.execute("DELETE FROM connections WHERE tenant_id = ?1 AND id = ?2", params![tid, id])?;
            audit(c, &tid, &uid, "connection.delete", &name, json!({"id": id}))?;
            Ok(())
        })
        .await?;
    st.mcp_pool.remove_conn(&ctx.tid, id);
    Ok(Json(json!({"ok": true})))
}

pub async fn test(State(st): State<AppState>, ctx: TenantCtx, Path((_, id)): Path<(String, i64)>) -> AppResult<Json<Value>> {
    ctx.require_admin()?;
    let conn = load_conn(&ctx.db, &ctx.tid, id).await?;
    let t0 = Instant::now();
    let (res, tools) = test_conn(&st, &ctx.tid, &conn).await;
    record_test(&ctx.db, &ctx.tid, id, &res, tools.as_ref()).await;
    let conn = load_conn(&ctx.db, &ctx.tid, id).await?;
    Ok(Json(json!({"ok": res.is_ok(), "result": res.as_ref().ok(), "error": res.as_ref().err(), "ms": t0.elapsed().as_millis() as u64, "connection": conn.to_json()})))
}

#[derive(Deserialize)]
pub struct CallReq {
    op: String,
    #[serde(default)]
    args: Value,
}

/// 管理者による試し実行（画面の「試しに実行」）
pub async fn call(State(st): State<AppState>, ctx: TenantCtx, Path((_, id)): Path<(String, i64)>, Json(r): Json<CallReq>) -> AppResult<Json<Value>> {
    ctx.require_admin()?;
    let conn = load_conn(&ctx.db, &ctx.tid, id).await?;
    let t0 = Instant::now();
    let res = invoke_conn(&st, &ctx.tid, &conn, &r.op, &r.args).await;
    log_call(&ctx, &conn, &r.op, "画面", &res).await;
    Ok(Json(json!({"ok": res.is_ok(), "result": res.as_ref().ok(), "error": res.as_ref().err(), "ms": t0.elapsed().as_millis() as u64})))
}

async fn log_call(ctx: &TenantCtx, conn: &Conn, op: &str, via: &str, res: &Result<Value, String>) {
    let (tid, uid, name, op, via, ok, id) = (ctx.tid.clone(), ctx.user.id.clone(), conn.name.clone(), op.to_string(), via.to_string(), res.is_ok(), conn.id);
    let _ = ctx.db.call(move |c| audit(c, &tid, &uid, "connection.call", &name, json!({"id": id, "op": op, "via": via, "ok": ok}))).await;
}

// ============================================================ AI エージェント（MCP・アシスタント）から使う

/// 「AI からの利用を許可」した連携先と、その操作の一覧
pub async fn agent_list(ctx: &TenantCtx) -> Result<Value, String> {
    let rows = load_all(&ctx.db, &ctx.tid).await.map_err(|_| "連携先を読み込めませんでした".to_string())?;
    let list: Vec<Value> = rows
        .iter()
        .filter(|c| c.allow_agents)
        .map(|c| {
            let ops: Vec<Value> = c
                .operations()
                .into_iter()
                .map(|o| {
                    let mut o = o;
                    if let Some(m) = o.as_object_mut() {
                        m.retain(|k, _| matches!(k.as_str(), "id" | "label" | "desc" | "params" | "input_schema" | "readonly"));
                    }
                    o
                })
                .collect();
            json!({"connection_id": c.id, "name": c.name, "service": entry(&c.connector).map(|e| e["name"].clone()), "kind": c.kind(), "operations": ops,
                   "note": if c.kind() == "mcp" && c.tools.is_null() { "ツール一覧が未取得です。管理者が外部連携の画面で接続テストを実行してください" } else { "" }})
        })
        .collect();
    Ok(json!({"connections": list, "hint": "call_connection で connection_id と operation（操作 ID / ツール名）、arguments を指定して実行します"}))
}

pub async fn agent_call(st: &AppState, ctx: &TenantCtx, args: &Value) -> Result<Value, String> {
    let id = args["connection_id"].as_i64().or_else(|| args["connection_id"].as_str().and_then(|s| s.parse().ok())).ok_or("connection_id が必要です")?;
    let op = args["operation"].as_str().unwrap_or("");
    let conn = load_conn(&ctx.db, &ctx.tid, id).await.map_err(|e| conn_err_string(e, id))?;
    if !conn.allow_agents {
        return Err("この連携先は AI からの利用が許可されていません（管理者が外部連携の画面で許可できます）".into());
    }
    let res = invoke_conn(st, &ctx.tid, &conn, op, &args["arguments"]).await;
    log_call(ctx, &conn, op, "AI エージェント", &res).await;
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_is_consistent() {
        let mut ids = std::collections::HashSet::new();
        for e in catalog().as_array().unwrap() {
            let id = e["id"].as_str().unwrap();
            assert!(ids.insert(id), "duplicate {id}");
            assert!(CATEGORIES.iter().any(|(c, _)| e["category"] == *c), "{id} category");
            let fields: Vec<&str> = e["fields"].as_array().unwrap().iter().map(|f| f["key"].as_str().unwrap()).collect();
            match e["kind"].as_str().unwrap() {
                "api" => {
                    let actions = e["actions"].as_array().unwrap();
                    assert!(!actions.is_empty(), "{id} actions");
                    if let Some(t) = e["test"]["action"].as_str() {
                        assert!(actions.iter().any(|a| a["id"] == t), "{id} test action");
                    }
                    for a in actions {
                        // 操作のテンプレートが参照する params.X は、すべて定義済みのパラメーター
                        let keys: Vec<&str> = a["params"].as_array().unwrap().iter().map(|p| p["key"].as_str().unwrap()).collect();
                        let s = a.to_string();
                        for m in s.split("{{params.").skip(1) {
                            let k = m.split("}}").next().unwrap();
                            assert!(keys.contains(&k), "{id}/{}: params.{k}", a["id"]);
                        }
                    }
                }
                "mcp" => assert!(matches!(e["transport"].as_str(), Some("http") | Some("stdio")), "{id} transport"),
                k => panic!("{id}: kind {k}"),
            }
            // config.X / secret.X は定義済みの項目
            let s = e.to_string();
            for pre in ["{{config.", "{{secret."] {
                for m in s.split(pre).skip(1) {
                    let k = m.split("}}").next().unwrap();
                    assert!(fields.contains(&k), "{id}: {pre}{k}");
                }
            }
        }
    }

    #[test]
    fn sse_and_params() {
        let sse = "event: message\ndata: {\"jsonrpc\":\"2.0\",\"method\":\"notifications/progress\"}\n\nevent: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{\"ok\":1}}\n\n";
        assert_eq!(parse_sse(sse, 3).unwrap()["result"]["ok"], 1);
        assert!(parse_sse(sse, 4).is_none());

        let action = json!({"params": [p("a", "A", true, "text", ""), p_default("b", "B", "text", "x", ""), p_select("c", "C", &["2:高", "3:中"], "3:中"), p("d", "D", false, "json", "")]});
        assert!(prepare_params(&action, &json!({})).is_err());
        let m = prepare_params(&action, &json!({"a": "1", "d": "{\"k\": [1]}"})).unwrap();
        assert_eq!(m["b"], "x");
        assert_eq!(m["c"], "3");
        assert_eq!(m["d"]["k"][0], 1);
        assert_eq!(form_encode(json!({"body": "a b&c=日本"}).as_object().unwrap()), "body=a+b%26c%3D%E6%97%A5%E6%9C%AC");
        assert_eq!(prune(json!({"a": "", "b": null, "c": {"d": ""}, "e": [""]})), json!({"c": {}, "e": [""]}));

        let mut kp = json!({"record": {"title": "x", "n": {"value": 1}}}).as_object().cloned().unwrap();
        pre_transform("kintone_record", &mut kp).unwrap();
        assert_eq!(kp["record"], json!({"title": {"value": "x"}, "n": {"value": 1}}));
        let mut zp = json!({"zipcode": "100-0001"}).as_object().cloned().unwrap();
        pre_transform("zipcode", &mut zp).unwrap();
        assert_eq!(zp["zipcode"], "1000001");
    }

    #[test]
    fn holiday_post() {
        let body = json!({"2026-01-01": "元日"});
        let pm = |d: &str, stop: &str| json!({"date": d, "weekend": "はい", "stop": stop}).as_object().cloned().unwrap();
        let o = post_transform("holiday", &pm("2026-01-01", "はい"), &body).unwrap();
        assert_eq!(o["is_holiday"], true);
        assert_eq!(o["name"], "元日");
        assert!(o["_stop"].is_string());
        // 2026-01-03 は土曜日
        let o = post_transform("holiday", &pm("2026-01-03", "いいえ"), &body).unwrap();
        assert_eq!(o["is_holiday"], true);
        assert!(o.get("_stop").is_none());
        let o = post_transform("holiday", &pm("2026-01-05", "はい"), &body).unwrap();
        assert_eq!(o["is_holiday"], false);
    }
}

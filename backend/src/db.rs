//! データストア層。
//!
//! Phase 0 では「テナントごとのローカルDB」方式を採用する:
//!   data/control.sqlite3          … ユーザー・テナント・所属・セッション（コントロールプレーン）
//!   data/tenants/{tenant_id}.sqlite3 … テナントの業務データ（アプリ・レコード等）
//!
//! テナントDBの全テーブルにも tenant_id を持たせ、全クエリで tenant_id を条件に含める。
//! これにより将来 Cloudflare D1（テナント単位DB）や共有PostgreSQL + RLS へ
//! スキーマ変更なしで移行できる。詳細は docs/architecture.md を参照。

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, RwLock},
    time::Duration,
};

use rusqlite::Connection;

use crate::{
    error::{AppError, AppResult},
    util::is_valid_id,
};

#[derive(Clone)]
pub struct Db {
    conn: Arc<Mutex<Connection>>,
}

impl Db {
    fn open(path: &Path, migrations: &[&str]) -> rusqlite::Result<Self> {
        let mut conn = Connection::open(path)?;
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON; PRAGMA synchronous=NORMAL;",
        )?;
        migrate(&mut conn, migrations)?;
        Ok(Db { conn: Arc::new(Mutex::new(conn)) })
    }

    /// ブロッキングなSQLite処理を専用スレッドで実行する
    pub async fn call<F, T>(&self, f: F) -> AppResult<T>
    where
        F: FnOnce(&mut Connection) -> AppResult<T> + Send + 'static,
        T: Send + 'static,
    {
        let c = self.conn.clone();
        tokio::task::spawn_blocking(move || {
            let mut g = c.lock().unwrap_or_else(|p| p.into_inner());
            f(&mut g)
        })
        .await
        .map_err(|e| AppError::Internal(format!("db task: {e}")))?
    }
}

fn migrate(conn: &mut Connection, migrations: &[&str]) -> rusqlite::Result<()> {
    let v: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    for (i, m) in migrations.iter().enumerate().skip(v.max(0) as usize) {
        let tx = conn.transaction()?;
        tx.execute_batch(m)?;
        tx.pragma_update(None, "user_version", (i + 1) as i64)?;
        tx.commit()?;
    }
    Ok(())
}

pub struct Store {
    root: PathBuf,
    pub control: Db,
    tenants: RwLock<HashMap<String, Db>>,
}

impl Store {
    pub fn open(root: &Path) -> rusqlite::Result<Self> {
        std::fs::create_dir_all(root.join("tenants")).ok();
        std::fs::create_dir_all(root.join("files")).ok();
        let control = Db::open(&root.join("control.sqlite3"), CONTROL_MIGRATIONS)?;
        Ok(Store { root: root.to_path_buf(), control, tenants: RwLock::new(HashMap::new()) })
    }

    pub fn tenant(&self, tid: &str) -> AppResult<Db> {
        if !is_valid_id(tid) {
            return Err(AppError::NotFound);
        }
        if let Some(db) = self.tenants.read().unwrap_or_else(|p| p.into_inner()).get(tid) {
            return Ok(db.clone());
        }
        let mut w = self.tenants.write().unwrap_or_else(|p| p.into_inner());
        if let Some(db) = w.get(tid) {
            return Ok(db.clone());
        }
        let path = self.root.join("tenants").join(format!("{tid}.sqlite3"));
        let db = Db::open(&path, TENANT_MIGRATIONS)?;
        w.insert(tid.to_string(), db.clone());
        Ok(db)
    }

    pub fn files_dir(&self, tid: &str) -> PathBuf {
        self.root.join("files").join(tid)
    }
}

pub const CONTROL_MIGRATIONS: &[&str] = &[r#"
CREATE TABLE users (
    id TEXT PRIMARY KEY,
    email TEXT NOT NULL UNIQUE COLLATE NOCASE,
    name TEXT NOT NULL,
    password_hash TEXT NOT NULL,
    created_at TEXT NOT NULL
);
CREATE TABLE tenants (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    created_at TEXT NOT NULL
);
CREATE TABLE memberships (
    tenant_id TEXT NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    role TEXT NOT NULL,
    created_at TEXT NOT NULL,
    PRIMARY KEY (tenant_id, user_id)
);
CREATE INDEX idx_memberships_user ON memberships(user_id);
CREATE TABLE sessions (
    token_hash TEXT PRIMARY KEY,
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    csrf TEXT NOT NULL,
    created_at TEXT NOT NULL,
    expires_at TEXT NOT NULL
);
CREATE INDEX idx_sessions_user ON sessions(user_id);
CREATE TABLE invites (
    token TEXT PRIMARY KEY,
    tenant_id TEXT NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
    role TEXT NOT NULL,
    created_by TEXT NOT NULL,
    created_at TEXT NOT NULL,
    expires_at TEXT NOT NULL,
    max_uses INTEGER NOT NULL,
    uses INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX idx_invites_tenant ON invites(tenant_id);
CREATE TABLE api_tokens (
    id TEXT PRIMARY KEY,
    token_hash TEXT NOT NULL UNIQUE,
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    tenant_id TEXT NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    created_at TEXT NOT NULL,
    last_used_at TEXT
);
"#];

pub const TENANT_MIGRATIONS: &[&str] = &[r#"
CREATE TABLE groups (
    id TEXT PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    name TEXT NOT NULL,
    created_at TEXT NOT NULL
);
CREATE TABLE group_members (
    tenant_id TEXT NOT NULL,
    group_id TEXT NOT NULL REFERENCES groups(id) ON DELETE CASCADE,
    user_id TEXT NOT NULL,
    PRIMARY KEY (group_id, user_id)
);
CREATE INDEX idx_group_members_user ON group_members(tenant_id, user_id);
CREATE TABLE apps (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    tenant_id TEXT NOT NULL,
    name TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    icon TEXT NOT NULL DEFAULT '',
    fields TEXT NOT NULL DEFAULT '[]',
    settings TEXT NOT NULL DEFAULT '{}',
    published INTEGER NOT NULL DEFAULT 1,
    created_by TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    revision INTEGER NOT NULL DEFAULT 1
);
CREATE INDEX idx_apps_tenant ON apps(tenant_id);
CREATE TABLE records (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    tenant_id TEXT NOT NULL,
    app_id INTEGER NOT NULL REFERENCES apps(id) ON DELETE CASCADE,
    data TEXT NOT NULL,
    search_text TEXT NOT NULL DEFAULT '',
    status TEXT,
    assignees TEXT NOT NULL DEFAULT '[]',
    created_by TEXT NOT NULL,
    updated_by TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    revision INTEGER NOT NULL DEFAULT 1
);
CREATE INDEX idx_records_app ON records(tenant_id, app_id, id);
CREATE INDEX idx_records_app_updated ON records(tenant_id, app_id, updated_at);
CREATE INDEX idx_records_app_status ON records(tenant_id, app_id, status);
CREATE TABLE record_history (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    tenant_id TEXT NOT NULL,
    app_id INTEGER NOT NULL,
    record_id INTEGER NOT NULL,
    user_id TEXT NOT NULL,
    action TEXT NOT NULL,
    detail TEXT NOT NULL DEFAULT '{}',
    created_at TEXT NOT NULL
);
CREATE INDEX idx_history_record ON record_history(tenant_id, app_id, record_id);
CREATE TABLE comments (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    tenant_id TEXT NOT NULL,
    app_id INTEGER NOT NULL,
    record_id INTEGER NOT NULL,
    user_id TEXT NOT NULL,
    body TEXT NOT NULL,
    mentions TEXT NOT NULL DEFAULT '[]',
    created_at TEXT NOT NULL
);
CREATE INDEX idx_comments_record ON comments(tenant_id, app_id, record_id);
CREATE TABLE views (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    tenant_id TEXT NOT NULL,
    app_id INTEGER NOT NULL REFERENCES apps(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    kind TEXT NOT NULL DEFAULT 'list',
    config TEXT NOT NULL DEFAULT '{}',
    shared INTEGER NOT NULL DEFAULT 1,
    owner_id TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX idx_views_app ON views(tenant_id, app_id);
CREATE TABLE files (
    id TEXT PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    app_id INTEGER NOT NULL,
    name TEXT NOT NULL,
    mime TEXT NOT NULL,
    size INTEGER NOT NULL,
    created_by TEXT NOT NULL,
    created_at TEXT NOT NULL
);
CREATE INDEX idx_files_app ON files(tenant_id, app_id);
CREATE TABLE notifications (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    tenant_id TEXT NOT NULL,
    user_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    title TEXT NOT NULL,
    body TEXT NOT NULL DEFAULT '',
    link TEXT NOT NULL DEFAULT '{}',
    is_read INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL
);
CREATE INDEX idx_notifications_user ON notifications(tenant_id, user_id, is_read, id);
CREATE TABLE audit_logs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    tenant_id TEXT NOT NULL,
    user_id TEXT NOT NULL,
    action TEXT NOT NULL,
    target TEXT NOT NULL DEFAULT '',
    detail TEXT NOT NULL DEFAULT '{}',
    created_at TEXT NOT NULL
);
CREATE INDEX idx_audit_tenant ON audit_logs(tenant_id, id);
"#];

/// 監査ログを書き込む（テナントDB）
pub fn audit(
    conn: &Connection,
    tid: &str,
    uid: &str,
    action: &str,
    target: &str,
    detail: serde_json::Value,
) -> AppResult<()> {
    conn.execute(
        "INSERT INTO audit_logs (tenant_id, user_id, action, target, detail, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        rusqlite::params![tid, uid, action, target, detail.to_string(), crate::util::now()],
    )?;
    Ok(())
}

/// アプリ内通知を作成する（except の本人には送らない）
pub fn notify(
    conn: &Connection,
    tid: &str,
    users: &[String],
    except: &str,
    kind: &str,
    title: &str,
    body: &str,
    link: serde_json::Value,
) -> AppResult<()> {
    let now = crate::util::now();
    let mut seen = std::collections::HashSet::new();
    for u in users {
        if u == except || !seen.insert(u.clone()) {
            continue;
        }
        conn.execute(
            "INSERT INTO notifications (tenant_id, user_id, kind, title, body, link, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            rusqlite::params![tid, u, kind, title, body, link.to_string(), now],
        )?;
    }
    Ok(())
}

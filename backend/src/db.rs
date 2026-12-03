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
    sync::{
        atomic::{AtomicU64, AtomicUsize, Ordering},
        Arc, Mutex, RwLock,
    },
    time::Duration,
};

use rusqlite::Connection;

use crate::{
    error::{AppError, AppResult},
    util::is_valid_id,
};

/// 1つのSQLiteファイルへの接続群。
/// 書き込みは単一の writer 接続で直列化し、読み取りは WAL を活かして複数の reader 接続で並列に処理する。
#[derive(Clone)]
pub struct Db {
    inner: Arc<DbInner>,
}

struct DbInner {
    writer: Mutex<Connection>,
    readers: Vec<Mutex<Connection>>,
    next: AtomicUsize,
    last_used: AtomicU64,
}

static CLOCK: AtomicU64 = AtomicU64::new(0);

fn configure(conn: &Connection) -> rusqlite::Result<()> {
    conn.busy_timeout(Duration::from_secs(5))?;
    conn.execute_batch(
        "PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON; PRAGMA synchronous=NORMAL; \
         PRAGMA temp_store=MEMORY; PRAGMA cache_size=-16000; PRAGMA mmap_size=268435456;",
    )?;
    Ok(())
}

impl Db {
    fn open(path: &Path, migrations: &[&str], readers: usize) -> rusqlite::Result<Self> {
        let mut conn = Connection::open(path)?;
        configure(&conn)?;
        migrate(&mut conn, migrations)?;
        let mut rs = Vec::with_capacity(readers);
        for _ in 0..readers {
            let r = Connection::open_with_flags(
                path,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )?;
            configure(&r)?;
            r.execute_batch("PRAGMA query_only=1;")?;
            rs.push(Mutex::new(r));
        }
        Ok(Db {
            inner: Arc::new(DbInner {
                writer: Mutex::new(conn),
                readers: rs,
                next: AtomicUsize::new(0),
                last_used: AtomicU64::new(CLOCK.fetch_add(1, Ordering::Relaxed)),
            }),
        })
    }

    fn touch(&self) {
        self.inner.last_used.store(CLOCK.fetch_add(1, Ordering::Relaxed), Ordering::Relaxed);
    }

    /// 書き込みを含む処理（writer 接続で直列実行）
    pub async fn call<F, T>(&self, f: F) -> AppResult<T>
    where
        F: FnOnce(&mut Connection) -> AppResult<T> + Send + 'static,
        T: Send + 'static,
    {
        self.touch();
        let inner = self.inner.clone();
        tokio::task::spawn_blocking(move || {
            let mut g = inner.writer.lock().unwrap_or_else(|p| p.into_inner());
            f(&mut g)
        })
        .await
        .map_err(|e| AppError::Internal(format!("db task: {e}")))?
    }

    /// 読み取り専用の処理（reader 接続プールで並列実行）
    pub async fn read<F, T>(&self, f: F) -> AppResult<T>
    where
        F: FnOnce(&mut Connection) -> AppResult<T> + Send + 'static,
        T: Send + 'static,
    {
        if self.inner.readers.is_empty() {
            return self.call(f).await;
        }
        self.touch();
        let inner = self.inner.clone();
        tokio::task::spawn_blocking(move || {
            let n = inner.readers.len();
            let start = inner.next.fetch_add(1, Ordering::Relaxed) % n;
            // 空いている接続を優先し、全て使用中なら順番待ち
            for i in 0..n {
                if let Ok(mut g) = inner.readers[(start + i) % n].try_lock() {
                    return f(&mut g);
                }
            }
            let mut g = inner.readers[start].lock().unwrap_or_else(|p| p.into_inner());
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
    readers: usize,
    max_open: usize,
}

impl Store {
    /// readers: 1DBあたりの読み取り接続数 / max_open: 同時に開いておくテナントDBの上限（LRUで閉じる）
    pub fn open(root: &Path, readers: usize, max_open: usize) -> rusqlite::Result<Self> {
        std::fs::create_dir_all(root.join("tenants")).ok();
        std::fs::create_dir_all(root.join("files")).ok();
        let control = Db::open(&root.join("control.sqlite3"), CONTROL_MIGRATIONS, readers.max(2) * 2)?;
        Ok(Store {
            root: root.to_path_buf(),
            control,
            tenants: RwLock::new(HashMap::new()),
            readers,
            max_open: max_open.max(1),
        })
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
        let db = Db::open(&path, TENANT_MIGRATIONS, self.readers)?;
        {
            let c = db.inner.writer.lock().unwrap_or_else(|p| p.into_inner());
            crate::search::ensure_all(&c, tid)?;
        }
        // 開いているテナントDBが上限を超えたら、最も長く使われていないものを閉じる
        // （他のリクエストが保持中の Db は Arc により使用終了まで生き続ける）
        while w.len() >= self.max_open {
            let oldest = w
                .iter()
                .min_by_key(|(_, d)| d.inner.last_used.load(Ordering::Relaxed))
                .map(|(k, _)| k.clone());
            match oldest {
                Some(k) => {
                    w.remove(&k);
                }
                None => break,
            }
        }
        w.insert(tid.to_string(), db.clone());
        Ok(db)
    }

    pub fn tenant_db_size(&self, tid: &str) -> u64 {
        if !is_valid_id(tid) {
            return 0;
        }
        ["", "-wal"].iter().filter_map(|s| std::fs::metadata(self.root.join("tenants").join(format!("{tid}.sqlite3{s}"))).ok()).map(|m| m.len()).sum()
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
"#,
// v2: パスワード再設定
r#"
CREATE TABLE password_resets (
    token_hash TEXT PRIMARY KEY,
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at TEXT NOT NULL,
    expires_at TEXT NOT NULL,
    used INTEGER NOT NULL DEFAULT 0
);
"#,
// v3: 自動化のスケジュール実行と受信 Webhook の索引（テナントDBを開かずに探すため）
r#"
CREATE TABLE automation_schedules (
    tenant_id TEXT NOT NULL,
    automation_id INTEGER NOT NULL,
    spec TEXT NOT NULL,
    next_run_at TEXT NOT NULL,
    PRIMARY KEY (tenant_id, automation_id)
);
CREATE INDEX idx_sched_next ON automation_schedules(next_run_at);
CREATE TABLE automation_hooks (
    token_hash TEXT PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    automation_id INTEGER NOT NULL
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
"#,
// v2: 全文検索（FTS5 trigram）。search_text 列の内容を移し、列は空にする
r#"
CREATE VIRTUAL TABLE records_fts USING fts5(body, tokenize = 'trigram');
INSERT INTO records_fts (rowid, body) SELECT id, search_text FROM records;
UPDATE records SET search_text = '';
"#,
// v3: 複数値（チェックボックス・ユーザー選択・作業者）の索引表。概念モデルの RecordValue に相当
r#"
CREATE TABLE record_multi (
    tenant_id TEXT NOT NULL,
    app_id INTEGER NOT NULL,
    record_id INTEGER NOT NULL,
    code TEXT NOT NULL,
    value TEXT NOT NULL
);
CREATE INDEX idx_multi_lookup ON record_multi(tenant_id, app_id, code, value, record_id);
CREATE INDEX idx_multi_record ON record_multi(record_id);
INSERT INTO record_multi (tenant_id, app_id, record_id, code, value)
    SELECT r.tenant_id, r.app_id, r.id, j.key, je.value
    FROM records r, json_each(r.data) j, json_each(j.value) je
    WHERE j.type = 'array' AND je.type = 'text';
INSERT INTO record_multi (tenant_id, app_id, record_id, code, value)
    SELECT r.tenant_id, r.app_id, r.id, '$assignee', j.value FROM records r, json_each(r.assignees) j;
"#,
// v4: 添付ファイルと所属レコードの紐付け（レコード単位の権限でダウンロードを判定する）
r#"
ALTER TABLE files ADD COLUMN record_id INTEGER;
UPDATE files SET record_id = (
    SELECT r.id FROM records r, json_each(r.data) j, json_each(j.value) f
    WHERE r.app_id = files.app_id AND j.type = 'array' AND f.type = 'object' AND json_extract(f.value, '$.id') = files.id
    LIMIT 1
);
CREATE INDEX idx_files_record ON files(record_id);
"#,
// v5: Webhook・メール配信のアウトボックス、配信ログ、通知設定
r#"
CREATE TABLE outbox (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    tenant_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    payload TEXT NOT NULL,
    attempts INTEGER NOT NULL DEFAULT 0,
    next_at TEXT NOT NULL,
    last_error TEXT,
    created_at TEXT NOT NULL
);
CREATE INDEX idx_outbox_next ON outbox(next_at);
CREATE TABLE webhook_deliveries (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    tenant_id TEXT NOT NULL,
    app_id INTEGER NOT NULL,
    webhook_id TEXT NOT NULL,
    event TEXT NOT NULL,
    url TEXT NOT NULL,
    status INTEGER,
    error TEXT,
    attempts INTEGER NOT NULL,
    created_at TEXT NOT NULL
);
CREATE INDEX idx_wh_deliveries ON webhook_deliveries(tenant_id, app_id, id);
CREATE TABLE notification_prefs (
    tenant_id TEXT NOT NULL,
    user_id TEXT NOT NULL,
    email_assigned INTEGER NOT NULL DEFAULT 1,
    email_mention INTEGER NOT NULL DEFAULT 1,
    email_comment INTEGER NOT NULL DEFAULT 0,
    email_status INTEGER NOT NULL DEFAULT 1,
    PRIMARY KEY (tenant_id, user_id)
);
"#,
// v6: 自動化（ワークフロー）・実行履歴・AI 設定
r#"
CREATE TABLE automations (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    tenant_id TEXT NOT NULL,
    app_id INTEGER NOT NULL,
    name TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    enabled INTEGER NOT NULL DEFAULT 1,
    trigger TEXT NOT NULL,
    conditions TEXT NOT NULL DEFAULT '[]',
    steps TEXT NOT NULL DEFAULT '[]',
    created_by TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    last_run_at TEXT,
    last_status TEXT,
    run_count INTEGER NOT NULL DEFAULT 0,
    hook_token TEXT
);
CREATE INDEX idx_automations_app ON automations(tenant_id, app_id);
CREATE TABLE automation_runs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    tenant_id TEXT NOT NULL,
    automation_id INTEGER NOT NULL,
    app_id INTEGER,
    record_id INTEGER,
    event TEXT NOT NULL,
    status TEXT NOT NULL,
    started_at TEXT NOT NULL,
    finished_at TEXT,
    duration_ms INTEGER,
    steps TEXT NOT NULL DEFAULT '[]',
    error TEXT
);
CREATE INDEX idx_runs_auto ON automation_runs(tenant_id, automation_id, id);
CREATE INDEX idx_runs_time ON automation_runs(tenant_id, started_at);
CREATE TABLE ai_settings (
    tenant_id TEXT PRIMARY KEY,
    settings TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
"#,
r#"
CREATE TABLE secrets (
    tenant_id TEXT NOT NULL,
    name TEXT NOT NULL,
    value TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    updated_by TEXT NOT NULL,
    PRIMARY KEY (tenant_id, name)
);
CREATE TABLE ai_logs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    tenant_id TEXT NOT NULL,
    purpose TEXT NOT NULL,
    provider TEXT NOT NULL,
    model TEXT NOT NULL,
    ok INTEGER NOT NULL,
    error TEXT,
    ms INTEGER NOT NULL,
    prompt_chars INTEGER NOT NULL,
    output_chars INTEGER NOT NULL,
    created_at TEXT NOT NULL
);
CREATE INDEX idx_ai_logs ON ai_logs(tenant_id, id);
"#,
r#"
-- 外部連携（コネクション）: 認証情報は secrets 列にだけ保存し、API では返さない
CREATE TABLE connections (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    tenant_id TEXT NOT NULL,
    name TEXT NOT NULL,
    connector TEXT NOT NULL,
    config TEXT NOT NULL DEFAULT '{}',
    secrets TEXT NOT NULL DEFAULT '{}',
    allow_agents INTEGER NOT NULL DEFAULT 0,
    tools TEXT,
    last_test_at TEXT,
    last_test_ok INTEGER,
    last_error TEXT,
    created_by TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX idx_connections ON connections(tenant_id, id);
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
        crate::outbox::mail_notification(conn, tid, u, kind, title, body, &link)?;
    }
    Ok(())
}

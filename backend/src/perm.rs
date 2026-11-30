//! 認可（RBAC）: テナントロール × アプリ権限 × レコード閲覧範囲

use rusqlite::Connection;
use serde::Serialize;

use crate::{error::AppResult, model::AppRow};

#[derive(Clone, Debug)]
pub struct Actor {
    pub uid: String,
    pub role: String,
    pub groups: Vec<String>,
}

impl Actor {
    pub fn is_admin(&self) -> bool {
        self.role == "owner" || self.role == "admin"
    }
}

#[derive(Serialize, Clone, Copy, Debug, Default)]
pub struct AppPerms {
    pub view: bool,
    pub add: bool,
    pub edit: bool,
    pub delete: bool,
    pub manage: bool,
}

impl AppPerms {
    fn all() -> Self {
        AppPerms { view: true, add: true, edit: true, delete: true, manage: true }
    }
}

/// アプリに対する権限を計算する。
/// テナント管理者・アプリ作成者は全権限。それ以外は権限エントリの和集合。
/// 非公開アプリは管理権限を持つ人のみ利用可能。
pub fn compute(actor: &Actor, app: &AppRow) -> AppPerms {
    if actor.is_admin() || app.created_by == actor.uid {
        return AppPerms::all();
    }
    let mut p = AppPerms::default();
    for e in &app.settings.permissions {
        let hit = match e.subject_type.as_str() {
            "everyone" => true,
            "user" => e.id.as_deref() == Some(actor.uid.as_str()),
            "group" => e.id.as_ref().map(|g| actor.groups.contains(g)).unwrap_or(false),
            _ => false,
        };
        if hit {
            p.view |= e.view || e.add || e.edit || e.delete || e.manage;
            p.add |= e.add;
            p.edit |= e.edit;
            p.delete |= e.delete;
            p.manage |= e.manage;
        }
    }
    if p.manage {
        return AppPerms::all();
    }
    if !app.published {
        return AppPerms::default();
    }
    p
}

/// レコード単位の閲覧範囲
#[derive(Clone, Debug)]
pub enum Access {
    All,
    /// 作成者本人＋作業者
    Own { uid: String },
    /// 作成者と同じグループのメンバー＋作業者
    Group { uid: String, peers: Vec<String> },
}

impl Access {
    pub fn build(conn: &Connection, tid: &str, actor: &Actor, app: &AppRow, perms: &AppPerms) -> AppResult<Self> {
        if perms.manage {
            return Ok(Access::All);
        }
        Ok(match app.settings.record_access.as_str() {
            "creator" => Access::Own { uid: actor.uid.clone() },
            "creator_group" => {
                let mut peers = vec![actor.uid.clone()];
                if !actor.groups.is_empty() {
                    let groups = serde_json::to_string(&actor.groups)?;
                    let mut st = conn.prepare(
                        "SELECT DISTINCT user_id FROM group_members WHERE tenant_id = ?1 AND group_id IN (SELECT value FROM json_each(?2))",
                    )?;
                    let rows = st.query_map(rusqlite::params![tid, groups], |r| r.get::<_, String>(0))?;
                    for r in rows {
                        peers.push(r?);
                    }
                }
                Access::Group { uid: actor.uid.clone(), peers }
            }
            _ => Access::All,
        })
    }

    pub fn sql(&self, params: &mut Vec<rusqlite::types::Value>) -> String {
        use rusqlite::types::Value as V;
        match self {
            Access::All => "1=1".into(),
            Access::Own { uid } => {
                params.push(V::Text(uid.clone()));
                params.push(V::Text(uid.clone()));
                "(records.created_by = ? OR EXISTS (SELECT 1 FROM json_each(records.assignees) WHERE value = ?))".into()
            }
            Access::Group { uid, peers } => {
                params.push(V::Text(serde_json::to_string(peers).unwrap_or_else(|_| "[]".into())));
                params.push(V::Text(uid.clone()));
                "(records.created_by IN (SELECT value FROM json_each(?)) OR EXISTS (SELECT 1 FROM json_each(records.assignees) WHERE value = ?))".into()
            }
        }
    }

    pub fn can_see(&self, created_by: &str, assignees: &[String]) -> bool {
        match self {
            Access::All => true,
            Access::Own { uid } => created_by == uid || assignees.contains(uid),
            Access::Group { uid, peers } => peers.iter().any(|p| p == created_by) || assignees.contains(uid),
        }
    }
}

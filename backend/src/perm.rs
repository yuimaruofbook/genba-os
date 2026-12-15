//! 認可（RBAC）: テナントロール × アプリ権限 × レコード閲覧範囲

use std::collections::HashSet;

use rusqlite::Connection;
use serde::Serialize;
use serde_json::{Map, Value};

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
        if subject_hits(actor, &e.subject_type, e.id.as_deref()) {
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

fn subject_hits(actor: &Actor, subject_type: &str, id: Option<&str>) -> bool {
    match subject_type {
        "everyone" => true,
        "user" => id == Some(actor.uid.as_str()),
        "group" => id.map(|g| actor.groups.iter().any(|x| x == g)).unwrap_or(false),
        _ => false,
    }
}

/// 項目単位の権限: 見せない項目と、見えるが編集できない項目
#[derive(Clone, Debug, Default)]
pub struct FieldPerms {
    pub hidden: HashSet<String>,
    pub readonly: HashSet<String>,
}

impl FieldPerms {
    /// アプリの管理権限を持つ人は全項目を編集できる。それ以外は項目ごとの権限の最初に当てはまった行を使い、
    /// どれにも当てはまらなければ見せない。
    pub fn compute(actor: &Actor, app: &AppRow, perms: &AppPerms) -> Self {
        let mut fp = FieldPerms::default();
        if perms.manage {
            return fp;
        }
        for f in app.fields.iter().filter(|f| !f.access.is_empty()) {
            let level = f
                .access
                .iter()
                .find(|a| subject_hits(actor, &a.subject_type, a.id.as_deref()))
                .map(|a| a.level.as_str())
                .unwrap_or("none");
            match level {
                "edit" => {}
                "view" => {
                    fp.readonly.insert(f.code.clone());
                }
                _ => {
                    fp.hidden.insert(f.code.clone());
                }
            }
        }
        fp
    }

    pub fn is_empty(&self) -> bool {
        self.hidden.is_empty() && self.readonly.is_empty()
    }

    /// 利用者に見せるアプリ定義（見せない項目を除く）。絞り込み・並び替え・集計・CSV の対象もこれで決まる
    pub fn visible_app(&self, app: &AppRow) -> AppRow {
        if self.hidden.is_empty() {
            return app.clone();
        }
        let mut a = app.clone();
        a.fields.retain(|f| !self.hidden.contains(&f.code));
        if a.settings.title_field.as_ref().map(|t| self.hidden.contains(t)).unwrap_or(false) {
            a.settings.title_field = None;
        }
        a
    }

    /// レコードの値から見せない項目を取り除く
    pub fn redact(&self, data: &mut Map<String, Value>) {
        for code in &self.hidden {
            data.remove(code);
        }
    }

    /// 変更履歴の詳細（{"changes": {code: {from, to}}}）から見せない項目を取り除く
    pub fn redact_history(&self, detail: &mut Value) {
        if let Some(ch) = detail.get_mut("changes").and_then(Value::as_object_mut) {
            for code in &self.hidden {
                ch.remove(code);
            }
        }
    }

    pub fn to_json(&self) -> Value {
        let mut h: Vec<&String> = self.hidden.iter().collect();
        let mut r: Vec<&String> = self.readonly.iter().collect();
        h.sort();
        r.sort();
        serde_json::json!({"hidden": h, "readonly": r})
    }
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

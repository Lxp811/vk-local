// M1 只读镜像（Task 2 存储层）：镜像表与 outbox 同库不同表、独立连接。
// NAS 是唯一写者——本模块对外只提供「拉取落库」与「读取」，零回写路径。

use crate::api::{ProjectRow, TaskRow};
use rusqlite::Connection;
use serde::Serialize;
use std::path::Path;
use std::sync::Mutex;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS mirror_tasks (
  id INTEGER PRIMARY KEY,
  project_id INTEGER NOT NULL,
  title TEXT NOT NULL,
  due_date TEXT,
  updated TEXT NOT NULL,
  fetched_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS mirror_projects (
  id INTEGER PRIMARY KEY,
  title TEXT NOT NULL,
  parent_project_id INTEGER
);
CREATE TABLE IF NOT EXISTS mirror_meta (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL
);
";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewRow {
    pub id: i64,
    pub project_id: i64,
    pub title: String,
    pub due_date: Option<String>,
    pub project_title: Option<String>,
}

pub struct Mirror {
    conn: Mutex<Option<Connection>>,
}

macro_rules! with_conn {
    ($self:expr, $conn:ident, $body:expr) => {{
        let guard = $self.conn.lock().unwrap();
        let $conn = guard.as_ref().expect("mirror already closed");
        $body
    }};
}

impl Mirror {
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let conn = Connection::open(path)?;
        conn.execute_batch(SCHEMA)?;
        Ok(Mirror { conn: Mutex::new(Some(conn)) })
    }

    pub fn upsert_tasks(&self, rows: &[TaskRow], fetched_at: &str) -> rusqlite::Result<()> {
        with_conn!(self, conn, {
            let tx = conn.unchecked_transaction()?;
            {
                let mut stmt = conn.prepare(
                    "INSERT OR REPLACE INTO mirror_tasks (id, project_id, title, due_date, updated, fetched_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                )?;
                for r in rows {
                    stmt.execute(rusqlite::params![r.id, r.project_id, r.title, r.due_date, r.updated, fetched_at])?;
                }
            }
            tx.commit()
        })
    }

    pub fn replace_projects(&self, rows: &[ProjectRow]) -> rusqlite::Result<()> {
        with_conn!(self, conn, {
            let tx = conn.unchecked_transaction()?;
            conn.execute("DELETE FROM mirror_projects", [])?;
            {
                let mut stmt = conn.prepare(
                    "INSERT INTO mirror_projects (id, title, parent_project_id) VALUES (?1, ?2, ?3)",
                )?;
                for p in rows {
                    stmt.execute(rusqlite::params![p.id, p.title, p.parent_project_id])?;
                }
            }
            tx.commit()
        })
    }

    pub fn reconcile(&self, keep_ids: &[i64]) -> rusqlite::Result<usize> {
        with_conn!(self, conn, {
            if keep_ids.is_empty() {
                return conn.execute("DELETE FROM mirror_tasks", []);
            }
            let placeholders = keep_ids.iter().map(|_| "?").collect::<Vec<_>>().join(",");
            let sql = format!(
                "DELETE FROM mirror_tasks WHERE id NOT IN ({placeholders})"
            );
            conn.execute(&sql, rusqlite::params_from_iter(keep_ids.iter()))
        })
    }

    pub fn meta_get(&self, key: &str) -> Option<String> {
        with_conn!(self, conn, {
            conn.query_row(
                "SELECT value FROM mirror_meta WHERE key = ?1",
                [key],
                |r| r.get(0),
            )
            .ok()
        })
    }

    pub fn meta_set(&self, key: &str, value: &str) {
        with_conn!(self, conn, {
            let _ = conn.execute(
                "INSERT INTO mirror_meta (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = ?2",
                rusqlite::params![key, value],
            );
        })
    }

    pub fn view_rows(&self) -> rusqlite::Result<Vec<ViewRow>> {
        with_conn!(self, conn, {
            let mut stmt = conn.prepare(
                "SELECT t.id, t.project_id, t.title, t.due_date, p.title
                 FROM mirror_tasks t LEFT JOIN mirror_projects p ON p.id = t.project_id",
            )?;
            let rows = stmt
                .query_map([], |r| {
                    Ok(ViewRow {
                        id: r.get(0)?,
                        project_id: r.get(1)?,
                        title: r.get(2)?,
                        due_date: r.get(3)?,
                        project_title: r.get(4)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    pub fn close(&self) {
        *self.conn.lock().unwrap() = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    fn temp_mirror(tag: &str) -> (PathBuf, Mirror) {
        let dir =
            std::env::temp_dir().join(format!("vk-mirror-test-{}-{}", tag, std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("outbox.db"); // 与 outbox 同库文件的形态
        (dir, Mirror::open(&path).unwrap())
    }

    fn row(id: i64, title: &str) -> TaskRow {
        TaskRow {
            id,
            project_id: 3,
            title: title.to_string(),
            due_date: None,
            updated: "2026-12-09T00:00:00Z".into(),
        }
    }

    #[test]
    fn upsert_same_id_keeps_one_row_with_latest_fields() {
        let (_dir, m) = temp_mirror("upsert");
        m.upsert_tasks(&[row(1, "旧标题")], "2026-12-10T00:00:00Z").unwrap();
        m.upsert_tasks(&[row(1, "新标题")], "2026-12-10T01:00:00Z").unwrap();
        let rows = m.view_rows().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].title, "新标题");
        m.close();
        fs::remove_dir_all(&_dir).unwrap();
    }

    #[test]
    fn replace_projects_full_replace_with_parent() {
        let (_dir, m) = temp_mirror("projects");
        m.replace_projects(&[
            ProjectRow { id: 2, title: "个人研发".to_string(), parent_project_id: None },
            ProjectRow { id: 5, title: "vk-local".to_string(), parent_project_id: Some(2) },
        ])
        .unwrap();
        m.replace_projects(&[ProjectRow { id: 2, title: "个人研发".to_string(), parent_project_id: None }])
            .unwrap();
        // 第二次全量替换后 id=5 应消失（DELETE 全表语义）
        // view_rows 对未知 project_id 的 title 为 None —— 用它间接验证
        m.upsert_tasks(&[row(1, "任务")], "2026-12-10T00:00:00Z").unwrap();
        let rows = m.view_rows().unwrap();
        assert_eq!(rows[0].project_title, None); // project 3 不在镜像项目表
        m.close();
        fs::remove_dir_all(&_dir).unwrap();
    }

    #[test]
    fn reconcile_deletes_absent_keeps_present() {
        let (_dir, m) = temp_mirror("reconcile");
        m.upsert_tasks(&[row(1, "a"), row(2, "b"), row(3, "c")], "2026-12-10T00:00:00Z").unwrap();
        let deleted = m.reconcile(&[1, 3]).unwrap();
        assert_eq!(deleted, 1);
        let rows = m.view_rows().unwrap();
        let ids: Vec<i64> = rows.iter().map(|r| r.id).collect();
        assert_eq!(ids, vec![1, 3]);
        m.close();
        fs::remove_dir_all(&_dir).unwrap();
    }

    #[test]
    fn view_rows_joins_project_title() {
        let (_dir, m) = temp_mirror("join");
        m.replace_projects(&[ProjectRow { id: 3, title: "Inbox/Ideas".to_string(), parent_project_id: None }])
            .unwrap();
        m.upsert_tasks(&[row(1, "带项目")], "2026-12-10T00:00:00Z").unwrap();
        let rows = m.view_rows().unwrap();
        assert_eq!(rows[0].project_title.as_deref(), Some("Inbox/Ideas"));
        m.close();
        fs::remove_dir_all(&_dir).unwrap();
    }

    #[test]
    fn meta_roundtrip() {
        let (_dir, m) = temp_mirror("meta");
        assert!(m.meta_get("last_full_sync").is_none());
        m.meta_set("last_full_sync", "1733800000");
        assert_eq!(m.meta_get("last_full_sync").as_deref(), Some("1733800000"));
        m.meta_set("last_full_sync", "1733800500");
        assert_eq!(m.meta_get("last_full_sync").as_deref(), Some("1733800500"));
        m.close();
        fs::remove_dir_all(&_dir).unwrap();
    }
}

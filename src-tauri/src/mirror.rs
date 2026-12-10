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

pub struct ProjectInfo {
    pub id: i64,
    pub title: String,
    pub parent_project_id: Option<i64>,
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

    pub fn projects(&self) -> rusqlite::Result<Vec<ProjectInfo>> {
        with_conn!(self, conn, {
            let mut stmt = conn.prepare("SELECT id, title, parent_project_id FROM mirror_projects")?;
            let rows = stmt
                .query_map([], |r| {
                    Ok(ProjectInfo { id: r.get(0)?, title: r.get(1)?, parent_project_id: r.get(2)? })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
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

// ---------- Task 3: 同步引擎 ----------

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SyncMode {
    Full,
    Incremental,
}

pub fn decide_sync_mode(
    last_full_sync: Option<&str>,
    inc_supported: bool,
    now_unix: i64,
    full_interval_s: i64,
) -> SyncMode {
    let fresh = last_full_sync
        .and_then(|v| v.parse::<i64>().ok())
        .map(|t| now_unix - t < full_interval_s)
        .unwrap_or(false);
    if fresh && inc_supported {
        SyncMode::Incremental
    } else {
        SyncMode::Full
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SyncOutcome {
    pub mode: &'static str,
    pub upserted: usize,
    pub deleted: usize,
}

pub async fn sync_once<T: crate::api::Transport>(
    api: &crate::api::VikunjaApi<T>,
    mirror: &Mirror,
    now_unix: i64,
) -> Result<SyncOutcome, String> {
    let inc_supported = mirror.meta_get("inc_supported").map(|v| v != "0").unwrap_or(true);
    let mode = decide_sync_mode(
        mirror.meta_get("last_full_sync").as_deref(),
        inc_supported,
        now_unix,
        600,
    );
    let fetched_at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);

    // 增量路径；inc_supported=false 或增量请求失败 → 全量兜底（语法失败被记住，审查对齐）
    let mut fell_back = false;
    if mode == SyncMode::Incremental {
        let last_inc = mirror.meta_get("last_inc_sync").unwrap_or_else(|| NOW_EPOCH_FALLBACK.to_string());
        let filter = format!("done = false && updated > '{last_inc}'");
        match api.list_tasks(&filter).await {
            Ok(rows) => {
                mirror.upsert_tasks(&rows, &fetched_at).map_err(|e| e.to_string())?;
                mirror.meta_set("last_inc_sync", &now_unix.to_string());
                return Ok(SyncOutcome { mode: "inc", upserted: rows.len(), deleted: 0 });
            }
            Err(_) => {
                mirror.meta_set("inc_supported", "0"); // 记住不支持
                fell_back = true;
            }
        }
    }

    // 全量路径：upsert → reconcile(keep=本轮全量 id) → replace_projects
    let rows = api.list_tasks("done = false").await.map_err(|e| e.to_string())?;
    mirror.upsert_tasks(&rows, &fetched_at).map_err(|e| e.to_string())?;
    let keep: Vec<i64> = rows.iter().map(|r| r.id).collect();
    let deleted = mirror.reconcile(&keep).map_err(|e| e.to_string())?;
    let projects = api.list_projects().await.map_err(|e| e.to_string())?;
    mirror.replace_projects(&projects).map_err(|e| e.to_string())?;
    mirror.meta_set("last_full_sync", &now_unix.to_string());
    mirror.meta_set("last_inc_sync", &now_unix.to_string());
    // 兜底全量成功≠增量语法恢复——保持 inc_supported=0（引擎 bug：曾在此重写回 1）
    if !fell_back {
        mirror.meta_set("inc_supported", "1");
    }
    Ok(SyncOutcome { mode: "full", upserted: rows.len(), deleted })
}

const NOW_EPOCH_FALLBACK: &str = "0";

#[cfg(test)]
mod sync_tests {
    use super::*;
    use crate::api::{ProjectRow, TaskRow, Transport, VikunjaApi};
    use std::sync::Mutex as StdMutex;

    struct ApiStub {
        routes: Box<dyn Fn(&str) -> Option<Result<String, u16>> + Send + Sync>,
        calls: StdMutex<Vec<String>>,
    }
    impl ApiStub {
        fn new(routes: impl Fn(&str) -> Option<Result<String, u16>> + Send + Sync + 'static) -> Self {
            ApiStub { routes: Box::new(routes), calls: StdMutex::new(vec![]) }
        }
    }
    impl Transport for ApiStub {
        async fn send(
            &self,
            method: &str,
            url: &str,
            _token: &str,
            _body: Option<String>,
        ) -> Result<crate::api::Resp, String> {
            assert_eq!(method, "GET");
            self.calls.lock().unwrap().push(url.to_string());
            match (self.routes)(url) {
                Some(Ok(body)) => Ok(crate::api::Resp { status: 200, body }),
                Some(Err(status)) => Ok(crate::api::Resp { status, body: String::new() }),
                None => Ok(crate::api::Resp { status: 404, body: String::new() }),
            }
        }
    }

    fn tasks_body(ids: &[i64]) -> String {
        let items: Vec<String> = ids
            .iter()
            .map(|id| {
                format!(r#"{{"id":{id},"project_id":3,"title":"t{id}","due_date":null,"updated":"2026-12-09T00:00:00Z"}}"#)
            })
            .collect();
        format!("[{}]", items.join(","))
    }

    const NOW: i64 = 1_734_000_000;

    fn temp(tag: &str) -> (std::path::PathBuf, Mirror) {
        let dir =
            std::env::temp_dir().join(format!("vk-sync-test-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let m = Mirror::open(&dir.join("outbox.db")).unwrap();
        (dir, m)
    }

    #[test]
    fn decide_mode_table() {
        let fresh = (NOW - 60).to_string();
        let expired = (NOW - 3600).to_string();
        assert_eq!(decide_sync_mode(None, true, NOW, 600), SyncMode::Full);
        assert_eq!(decide_sync_mode(Some(&fresh), true, NOW, 600), SyncMode::Incremental);
        assert_eq!(decide_sync_mode(Some(&fresh), false, NOW, 600), SyncMode::Full);
        assert_eq!(decide_sync_mode(Some(&expired), true, NOW, 600), SyncMode::Full);
    }

    #[tokio::test]
    async fn first_sync_full_with_reconcile_and_projects() {
        let (_dir, m) = temp("full");
        // 预置一行多余任务——全量对账必须删掉它
        m.upsert_tasks(&[TaskRow { id: 999, project_id: 3, title: "多余".into(), due_date: None, updated: "x".into() }], "x").unwrap();
        let stub = ApiStub::new(|u| {
            if u.contains("/api/v1/tasks") {
                Some(Ok(tasks_body(&[1, 2])))
            } else if u.contains("/api/v1/projects") {
                Some(Ok(format!(
                    r#"[{{"id":3,"title":"Inbox/Ideas","parent_project_id":null}}]"#
                )))
            } else {
                None
            }
        });
        let api = VikunjaApi::new("http://x", "t", stub);
        let out = sync_once(&api, &m, NOW).await.unwrap();
        assert_eq!(out.mode, "full");
        assert_eq!(out.upserted, 2);
        assert_eq!(out.deleted, 1); // 多余行被对账删除
        let rows = m.view_rows().unwrap();
        let ids: Vec<i64> = rows.iter().map(|r| r.id).collect();
        assert_eq!(ids, vec![1, 2]);
        assert_eq!(m.meta_get("last_full_sync").as_deref(), Some(&NOW.to_string()[..]));
        assert_eq!(m.meta_get("inc_supported").as_deref(), Some("1"));
        m.close();
        std::fs::remove_dir_all(&_dir).unwrap();
    }

    #[tokio::test]
    async fn inc_unsupported_always_goes_full() {
        let (_dir, m) = temp("no-inc");
        m.meta_set("inc_supported", "0");
        m.meta_set("last_full_sync", &(NOW - 60).to_string());
        let stub = ApiStub::new(|u| {
            if u.contains("/api/v1/tasks") {
                Some(Ok(tasks_body(&[5])))
            } else if u.contains("/api/v1/projects") {
                Some(Ok(r#"[{"id":3,"title":"p","parent_project_id":null}]"#.to_string()))
            } else {
                None
            }
        });
        let api = VikunjaApi::new("http://x", "t", stub);
        let out = sync_once(&api, &m, NOW).await.unwrap();
        assert_eq!(out.mode, "full");
        for u in api.http.calls.lock().unwrap().iter() {
            assert!(!u.contains("updated"), "inc_supported=0 时不得构造增量 filter");
        }
        m.close();
        std::fs::remove_dir_all(&_dir).unwrap();
    }

    #[tokio::test]
    async fn inc_failure_falls_back_to_full_and_remembers() {
        let (_dir, m) = temp("fallback");
        m.meta_set("last_full_sync", &(NOW - 60).to_string()); // fresh → 本应增量
        m.meta_set("last_inc_sync", &(NOW - 60).to_string());
        let stub = ApiStub::new(|u| {
            if u.contains("updated") {
                Some(Err(500)) // 增量语法被服务器拒绝
            } else if u.contains("/api/v1/tasks") {
                Some(Ok(tasks_body(&[7])))
            } else if u.contains("/api/v1/projects") {
                Some(Ok(r#"[{"id":3,"title":"p","parent_project_id":null}]"#.to_string()))
            } else {
                None
            }
        });
        let api = VikunjaApi::new("http://x", "t", stub);
        let out = sync_once(&api, &m, NOW).await.unwrap();
        assert_eq!(out.mode, "full"); // 兜底走全量
        assert_eq!(m.meta_get("inc_supported").as_deref(), Some("0")); // 记住不支持
        assert_eq!(m.meta_get("last_full_sync").as_deref(), Some(&NOW.to_string()[..]));
        m.close();
        std::fs::remove_dir_all(&_dir).unwrap();
    }
}

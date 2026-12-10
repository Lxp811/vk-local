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
  fetched_at TEXT NOT NULL,
  done INTEGER NOT NULL DEFAULT 0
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
CREATE TABLE IF NOT EXISTS editlog (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  task_id INTEGER NOT NULL,
  field TEXT NOT NULL,
  old_value TEXT,
  new_value TEXT NOT NULL,
  created_at TEXT NOT NULL,
  error TEXT
);
CREATE INDEX IF NOT EXISTS idx_editlog_task ON editlog(task_id, field);
";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewRow {
    pub id: i64,
    pub project_id: i64,
    pub title: String,
    pub due_date: Option<String>,
    pub project_title: Option<String>,
    pub done: bool,
    pub updated: String,
    pub edited: bool,
    pub done_pending: bool,
}

pub struct Mirror {
    conn: Mutex<Option<Connection>>,
    // 增量是否被服务器接受（进程内存态：被 4xx 拒绝即粘住，重启重试——审查 I1；
    // 传输/鉴权/5xx 错误不粘——审查 I2）
    inc_supported: std::sync::atomic::AtomicBool,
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
        migrate_done_column(&conn);
        Ok(Mirror {
            conn: Mutex::new(Some(conn)),
            inc_supported: std::sync::atomic::AtomicBool::new(true),
        })
    }

    pub fn upsert_tasks(&self, rows: &[TaskRow], fetched_at: &str) -> rusqlite::Result<()> {
        with_conn!(self, conn, {
            let tx = conn.unchecked_transaction()?;
            {
                let mut stmt = conn.prepare(
                    "INSERT OR REPLACE INTO mirror_tasks (id, project_id, title, due_date, updated, fetched_at, done) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                )?;
                for r in rows {
                    stmt.execute(rusqlite::params![r.id, r.project_id, r.title, r.due_date, r.updated, fetched_at, r.done as i64])?;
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
        let mut rows = self.view_rows_base()?;
        // editlog overlay：collapse 后最新 op 覆盖显示值 + edited/done_pending 标记
        let ops = self.pending_ops()?;
        let mut by_task: std::collections::HashMap<i64, Vec<&EditOp>> = std::collections::HashMap::new();
        for o in &ops {
            by_task.entry(o.task_id).or_default().push(o);
        }
        for row in rows.iter_mut() {
            if let Some(task_ops) = by_task.get(&row.id) {
                row.edited = true;
                for o in task_ops {
                    match o.field.as_str() {
                        "title" => {
                            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&o.new_value) {
                                if let Some(t) = v.as_str() {
                                    row.title = t.to_string();
                                }
                            }
                        }
                        "due_date" => {
                            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&o.new_value) {
                                row.due_date = if v.is_null() { None } else { v.as_str().map(|s| s.to_string()) };
                            }
                        }
                        "done" => {
                            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&o.new_value) {
                                if v.as_bool().unwrap_or(false) {
                                    row.done_pending = true;
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        Ok(rows)
    }

    fn view_rows_base(&self) -> rusqlite::Result<Vec<ViewRow>> {
        with_conn!(self, conn, {
            let mut stmt = conn.prepare(
                "SELECT t.id, t.project_id, t.title, t.due_date, p.title, t.done, t.updated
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
                        done: r.get::<_, i64>(5)? != 0,
                        updated: r.get(6)?,
                        edited: false,
                        done_pending: r.get::<_, i64>(5)? != 0, // 行 done=1（推送完成待 reconcile）同显已完成待同步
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
            done: false,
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
    pub pushed: usize,
    pub push_failed: Option<String>,
    pub dropped_conflicts: usize,
    pub dropped_404: usize,
}

pub async fn sync_once<T: crate::api::Transport, U: crate::api::TaskUpdater>(
    api: &crate::api::VikunjaApi<T>,
    updater: &U,
    mirror: &Mirror,
    now_unix: i64,
) -> Result<SyncOutcome, String> {
    let result = sync_inner(api, updater, mirror, now_unix).await;
    // 失败/成功状态落 meta（界面 stale 分支与「更新于」的数据源——审查 I5）；
    // M2：拉取成功但推送失败时错误也可见（builder check Q2 契约）
    match &result {
        Ok(o) => mirror.meta_set("last_sync_error", o.push_failed.as_deref().unwrap_or("")),
        Err(e) => mirror.meta_set("last_sync_error", e),
    }
    result
}

async fn sync_inner<T: crate::api::Transport, U: crate::api::TaskUpdater>(
    api: &crate::api::VikunjaApi<T>,
    updater: &U,
    mirror: &Mirror,
    now_unix: i64,
) -> Result<SyncOutcome, String> {
    let pending = mirror.pending_ops().map_err(|e| e.to_string())?;
    if pending.is_empty() {
        return m1_sync_inner(api, mirror, now_unix).await;
    }
    m2_sync_pending(api, updater, mirror, pending, now_unix).await
}

// M1 原路径（无编辑推送）：增量优先、退化全量
async fn m1_sync_inner<T: crate::api::Transport>(
    api: &crate::api::VikunjaApi<T>,
    mirror: &Mirror,
    now_unix: i64,
) -> Result<SyncOutcome, String> {
    let inc_supported = mirror
        .inc_supported
        .load(std::sync::atomic::Ordering::SeqCst);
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
                return Ok(SyncOutcome { mode: "inc", upserted: rows.len(), deleted: 0, pushed: 0, push_failed: None, dropped_conflicts: 0, dropped_404: 0 });
            }
            Err(e) => {
                // 仅服务器明确拒绝（4xx，非鉴权）才粘住；传输/鉴权/5xx 只当轮退化（审查 I2）
                let sticky = (400..=499).contains(&e.status) && e.status != 401 && e.status != 403;
                if sticky {
                    mirror.inc_supported.store(false, std::sync::atomic::Ordering::SeqCst);
                }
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
    let _ = fell_back;
    Ok(SyncOutcome { mode: "full", upserted: rows.len(), deleted, pushed: 0, push_failed: None, dropped_conflicts: 0, dropped_404: 0 })
}

const NOW_EPOCH_FALLBACK: &str = "0";

#[cfg(test)]
mod sync_tests {
    use super::*;
    use crate::api::{TaskRow, Transport, VikunjaApi};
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
        m.upsert_tasks(&[TaskRow { id: 999, project_id: 3, title: "多余".into(), due_date: None, updated: "x".into(), done: false }], "x").unwrap();
        let stub = ApiStub::new(|u| {
            if u.contains("/api/v1/tasks") {
                if u.contains("page=1") {
                    Some(Ok(tasks_body(&[1, 2])))
                } else {
                    Some(Ok("[]".to_string())) // 页尾空数组（真实服务器语义）
                }
            } else if u.contains("/api/v1/projects") {
                if u.contains("page=1") {
                    Some(Ok(format!(
                        r#"[{{"id":3,"title":"Inbox/Ideas","parent_project_id":null}}]"#
                    )))
                } else {
                    Some(Ok("[]".to_string()))
                }
            } else {
                None
            }
        });
        let api = VikunjaApi::new("http://x", "t", stub);
        let out = sync_once(&api, &api, &m, NOW).await.unwrap();
        assert_eq!(out.mode, "full");
        assert_eq!(out.upserted, 2);
        assert_eq!(out.deleted, 1); // 多余行被对账删除
        let rows = m.view_rows().unwrap();
        let ids: Vec<i64> = rows.iter().map(|r| r.id).collect();
        assert_eq!(ids, vec![1, 2]);
        assert_eq!(m.meta_get("last_full_sync").as_deref(), Some(&NOW.to_string()[..]));
        m.close();
        std::fs::remove_dir_all(&_dir).unwrap();
    }

    #[tokio::test]
    async fn inc_unsupported_always_goes_full() {
        let (_dir, m) = temp("no-inc");
        m.inc_supported.store(false, std::sync::atomic::Ordering::SeqCst);
        m.meta_set("last_full_sync", &(NOW - 60).to_string());
        let stub = ApiStub::new(|u| {
            if u.contains("/api/v1/tasks") {
                if u.contains("page=1") {
                    Some(Ok(tasks_body(&[5])))
                } else {
                    Some(Ok("[]".to_string()))
                }
            } else if u.contains("/api/v1/projects") {
                if u.contains("page=1") {
                    Some(Ok(r#"[{"id":3,"title":"p","parent_project_id":null}]"#.to_string()))
                } else {
                    Some(Ok("[]".to_string()))
                }
            } else {
                None
            }
        });
        let api = VikunjaApi::new("http://x", "t", stub);
        let out = sync_once(&api, &api, &m, NOW).await.unwrap();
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
                if u.contains("page=1") {
                    Some(Ok(tasks_body(&[7])))
                } else {
                    Some(Ok("[]".to_string()))
                }
            } else if u.contains("/api/v1/projects") {
                if u.contains("page=1") {
                    Some(Ok(r#"[{"id":3,"title":"p","parent_project_id":null}]"#.to_string()))
                } else {
                    Some(Ok("[]".to_string()))
                }
            } else {
                None
            }
        });
        let api = VikunjaApi::new("http://x", "t", stub);
        let out = sync_once(&api, &api, &m, NOW).await.unwrap();
        assert_eq!(out.mode, "full"); // 兜底走全量
        // inc_supported 粘性断言由 sync_fix_tests 接管（AtomicBool 替代 meta 键）
        assert_eq!(m.meta_get("last_full_sync").as_deref(), Some(&NOW.to_string()[..]));
        m.close();
        std::fs::remove_dir_all(&_dir).unwrap();
    }
}

#[cfg(test)]
mod sync_fix_tests {
    use super::*;
    use crate::api::{Transport, VikunjaApi};

    // 复用 sync_tests 的 ApiStub 形状（独立小桩，避免跨模块可见性纠缠）
    struct MiniStub {
        routes: Box<dyn Fn(&str) -> Option<Result<String, u16>> + Send + Sync>,
        calls: std::sync::Mutex<Vec<String>>,
    }
    impl MiniStub {
        fn new(routes: impl Fn(&str) -> Option<Result<String, u16>> + Send + Sync + 'static) -> Self {
            MiniStub { routes: Box::new(routes), calls: std::sync::Mutex::new(vec![]) }
        }
    }
    impl Transport for MiniStub {
        async fn send(
            &self,
            _method: &str,
            url: &str,
            _token: &str,
            _body: Option<String>,
        ) -> Result<crate::api::Resp, String> {
            self.calls.lock().unwrap().push(url.to_string());
            match (self.routes)(url) {
                Some(Ok(body)) => Ok(crate::api::Resp { status: 200, body }),
                Some(Err(0)) => Err("transport down".to_string()), // 传输层错误（status 0 的形状）
                Some(Err(code)) => Ok(crate::api::Resp { status: code, body: String::new() }),
                None => Ok(crate::api::Resp { status: 404, body: String::new() }),
            }
        }
    }

    fn ok_tasks(ids: &[i64]) -> Option<Result<String, u16>> {
        let items: Vec<String> = ids
            .iter()
            .map(|id| {
                format!(r#"{{"id":{id},"project_id":3,"title":"t{id}","due_date":null,"updated":"2026-12-09T00:00:00Z"}}"#)
            })
            .collect();
        Some(Ok(format!("[{}]", items.join(","))))
    }
    fn ok_projects() -> Option<Result<String, u16>> {
        Some(Ok(r#"[{"id":3,"title":"p","parent_project_id":null}]"#.to_string()))
    }

    const NOW: i64 = 1_734_000_000;

    fn temp(tag: &str) -> (std::path::PathBuf, Mirror) {
        let dir =
            std::env::temp_dir().join(format!("vk-syncfix-test-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let m = Mirror::open(&dir.join("outbox.db")).unwrap();
        (dir, m)
    }

    // 审查 I1：4xx 拒绝必须「粘住」——三轮之内不得再构造增量 URL（旧实现第二轮全量后回写 1，第三轮再撞）
    #[tokio::test]
    async fn inc_4xx_rejection_is_sticky() {
        let (_dir, m) = temp("sticky4xx");
        m.meta_set("last_full_sync", &(NOW - 60).to_string());
        let stub = MiniStub::new(|u| {
            if u.contains("updated") {
                Some(Err(400))
            } else if u.contains("/api/v1/tasks") {
                if u.contains("page=1") {
                    ok_tasks(&[5])
                } else {
                    Some(Ok("[]".to_string()))
                }
            } else if u.contains("/api/v1/projects") {
                if u.contains("page=1") {
                    ok_projects()
                } else {
                    Some(Ok("[]".to_string()))
                }
            } else {
                None
            }
        });
        let api = VikunjaApi::new("http://x", "t", stub);
        for round in 1..=3 {
            let out = sync_once(&api, &api, &m, NOW + round).await.unwrap();
            assert_eq!(out.mode, "full", "第 {round} 轮应走全量");
        }
        let inc_attempts = api
            .http
            .calls
            .lock()
            .unwrap()
            .iter()
            .filter(|u| u.contains("updated"))
            .count();
        // 发现拒绝的那一轮必然试过一次增量；粘住 = 之后再无尝试（旧实现三轮撞三次）
        assert_eq!(
            inc_attempts, 1,
            "4xx 拒绝必须粘住：三轮只有发现拒绝的那 1 次增量尝试（实际 {inc_attempts} 次）"
        );
        m.close();
        std::fs::remove_dir_all(&_dir).unwrap();
    }

    // 审查 I2：传输层错误（status 0 形状）不得粘住——下一轮必须再试增量
    #[tokio::test]
    async fn inc_transport_error_does_not_stick() {
        let (_dir, m) = temp("transport");
        m.meta_set("last_full_sync", &(NOW - 60).to_string());
        m.meta_set("last_inc_sync", &(NOW - 60).to_string());
        let stub = MiniStub::new(|u| {
            if u.contains("updated") {
                Some(Err(0))
            } else if u.contains("/api/v1/tasks") {
                if u.contains("page=1") {
                    ok_tasks(&[5])
                } else {
                    Some(Ok("[]".to_string()))
                }
            } else if u.contains("/api/v1/projects") {
                if u.contains("page=1") {
                    ok_projects()
                } else {
                    Some(Ok("[]".to_string()))
                }
            } else {
                None
            }
        });
        let api = VikunjaApi::new("http://x", "t", stub);
        let out1 = sync_once(&api, &api, &m, NOW).await.unwrap();
        assert_eq!(out1.mode, "full"); // 当轮退化
        let out2 = sync_once(&api, &api, &m, NOW + 1).await.unwrap();
        let _ = out2;
        let inc_attempts = api
            .http
            .calls
            .lock()
            .unwrap()
            .iter()
            .filter(|u| u.contains("updated"))
            .count();
        assert!(
            inc_attempts >= 2,
            "传输错误不得粘住：第二轮必须再试增量（实际尝试 {inc_attempts} 次）"
        );
        m.close();
        std::fs::remove_dir_all(&_dir).unwrap();
    }

    // 审查 I5：失败写 last_sync_error，成功清除（界面 stale 分支的数据源）
    #[tokio::test]
    async fn sync_failure_records_error_and_success_clears() {
        let (_dir, m) = temp("errstate");
        let routes_failed = std::sync::Arc::new(StdMutexLite::new(true));
        {
            let r = std::sync::Arc::clone(&routes_failed);
            let stub = MiniStub::new(move |u| {
                let failed = *r.lock().unwrap();
                if u.contains("/api/v1/tasks") {
                    if failed {
                        Some(Err(500))
                    } else if u.contains("page=1") {
                        ok_tasks(&[5])
                    } else {
                        Some(Ok("[]".to_string()))
                    }
                } else if failed {
                    Some(Err(500))
                } else if u.contains("page=1") {
                    ok_projects()
                } else {
                    Some(Ok("[]".to_string()))
                }
            });
            let api = VikunjaApi::new("http://x", "t", stub);
            let r1 = sync_once(&api, &api, &m, NOW).await;
            assert!(r1.is_err());
            let err = m.meta_get("last_sync_error").unwrap_or_default();
            assert!(!err.is_empty(), "失败必须写 last_sync_error");
            // 恢复
            *routes_failed.lock().unwrap() = false;
            let r2 = sync_once(&api, &api, &m, NOW + 1).await;
            assert!(r2.is_ok());
            assert!(
                m.meta_get("last_sync_error").map(|v| v.is_empty()).unwrap_or(true),
                "成功必须清除 last_sync_error"
            );
        }
        m.close();
        std::fs::remove_dir_all(&_dir).unwrap();
    }

    // 轻 StdMutex 别名（避免再引 once_cell 之类）
    type StdMutexLite<T> = std::sync::Mutex<T>;
}

// ---------- M2 Task 2: editlog 存储层 ----------

#[cfg(test)]
mod editlog_tests {
    use super::*;
    use std::fs;

    fn temp(tag: &str) -> (std::path::PathBuf, Mirror) {
        let dir =
            std::env::temp_dir().join(format!("vk-edit-test-{}-{}", tag, std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let m = Mirror::open(&dir.join("outbox.db")).unwrap();
        (dir, m)
    }

    #[test]
    fn enqueue_and_pending_roundtrip_ordered() {
        let (_d, m) = temp("roundtrip");
        let a = m.enqueue_edit(5, "title", Some("A"), "\"B\"", "2026-12-10T01:00:00Z").unwrap();
        let b = m.enqueue_edit(5, "due_date", Some("2026-12-20T00:00:00+08:00"), "null", "2026-12-10T02:00:00Z").unwrap();
        let c = m.enqueue_edit(7, "done", Some("false"), "true", "2026-12-10T03:00:00Z").unwrap();
        assert!(a < b && b < c);
        let ops = m.pending_ops().unwrap();
        assert_eq!(ops.len(), 3);
        assert_eq!(ops[0].id, a);
        assert_eq!(ops[0].task_id, 5);
        assert_eq!(ops[0].field, "title");
        assert_eq!(ops[0].old_value.as_deref(), Some("A"));
        assert_eq!(ops[0].new_value, "\"B\"");
        assert_eq!(ops[0].created_at, "2026-12-10T01:00:00Z");
        assert!(ops[0].error.is_none());
        assert_eq!(ops[2].field, "done");
        m.close();
        fs::remove_dir_all(&_d).unwrap();
    }

    #[test]
    fn open_migrates_done_column_for_legacy_db() {
        let dir = std::env::temp_dir().join(format!("vk-edit-mig-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("outbox.db");
        // 手工建 M1 旧 schema（无 done 列）
        {
            let conn = rusqlite::Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS mirror_tasks (
                   id INTEGER PRIMARY KEY,
                   project_id INTEGER NOT NULL,
                   title TEXT NOT NULL,
                   due_date TEXT,
                   updated TEXT NOT NULL,
                   fetched_at TEXT NOT NULL
                 );
                 CREATE TABLE IF NOT EXISTS mirror_projects (id INTEGER PRIMARY KEY, title TEXT NOT NULL, parent_project_id INTEGER);
                 CREATE TABLE IF NOT EXISTS mirror_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
                 INSERT INTO mirror_tasks (id, project_id, title, updated, fetched_at) VALUES (42, 3, '旧行', 'u', 'f');",
            )
            .unwrap();
        }
        let m = Mirror::open(&path).unwrap();
        let rows = m.view_rows().unwrap();
        assert_eq!(rows.len(), 1, "存量行必须保留");
        assert!(!rows[0].done, "迁移列默认 0");
        assert!(!rows[0].edited);
        assert!(!rows[0].done_pending);
        m.close();
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn view_rows_overlays_collapsed_edits_and_flags() {
        let (_d, m) = temp("overlay");
        m.upsert_tasks(&[TaskRow {
            id: 5, project_id: 3, title: "A".into(),
            due_date: Some("2026-12-20T00:00:00+08:00".into()),
            updated: "u".into(), done: false,
        }], "f").unwrap();
        m.enqueue_edit(5, "title", Some("A"), "\"B\"", "t1").unwrap();
        m.enqueue_edit(5, "title", Some("A"), "\"C\"", "t2").unwrap(); // 同字段第二条：取最新
        m.enqueue_edit(5, "done", Some("false"), "true", "t3").unwrap();
        let rows = m.view_rows().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].title, "C", "显示值取最新 op");
        assert_eq!(rows[0].due_date.as_deref(), Some("2026-12-20T00:00:00+08:00"), "其它字段不受 done op 影响");
        assert!(rows[0].edited);
        assert!(rows[0].done_pending);
        m.close();
        fs::remove_dir_all(&_d).unwrap();
    }

    #[test]
    fn rebase_updates_old_value_of_remaining_ops() {
        let (_d, m) = temp("rebase");
        let a = m.enqueue_edit(5, "title", Some("A"), "\"B\"", "t1").unwrap();
        let b = m.enqueue_edit(5, "title", Some("A"), "\"C\"", "t2").unwrap();
        m.rebase_ops(5, "title", "B2");
        let ops = m.pending_ops().unwrap();
        assert_eq!(ops.len(), 2);
        assert_eq!(ops[0].old_value.as_deref(), Some("B2"));
        assert_eq!(ops[1].old_value.as_deref(), Some("B2"));
        let _ = (a, b);
        m.close();
        fs::remove_dir_all(&_d).unwrap();
    }

    #[test]
    fn delete_task_with_ops_cleans_both() {
        let (_d, m) = temp("cleanup");
        m.upsert_tasks(&[TaskRow { id: 5, project_id: 3, title: "t".into(), due_date: None, updated: "u".into(), done: false }], "f").unwrap();
        m.enqueue_edit(5, "title", Some("t"), "\"x\"", "t1").unwrap();
        m.delete_task_with_ops(5);
        assert!(m.pending_ops().unwrap().is_empty());
        assert!(m.view_rows().unwrap().is_empty());
        m.close();
        fs::remove_dir_all(&_d).unwrap();
    }

    #[test]
    fn task_field_value_reads_mirror_row() {
        let (_d, m) = temp("fieldval");
        m.upsert_tasks(&[TaskRow { id: 5, project_id: 3, title: "标题".into(), due_date: Some("2026-12-20T00:00:00+08:00".into()), updated: "u".into(), done: false }], "f").unwrap();
        assert_eq!(m.task_field_value(5, "title"), Some(Some("标题".to_string())));
        assert_eq!(m.task_field_value(5, "due_date"), Some(Some("2026-12-20T00:00:00+08:00".to_string())));
        assert_eq!(m.task_field_value(5, "done"), Some(Some("false".to_string())));
        assert_eq!(m.task_field_value(999, "title"), None);
        m.close();
        fs::remove_dir_all(&_d).unwrap();
    }

    #[test]
    fn delete_ops_and_set_errors_and_pending_ids() {
        let (_d, m) = temp("opsaux");
        let a = m.enqueue_edit(5, "title", Some("A"), "\"B\"", "t1").unwrap();
        let b = m.enqueue_edit(7, "done", Some("false"), "true", "t2").unwrap();
        m.set_op_errors(&[a], "boom 401");
        let ops = m.pending_ops().unwrap();
        assert_eq!(ops[0].error.as_deref(), Some("boom 401"));
        assert_eq!(m.pending_task_ids(), vec![5, 7]);
        assert_eq!(m.delete_ops(&[a]), 1);
        assert_eq!(m.pending_task_ids(), vec![7]);
        let _ = b;
        m.close();
        fs::remove_dir_all(&_d).unwrap();
    }
}

// ---------- M2 Task 2 实现: editlog 存储层 ----------

#[derive(Debug, Clone, PartialEq)]
pub struct EditOp {
    pub id: i64,
    pub task_id: i64,
    pub field: String,
    pub old_value: Option<String>,
    pub new_value: String,
    pub created_at: String,
    pub error: Option<String>,
}

// M1 库升级：mirror_tasks 无 done 列时 ALTER（幂等）
fn migrate_done_column(conn: &Connection) {
    let has_done = conn
        .query_row(
            "SELECT COUNT(*) FROM pragma_table_info('mirror_tasks') WHERE name = 'done'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .unwrap_or(1);
    if has_done == 0 {
        let _ = conn.execute("ALTER TABLE mirror_tasks ADD COLUMN done INTEGER NOT NULL DEFAULT 0", []);
    }
}

impl Mirror {
    pub fn enqueue_edit(
        &self,
        task_id: i64,
        field: &str,
        old: Option<&str>,
        new_json: &str,
        ts: &str,
    ) -> rusqlite::Result<i64> {
        with_conn!(self, conn, {
            conn.execute(
                "INSERT INTO editlog (task_id, field, old_value, new_value, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
                rusqlite::params![task_id, field, old, new_json, ts],
            )?;
            Ok(conn.last_insert_rowid())
        })
    }

    pub fn pending_ops(&self) -> rusqlite::Result<Vec<EditOp>> {
        with_conn!(self, conn, {
            let mut stmt = conn.prepare(
                "SELECT id, task_id, field, old_value, new_value, created_at, error FROM editlog ORDER BY id",
            )?;
            let rows = stmt
                .query_map([], |r| {
                    Ok(EditOp {
                        id: r.get(0)?,
                        task_id: r.get(1)?,
                        field: r.get(2)?,
                        old_value: r.get(3)?,
                        new_value: r.get(4)?,
                        created_at: r.get(5)?,
                        error: r.get(6)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    pub fn pending_ops_for_task(&self, task_id: i64) -> Vec<EditOp> {
        self.pending_ops()
            .unwrap_or_default()
            .into_iter()
            .filter(|o| o.task_id == task_id)
            .collect()
    }

    pub fn delete_ops(&self, ids: &[i64]) -> usize {
        if ids.is_empty() {
            return 0;
        }
        with_conn!(self, conn, {
            let placeholders = ids.iter().map(|_| "?").collect::<Vec<_>>().join(",");
            let sql = format!("DELETE FROM editlog WHERE id IN ({placeholders})");
            conn.execute(&sql, rusqlite::params_from_iter(ids.iter())).unwrap_or(0)
        })
    }

    pub fn set_op_errors(&self, ids: &[i64], error: &str) {
        if ids.is_empty() {
            return;
        }
        with_conn!(self, conn, {
            for id in ids {
                let _ = conn.execute(
                    "UPDATE editlog SET error = ?1 WHERE id = ?2",
                    rusqlite::params![error, id],
                );
            }
        })
    }

    pub fn rebase_ops(&self, task_id: i64, field: &str, new_base: &str) {
        with_conn!(self, conn, {
            let _ = conn.execute(
                "UPDATE editlog SET old_value = ?1 WHERE task_id = ?2 AND field = ?3",
                rusqlite::params![new_base, task_id, field],
            );
        })
    }

    pub fn delete_task_with_ops(&self, task_id: i64) {
        with_conn!(self, conn, {
            let _ = conn.execute("DELETE FROM editlog WHERE task_id = ?1", [task_id]);
            let _ = conn.execute("DELETE FROM mirror_tasks WHERE id = ?1", [task_id]);
        })
    }

    pub fn pending_task_ids(&self) -> Vec<i64> {
        with_conn!(self, conn, {
            let Ok(mut stmt) = conn.prepare("SELECT DISTINCT task_id FROM editlog ORDER BY task_id") else {
                return vec![];
            };
            let Ok(mapped) = stmt.query_map([], |r| r.get(0)) else {
                return vec![];
            };
            mapped.filter_map(|r| r.ok()).collect()
        })
    }

    // 推送载荷用：读整行镜像值（TaskRow 形状）
    pub fn task_row(&self, id: i64) -> Option<crate::api::TaskRow> {
        with_conn!(self, conn, {
            conn.query_row(
                "SELECT id, project_id, title, due_date, updated, done FROM mirror_tasks WHERE id = ?1",
                [id],
                |r| {
                    Ok(crate::api::TaskRow {
                        id: r.get(0)?,
                        project_id: r.get(1)?,
                        title: r.get(2)?,
                        due_date: r.get(3)?,
                        updated: r.get(4)?,
                        done: r.get::<_, i64>(5)? != 0,
                    })
                },
            )
            .ok()
        })
    }

    // 编辑录入用：读镜像行现值（base）。done 恒 "false"（只镜像 done=false）。
    pub fn task_field_value(&self, task_id: i64, field: &str) -> Option<Option<String>> {
        let field = field.to_string();
        with_conn!(self, conn, {
            match field.as_str() {
                "done" => {
                    let n: Result<i64, _> = conn.query_row(
                        "SELECT COUNT(*) FROM mirror_tasks WHERE id = ?1",
                        [task_id],
                        |r| r.get(0),
                    );
                    match n {
                        Ok(c) if c > 0 => Some(Some("false".to_string())),
                        _ => None,
                    }
                }
                "title" | "due_date" => {
                    let col = if field == "title" { "title" } else { "due_date" };
                    let sql = format!("SELECT {col} FROM mirror_tasks WHERE id = ?1");
                    let v: Result<Option<String>, _> =
                        conn.query_row(&sql, [task_id], |r| r.get(0));
                    match v {
                        Ok(val) => Some(val),
                        Err(_) => None,
                    }
                }
                _ => None,
            }
        })
    }
}

// ---------- M2 Task 3: 合并引擎纯函数 ----------

#[cfg(test)]
mod merge_tests {
    use super::*;

    fn op(id: i64, task: i64, field: &str, old: Option<&str>, new: &str, ts: &str) -> EditOp {
        EditOp {
            id,
            task_id: task,
            field: field.to_string(),
            old_value: old.map(|s| s.to_string()),
            new_value: new.to_string(),
            created_at: ts.to_string(),
            error: None,
        }
    }

    #[test]
    fn server_untouched_keeps_local_edit() {
        let v = merge_field("title", Some("A"), "B", 1000, Some("A"), 2000);
        assert_eq!(v, MergeVerdict::Keep);
    }

    #[test]
    fn server_converged_drops() {
        let v = merge_field("title", Some("A"), "B", 1000, Some("B"), 2000);
        assert_eq!(v, MergeVerdict::Drop);
    }

    #[test]
    fn server_newer_wins() {
        let v = merge_field("title", Some("A"), "B", 1000, Some("C"), 2000);
        assert_eq!(v, MergeVerdict::Drop);
    }

    #[test]
    fn local_newer_wins_and_tie_goes_local() {
        let v = merge_field("title", Some("A"), "B", 3000, Some("C"), 2000);
        assert_eq!(v, MergeVerdict::Keep);
        let tie = merge_field("title", Some("A"), "B", 2000, Some("C"), 2000);
        assert_eq!(tie, MergeVerdict::Keep, "平手归本地");
    }

    #[test]
    fn due_null_and_zero_date_are_equivalent() {
        // base 本地记的 None，服务器现值是零日期占位 → 等价于「远端没动」
        let v1 = merge_field("due_date", None, "2026-12-25T00:00:00+08:00", 1000, Some("0001-01-01T00:00:00Z"), 2000);
        assert_eq!(v1, MergeVerdict::Keep);
        // 反向：base 是零日期、服务器回 null/缺失
        let v2 = merge_field("due_date", Some("0001-01-01T00:00:00Z"), "null", 1000, None, 2000);
        assert_eq!(v2, MergeVerdict::Keep);
    }

    #[test]
    fn absent_server_row_keeps_for_push_adjudication() {
        let v = merge_field("title", Some("A"), "B", 1000, None, 2000);
        assert_eq!(v, MergeVerdict::Keep);
    }

    #[test]
    fn collapse_groups_by_task_orders_fields_and_picks_base_new() {
        let ops = vec![
            op(1, 7, "due_date", Some("D0"), "\"D1\"", "2026-12-10T03:00:00Z"),
            op(2, 5, "title", Some("A"), "\"B\"", "2026-12-10T01:00:00Z"),
            op(3, 5, "title", Some("A"), "\"C\"", "2026-12-10T02:00:00Z"),
            op(4, 5, "done", Some("false"), "true", "2026-12-10T02:30:00Z"),
        ];
        let groups = collapse_ops(&ops);
        assert_eq!(groups.len(), 2, "两个 task 分组");
        assert_eq!(groups[0].task_id, 5, "task 5 最老 op（01:00）在前");
        assert_eq!(groups[1].task_id, 7);
        let g5 = &groups[0];
        assert_eq!(g5.fields.len(), 2, "title/done 两字段");
        let title = g5.fields.iter().find(|f| f.field == "title").unwrap();
        assert_eq!(title.base.as_deref(), Some("A"), "base 取最老 old");
        assert_eq!(title.new, "\"C\"", "new 取最新");
        let done = g5.fields.iter().find(|f| f.field == "done").unwrap();
        assert_eq!(done.new, "true");
        let g7 = &groups[1];
        assert_eq!(g7.fields[0].field, "due_date");
    }

    #[test]
    fn unparsable_server_updated_local_wins() {
        let v = merge_field("title", Some("A"), "B", 1000, Some("C"), 0);
        assert_eq!(v, MergeVerdict::Keep, "updated 解析失败按 0，本地必胜");
    }

    #[test]
    fn iso_to_unix_parses_offsets_and_fractional() {
        assert_eq!(iso_to_unix("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(iso_to_unix("2026-12-10T07:08:34Z"), Some(1796886514));
        assert_eq!(iso_to_unix("2026-12-10T15:08:34+08:00"), Some(1796886514), "带时区偏移");
        assert_eq!(iso_to_unix("2026-12-10T07:08:34.837477299Z"), Some(1796886514), "纳秒精度");
        assert_eq!(iso_to_unix("garbage"), None);
        assert_eq!(iso_to_unix("0001-01-01T00:00:00Z"), Some(-62135596800));
    }
}

// ---------- M2 Task 3 实现: 合并引擎 ----------

#[derive(Debug, Clone, PartialEq)]
pub struct FieldEdit {
    pub field: String,
    pub base: Option<String>,
    pub new: String,
    pub ts_unix: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TaskEdits {
    pub task_id: i64,
    pub oldest_ts_unix: i64,
    pub fields: Vec<FieldEdit>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MergeVerdict {
    Keep,
    Drop,
}

// RFC3339 → unix 秒（秒级/纳秒/时区偏移通吃；解析失败 None）
pub fn iso_to_unix(s: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|d| d.timestamp())
}

// due_date 归一化：None 与零日期占位同归「无日期」哨兵（比较相等性用）
pub fn norm_due(v: Option<&str>) -> String {
    match v {
        None => "~none~".to_string(),
        Some(s) if s.starts_with("0001-01-01") => "~none~".to_string(),
        Some(s) => s.to_string(),
    }
}

// 同字段多条 pending op 折叠：base=最老 old_value，new/ts=最新 op；task 按最老 op 时间升序
pub fn collapse_ops(ops: &[EditOp]) -> Vec<TaskEdits> {
    let mut per_task: Vec<(i64, Vec<(String, Option<String>, String, i64, i64)>)> = Vec::new();
    for o in ops {
        let ts = iso_to_unix(&o.created_at).unwrap_or(0);
        let entry = per_task.iter_mut().find(|(t, _)| *t == o.task_id);
        match entry {
            Some((_, fields)) => fields.push((o.field.clone(), o.old_value.clone(), o.new_value.clone(), ts, o.id)),
            None => per_task.push((o.task_id, vec![(o.field.clone(), o.old_value.clone(), o.new_value.clone(), ts, o.id)])),
        }
    }
    let mut groups: Vec<TaskEdits> = per_task
        .into_iter()
        .map(|(task_id, fields)| {
            let mut fields = fields;
            fields.sort_by_key(|(_, _, _, _, id)| *id);
            let oldest = fields.iter().map(|(_, _, _, ts, _)| *ts).min().unwrap_or(0);
            let mut out: Vec<FieldEdit> = Vec::new();
            for (field, _, _, _, _) in &fields {
                if out.iter().any(|f: &FieldEdit| &f.field == field) {
                    continue;
                }
                let same: Vec<&(String, Option<String>, String, i64, i64)> =
                    fields.iter().filter(|(f, _, _, _, _)| f == field).collect();
                let base = same.first().and_then(|(_, o, _, _, _)| o.clone());
                let latest = same.last().unwrap();
                out.push(FieldEdit {
                    field: field.clone(),
                    base,
                    new: latest.2.clone(),
                    ts_unix: latest.3,
                });
            }
            TaskEdits { task_id, oldest_ts_unix: oldest, fields: out }
        })
        .collect();
    groups.sort_by_key(|g| g.oldest_ts_unix);
    groups
}

// 每字段三方合并裁决（S=本轮拉到的服务器现值；None=任务不在拉取结果 → 推送裁决）
pub fn merge_field(
    field: &str,
    base: Option<&str>,
    new: &str,
    ts_unix: i64,
    server_now: Option<&str>,
    server_updated_unix: i64,
) -> MergeVerdict {
    let Some(s) = server_now else {
        return MergeVerdict::Keep;
    };
    // new_value 是 JSON 编码：统一解码到裸值空间再与服务器值比较
    let new_decoded = json_str_or_none(new);
    let eq_base = if field == "due_date" {
        norm_due(base) == norm_due(Some(s))
    } else {
        base == Some(s)
    };
    if eq_base {
        return MergeVerdict::Keep; // 远端没动 → 推本地
    }
    let s_eq_new = if field == "due_date" {
        norm_due(Some(s)) == norm_due(new_decoded.as_deref())
    } else {
        new_decoded.as_deref() == Some(s)
    };
    if s_eq_new {
        return MergeVerdict::Drop; // 远端已收敛
    }
    // 时钟偏差容忍（验收实锤：NAS 时钟略快导致本地新编辑被判负）：
    // 本地 ts +2s 之内视同平手，归本地（用户意图优先）
    const SKEW_TOLERANCE_S: i64 = 2;
    if ts_unix + SKEW_TOLERANCE_S >= server_updated_unix {
        MergeVerdict::Keep
    } else {
        MergeVerdict::Drop
    }
}

// new_value 是 JSON：due_date 的服务器值与 JSON 值比较时解码（null → 无日期哨兵）
fn json_str_or_none(json: &str) -> Option<String> {
    match serde_json::from_str::<serde_json::Value>(json) {
        Ok(serde_json::Value::Null) => None,
        Ok(v) => v.as_str().map(|s| s.to_string()).or(Some(json.to_string())),
        Err(_) => Some(json.to_string()),
    }
}

// ---------- M2 Task 4: 推送引擎 ----------

#[cfg(test)]
mod push_tests {
    use super::*;
    use crate::api::{ApiError, Resp, TaskRow, Transport, VikunjaApi};
    use std::sync::Mutex as StdMutex;

    const SERVER_UPDATED: i64 = 1_796_886_000; // 2026-12-10T07:00:00Z
    const NOW: i64 = SERVER_UPDATED + 600;

    struct MiniStub {
        routes: Box<dyn Fn(&str) -> Option<Result<String, u16>> + Send + Sync>,
        calls: StdMutex<Vec<String>>,
    }
    impl MiniStub {
        fn new(routes: impl Fn(&str) -> Option<Result<String, u16>> + Send + Sync + 'static) -> Self {
            MiniStub { routes: Box::new(routes), calls: StdMutex::new(vec![]) }
        }
    }
    impl Transport for MiniStub {
        async fn send(
            &self,
            _method: &str,
            url: &str,
            _token: &str,
            _body: Option<String>,
        ) -> Result<Resp, String> {
            self.calls.lock().unwrap().push(url.to_string());
            match (self.routes)(url) {
                Some(Ok(body)) => Ok(Resp { status: 200, body }),
                Some(Err(0)) => Err("transport down".to_string()),
                Some(Err(code)) => Ok(Resp { status: code, body: String::new() }),
                None => Ok(Resp { status: 404, body: String::new() }),
            }
        }
    }

    struct StubUpdater {
        behavior: Box<dyn Fn(i64, String) -> Result<TaskRow, ApiError> + Send + Sync>,
        calls: StdMutex<Vec<(String, String)>>, // (path, body)
    }
    impl StubUpdater {
        fn ok_all() -> Self {
            StubUpdater {
                behavior: Box::new(|id, _| Ok(row_resp(id, false))),
                calls: StdMutex::new(vec![]),
            }
        }
        fn custom(b: impl Fn(i64, String) -> Result<TaskRow, ApiError> + Send + Sync + 'static) -> Self {
            StubUpdater { behavior: Box::new(b), calls: StdMutex::new(vec![]) }
        }
    }
    impl crate::api::TaskUpdater for StubUpdater {
        fn update_task(
            &self,
            id: i64,
            payload: &serde_json::Value,
        ) -> impl std::future::Future<Output = Result<TaskRow, ApiError>> + Send {
            self.calls.lock().unwrap().push((format!("/api/v1/tasks/{id}"), payload.to_string()));
            std::future::ready((self.behavior)(id, payload.to_string()))
        }
    }

    fn row_resp(id: i64, done: bool) -> TaskRow {
        TaskRow {
            id,
            project_id: 3,
            title: format!("t{id}"),
            due_date: Some("0001-01-01T00:00:00Z".to_string()),
            updated: "2026-12-10T08:00:00Z".to_string(),
            done,
        }
    }

    fn tasks_body(rows: &[TaskRow]) -> String {
        let items: Vec<String> = rows
            .iter()
            .map(|r| {
                format!(
                    r#"{{"id":{},"project_id":{},"title":"{}","due_date":{},"updated":"{}","done":{}}}"#,
                    r.id,
                    r.project_id,
                    r.title,
                    match &r.due_date { Some(d) => format!("\"{d}\""), None => "null".to_string() },
                    r.updated,
                    r.done
                )
            })
            .collect();
        format!("[{}]", items.join(","))
    }

    fn tr(id: i64, title: &str, updated: &str, done: bool) -> TaskRow {
        TaskRow {
            id,
            project_id: 3,
            title: title.to_string(),
            due_date: Some("0001-01-01T00:00:00Z".to_string()),
            updated: updated.to_string(),
            done,
        }
    }

    fn iso(ts: i64) -> String {
        chrono::DateTime::from_timestamp(ts, 0).unwrap().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
    }

    fn stub_routes(full_rows: Vec<TaskRow>) -> MiniStub {
        MiniStub::new(move |u| {
            if u.contains("/api/v1/tasks") {
                if u.contains("page=1") {
                    Some(Ok(tasks_body(&full_rows)))
                } else {
                    Some(Ok("[]".to_string()))
                }
            } else if u.contains("/api/v1/projects") {
                if u.contains("page=1") {
                    Some(Ok(r#"[{"id":3,"title":"p","parent_project_id":null}]"#.to_string()))
                } else {
                    Some(Ok("[]".to_string()))
                }
            } else {
                None
            }
        })
    }

    fn temp(tag: &str) -> (std::path::PathBuf, Mirror) {
        let dir =
            std::env::temp_dir().join(format!("vk-push-test-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let m = Mirror::open(&dir.join("outbox.db")).unwrap();
        (dir, m)
    }

    fn op(task: i64, field: &str, old: Option<&str>, new: &str, ts_unix: i64) -> EditOp {
        EditOp {
            id: 0,
            task_id: task,
            field: field.to_string(),
            old_value: old.map(|s| s.to_string()),
            new_value: new.to_string(),
            created_at: iso(ts_unix),
            error: None,
        }
    }

    #[tokio::test]
    async fn pending_ops_force_full_pull() {
        let (_d, m) = temp("forcefull");
        m.upsert_tasks(&[tr(5, "A", "old", false)], "f").unwrap();
        m.enqueue_edit(5, "title", Some("A"), "\"B\"", &iso(NOW)).unwrap();
        m.meta_set("last_full_sync", &(NOW - 60).to_string()); // fresh → M1 会走增量
        let stub = stub_routes(vec![tr(5, "A", "old", false)]);
        let upd = StubUpdater::ok_all();
        let api = VikunjaApi::new("http://x", "t", stub);
        let out = sync_once(&api, &upd, &m, NOW).await.unwrap();
        for u in api.http.calls.lock().unwrap().iter() {
            if u.contains("/api/v1/tasks") {
                assert!(!u.contains("updated"), "有 pending op 必须全量：URL 不得含 updated 过滤（{u}）");
            }
        }
        assert_eq!(upd.calls.lock().unwrap().len(), 1, "推送发生");
        let _ = out;
        m.close();
        std::fs::remove_dir_all(&_d).unwrap();
    }

    #[tokio::test]
    async fn push_success_updates_row_deletes_ops() {
        let (_d, m) = temp("pushok");
        m.upsert_tasks(&[tr(5, "A", "old", false)], "f").unwrap();
        m.enqueue_edit(5, "title", Some("A"), "\"B\"", &iso(NOW)).unwrap();
        let upd = StubUpdater::custom(|id, _b| {
            Ok(TaskRow { title: "B".into(), ..row_resp(id, false) })
        });
        let stub = stub_routes(vec![tr(5, "A", "old", false)]);
        let api = VikunjaApi::new("http://x", "t", stub);
        let out = sync_once(&api, &upd, &m, NOW).await.unwrap();
        let calls = upd.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, "/api/v1/tasks/5");
        // 全三字段载荷（镜像行打底 + op 覆盖；live 实锤：省略 due_date = 显式清空）
        let body: serde_json::Value = serde_json::from_str(&calls[0].1).unwrap();
        assert_eq!(
            body,
            serde_json::json!({"title": "B", "due_date": "0001-01-01T00:00:00Z", "done": false})
        );
        assert_eq!(out.pushed, 1);
        assert!(out.push_failed.is_none());
        assert!(m.pending_ops().unwrap().is_empty(), "成功后 op 删除");
        let rows = m.view_rows().unwrap();
        assert_eq!(rows[0].title, "B", "镜像行用响应体更新");
        assert_eq!(rows[0].updated, "2026-12-10T08:00:00Z");
        m.close();
        std::fs::remove_dir_all(&_d).unwrap();
    }

    #[tokio::test]
    async fn conflict_server_newer_drops_without_post() {
        let (_d, m) = temp("srvwin");
        m.upsert_tasks(&[tr(5, "A", "old", false)], "f").unwrap();
        // 本地 op 早于服务器 updated
        m.enqueue_edit(5, "title", Some("A"), "\"B\"", &iso(SERVER_UPDATED - 3600)).unwrap();
        let upd = StubUpdater::ok_all();
        let stub = stub_routes(vec![tr(5, "C", "2026-12-10T07:00:00Z", false)]);
        let api = VikunjaApi::new("http://x", "t", stub);
        let out = sync_once(&api, &upd, &m, NOW).await.unwrap();
        assert_eq!(upd.calls.lock().unwrap().len(), 0, "服务器胜不推送");
        assert!(m.pending_ops().unwrap().is_empty(), "败局 op 删除");
        assert_eq!(out.dropped_conflicts, 1);
        assert_eq!(m.view_rows().unwrap()[0].title, "C", "显示服务器值");
        m.close();
        std::fs::remove_dir_all(&_d).unwrap();
    }

    #[tokio::test]
    async fn conflict_local_newer_pushes() {
        let (_d, m) = temp("locwin");
        m.upsert_tasks(&[tr(5, "A", "old", false)], "f").unwrap();
        m.enqueue_edit(5, "title", Some("A"), "\"B\"", &iso(SERVER_UPDATED + 3600)).unwrap();
        let upd = StubUpdater::custom(|id, _b| Ok(TaskRow { title: "B".into(), ..row_resp(id, false) }));
        let stub = stub_routes(vec![tr(5, "C", "2026-12-10T07:00:00Z", false)]);
        let api = VikunjaApi::new("http://x", "t", stub);
        let out = sync_once(&api, &upd, &m, NOW).await.unwrap();
        assert_eq!(upd.calls.lock().unwrap().len(), 1, "本地胜推送");
        assert_eq!(out.pushed, 1);
        assert_eq!(m.view_rows().unwrap()[0].title, "B");
        m.close();
        std::fs::remove_dir_all(&_d).unwrap();
    }

    #[tokio::test]
    async fn converged_field_dropped_no_post() {
        let (_d, m) = temp("conv");
        m.upsert_tasks(&[tr(5, "A", "old", false)], "f").unwrap();
        m.enqueue_edit(5, "title", Some("A"), "\"B\"", &iso(NOW)).unwrap();
        let upd = StubUpdater::ok_all();
        let stub = stub_routes(vec![tr(5, "B", "2026-12-10T07:00:00Z", false)]); // 服务器已同值
        let api = VikunjaApi::new("http://x", "t", stub);
        let out = sync_once(&api, &upd, &m, NOW).await.unwrap();
        assert_eq!(upd.calls.lock().unwrap().len(), 0);
        assert!(m.pending_ops().unwrap().is_empty());
        assert_eq!(out.pushed, 0);
        assert_eq!(out.dropped_conflicts, 0, "收敛不是冲突");
        m.close();
        std::fs::remove_dir_all(&_d).unwrap();
    }

    #[tokio::test]
    async fn push_404_drops_ops_and_row() {
        let (_d, m) = temp("gone404");
        m.upsert_tasks(&[tr(5, "A", "old", false)], "f").unwrap();
        m.enqueue_edit(5, "title", Some("A"), "\"B\"", &iso(NOW)).unwrap();
        let upd = StubUpdater::custom(|_id, _b| {
            Err(ApiError { status: 404, message: "not found".into() })
        });
        let stub = stub_routes(vec![]); // 服务器已无此任务
        let api = VikunjaApi::new("http://x", "t", stub);
        let out = sync_once(&api, &upd, &m, NOW).await.unwrap();
        assert!(m.pending_ops().unwrap().is_empty(), "404 清 op");
        assert!(m.view_rows().unwrap().is_empty(), "404 清行");
        assert!(out.push_failed.is_none(), "404 不算失败");
        assert_eq!(out.dropped_404, 1, "404 计数供 bootlog 留痕（反目标：静默丢编辑）");
        m.close();
        std::fs::remove_dir_all(&_d).unwrap();
    }

    #[tokio::test]
    async fn push_401_keeps_ops_stops_round() {
        let (_d, m) = temp("unauth401");
        m.upsert_tasks(&[tr(5, "A", "old", false), tr(7, "X", "old", false)], "f").unwrap();
        m.enqueue_edit(5, "title", Some("A"), "\"B\"", &iso(NOW)).unwrap();
        m.enqueue_edit(7, "title", Some("X"), "\"Y\"", &iso(NOW)).unwrap();
        let upd = StubUpdater::custom(|_id, _b| {
            Err(ApiError { status: 401, message: "Vikunja 认证失败：检查 VIKUNJA_API_TOKEN".into() })
        });
        let stub = stub_routes(vec![tr(5, "A", "old", false), tr(7, "X", "old", false)]);
        let api = VikunjaApi::new("http://x", "t", stub);
        let out = sync_once(&api, &upd, &m, NOW).await.unwrap();
        assert_eq!(upd.calls.lock().unwrap().len(), 1, "首个失败即停轮");
        assert_eq!(m.pending_ops().unwrap().len(), 2, "op 保留");
        assert!(out.push_failed.as_deref().unwrap_or("").contains("认证失败"));
        let errs = m.pending_ops().unwrap();
        assert!(errs[0].error.as_deref().unwrap_or("").contains("认证失败"), "错误落 op");
        m.close();
        std::fs::remove_dir_all(&_d).unwrap();
    }

    #[tokio::test]
    async fn pull_failure_blocks_push() {
        let (_d, m) = temp("pullfail");
        m.upsert_tasks(&[tr(5, "A", "old", false)], "f").unwrap();
        m.enqueue_edit(5, "title", Some("A"), "\"B\"", &iso(NOW)).unwrap();
        let stub = MiniStub::new(|u| {
            if u.contains("/api/v1/tasks") {
                Some(Err(0)) // 传输层错误
            } else {
                Some(Ok("[]".to_string()))
            }
        });
        let upd = StubUpdater::ok_all();
        let api = VikunjaApi::new("http://x", "t", stub);
        let r = sync_once(&api, &upd, &m, NOW).await;
        assert!(r.is_err(), "拉取失败 → Err");
        assert_eq!(upd.calls.lock().unwrap().len(), 0, "绝不盲推");
        assert_eq!(m.pending_ops().unwrap().len(), 1, "op 原样保留");
        m.close();
        std::fs::remove_dir_all(&_d).unwrap();
    }

    #[tokio::test]
    async fn reconcile_exempts_pending_and_pushed_rows() {
        let (_d, m) = temp("keep");
        // task 2：done op 推送成功（先入队→分组在前）→ 响应 done=true → 行保留且 done=1
        m.upsert_tasks(&[tr(999, "X", "old", false), tr(2, "T", "old", false)], "f").unwrap();
        m.enqueue_edit(2, "done", Some("false"), "true", &iso(NOW)).unwrap();
        // X=999：不在拉取结果里、有 op、推送 500 → op 保留 → 行豁免保留
        m.enqueue_edit(999, "title", Some("X"), "\"X2\"", &iso(NOW)).unwrap();
        let upd = StubUpdater::custom(|id, _b| {
            if id == 999 {
                Err(ApiError { status: 500, message: "boom".into() })
            } else {
                Ok(row_resp(id, true))
            }
        });
        let stub = stub_routes(vec![tr(2, "T", "old", false), tr(3, "Other", "old", false)]);
        let api = VikunjaApi::new("http://x", "t", stub);
        let out = sync_once(&api, &upd, &m, NOW).await.unwrap();
        let rows = m.view_rows().unwrap();
        let ids: Vec<i64> = rows.iter().map(|r| r.id).collect();
        assert!(ids.contains(&999), "未推 op 行豁免 reconcile");
        assert!(ids.contains(&2), "推送成功行不被误删");
        assert!(ids.contains(&3), "本轮拉到的行保留");
        let t2 = rows.iter().find(|r| r.id == 2).unwrap();
        assert!(t2.done_pending, "done=true 行显示已完成待同步");
        assert!(m.pending_ops_for_task(999).len() == 1, "999 的 op 保留");
        assert!(out.push_failed.is_some());
        // 推送成功 → 下一轮强制全量（done 行 60s 内被 reconcile 清理；撤销场景无缝返回）
        assert_eq!(m.meta_get("last_full_sync").as_deref(), Some("0"));
        m.close();
        std::fs::remove_dir_all(&_d).unwrap();
    }

    #[tokio::test]
    async fn push_rebases_ops_created_during_flight() {
        let (_d, m) = temp("rebase");
        m.upsert_tasks(&[tr(5, "A", "old", false)], "f").unwrap();
        let op1 = m.enqueue_edit(5, "title", Some("A"), "\"B\"", &iso(NOW)).unwrap();
        let op2 = m.enqueue_edit(5, "title", Some("A"), "\"C\"", &iso(NOW + 5)).unwrap();
        let upd = StubUpdater::custom(|id, _b| Ok(TaskRow { title: "B".into(), ..row_resp(id, false) }));
        let edits = vec![FieldEdit {
            field: "title".into(),
            base: Some("A".into()),
            new: "\"B\"".into(),
            ts_unix: NOW,
        }];
        let n = push_task_ops(&upd, &m, 5, &edits, &[op1]).await.unwrap();
        assert_eq!(n, 1);
        let left = m.pending_ops_for_task(5);
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].id, op2, "快照外 op 保留");
        assert_eq!(left[0].old_value.as_deref(), Some("B"), "rebase 到已推值");
        m.close();
        std::fs::remove_dir_all(&_d).unwrap();
    }

    #[tokio::test]
    async fn push_rereads_pending_before_post() {
        let (_d, m) = temp("reread");
        let op1 = m.enqueue_edit(5, "title", Some("A"), "\"B\"", &iso(NOW)).unwrap();
        m.delete_ops(&[op1]); // 推送前被 discard
        let upd = StubUpdater::ok_all();
        let edits = vec![FieldEdit {
            field: "title".into(),
            base: Some("A".into()),
            new: "\"B\"".into(),
            ts_unix: NOW,
        }];
        let n = push_task_ops(&upd, &m, 5, &edits, &[op1]).await.unwrap();
        assert_eq!(n, 0);
        assert_eq!(upd.calls.lock().unwrap().len(), 0, "op 已删 → 空载荷不请求");
        m.close();
        std::fs::remove_dir_all(&_d).unwrap();
    }
}

// ---------- M2 Task 4 实现: 推送引擎 ----------

#[derive(Debug)]
pub enum PushErr {
    Gone(String), // 404：任务已删，op 与镜像行清理
    Retry(String), // 其余失败：op 保留，下轮重试
}

fn field_value_of(r: &crate::api::TaskRow, field: &str) -> Option<String> {
    match field {
        "title" => Some(r.title.clone()),
        "due_date" => r.due_date.clone(),
        "done" => Some(if r.done { "true".to_string() } else { "false".to_string() }),
        _ => None,
    }
}

// M2 推送轮：有 pending op → 强制全量拉取（增量水位会漏老远端改动，盲推=覆盖没见过的状态）
async fn m2_sync_pending<T: crate::api::Transport, U: crate::api::TaskUpdater>(
    api: &crate::api::VikunjaApi<T>,
    updater: &U,
    mirror: &Mirror,
    pending: Vec<EditOp>,
    now_unix: i64,
) -> Result<SyncOutcome, String> {
    let fetched_at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    // 1. 全量拉取——先拉后推，拉取失败绝不推送
    let rows = api.list_tasks("done = false").await.map_err(|e| e.to_string())?;
    let projects = api.list_projects().await.map_err(|e| e.to_string())?;
    mirror.upsert_tasks(&rows, &fetched_at).map_err(|e| e.to_string())?;
    mirror.replace_projects(&projects).map_err(|e| e.to_string())?;

    // 2. 快照 → collapse → merge（丢弃的 op 此处落库删除并留痕）
    let groups = collapse_ops(&pending);
    let mut pushed = 0usize;
    let mut dropped_conflicts = 0usize;
    let mut dropped_404 = 0usize;
    let mut push_failed: Option<String> = None;
    let mut pushed_ids: Vec<i64> = Vec::new();

    for g in groups {
        let server = rows.iter().find(|r| r.id == g.task_id);
        let mut kept: Vec<FieldEdit> = Vec::new();
        for fe in &g.fields {
            let (server_now, s_updated) = match server {
                Some(r) => (field_value_of(r, &fe.field), iso_to_unix(&r.updated).unwrap_or(0)),
                None => (None, 0i64),
            };
            match merge_field(&fe.field, fe.base.as_deref(), &fe.new, fe.ts_unix, server_now.as_deref(), s_updated) {
                MergeVerdict::Keep => kept.push(fe.clone()),
                MergeVerdict::Drop => {
                    let ids: Vec<i64> = pending
                        .iter()
                        .filter(|o| o.task_id == g.task_id && o.field == fe.field)
                        .map(|o| o.id)
                        .collect();
                    mirror.delete_ops(&ids);
                    // 区分规则2（收敛，静默丢弃）与规则3（服务器胜，冲突计数＋日志留痕）
                    let converged = server_now.as_deref() == json_str_or_none(&fe.new).as_deref();
                    if converged {
                        eprintln!(
                            "[vk-local] merge converge: task {} field {} 与服务器同值，丢弃",
                            g.task_id, fe.field
                        );
                    } else {
                        dropped_conflicts += 1;
                        eprintln!(
                            "[vk-local] merge drop: task {} field {} 本地 {} → {} 被服务器值 {} 覆盖（server newer）",
                            g.task_id,
                            fe.field,
                            fe.base.as_deref().unwrap_or("None"),
                            json_str_or_none(&fe.new).unwrap_or_default(),
                            server_now.as_deref().unwrap_or("None")
                        );
                    }
                }
            }
        }
        if kept.is_empty() || push_failed.is_some() {
            continue;
        }
        // 3. 推送（快照 op id 限本 task；失败分叉见 push_task_ops）
        let ids: Vec<i64> = pending.iter().filter(|o| o.task_id == g.task_id).map(|o| o.id).collect();
        match push_task_ops(updater, mirror, g.task_id, &kept, &ids).await {
            Ok(n) => {
                pushed += n;
                if n > 0 {
                    pushed_ids.push(g.task_id);
                }
            }
            Err(PushErr::Gone(msg)) => {
                dropped_404 += 1;
                eprintln!("[vk-local] push 404: task {} 已删除，op 与镜像行清理（{msg}）", g.task_id);
            }
            Err(PushErr::Retry(msg)) => {
                eprintln!("[vk-local] push failed: task {} op 保留下轮重试（{msg}）", g.task_id);
                if push_failed.is_none() {
                    push_failed = Some(msg);
                }
                break; // 首个失败停轮，剩余 task 下轮重试
            }
        }
    }

    // 4. reconcile：keep = 本轮全量 ∪ 仍有 op 的行 ∪ 本轮推送成功的行
    let mut keep: Vec<i64> = rows.iter().map(|r| r.id).collect();
    for id in mirror.pending_task_ids() {
        if !keep.contains(&id) {
            keep.push(id);
        }
    }
    for id in pushed_ids {
        if !keep.contains(&id) {
            keep.push(id);
        }
    }
    let deleted = mirror.reconcile(&keep).map_err(|e| e.to_string())?;
    mirror.meta_set("last_full_sync", &now_unix.to_string());
    mirror.meta_set("last_inc_sync", &now_unix.to_string());
    if pushed > 0 {
        // 本轮推送成功 → 下一轮强制全量：done=true 行尽快被 reconcile 清理、
        // 撤销场景（push done=false）由全量拉取无缝带回（消除 inc 水位缝隙）
        mirror.meta_set("last_full_sync", "0");
    }
    Ok(SyncOutcome {
        mode: "full",
        upserted: rows.len(),
        deleted,
        pushed,
        push_failed,
        dropped_conflicts,
        dropped_404,
    })
}

// 推送一个 task 的幸存 op：POST 前重读 pending（并发 discard 生效）→ 成功删快照 op＋rebase＋行更新
pub async fn push_task_ops<U: crate::api::TaskUpdater>(
    updater: &U,
    mirror: &Mirror,
    task_id: i64,
    edits: &[FieldEdit],
    snapshot_ids: &[i64],
) -> Result<usize, PushErr> {
    let fresh = mirror.pending_ops_for_task(task_id);
    let snap_set: std::collections::HashSet<i64> = snapshot_ids.iter().copied().collect();
    let mut pushed_fields: Vec<&FieldEdit> = Vec::new();
    let mut overrides: Vec<(&str, serde_json::Value)> = Vec::new();
    for fe in edits {
        // 该字段还有任一快照 op 存活才推（期间被 discard 的字段不进载荷）
        let alive = fresh.iter().any(|o| snap_set.contains(&o.id) && o.field == fe.field);
        if !alive {
            continue;
        }
        let v: serde_json::Value = serde_json::from_str(&fe.new)
            .unwrap_or(serde_json::Value::String(fe.new.clone()));
        overrides.push((fe.field.as_str(), v));
        pushed_fields.push(fe);
    }
    if pushed_fields.is_empty() {
        return Ok(0);
    }
    // 全三字段载荷（live 验收实锤：省略 due_date = 显式清空）——镜像行值打底，op 值覆盖
    let row = mirror.task_row(task_id);
    let ov = |f: &str| overrides.iter().find(|(k, _)| *k == f).map(|(_, v)| v.clone());
    let mut payload = serde_json::Map::new();
    payload.insert(
        "title".to_string(),
        ov("title").unwrap_or(serde_json::Value::String(
            row.as_ref().map(|r| r.title.clone()).unwrap_or_default(),
        )),
    );
    payload.insert(
        "due_date".to_string(),
        ov("due_date").unwrap_or_else(|| {
            row.as_ref()
                .and_then(|r| r.due_date.clone())
                .map(serde_json::Value::String)
                .unwrap_or(serde_json::Value::Null)
        }),
    );
    payload.insert(
        "done".to_string(),
        ov("done").unwrap_or(serde_json::Value::Bool(
            row.as_ref().map(|r| r.done).unwrap_or(false),
        )),
    );
    let snap_alive: Vec<i64> = fresh
        .iter()
        .filter(|o| snap_set.contains(&o.id))
        .map(|o| o.id)
        .collect();
    let resp = match updater.update_task(task_id, &serde_json::Value::Object(payload)).await {
        Ok(r) => r,
        Err(e) => {
            let msg = e.to_string();
            if e.status == 404 {
                mirror.delete_task_with_ops(task_id);
                return Err(PushErr::Gone(msg));
            }
            mirror.set_op_errors(&snap_alive, &msg);
            return Err(PushErr::Retry(msg));
        }
    };
    // 成功：删快照中仍存 op；快照外同字段 op rebase base=已推值；镜像行用响应体更新
    mirror.delete_ops(&snap_alive);
    for fe in &pushed_fields {
        let new_base = match fe.field.as_str() {
            "title" => resp.title.clone(),
            "due_date" => resp
                .due_date
                .clone()
                .unwrap_or_else(|| "0001-01-01T00:00:00Z".to_string()),
            "done" => {
                if resp.done {
                    "true".to_string()
                } else {
                    "false".to_string()
                }
            }
            _ => continue,
        };
        mirror.rebase_ops(task_id, &fe.field, &new_base);
    }
    let fetched_at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    mirror
        .upsert_tasks(std::slice::from_ref(&resp), &fetched_at)
        .map_err(|e| PushErr::Retry(e.to_string()))?;
    Ok(pushed_fields.len())
}

#[cfg(test)]
mod skew_tests {
    use super::*;

    // 验收实锤（2026-12-10 live）：NAS 时钟略快，本地新编辑（差 1 秒内）被判负丢弃。
    // 容忍窗：本地 ts +2s ≥ server updated → 本地胜。
    #[test]
    fn skew_within_tolerance_local_wins() {
        let v = merge_field("title", Some("A"), "B", 1998, Some("C"), 2000);
        assert_eq!(v, MergeVerdict::Keep, "2 秒内的服务器改动视同平手，归本地");
        let v2 = merge_field("title", Some("A"), "B", 1000, Some("C"), 2000);
        assert_eq!(v2, MergeVerdict::Drop, "超出容忍窗仍按时间戳判");
    }
}

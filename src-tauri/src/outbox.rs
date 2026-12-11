// 本地离线收件箱队列（rusqlite 平移自 src/outbox.js）。
// NAS Vikunja 是唯一真相源，这里只是待发队列：
// queue() 返回非 sent 全集（含 failed，供补投重试），按 id 升序保证先记的先投。

use rusqlite::Connection;
use serde::Serialize;
use std::path::Path;
use std::sync::Mutex;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS outbox (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  title TEXT NOT NULL,
  created_at TEXT NOT NULL,
  status TEXT NOT NULL DEFAULT 'pending',
  sent_at TEXT,
  error TEXT,
  project_id INTEGER
);
";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub id: i64,
    pub title: String,
    pub created_at: String,
    pub status: String,
    pub error: Option<String>,
    pub project_id: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Counts {
    pub queue: i64,
    pub sent: i64,
    pub failed: i64,
}

pub struct Outbox {
    conn: Mutex<Option<Connection>>,
}

macro_rules! with_conn {
    ($self:expr, $conn:ident, $body:expr) => {{
        let guard = $self.conn.lock().unwrap();
        let $conn = guard.as_ref().expect("outbox already closed");
        $body
    }};
}

fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

impl Outbox {
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.execute_batch(SCHEMA)?;
        Self::migrate_project_id_column(&conn)?;
        Ok(Outbox { conn: Mutex::new(Some(conn)) })
    }

    // M3：升级兼容——旧库（M2 及以前无 project_id 列）补列；旧行 NULL=默认项目（Review Focus 1）
    fn migrate_project_id_column(conn: &Connection) -> rusqlite::Result<()> {
        let has_column: bool = conn
            .prepare("PRAGMA table_info(outbox)")?
            .query_map([], |r| r.get::<_, String>(1))?
            .filter_map(Result::ok)
            .any(|name| name == "project_id");
        if !has_column {
            conn.execute("ALTER TABLE outbox ADD COLUMN project_id INTEGER", [])?;
        }
        Ok(())
    }

    pub fn enqueue(&self, title: &str, project_id: Option<i64>) -> i64 {
        with_conn!(self, conn, {
            conn.execute(
                "INSERT INTO outbox (title, created_at, project_id) VALUES (?1, ?2, ?3)",
                rusqlite::params![title, now_iso(), project_id],
            )
            .unwrap();
            conn.last_insert_rowid()
        })
    }

    // M3：404 毒行重定向——清空目标项目，该行改投默认项目（flush.rs 调用）
    pub fn clear_project(&self, id: i64) {
        with_conn!(self, conn, {
            conn.execute("UPDATE outbox SET project_id = NULL WHERE id = ?1", [id])
                .unwrap();
        })
    }

    pub fn queue(&self) -> Vec<Row> {
        with_conn!(self, conn, {
        let mut stmt = conn
            .prepare("SELECT id, title, created_at, status, error, project_id FROM outbox WHERE status != 'sent' ORDER BY id")
            .unwrap();
            stmt.query_map([], |r| {
                Ok(Row {
                    id: r.get(0)?,
                    title: r.get(1)?,
                    created_at: r.get(2)?,
                    status: r.get(3)?,
                    error: r.get(4)?,
                    project_id: r.get(5)?,
                })
            })
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
        })
    }

    pub fn mark_sent(&self, id: i64) {
        with_conn!(self, conn, {
            conn.execute(
                "UPDATE outbox SET status = 'sent', sent_at = ?1, error = NULL WHERE id = ?2",
                rusqlite::params![now_iso(), id],
            )
            .unwrap();
        })
    }

    pub fn mark_failed(&self, id: i64, error: &str) {
        with_conn!(self, conn, {
            conn.execute(
                "UPDATE outbox SET status = 'failed', error = ?1 WHERE id = ?2",
                rusqlite::params![error, id],
            )
            .unwrap();
        })
    }

    pub fn counts(&self) -> Counts {
        with_conn!(self, conn, {
            conn.query_row(
                "SELECT
                   COUNT(*) FILTER (WHERE status != 'sent') AS queue,
                   COUNT(*) FILTER (WHERE status = 'sent') AS sent,
                   COUNT(*) FILTER (WHERE status = 'failed') AS failed
                 FROM outbox",
                [],
                |r| {
                    Ok(Counts {
                        queue: r.get(0)?,
                        sent: r.get(1)?,
                        failed: r.get(2)?,
                    })
                },
            )
            .unwrap()
        })
    }

    pub fn close(&self) {
        // 真正关连接释放 SQLite 文件句柄（OS error 32 的教训）；与 JS 版 close() 语义一致。
        // 显式 TRUNCATE checkpoint（退出路径 app.exit(0) 不跑 Drop——M1 遗留修复）；二次 close 幂等
        if let Ok(guard) = self.conn.lock() {
            if let Some(conn) = guard.as_ref() {
                let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
            }
        }
        *self.conn.lock().unwrap_or_else(|p| p.into_inner()) = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    fn temp_db(tag: &str) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("vk-outbox-test-{}-{}", tag, std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("outbox.db");
        (dir, path)
    }

    // 断言平移自 test/outbox.test.mjs
    #[test]
    fn enqueue_then_queue_has_one_row_with_correct_fields() {
        let (_dir, path) = temp_db("fields");
        let ob = Outbox::open(&path).unwrap();
        let id = ob.enqueue("周报", None);
        let q = ob.queue();
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].id, id);
        assert_eq!(q[0].title, "周报");
        assert_eq!(q[0].status, "pending");
        assert!(q[0].created_at.starts_with(|c: char| c.is_ascii_digit()));
        assert!(!q[0].created_at.is_empty());
        ob.close();
        fs::remove_dir_all(&_dir).unwrap();
    }

    #[test]
    fn mark_sent_removes_from_queue_and_counts_sent() {
        let (_dir, path) = temp_db("sent");
        let ob = Outbox::open(&path).unwrap();
        let id = ob.enqueue("a", None);
        ob.mark_sent(id);
        assert_eq!(ob.queue().len(), 0);
        assert_eq!(ob.counts(), Counts { queue: 0, sent: 1, failed: 0 });
        ob.close();
        fs::remove_dir_all(&_dir).unwrap();
    }

    #[test]
    fn mark_failed_keeps_row_in_queue_with_error() {
        let (_dir, path) = temp_db("failed");
        let ob = Outbox::open(&path).unwrap();
        let id = ob.enqueue("b", None);
        ob.mark_failed(id, "网络炸了");
        let q = ob.queue();
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].status, "failed");
        assert_eq!(q[0].error.as_deref(), Some("网络炸了"));
        assert_eq!(ob.counts(), Counts { queue: 1, sent: 0, failed: 1 });
        ob.close();
        fs::remove_dir_all(&_dir).unwrap();
    }

    #[test]
    fn queue_ordered_by_id_and_excludes_sent() {
        let (_dir, path) = temp_db("order");
        let ob = Outbox::open(&path).unwrap();
        let a = ob.enqueue("a", None);
        let b = ob.enqueue("b", None);
        let c = ob.enqueue("c", None);
        ob.mark_sent(b);
        let q = ob.queue();
        let ids: Vec<i64> = q.iter().map(|r| r.id).collect();
        assert_eq!(ids, vec![a, c]); // 升序且排除 sent
        ob.close();
        fs::remove_dir_all(&_dir).unwrap();
    }

    #[test]
    fn data_survives_reopen_sync_persistence() {
        let (_dir, path) = temp_db("persist");
        {
            let ob1 = Outbox::open(&path).unwrap();
            ob1.enqueue("持久化", None);
            ob1.close();
        }
        let ob2 = Outbox::open(&path).unwrap();
        let q = ob2.queue();
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].title, "持久化");
        ob2.close();
        fs::remove_dir_all(&_dir).unwrap();
    }

    // ---------- M3 Task 2: project_id 列 ----------

    #[test]
    fn enqueue_roundtrips_project_id() {
        let (_dir, path) = temp_db("projid");
        let ob = Outbox::open(&path).unwrap();
        let a = ob.enqueue("带项目", Some(7));
        let b = ob.enqueue("默认", None);
        let q = ob.queue();
        assert_eq!(q.len(), 2);
        let row_a = q.iter().find(|r| r.id == a).unwrap();
        let row_b = q.iter().find(|r| r.id == b).unwrap();
        assert_eq!(row_a.project_id, Some(7));
        assert_eq!(row_b.project_id, None);
        ob.close();
        fs::remove_dir_all(&_dir).unwrap();
    }

    // 升级兼容（Review Focus 1）：旧库（无 project_id 列）迁移后旧行照常在队、按默认项目投递
    #[test]
    fn legacy_rows_migrate_to_null_project() {
        let dir = std::env::temp_dir().join(format!("vk-outbox-legacy-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("outbox.db");
        // 旧表形状（M2 及以前）：无 project_id 列
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE outbox (
               id INTEGER PRIMARY KEY AUTOINCREMENT,
               title TEXT NOT NULL,
               created_at TEXT NOT NULL,
               status TEXT NOT NULL DEFAULT 'pending',
               sent_at TEXT,
               error TEXT
             );
             INSERT INTO outbox (title, created_at) VALUES ('旧行', '2026-12-10T00:00:00Z');",
        )
        .unwrap();
        drop(conn);
        let ob = Outbox::open(&path).unwrap();
        let q = ob.queue();
        assert_eq!(q.len(), 1, "旧行仍在队列");
        assert_eq!(q[0].project_id, None, "旧行迁移为 NULL=默认项目");
        ob.enqueue("新行", Some(9));
        let q2 = ob.queue();
        let new_row = q2.iter().find(|r| r.title == "新行").unwrap();
        assert_eq!(new_row.project_id, Some(9), "迁移后新行可带项目");
        ob.close();
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn clear_project_nulls_target_row() {
        let (_dir, path) = temp_db("clearproj");
        let ob = Outbox::open(&path).unwrap();
        let id = ob.enqueue("待重定向", Some(9));
        ob.clear_project(id);
        let q = ob.queue();
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].project_id, None, "clear_project 后该行改投默认项目");
        ob.close();
        fs::remove_dir_all(&_dir).unwrap();
    }
}

// ---------- M2 Task 5: 退出 checkpoint WAL ----------

#[cfg(test)]
mod close_tests {
    use super::*;
    use std::fs;

    #[test]
    fn close_checkpoints_wal_and_data_survives() {
        let dir = std::env::temp_dir().join(format!("vk-close-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("outbox.db");
        let ob = Outbox::open(&path).unwrap();
        ob.enqueue("checkpoint 数据", None);
        ob.close();
        // WAL 被 TRUNCATE：文件不存在或 0 字节
        let wal = dir.join("outbox.db-wal");
        let wal_size = fs::metadata(&wal).map(|m| m.len()).unwrap_or(0);
        assert!(wal_size == 0, "close 后 -wal 必须清空（实际 {wal_size} 字节）");
        // 数据完好
        let ob2 = Outbox::open(&path).unwrap();
        let q = ob2.queue();
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].title, "checkpoint 数据");
        ob2.close();
        // 二次 close 幂等不 panic
        ob2.close();
        fs::remove_dir_all(&dir).unwrap();
    }
}

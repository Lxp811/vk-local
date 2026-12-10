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
  error TEXT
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
        Ok(Outbox { conn: Mutex::new(Some(conn)) })
    }

    pub fn enqueue(&self, title: &str) -> i64 {
        with_conn!(self, conn, {
            conn.execute(
                "INSERT INTO outbox (title, created_at) VALUES (?1, ?2)",
                rusqlite::params![title, now_iso()],
            )
            .unwrap();
            conn.last_insert_rowid()
        })
    }

    pub fn queue(&self) -> Vec<Row> {
        with_conn!(self, conn, {
        let mut stmt = conn
            .prepare("SELECT id, title, created_at, status, error FROM outbox WHERE status != 'sent' ORDER BY id")
            .unwrap();
            stmt.query_map([], |r| {
                Ok(Row {
                    id: r.get(0)?,
                    title: r.get(1)?,
                    created_at: r.get(2)?,
                    status: r.get(3)?,
                    error: r.get(4)?,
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
        let id = ob.enqueue("周报");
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
        let id = ob.enqueue("a");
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
        let id = ob.enqueue("b");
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
        let a = ob.enqueue("a");
        let b = ob.enqueue("b");
        let c = ob.enqueue("c");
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
            ob1.enqueue("持久化");
            ob1.close();
        }
        let ob2 = Outbox::open(&path).unwrap();
        let q = ob2.queue();
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].title, "持久化");
        ob2.close();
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
        ob.enqueue("checkpoint 数据");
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

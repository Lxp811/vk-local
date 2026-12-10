// Task 2 GREEN 补丁：mirror.rs 存储层改造（一次性脚本，用后即删）
const fs = require("fs");
const p = "src-tauri/src/mirror.rs";
let s = fs.readFileSync(p, "utf8").replace(/\r\n/g, "\n");
let fail = (m) => { console.error("PATCH FAIL: " + m); process.exit(1); };

// 1. SCHEMA：mirror_tasks 加 done 列 + editlog 表
const oldSchema = `const SCHEMA: &str = "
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
";`;
const newSchema = `const SCHEMA: &str = "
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
";`;
if (!s.includes(oldSchema)) fail("schema");
s = s.replace(oldSchema, newSchema);

// 2. open(): done 列迁移（存量 M1 库无该列）
const oldOpen = `        let conn = Connection::open(path)?;
        conn.execute_batch(SCHEMA)?;`;
const newOpen = `        let conn = Connection::open(path)?;
        conn.execute_batch(SCHEMA)?;
        migrate_done_column(&conn);`;
if (!s.includes(oldOpen)) fail("open");
s = s.replace(oldOpen, newOpen);

// 3. ViewRow 扩展
const oldViewRow = `pub struct ViewRow {
    pub id: i64,
    pub project_id: i64,
    pub title: String,
    pub due_date: Option<String>,
    pub project_title: Option<String>,
}`;
const newViewRow = `pub struct ViewRow {
    pub id: i64,
    pub project_id: i64,
    pub title: String,
    pub due_date: Option<String>,
    pub project_title: Option<String>,
    pub done: bool,
    pub edited: bool,
    pub done_pending: bool,
}`;
if (!s.includes(oldViewRow)) fail("viewrow");
s = s.replace(oldViewRow, newViewRow);

// 4. upsert_tasks 写 done
const oldUpsert = `                let mut stmt = conn.prepare(
                    "INSERT OR REPLACE INTO mirror_tasks (id, project_id, title, due_date, updated, fetched_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                )?;
                for r in rows {
                    stmt.execute(rusqlite::params![r.id, r.project_id, r.title, r.due_date, r.updated, fetched_at])?;
                }`;
const newUpsert = `                let mut stmt = conn.prepare(
                    "INSERT OR REPLACE INTO mirror_tasks (id, project_id, title, due_date, updated, fetched_at, done) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                )?;
                for r in rows {
                    stmt.execute(rusqlite::params![r.id, r.project_id, r.title, r.due_date, r.updated, fetched_at, r.done as i64])?;
                }`;
if (!s.includes(oldUpsert)) fail("upsert");
s = s.replace(oldUpsert, newUpsert);

// 5. view_rows 全量重写（overlay 合并显示）
const oldViewRows = `    pub fn view_rows(&self) -> rusqlite::Result<Vec<ViewRow>> {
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
    }`;
const newViewRows = `    pub fn view_rows(&self) -> rusqlite::Result<Vec<ViewRow>> {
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
                "SELECT t.id, t.project_id, t.title, t.due_date, p.title, t.done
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
                        edited: false,
                        done_pending: false,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }`;
if (!s.includes(oldViewRows)) fail("view_rows");
s = s.replace(oldViewRows, newViewRows);

fs.writeFileSync(p, s);
console.log("patch applied");

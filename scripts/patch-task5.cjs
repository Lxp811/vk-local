// Task 5 GREEN 补丁：lib.rs 布线 + outbox/mirror close checkpoint
const fs = require("fs");
const path = require("path");
const root = path.resolve(__dirname, "..");
let fail = (m) => { console.error("PATCH FAIL: " + m); process.exit(1); };

// ---- outbox.rs: close 显式 checkpoint + 幂等 ----
let ob = fs.readFileSync(path.join(root, "src-tauri/src/outbox.rs"), "utf8").replace(/\r\n/g, "\n");
const oldClose = `    pub fn close(&self) {
        // 真正关连接释放 SQLite 文件句柄（OS error 32 的教训）；与 JS 版 close() 语义一致
        *self.conn.lock().unwrap() = None;
    }`;
const newClose = `    pub fn close(&self) {
        // 真正关连接释放 SQLite 文件句柄（OS error 32 的教训）；与 JS 版 close() 语义一致。
        // 显式 TRUNCATE checkpoint（退出路径 app.exit(0) 不跑 Drop——M1 遗留修复）；二次 close 幂等
        if let Ok(guard) = self.conn.lock() {
            if let Some(conn) = guard.as_ref() {
                let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
            }
        }
        *self.conn.lock().unwrap_or_else(|p| p.into_inner()) = None;
    }`;
if (!ob.includes(oldClose)) fail("outbox.close");
ob = ob.replace(oldClose, newClose);
fs.writeFileSync(path.join(root, "src-tauri/src/outbox.rs"), ob);

// ---- lib.rs ----
let s = fs.readFileSync(path.join(root, "src-tauri/src/lib.rs"), "utf8").replace(/\r\n/g, "\n");

// 1. quit 路径关闭两库
const oldQuit = `                    "quit" => app.exit(0),`;
const newQuit = `                    "quit" => {
                        // 退出前显式 checkpoint＋关闭（app.exit(0) 不跑 Drop——M1 遗留修复）
                        {
                            let state = app.state::<Arc<SharedApp>>();
                            let st = state.lock().unwrap();
                            if let Some(o) = &st.outbox {
                                o.close();
                            }
                            if let Some(m) = &st.mirror {
                                m.close();
                            }
                        }
                        app.exit(0);
                    }`;
if (!s.includes(oldQuit)) fail("quit");
s = s.replace(oldQuit, newQuit);

// 2. invoke_handler 注册新命令
const oldHandler = `.invoke_handler(tauri::generate_handler![quick_add, get_config, save_config, counts, view_data, refresh_mirror])`;
const newHandler = `.invoke_handler(tauri::generate_handler![
            quick_add, get_config, save_config, counts, view_data, refresh_mirror, edit_task, discard_edits
        ])`;
if (!s.includes(oldHandler)) fail("handler");
s = s.replace(oldHandler, newHandler);

// 3. ViewData 增加错误字段（builder check Q2）
const oldVd = `    pub last_sync_ok: bool,
    pub last_sync_at: Option<String>,
}`;
const newVd = `    pub last_sync_ok: bool,
    pub last_sync_at: Option<String>,
    pub last_sync_error: Option<String>,
}`;
if (!s.includes(oldVd)) fail("viewdata");
s = s.replace(oldVd, newVd);

const oldEmpty = `        return ViewData { tasks: vec![], pending: vec![], projects: vec![], last_sync_ok: false, last_sync_at: None };`;
const newEmpty = `        return ViewData { tasks: vec![], pending: vec![], projects: vec![], last_sync_ok: false, last_sync_at: None, last_sync_error: None };`;
if (!s.includes(oldEmpty)) fail("viewdata-empty");
s = s.replace(oldEmpty, newEmpty);

// 4. tasks 映射带新标记
const oldMap = `.map(|r| serde_json::json!({"id": r.id, "title": r.title, "dueDate": r.due_date, "projectId": r.project_id, "projectTitle": r.project_title}))`;
const newMap = `.map(|r| serde_json::json!({"id": r.id, "title": r.title, "dueDate": r.due_date, "projectId": r.project_id, "projectTitle": r.project_title, "done": r.done, "edited": r.edited, "donePending": r.done_pending}))`;
if (!s.includes(oldMap)) fail("tasks-map");
s = s.replace(oldMap, newMap);

const oldBuild = `    ViewData { tasks, pending, projects, last_sync_ok, last_sync_at }`;
const newBuild = `    ViewData { tasks, pending, projects, last_sync_ok, last_sync_at, last_sync_error: last_sync_error.filter(|v| !v.is_empty()) }`;
if (!s.includes(oldBuild)) fail("viewdata-build");
s = s.replace(oldBuild, newBuild);

// 5. sync_mirror：推送失败/冲突丢弃留痕 bootlog（契约：Ok 也发事件）
const oldSync = `        Ok(outcome) => {
            let _ = app.emit("mirror-updated", ());
            eprintln!("[vk-local] mirror {}: +{} -{}", outcome.mode, outcome.upserted, outcome.deleted);
        }`;
const newSync = `        Ok(outcome) => {
            let _ = app.emit("mirror-updated", ()); // push_failed 也发：视图同轮刷新出合并值＋错误行
            eprintln!(
                "[vk-local] mirror {}: +{} -{} push={} drop={}",
                outcome.mode, outcome.upserted, outcome.deleted, outcome.pushed, outcome.dropped_conflicts
            );
            if let Ok(d) = app.path().app_data_dir() {
                if let Some(pf) = &outcome.push_failed {
                    boot_log(&d, &format!("mirror push failed: {pf}"));
                }
                if outcome.dropped_conflicts > 0 {
                    boot_log(&d, &format!("mirror dropped {} conflicting edit(s) (server newer)", outcome.dropped_conflicts));
                }
            }
        }`;
if (!s.includes(oldSync)) fail("sync-mirror");
s = s.replace(oldSync, newSync);

fs.writeFileSync(path.join(root, "src-tauri/src/lib.rs"), s);
console.log("patch task5 applied");

// 7c GREEN：flush.rs sent_pairs + capture_direct；lib.rs quick_add 复用
const fs = require("fs");
const path = require("path");
const root = path.resolve(__dirname, "..");
let fail = (m) => { console.error("PATCH FAIL: " + m); process.exit(1); };

let f = fs.readFileSync(path.join(root, "src-tauri/src/flush.rs"), "utf8").replace(/\r\n/g, "\n");

const oldRes = `#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlushResult {
    pub flushed: usize,
    pub failed: usize,
    pub stopped: bool,
}`;
const newRes = `#[derive(Debug, Clone, PartialEq)]
pub struct FlushResult {
    pub flushed: usize,
    pub failed: usize,
    pub stopped: bool,
    pub sent_pairs: Vec<(i64, i64)>, // (本地 outbox id, 服务器 task id)——M1 遗留：结果可对上行
}`;
if (!f.includes(oldRes)) fail("flushresult");
f = f.replace(oldRes, newRes);

const oldBody = `pub async fn flush_once(outbox: &Outbox, api: &impl TaskCreator, project_id: i64) -> FlushResult {
    let queue = outbox.queue();
    if queue.is_empty() {
        return FlushResult { flushed: 0, failed: 0, stopped: false };
    }
    let mut flushed = 0usize;
    let mut failed = 0usize;
    for row in queue {
        match api.create_task(project_id, &row.title).await {
            Ok(_) => {
                outbox.mark_sent(row.id);
                flushed += 1;
            }
            Err(err) => {
                outbox.mark_failed(row.id, &err.message);
                failed += 1;
                return FlushResult { flushed, failed, stopped: true };
            }
        }
    }
    FlushResult { flushed, failed, stopped: false }
}`;
const newBody = `pub async fn flush_once(outbox: &Outbox, api: &impl TaskCreator, project_id: i64) -> FlushResult {
    let queue = outbox.queue();
    if queue.is_empty() {
        return FlushResult { flushed: 0, failed: 0, stopped: false, sent_pairs: vec![] };
    }
    let mut flushed = 0usize;
    let mut failed = 0usize;
    let mut sent_pairs = Vec::new();
    for row in queue {
        match api.create_task(project_id, &row.title).await {
            Ok(server_id) => {
                outbox.mark_sent(row.id);
                sent_pairs.push((row.id, server_id));
                flushed += 1;
            }
            Err(err) => {
                outbox.mark_failed(row.id, &err.message);
                failed += 1;
                return FlushResult { flushed, failed, stopped: true, sent_pairs };
            }
        }
    }
    FlushResult { flushed, failed, stopped: false, sent_pairs }
}

// 直投核心（quick_add 在线分支）：入队→直投→标记。返回 (本地 id, 模式, 服务器 id, 错误)。
// 抽出为可测单元（M1 遗留：直投失败路径无组件级测试）。
pub async fn capture_direct(
    ob: &Outbox,
    api: &impl TaskCreator,
    project_id: i64,
    title: &str,
) -> (i64, &'static str, Option<i64>, Option<String>) {
    let id = ob.enqueue(title);
    match api.create_task(project_id, title).await {
        Ok(task_id) => {
            ob.mark_sent(id);
            (id, "sent", Some(task_id), None)
        }
        Err(e) => {
            ob.mark_failed(id, &e.message);
            (id, "queued", None, Some(e.message))
        }
    }
}`;
if (!f.includes(oldBody)) fail("flush_once");
f = f.replace(oldBody, newBody);

// 旧测试字面量补字段
const oldLit = `FlushResult { flushed: 0, failed: 0, stopped: false }`;
const newLit = `FlushResult { flushed: 0, failed: 0, stopped: false, sent_pairs: vec![] }`;
if (!f.includes(oldLit)) fail("literal");
f = f.split(oldLit).join(newLit);

fs.writeFileSync(path.join(root, "src-tauri/src/flush.rs"), f);

// lib.rs：quick_add 复用 capture_direct + 补投成功 bootlog 带 (local,server) 对
let s = fs.readFileSync(path.join(root, "src-tauri/src/lib.rs"), "utf8").replace(/\r\n/g, "\n");

const oldQa = `    let (ob, api, project_id, id, queue_after) = {
        let st = shared.lock().unwrap();
        let Some(ob) = st.outbox.as_ref() else {
            return Ok(CaptureResult { mode: "error".into(), task_id: None, queue: None, error: Some("outbox 未初始化".into()) });
        };
        let id = ob.enqueue(&title);
        let queue = ob.counts().queue;
        (ob.clone(), st.api.clone(), st.project_id, id, queue)
    };

    let mut result = match (api, project_id) {
        (Some(api), Some(pid)) => match api.create_task(pid, &title).await {
            Ok(task_id) => {
                ob.mark_sent(id);
                CaptureResult { mode: "sent".into(), task_id: Some(task_id), queue: None, error: None }
            }
            Err(e) => {
                ob.mark_failed(id, &e.message);
                CaptureResult { mode: "queued".into(), task_id: None, queue: Some(ob.counts().queue), error: Some(e.message) }
            }
        },
        _ => CaptureResult { mode: "queued".into(), task_id: None, queue: Some(queue_after), error: None },
    };`;
const newQa = `    let (ob, api, project_id) = {
        let st = shared.lock().unwrap();
        let Some(ob) = st.outbox.as_ref() else {
            return Ok(CaptureResult { mode: "error".into(), task_id: None, queue: None, error: Some("outbox 未初始化".into()) });
        };
        (ob.clone(), st.api.clone(), st.project_id)
    };

    let mut result = match (api, project_id) {
        (Some(api), Some(pid)) => {
            // 直投核心（capture_direct，flush.rs 可测单元；语义与原内联分支一致）
            let (id, mode, task_id, err) =
                flush::capture_direct(ob.as_ref(), api.as_ref(), pid, &title).await;
            let _ = id;
            CaptureResult { mode: mode.into(), task_id, queue: None, error: err }
        }
        _ => {
            ob.enqueue(&title);
            CaptureResult { mode: "queued".into(), task_id: None, queue: Some(ob.counts().queue), error: None }
        }
    };`;
if (!s.includes(oldQa)) fail("quick_add");
s = s.replace(oldQa, newQa);

const oldLog = `    rebuild_tray(app);
    if r.flushed > 0 {
        trigger_mirror(shared); // 补投成功即保鲜镜像（V8 无缝隙——审查 I4）
    }`;
const newLog = `    rebuild_tray(app);
    if !r.sent_pairs.is_empty() {
        // M1 遗留：补投结果对得上具体 outbox 行（local id ↔ server id）
        if let Ok(d) = app.path().app_data_dir() {
            boot_log(&d, &format!("flush sent {} task(s): {:?}", r.sent_pairs.len(), r.sent_pairs));
        }
    }
    if r.flushed > 0 {
        trigger_mirror(shared); // 补投成功即保鲜镜像（V8 无缝隙——审查 I4）
    }`;
if (!s.includes(oldLog)) fail("flush-log");
s = s.replace(oldLog, newLog);

fs.writeFileSync(path.join(root, "src-tauri/src/lib.rs"), s);
console.log("patch 7c applied");

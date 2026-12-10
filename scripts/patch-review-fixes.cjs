// Final review 修复：C1 复活 + I1 孤儿 op + I4 收敛误计/逐条留痕
const fs = require("fs");
const path = require("path");
const p = path.resolve(__dirname, "..", "src-tauri", "src", "mirror.rs");
let s = fs.readFileSync(p, "utf8").replace(/\r\n/g, "\n");
let fail = (x) => { console.error("PATCH FAIL: " + x); process.exit(1); };

// 1. SyncOutcome + drop_details
const oldOutcome = `    pub pushed: usize,
    pub push_failed: Option<String>,
    pub dropped_conflicts: usize,
    pub dropped_404: usize,
}`;
const newOutcome = `    pub pushed: usize,
    pub push_failed: Option<String>,
    pub dropped_conflicts: usize,
    pub dropped_404: usize,
    pub drop_details: Vec<String>, // 逐条丢弃留痕（lib.rs 逐行 bootlog——I4）
}`;
if (!s.includes(oldOutcome)) fail("outcome");
s = s.split(oldOutcome).join(newOutcome);

// 2. 签名：sync_once/sync_inner 五参（+fetcher）；调用点升级
const oldSig = `pub async fn sync_once<T: crate::api::Transport, U: crate::api::TaskUpdater>(
    api: &crate::api::VikunjaApi<T>,
    updater: &U,
    mirror: &Mirror,
    now_unix: i64,
) -> Result<SyncOutcome, String> {
    let result = sync_inner(api, updater, mirror, now_unix).await;`;
const newSig = `pub async fn sync_once<T: crate::api::Transport, U: crate::api::TaskUpdater, F: crate::api::TaskFetcher>(
    api: &crate::api::VikunjaApi<T>,
    updater: &U,
    fetcher: &F,
    mirror: &Mirror,
    now_unix: i64,
) -> Result<SyncOutcome, String> {
    let result = sync_inner(api, updater, fetcher, mirror, now_unix).await;`;
if (!s.includes(oldSig)) fail("sync_once-sig");
s = s.replace(oldSig, newSig);

const oldInner = `async fn sync_inner<T: crate::api::Transport, U: crate::api::TaskUpdater>(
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
}`;
const newInner = `async fn sync_inner<T: crate::api::Transport, U: crate::api::TaskUpdater, F: crate::api::TaskFetcher>(
    api: &crate::api::VikunjaApi<T>,
    updater: &U,
    fetcher: &F,
    mirror: &Mirror,
    now_unix: i64,
) -> Result<SyncOutcome, String> {
    let pending = mirror.pending_ops().map_err(|e| e.to_string())?;
    if pending.is_empty() {
        return m1_sync_inner(api, mirror, now_unix).await;
    }
    m2_sync_pending(api, updater, fetcher, mirror, pending, now_unix).await
}`;
if (!s.includes(oldInner)) fail("sync_inner");
s = s.replace(oldInner, newInner);

// 3. 存量调用点补 fetcher 实参（api 兼任 fetcher）
const n = (s.match(/sync_once\(&api, &api, &m, /g) || []).length;
if (n === 0) fail("no-call-sites");
s = s.split("sync_once(&api, &api, &m, ").join("sync_once(&api, &api, &api, &m, ");

// 4. M1 全量 reconcile 豁免轮内新编辑（I1 前半）
const oldM1Reconcile = `    let rows = api.list_tasks("done = false").await.map_err(|e| e.to_string())?;`;
if (!s.includes(oldM1Reconcile)) fail("m1-pull");
// m1 路径的 reconcile 在 replace_projects 之后：
const oldM1Keep = `    let projects = api.list_projects().await.map_err(|e| e.to_string())?;
    mirror.replace_projects(&projects).map_err(|e| e.to_string())?;
    mirror.meta_set("last_full_sync", &now_unix.to_string());
    mirror.meta_set("last_inc_sync", &now_unix.to_string());
    let _ = fell_back;
    Ok(SyncOutcome { mode: "full", upserted: rows.len(), deleted, pushed: 0, push_failed: None, dropped_conflicts: 0, dropped_404: 0 })`;
const newM1Keep = `    let projects = api.list_projects().await.map_err(|e| e.to_string())?;
    mirror.replace_projects(&projects).map_err(|e| e.to_string())?;
    // I1：拉取在途期间新入队的 op，其行不得被对账删除（重读 pending）
    let mut keep = keep;
    for id in mirror.pending_task_ids() {
        if !keep.contains(&id) {
            keep.push(id);
        }
    }
    let deleted = mirror.reconcile(&keep).map_err(|e| e.to_string())?;
    mirror.meta_set("last_full_sync", &now_unix.to_string());
    mirror.meta_set("last_inc_sync", &now_unix.to_string());
    let _ = fell_back;
    Ok(SyncOutcome { mode: "full", upserted: rows.len(), deleted, pushed: 0, push_failed: None, dropped_conflicts: 0, dropped_404: 0, drop_details: vec![] })`;
if (!s.includes(oldM1Keep)) fail("m1-keep");
s = s.replace(oldM1Keep, newM1Keep);

// 原 m1 路径 reconcile 调用去掉（keep 声明保留）
const oldM1Rec = `    let keep: Vec<i64> = rows.iter().map(|r| r.id).collect();
    let deleted = mirror.reconcile(&keep).map_err(|e| e.to_string())?;
    let projects = api.list_projects().await.map_err(|e| e.to_string())?;`;
const newM1Rec = `    let keep: Vec<i64> = rows.iter().map(|r| r.id).collect();
    let projects = api.list_projects().await.map_err(|e| e.to_string())?;`;
if (!s.includes(oldM1Rec)) fail("m1-rec");
s = s.replace(oldM1Rec, newM1Rec);

// 5. m2 签名 + wrapper：行缺失先 GET（C1）；Superseded 计冲突；drop_details 逐条
const oldM2Sig = `async fn m2_sync_pending<T: crate::api::Transport, U: crate::api::TaskUpdater>(
    api: &crate::api::VikunjaApi<T>,
    updater: &U,
    mirror: &Mirror,
    pending: Vec<EditOp>,
    now_unix: i64,
) -> Result<SyncOutcome, String> {`;
const newM2Sig = `async fn m2_sync_pending<T: crate::api::Transport, U: crate::api::TaskUpdater, F: crate::api::TaskFetcher>(
    api: &crate::api::VikunjaApi<T>,
    updater: &U,
    fetcher: &F,
    mirror: &Mirror,
    pending: Vec<EditOp>,
    now_unix: i64,
) -> Result<SyncOutcome, String> {`;
if (!s.includes(oldM2Sig)) fail("m2-sig");
s = s.replace(oldM2Sig, newM2Sig);

const oldDecl = `    let mut dropped_conflicts = 0usize;
    let mut dropped_404 = 0usize;`;
const newDecl = `    let mut dropped_conflicts = 0usize;
    let mut dropped_404 = 0usize;
    let mut drop_details: Vec<String> = Vec::new();`;
if (!s.includes(oldDecl)) fail("decl");
s = s.replace(oldDecl, newDecl);

// Drop 分支：收敛判定走与 merge_field 相同的归一（I4）；详情逐条收集
const oldDrop = `                    mirror.delete_ops(&ids);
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
                    }`;
const newDrop = `                    mirror.delete_ops(&ids);
                    // 区分规则2（收敛，静默丢弃）与规则3（服务器胜，冲突计数＋留痕）；判定与 merge_field 同一归一（I4）
                    if is_converged(&fe.field, &fe.new, server_now.as_deref()) {
                        let line = format!(
                            "task {} field {} 与服务器已同值（收敛），丢弃",
                            g.task_id, fe.field
                        );
                        eprintln!("[vk-local] merge converge: {}", line);
                        drop_details.push(line);
                    } else {
                        dropped_conflicts += 1;
                        let line = format!(
                            "task {} field {} 本地 {} → {} 被服务器值 {} 覆盖（server newer）",
                            g.task_id,
                            fe.field,
                            fe.base.as_deref().unwrap_or("None"),
                            json_str_or_none(&fe.new).unwrap_or_default(),
                            server_now.as_deref().unwrap_or("None")
                        );
                        eprintln!("[vk-local] merge drop: {}", line);
                        drop_details.push(line);
                    }`;
if (!s.includes(oldDrop)) fail("drop-branch");
s = s.replace(oldDrop, newDrop);

// 推送调用点：行缺失先 GET（C1），fetched 传入 push_task_ops；Superseded 处理
const oldPush = `        if kept.is_empty() || push_failed.is_some() {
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
        }`;
const newPush = `        if kept.is_empty() || push_failed.is_some() {
            continue;
        }
        // 3. 推送（快照 op id 限本 task；失败分叉见 push_task_ops）
        let ids: Vec<i64> = pending.iter().filter(|o| o.task_id == g.task_id).map(|o| o.id).collect();
        // C1：任务不在 done=false 拉取里 ≠ 不存在（可能服务器已完成）——先 GET 真相再裁决
        let mut fetched: Option<crate::api::TaskRow> = None;
        if server.is_none() {
            match fetcher.get_task(g.task_id).await {
                Ok(row) => fetched = Some(row),
                Err(e) if e.status == 404 => {
                    dropped_404 += 1;
                    let line = format!("task {} 已在服务器删除（404），op 与镜像行清理", g.task_id);
                    eprintln!("[vk-local] push 404: {}", line);
                    drop_details.push(line);
                    mirror.delete_task_with_ops(g.task_id);
                    continue;
                }
                Err(e) => {
                    let msg = e.to_string();
                    eprintln!("[vk-local] push failed: task {} op 保留下轮重试（{msg}）", g.task_id);
                    mirror.set_op_errors(&ids, &msg);
                    if push_failed.is_none() {
                        push_failed = Some(msg);
                    }
                    break;
                }
            }
        }
        match push_task_ops(updater, fetcher, mirror, g.task_id, &kept, &ids, fetched).await {
            Ok(n) => {
                pushed += n;
                if n > 0 {
                    pushed_ids.push(g.task_id);
                }
            }
            Err(PushErr::Superseded(line)) => {
                // 服务器已完成且无撤销 op：title/due 编辑让位（防复活，C1）
                dropped_conflicts += 1;
                eprintln!("[vk-local] push superseded: {}", line);
                drop_details.push(line);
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
        }`;
if (!s.includes(oldPush)) fail("push-call");
s = s.replace(oldPush, newPush);

// outcome 构造带 details
const oldOut = `    Ok(SyncOutcome {
        mode: "full",
        upserted: rows.len(),
        deleted,
        pushed,
        push_failed,
        dropped_conflicts,
        dropped_404,
    })`;
const newOut = `    Ok(SyncOutcome {
        mode: "full",
        upserted: rows.len(),
        deleted,
        pushed,
        push_failed,
        dropped_conflicts,
        dropped_404,
        drop_details,
    })`;
if (!s.includes(oldOut)) fail("m2-out");
s = s.replace(oldOut, newOut);

fs.writeFileSync(p, s);
console.log("review-fixes part1 applied, upgraded " + n + " call sites");

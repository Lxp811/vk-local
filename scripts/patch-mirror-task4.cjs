// Task 4 GREEN 补丁：sync_once 推送引擎（一次性，用后删）
const fs = require("fs");
const path = require("path");
const p = path.resolve(__dirname, "..", "src-tauri", "src", "mirror.rs");
let s = fs.readFileSync(p, "utf8").replace(/\r\n/g, "\n");
let fail = (m) => { console.error("PATCH FAIL: " + m); process.exit(1); };

// 1. SyncOutcome 扩展
const oldOutcome = `#[derive(Debug, Clone, PartialEq)]
pub struct SyncOutcome {
    pub mode: &'static str,
    pub upserted: usize,
    pub deleted: usize,
}`;
const newOutcome = `#[derive(Debug, Clone, PartialEq)]
pub struct SyncOutcome {
    pub mode: &'static str,
    pub upserted: usize,
    pub deleted: usize,
    pub pushed: usize,
    pub push_failed: Option<String>,
    pub dropped_conflicts: usize,
}`;
if (!s.includes(oldOutcome)) fail("outcome");
s = s.replace(oldOutcome, newOutcome);

// 2. sync_once 四参 + wrapper 契约（Ok(push_failed) 也写 meta）
const oldOnce = `pub async fn sync_once<T: crate::api::Transport>(
    api: &crate::api::VikunjaApi<T>,
    mirror: &Mirror,
    now_unix: i64,
) -> Result<SyncOutcome, String> {
    let result = sync_inner(api, mirror, now_unix).await;
    // 失败/成功状态落 meta（界面 stale 分支与「更新于」的数据源——审查 I5）
    match &result {
        Ok(_) => mirror.meta_set("last_sync_error", ""),
        Err(e) => mirror.meta_set("last_sync_error", e),
    }
    result
}

async fn sync_inner<T: crate::api::Transport>(
    api: &crate::api::VikunjaApi<T>,
    mirror: &Mirror,
    now_unix: i64,
) -> Result<SyncOutcome, String> {
    let inc_supported = mirror`;
const newOnce = `pub async fn sync_once<T: crate::api::Transport, U: crate::api::TaskUpdater>(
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
    let inc_supported = mirror`;
if (!s.includes(oldOnce)) fail("sync_once");
s = s.replace(oldOnce, newOnce);

// 3. M1 路径两个 Ok 返回补新字段
const oldIncRet = `return Ok(SyncOutcome { mode: "inc", upserted: rows.len(), deleted: 0 });`;
const newIncRet = `return Ok(SyncOutcome { mode: "inc", upserted: rows.len(), deleted: 0, pushed: 0, push_failed: None, dropped_conflicts: 0 });`;
if (!s.includes(oldIncRet)) fail("inc-ret");
s = s.replace(oldIncRet, newIncRet);

const oldFullRet = `Ok(SyncOutcome { mode: "full", upserted: rows.len(), deleted })`;
const newFullRet = `Ok(SyncOutcome { mode: "full", upserted: rows.len(), deleted, pushed: 0, push_failed: None, dropped_conflicts: 0 })`;
if (!s.includes(oldFullRet)) fail("full-ret");
s = s.replace(oldFullRet, newFullRet);

// 4. M1 测试调用点签名升级
const calls = (s.match(/sync_once\(&api, &m, /g) || []).length;
if (calls === 0) fail("no-call-sites");
s = s.split("sync_once(&api, &m, ").join("sync_once(&api, &api, &m, ");

fs.writeFileSync(p, s);
console.log("patch applied, upgraded " + calls + " call sites");

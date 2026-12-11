// vk-local Tauri 版壳层：托盘、全局热键、快录/设置/查看窗口、单实例、IPC 命令、补投调度（退避）、镜像同步调度、%APPDATA% 数据迁移。
// 业务模块：config / api / outbox / flush / schedule / mirror。

pub mod api;
pub mod mirror;
pub mod config;
pub mod flush;
pub mod outbox;
pub mod schedule;

use api::{ReqwestTransport, TaskCreator, VikunjaApi};
use config::Config;
use outbox::Outbox;
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use mirror::{Mirror, refresh_projects_only};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_global_shortcut::GlobalShortcutExt;

const HOTKEY_LABEL: &str = "Alt+Shift+V";

// ---------- 状态 ----------

pub struct App {
    outbox: Option<Arc<Outbox>>,
    api: Option<Arc<VikunjaApi<ReqwestTransport>>>,
    config: Option<Config>,
    project_id: Option<i64>,
    failure_streak: u32,
    hotkey_ok: bool,
    flushing: AtomicBool,
    trigger_tx: Option<tokio::sync::mpsc::UnboundedSender<()>>,
    mirror: Option<Arc<Mirror>>,
    mirror_tx: Option<tokio::sync::mpsc::UnboundedSender<()>>,
    last_tray_click: Option<std::time::Instant>,
}

impl Default for App {
    fn default() -> Self {
        App {
            outbox: None,
            api: None,
            config: None,
            project_id: None,
            failure_streak: 0,
            hotkey_ok: false,
            flushing: AtomicBool::new(false),
            trigger_tx: None,
            mirror: None,
            mirror_tx: None,
            last_tray_click: None,
        }
    }
}

type SharedApp = Mutex<App>;

// Arc 转发，让 flush_once 能吃 Arc 包着的 api（命令里从锁内克隆出来再 await）
impl<V: TaskCreator + ?Sized> TaskCreator for Arc<V> {
    fn create_task(
        &self,
        project_id: i64,
        title: &str,
    ) -> impl std::future::Future<Output = Result<i64, api::ApiError>> + Send {
        V::create_task(self.as_ref(), project_id, title)
    }
}

// ---------- IPC 返回形状（与 main.cjs 逐字段一致，JS 只换桥不改逻辑） ----------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureResult {
    mode: String, // "empty" | "queued" | "sent" | "error"
    #[serde(skip_serializing_if = "Option::is_none")]
    task_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    queue: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigView {
    base_url: String,
    default_project_title: String,
    has_token: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveResult {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    project_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

// ---------- 工具 ----------

fn boot_log(data_dir: &std::path::Path, msg: &str) {
    let _ = std::fs::create_dir_all(data_dir);
    let line = format!(
        "{} {}\n",
        chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        msg
    );
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(data_dir.join("bootlog.txt"))
    {
        let _ = f.write_all(line.as_bytes());
    }
}

// 首启数据迁移：%APPDATA%\vk-local → %APPDATA%\com.vk.local（绝不丢已入队任务）。
// 真实库名来自旧 config.outboxDb（本机曾是 outbox2.db，写死 outbox.db 曾漏拷真实队列
// ——审查 C1）。库三件先拷，config.json 最后拷（兼完成标记：中途被杀下次仍会重跑）。
fn migrate_legacy(data_dir: &std::path::Path) {
    if data_dir.join("config.json").exists() {
        return; // 新目录已初始化
    }
    let Some(old_dir) = data_dir.parent().map(|p| p.join("vk-local")) else {
        return;
    };
    if !old_dir.exists() {
        return;
    }
    let legacy_db = std::fs::read_to_string(old_dir.join("config.json"))
        .ok()
        .and_then(|s| {
            serde_json::from_str::<serde_json::Value>(s.trim_start_matches('\u{FEFF}')).ok()
        })
        .and_then(|v| {
            v.get("outboxDb")
                .and_then(|d| d.as_str())
                .map(|s| s.to_string())
        })
        .unwrap_or_else(|| "outbox.db".to_string());
    let mut ok = true;
    for name in [legacy_db.clone(), format!("{legacy_db}-wal"), format!("{legacy_db}-shm")] {
        let src = old_dir.join(&name);
        if src.exists() && std::fs::copy(&src, data_dir.join(&name)).is_err() {
            ok = false;
        }
    }
    if std::fs::copy(old_dir.join("config.json"), data_dir.join("config.json")).is_err() {
        ok = false;
    }
    if ok {
        boot_log(data_dir, &format!("legacy data migrated (db: {legacy_db})"));
    } else {
        boot_log(data_dir, "legacy migration PARTIAL — 手工核对旧目录！");
    }
}

fn rebuild_tray(app: &AppHandle) {
    // manage 的是 Arc<SharedApp>（类型即键），这里必须查同一个类型
    let state = app.state::<Arc<SharedApp>>();
    let st = state.lock().unwrap();
    let Some(tray) = app.tray_by_id("main") else { return };
    let c = st
        .outbox
        .as_ref()
        .map(|o| o.counts())
        .unwrap_or(outbox::Counts { queue: 0, sent: 0, failed: 0 });
    let pending_text = if c.failed > 0 {
        format!("待同步: {}（失败 {}）", c.queue, c.failed)
    } else {
        format!("待同步: {}", c.queue)
    };
    let toggle_label = if st.hotkey_ok {
        format!("快速记录 ({HOTKEY_LABEL})")
    } else {
        format!("快速记录（快捷键 {HOTKEY_LABEL} 被占用，点这里）")
    };
    use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
    let toggle = MenuItem::with_id(app, "toggle", &toggle_label, true, None::<&str>).unwrap();
    let pending = MenuItem::with_id(app, "pending", &pending_text, false, None::<&str>).unwrap();
    let view_item = MenuItem::with_id(app, "view", "查看任务…", true, None::<&str>).unwrap();
    let settings = MenuItem::with_id(app, "settings", "设置…", true, None::<&str>).unwrap();
    let quit = MenuItem::with_id(app, "quit", "退出", true, None::<&str>).unwrap();
    let menu = Menu::with_items(
        app,
        &[&toggle, &pending, &PredefinedMenuItem::separator(app).unwrap(), &view_item, &settings, &PredefinedMenuItem::separator(app).unwrap(), &quit],
    )
    .unwrap();
    let _ = tray.set_menu(Some(menu));
    // 热键占用时托盘可见提示（M1 遗留：原先只有菜单标签降级，无 tooltip 提示）
    let tooltip = if st.hotkey_ok {
        format!("vk-local — {pending_text}")
    } else {
        format!("vk-local — {pending_text}（热键 {HOTKEY_LABEL} 被占用，用菜单入口）")
    };
    let _ = tray.set_tooltip(Some(tooltip));
}

fn toggle_quickadd(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("quickadd") {
        if w.is_visible().unwrap_or(false) {
            let _ = w.hide();
        } else {
            let _ = w.show();
            let _ = w.set_focus();
        }
    }
}

fn show_view(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("view") {
        let _ = w.show();
        let _ = w.set_focus();
    }
}

fn show_settings(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("settings") {
        let _ = w.show();
        let _ = w.set_focus();
    }
}

// ---------- 补投（平移 main.cjs tryFlush） ----------

// flushing 复位守卫：panic 时也能复位（否则补投从此停摆——审查 I2）
struct FlushingGuard(Arc<SharedApp>);
impl Drop for FlushingGuard {
    fn drop(&mut self) {
        self.0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .flushing
            .store(false, Ordering::SeqCst);
    }
}

async fn try_flush(app: AppHandle, shared: Arc<SharedApp>) {
    // flushing 标志：并发进入直接跳过（平移 main.cjs 的 flushing 布尔）
    if shared
        .lock()
        .unwrap()
        .flushing
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return;
    }
    let _guard = FlushingGuard(shared.clone());
    let result = try_flush_inner(&app, &shared).await;
    let _ = result;
}

async fn try_flush_inner(app: &AppHandle, shared: &Arc<SharedApp>) {
    let (outbox_arc, api_arc, default_title) = {
        let st = shared.lock().unwrap();
        match (&st.outbox, &st.api, &st.config) {
            (Some(o), Some(a), Some(c)) if c.token.is_some() => {
                if o.counts().queue == 0 {
                    return;
                }
                (o.clone(), a.clone(), c.default_project_title.clone())
            }
            _ => return,
        }
    };
    // 解析默认项目（若未知）；失败计 streak、不外抛
    if shared.lock().unwrap().project_id.is_none() {
        match api_arc.resolve_default_project(&default_title).await {
            Ok(id) => shared.lock().unwrap().project_id = Some(id),
            Err(e) => {
                shared.lock().unwrap().failure_streak += 1;
                eprintln!("[vk-local] flush: {}", e);
                rebuild_tray(app);
                return;
            }
        }
    }
    let project_id = shared.lock().unwrap().project_id.expect("resolved above");
    let r = flush::flush_once(outbox_arc.as_ref(), api_arc.as_ref(), project_id).await;
    {
        let mut st = shared.lock().unwrap();
        if r.failed > 0 {
            st.failure_streak += 1;
        } else {
            st.failure_streak = 0;
        }
    }
    rebuild_tray(app);
    if !r.sent_pairs.is_empty() {
        // M1 遗留：补投结果对得上具体 outbox 行（local id ↔ server id）
        if let Ok(d) = app.path().app_data_dir() {
            boot_log(&d, &format!("flush sent {} task(s): {:?}", r.sent_pairs.len(), r.sent_pairs));
        }
    }
    if !r.retargeted.is_empty() {
        // M3：毒行 404 重定向留痕（spec §5.4 Q1 裁定——任务不丢，改投默认项目）
        if let Ok(d) = app.path().app_data_dir() {
            boot_log(&d, &format!("flush retargeted {} row(s) to default project: {:?}", r.retargeted.len(), r.retargeted));
        }
    }
    if r.flushed > 0 {
        trigger_mirror(shared); // 补投成功即保鲜镜像（V8 无缝隙——审查 I4）
    }
}

// 调度任务：退避睡眠或被立即触发 → try_flush（平移 main.cjs 的 scheduleFlush/tryFlush 组合）
async fn scheduler(app: AppHandle, shared: Arc<SharedApp>, mut rx: tokio::sync::mpsc::UnboundedReceiver<()>) {
    loop {
        let (streak, has_queue) = {
            let st = shared.lock().unwrap();
            let has_queue = st.outbox.as_ref().map(|o| o.counts().queue > 0).unwrap_or(false);
            (st.failure_streak, has_queue)
        };
        let delay = schedule::next_delay_ms(streak, has_queue);
        tokio::select! {
            _ = tokio::time::sleep(std::time::Duration::from_millis(delay)) => {}
            _ = rx.recv() => {}
        }
        try_flush(app.clone(), shared.clone()).await;
    }
}

// ---------- M1 镜像同步（独立于补投循环） ----------

async fn sync_mirror(app: &AppHandle, shared: &Arc<SharedApp>) {
    let (api, mirror) = {
        let st = shared.lock().unwrap();
        (st.api.clone(), st.mirror.clone())
    };
    let (Some(api), Some(mirror)) = (api, mirror) else { return };
    let now = chrono::Utc::now().timestamp();
    // 失败完全解耦：只记日志，绝不影响录入/补投（spec 反目标）
    match mirror::sync_once(api.as_ref(), api.as_ref(), api.as_ref(), mirror.as_ref(), now).await {
        Ok(outcome) => {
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
                if outcome.dropped_404 > 0 {
                    boot_log(&d, &format!("mirror dropped {} edit(s) for tasks deleted on server (404)", outcome.dropped_404));
                }
                for line in &outcome.drop_details {
                    boot_log(&d, &format!("mirror edit dropped: {line}"));
                }
            }
        }
        Err(e) => {
            eprintln!("[vk-local] mirror sync failed: {e}");
            if let Ok(d) = app.path().app_data_dir() {
                boot_log(&d, &format!("mirror sync failed: {e}"));
            }
        }
    }
}

async fn mirror_scheduler(app: AppHandle, shared: Arc<SharedApp>, mut rx: tokio::sync::mpsc::UnboundedReceiver<()>) {
    loop {
        tokio::select! {
            _ = tokio::time::sleep(std::time::Duration::from_secs(60)) => {}
            _ = rx.recv() => {}
        }
        sync_mirror(&app, &shared).await;
    }
}

fn trigger_mirror(shared: &Arc<SharedApp>) {
    if let Some(tx) = shared.lock().unwrap().mirror_tx.clone() {
        let _ = tx.send(());
    }
}

// ---------- IPC 命令（返回形状见 Global Constraints） ----------

#[tauri::command]
async fn quick_add(
    app: AppHandle,
    shared: tauri::State<'_, Arc<SharedApp>>,
    title: String,
    project_id: Option<i64>,
) -> Result<CaptureResult, String> {
    let title = title.trim().to_string();
    if title.is_empty() {
        return Ok(CaptureResult { mode: "empty".into(), task_id: None, queue: None, error: None });
    }
    let data_dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    boot_log(&data_dir, &format!("quick-add: {}", &title.chars().take(30).collect::<String>()));

    // 锁内只做同步工作：入队 + 克隆 Arc，await 在锁外（平移 main.cjs quick-add handler）
    let (ob, api, resolved_default) = {
        let st = shared.lock().unwrap();
        let Some(ob) = st.outbox.as_ref() else {
            return Ok(CaptureResult { mode: "error".into(), task_id: None, queue: None, error: Some("outbox 未初始化".into()) });
        };
        (ob.clone(), st.api.clone(), st.project_id)
    };
    // M3：显式目标优先，缺省落默认项目（解析后的 state 值）
    let target = project_id.or(resolved_default);

    let mut result = match (api, target) {
        (Some(api), Some(pid)) => {
            // 直投核心（capture_direct，flush.rs 可测单元；语义与原内联分支一致）
            let (id, mode, task_id, err) =
                flush::capture_direct(ob.as_ref(), api.as_ref(), pid, &title).await;
            let _ = id;
            CaptureResult { mode: mode.into(), task_id, queue: None, error: err }
        }
        _ => {
            // 离线/默认未解析：显式目标随行落库（Task 2 的 project_id 列）
            ob.enqueue(&title, project_id);
            CaptureResult { mode: "queued".into(), task_id: None, queue: Some(ob.counts().queue), error: None }
        }
    };
    if result.mode == "queued" {
        result.queue = Some(ob.counts().queue); // 以最终状态为准（直投失败已 markFailed）
        // M3：入队即触发一轮补投（覆盖离线转在线与默认未解析两况；直投失败的同轮立即重试）
        let (h, s) = (app.clone(), shared.inner().clone());
        tauri::async_runtime::spawn(async move { try_flush(h, s).await });
    }
    rebuild_tray(&app);
    if result.mode == "sent" {
        trigger_mirror(&shared); // 录入成功即保鲜镜像（V8 无缝隙的秒级窗口）
    }
    boot_log(&data_dir, &format!("quick-add done: {}", result.mode));
    Ok(result)
}

#[tauri::command]
fn get_config(shared: tauri::State<'_, Arc<SharedApp>>) -> ConfigView {
    let st = shared.lock().unwrap();
    let c = st.config.clone().unwrap_or_default();
    ConfigView {
        base_url: c.base_url,
        default_project_title: c.default_project_title,
        has_token: c.token.is_some(),
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewData {
    pub tasks: Vec<serde_json::Value>,
    pub pending: Vec<serde_json::Value>,
    pub projects: Vec<serde_json::Value>,
    pub last_sync_ok: bool,
    pub last_sync_at: Option<String>,
    pub last_sync_error: Option<String>,
    pub default_project_id: Option<i64>,
}

// ---------- M3.2 Task 1: defaultProjectId 契约 ----------

#[cfg(test)]
mod view_data_tests {
    use super::*;

    fn vd(default_project_id: Option<i64>) -> ViewData {
        ViewData {
            tasks: vec![],
            pending: vec![],
            projects: vec![],
            last_sync_ok: true,
            last_sync_at: None,
            last_sync_error: None,
            default_project_id,
        }
    }

    #[test]
    fn view_data_serializes_default_project_id() {
        let v = serde_json::to_value(&vd(Some(5))).unwrap();
        assert_eq!(v["defaultProjectId"], serde_json::json!(5), "camelCase 字段名是前端路由契约");
        let v2 = serde_json::to_value(&vd(None)).unwrap();
        assert!(v2["defaultProjectId"].is_null(), "未解析= null（⏳ 行只在智能清单兜底可见）");
    }
}

#[tauri::command]
fn view_data(shared: tauri::State<'_, Arc<SharedApp>>) -> ViewData {
    let st = shared.lock().unwrap();
    let (Some(outbox), Some(mirror)) = (st.outbox.as_ref(), st.mirror.as_ref()) else {
        return ViewData { tasks: vec![], pending: vec![], projects: vec![], last_sync_ok: false, last_sync_at: None, last_sync_error: None, default_project_id: st.project_id };
    };
    let tasks = mirror
        .view_rows()
        .unwrap_or_default()
        .iter()
        .map(|r| serde_json::json!({"id": r.id, "title": r.title, "dueDate": r.due_date, "projectId": r.project_id, "projectTitle": r.project_title, "done": r.done, "edited": r.edited, "donePending": r.done_pending}))
        .collect();
    // M3：pending 行带出目标项目名（NULL=默认项目）；视图显示「⏳ 待同步 → 项目名」
    let proj_titles: std::collections::HashMap<i64, String> = mirror
        .projects()
        .unwrap_or_default()
        .into_iter()
        .filter(|p| p.id > 0)
        .map(|p| (p.id, p.title))
        .collect();
    let default_title = st
        .config
        .as_ref()
        .map(|c| c.default_project_title.clone())
        .unwrap_or_default();
    let pending = outbox
        .queue()
        .iter()
        .map(|r| {
            let pt = r
                .project_id
                .and_then(|pid| proj_titles.get(&pid).cloned())
                .unwrap_or_else(|| default_title.clone());
            serde_json::json!({
                "id": r.id, "title": r.title, "createdAt": r.created_at,
                "projectId": r.project_id, "projectTitle": pt
            })
        })
        .collect();
    let projects = mirror
        .projects()
        .unwrap_or_default()
        .iter()
        .map(|p| serde_json::json!({"id": p.id, "title": p.title, "parentId": p.parent_project_id}))
        .collect();
    // last_sync_ok 由错误态推导（成功过一次不再是永久 true——审查 I5）；
    // last_sync_at 取双水位较大者（增量每分钟成功时不再少报 10 分钟）
    let last_sync_error = mirror.meta_get("last_sync_error");
    let last_sync_ok = last_sync_error.as_deref().map(|v| v.is_empty()).unwrap_or(true);
    let last_sync_at = ["last_full_sync", "last_inc_sync"]
        .iter()
        .filter_map(|k| mirror.meta_get(k).and_then(|v| v.parse::<i64>().ok()))
        .max()
        .map(|v| v.to_string());
    ViewData { tasks, pending, projects, last_sync_ok, last_sync_at, last_sync_error: last_sync_error.filter(|v| !v.is_empty()), default_project_id: st.project_id }
}

#[tauri::command]
fn refresh_mirror(shared: tauri::State<'_, Arc<SharedApp>>) {
    trigger_mirror(&shared);
}

#[tauri::command]
fn counts(shared: tauri::State<'_, Arc<SharedApp>>) -> outbox::Counts {
    shared
        .lock()
        .unwrap()
        .outbox
        .as_ref()
        .map(|o| o.counts())
        .unwrap_or(outbox::Counts { queue: 0, sent: 0, failed: 0 })
}

// 配置就绪后的运行期初始化（审查 I1）：开库、补注册热键。setup 与 save_config 共用，
// 保证「首启无 token → 设置保存成功」后录入/补投立即可用，无需重启。
fn ensure_runtime_ready(
    handle: &AppHandle,
    shared: &Arc<SharedApp>,
    data_dir: &std::path::Path,
) -> Result<(), String> {
    let mut st = shared.lock().unwrap();
    let Some(cfg) = st.config.clone() else {
        return Ok(());
    };
    if cfg.token.is_some() && st.outbox.is_none() {
        let db_name = cfg.outbox_db.clone().unwrap_or_else(|| "outbox.db".into());
        let ob = Outbox::open(&data_dir.join(&db_name)).map_err(|e| e.to_string())?;
        st.outbox = Some(Arc::new(ob));
    }
    if cfg.token.is_some() && st.mirror.is_none() {
        let db_name = cfg.outbox_db.clone().unwrap_or_else(|| "outbox.db".into());
        let m = Mirror::open(&data_dir.join(&db_name)).map_err(|e| e.to_string())?;
        st.mirror = Some(Arc::new(m));
    }
    if st.api.is_some() && !st.hotkey_ok {
        let registered = handle.global_shortcut().register("alt+shift+v").is_ok();
        st.hotkey_ok = registered;
    }
    Ok(())
}

#[tauri::command]
async fn save_config(app: AppHandle, shared: tauri::State<'_, Arc<SharedApp>>, patch: serde_json::Map<String, serde_json::Value>) -> Result<SaveResult, String> {
    let data_dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let pairs: Vec<(String, serde_json::Value)> = patch.into_iter().collect();
    let merged = match config::save(&data_dir, &pairs) {
        Ok(c) => c,
        Err(e) => {
            // 写盘失败如实报错（M1 审查：曾假报保存成功）
            return Ok(SaveResult { ok: false, project_id: None, error: Some(format!("配置写盘失败：{e}")) });
        }
    };
    let (api, default_title) = {
        let mut st = shared.lock().unwrap();
        st.config = Some(merged.clone());
        st.project_id = None;
        st.failure_streak = 0;
        let has_token = merged.token.is_some();
        let api = has_token.then(|| {
            Arc::new(VikunjaApi::new(&merged.base_url, merged.token.as_ref().unwrap(), ReqwestTransport::new()))
        });
        st.api = api.clone();
        (api, merged.default_project_title.clone())
    };
    match api {
        None => Ok(SaveResult { ok: false, project_id: None, error: Some("未设置令牌".into()) }),
        Some(api) => match api.resolve_default_project(&default_title).await {
            Ok(pid) => {
                ensure_runtime_ready(&app, shared.inner(), &data_dir)?;
                shared.lock().unwrap().project_id = Some(pid);
                if let Some(tx) = shared.lock().unwrap().trigger_tx.clone() {
                    let _ = tx.send(());
                }
                trigger_mirror(&shared);
                rebuild_tray(&app);
                Ok(SaveResult { ok: true, project_id: Some(pid), error: None })
            }
            Err(e) => {
                rebuild_tray(&app);
                Ok(SaveResult { ok: false, project_id: None, error: Some(e.to_string()) })
            }
        },
    }
}

// ---------- 入口 ----------

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            toggle_quickadd(app);
        }))
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, _shortcut, event| {
                    use tauri_plugin_global_shortcut::ShortcutState;
                    if event.state() == ShortcutState::Pressed {
                        toggle_quickadd(app);
                    }
                })
                .build(),
        )
        .invoke_handler(tauri::generate_handler![
            quick_add, get_config, save_config, counts, view_data, refresh_mirror, edit_task, discard_edits,
            create_project, capture_projects, delete_task, open_quickadd
        ])
        .setup(|app| {
            let handle = app.handle().clone();
            let data_dir = handle.path().app_data_dir()?;
            boot_log(&data_dir, "M2: setup");
            migrate_legacy(&data_dir);
            let cfg = config::load(&data_dir);
            boot_log(&data_dir, "M3: config loaded");

            let mut st = App::default();
            st.config = cfg.clone();
            if let Some(c) = &cfg {
                if c.token.is_some() {
                    let db_name = c.outbox_db.clone().unwrap_or_else(|| "outbox.db".into());
                    st.outbox = Some(Arc::new(Outbox::open(&data_dir.join(&db_name)).map_err(|e| format!("{e}"))?));
                    st.mirror = Some(Arc::new(Mirror::open(&data_dir.join(&db_name)).map_err(|e| format!("{e}"))?));
                    st.api = Some(Arc::new(VikunjaApi::new(&c.base_url, c.token.as_ref().unwrap(), ReqwestTransport::new())));
                }
            }

            // 托盘：始终创建，图标=应用图标（M3 起与安装包/开始菜单同源；Electron 时代占位图已删）
            use tauri::tray::TrayIconBuilder;
            const TRAY_PNG: &[u8] = include_bytes!("../icons/32x32.png");
            let icon = tauri::image::Image::from_bytes(TRAY_PNG)
                .map_err(|e| format!("tray icon: {e}"))?
                .to_owned();
            TrayIconBuilder::with_id("main")
                .icon(icon)
                .tooltip("vk-local")
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "toggle" => toggle_quickadd(app),
                    "view" => show_view(app),
                    "settings" => show_settings(app),
                    "quit" => {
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
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    // 双击会产生两次 Up → 两次 toggle 窗口闪现即隐（审查 I5）：400ms 内的第二次点击忽略
                    if let tauri::tray::TrayIconEvent::Click { button: tauri::tray::MouseButton::Left, button_state: tauri::tray::MouseButtonState::Up, .. } = event {
                        let app = tray.app_handle();
                        let state = app.state::<Arc<SharedApp>>();
                        let now = std::time::Instant::now();
                        let skip = {
                            let mut st = state.lock().unwrap();
                            let skip = st
                                .last_tray_click
                                .map(|t| now.duration_since(t).as_millis() < 400)
                                .unwrap_or(false);
                            st.last_tray_click = Some(now);
                            skip
                        };
                        if !skip {
                            toggle_quickadd(app);
                        }
                    }
                })
                .build(&handle)?;

            let shared = Arc::new(SharedApp::new(st));
            let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
            shared.lock().unwrap().trigger_tx = Some(tx);
            handle.manage(shared.clone());

            // 调度器无条件启动（审查 I1：无 token 会话 save_config 后也要有循环在跑）
            tauri::async_runtime::spawn(scheduler(handle.clone(), shared.clone(), rx));
            // M1 镜像调度：独立 60s 定时 + 触发通道（与补投退避解耦）
            let (mtx, mrx) = tokio::sync::mpsc::unbounded_channel();
            shared.lock().unwrap().mirror_tx = Some(mtx);
            tauri::async_runtime::spawn(mirror_scheduler(handle.clone(), shared.clone(), mrx));

            let has_api = shared.lock().unwrap().api.is_some();
            if has_api {
                // 热键：注册失败降级（菜单标签提示），不崩溃（spike panic 的教训）
                let registered = handle
                    .global_shortcut()
                    .register("alt+shift+v")
                    .is_ok();
                shared.lock().unwrap().hotkey_ok = registered;
                if !registered {
                    eprintln!("[vk-local] hotkey {HOTKEY_LABEL} 被占用，可从托盘菜单打开快速记录");
                }
                rebuild_tray(&handle);
                boot_log(&data_dir, "M4: outbox+api ready, hotkey registered");
                tauri::async_runtime::spawn(try_flush(handle.clone(), shared.clone()));
                trigger_mirror(&shared); // 启动即保鲜
            } else {
                rebuild_tray(&handle);
                boot_log(&data_dir, "M4: no token → open settings");
                show_settings(&handle);
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            // 只有快录窗失焦自动隐藏（平移 main.cjs：settings 窗不隐藏）
            if window.label() == "quickadd" {
                if let tauri::WindowEvent::Focused(false) = event {
                    let _ = window.hide();
                }
            }
            // 拦截关闭：窗口销毁后托盘入口静默失效、两窗全销毁会退出应用（审查 C2；
            // view 是 M1 审查 C1 的同类缺陷——三个窗口全部拦截）
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "quickadd" || window.label() == "settings" || window.label() == "view" {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(test)]
mod migrate_tests {
    use super::*;

    // 审查 C1：真实库名来自旧 config.outboxDb（本机为 outbox2.db），不能写死 outbox.db
    #[test]
    fn migrate_copies_db_named_by_legacy_config() {
        let root =
            std::env::temp_dir().join(format!("vk-mig-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let old = root.join("vk-local");
        let new = root.join("com.vk.local");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::create_dir_all(&new).unwrap();
        std::fs::write(
            old.join("config.json"),
            "{\"outboxDb\":\"custom.db\",\"token\":\"t\"}",
        )
        .unwrap();
        std::fs::write(old.join("custom.db"), "REAL-DATA").unwrap();
        std::fs::write(old.join("outbox.db"), "STALE").unwrap();

        migrate_legacy(&new);

        assert_eq!(
            std::fs::read(new.join("custom.db")).unwrap(),
            b"REAL-DATA",
            "config.outboxDb 指定的库必须被拷"
        );
        assert!(
            !new.join("outbox.db").exists(),
            "写死的 outbox.db 不该被拷（旧名可能只是残留）"
        );
        assert!(new.join("config.json").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }
}

// ---------- M2 Task 5: 编辑值校验 ----------

#[cfg(test)]
mod edit_value_tests {
    use super::*;

    #[test]
    fn parse_edit_value_table() {
        // title
        assert_eq!(
            parse_edit_value("title", &serde_json::json!("新标题")).unwrap(),
            ("title".to_string(), "\"新标题\"".to_string())
        );
        assert!(parse_edit_value("title", &serde_json::json!("   ")).is_err(), "空白拒绝");
        assert!(parse_edit_value("title", &serde_json::json!(123)).is_err(), "非字符串拒绝");
        // due_date
        assert_eq!(
            parse_edit_value("due_date", &serde_json::json!(null)).unwrap(),
            ("due_date".to_string(), "null".to_string())
        );
        assert_eq!(
            parse_edit_value("due_date", &serde_json::json!("2026-12-25")).unwrap(),
            ("due_date".to_string(), "\"2026-12-25T00:00:00+08:00\"".to_string()),
            "上海零点约定"
        );
        assert!(parse_edit_value("due_date", &serde_json::json!("2026-13-40")).is_err(), "非法日期拒绝");
        assert!(parse_edit_value("due_date", &serde_json::json!("not-a-date")).is_err());
        assert!(parse_edit_value("due_date", &serde_json::json!(123)).is_err());
        // done
        assert_eq!(
            parse_edit_value("done", &serde_json::json!(true)).unwrap(),
            ("done".to_string(), "true".to_string())
        );
        assert_eq!(
            parse_edit_value("done", &serde_json::json!(false)).unwrap(),
            ("done".to_string(), "false".to_string())
        );
        assert!(parse_edit_value("done", &serde_json::json!("yes")).is_err(), "非布尔拒绝");
        // 未知字段（M3 起 project_id 合法，见 m3_move_tests）
        assert!(parse_edit_value("priority", &serde_json::json!(1)).is_err());
    }
}

// ---------- M3 Task 6: project_id 编辑（parse 矩阵＋移动目标校验） ----------

#[cfg(test)]
mod m3_move_tests {
    use super::*;
    use crate::api::ProjectRow;
    use crate::mirror::Mirror;

    fn temp_mirror(tag: &str) -> (std::path::PathBuf, Mirror) {
        let dir = std::env::temp_dir().join(format!("vk-move-test-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let m = Mirror::open(&dir.join("outbox.db")).unwrap();
        (dir, m)
    }

    #[test]
    fn parse_project_id_matrix() {
        assert_eq!(
            parse_edit_value("project_id", &serde_json::json!(5)).unwrap(),
            ("project_id".to_string(), "5".to_string())
        );
        assert!(parse_edit_value("project_id", &serde_json::json!(0)).is_ok(), "parse 层只拦负数；0/存在性由命令层裁决");
        assert!(parse_edit_value("project_id", &serde_json::json!(-1)).is_err(), "负数拒绝");
        assert!(parse_edit_value("project_id", &serde_json::json!(1.5)).is_err(), "非整数拒绝");
        assert!(parse_edit_value("project_id", &serde_json::json!("5")).is_err(), "字符串拒绝");
        assert!(parse_edit_value("project_id", &serde_json::json!(null)).is_err(), "null 拒绝");
    }

    #[test]
    fn validate_move_target_matrix() {
        let (_d, m) = temp_mirror("matrix");
        m.replace_projects(&[
            ProjectRow { id: 5, title: "p5".to_string(), parent_project_id: None },
            ProjectRow { id: -2, title: "My Open Tasks".to_string(), parent_project_id: None },
        ])
        .unwrap();
        assert!(validate_move_target(&m, 5).is_ok());
        assert!(validate_move_target(&m, 0).is_err(), "顶级不是合法移动目标");
        assert!(validate_move_target(&m, -2).is_err(), "虚拟项目拒绝（Review Focus 2）");
        assert!(validate_move_target(&m, 9).is_err(), "镜像中不存在");
        m.close();
        std::fs::remove_dir_all(&_d).unwrap();
    }
}

// ---------- M2 Task 5 实现: 编辑命令 ----------

// 编辑值校验＋编码：(field, new_value_json)。title 空白拒绝；due_date YYYY-MM-DD|null；
// done 布尔。due_date 落库前换算上海零点（与服务器同形）。
pub fn parse_edit_value(field: &str, value: &serde_json::Value) -> Result<(String, String), String> {
    match field {
        "title" => {
            let s = value.as_str().ok_or_else(|| "标题必须是字符串".to_string())?;
            let t = s.trim();
            if t.is_empty() {
                return Err("标题不能为空".to_string());
            }
            Ok(("title".to_string(), serde_json::json!(t).to_string()))
        }
        "due_date" => {
            if value.is_null() {
                return Ok(("due_date".to_string(), "null".to_string()));
            }
            let s = value
                .as_str()
                .ok_or_else(|| "到期日必须是 null 或 YYYY-MM-DD 字符串".to_string())?;
            let d = chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d")
                .map_err(|_| format!("到期日格式必须是 YYYY-MM-DD：{s}"))?;
            Ok((
                "due_date".to_string(),
                serde_json::json!(format!("{d}T00:00:00+08:00")).to_string(),
            ))
        }
        "done" => {
            let b = value.as_bool().ok_or_else(|| "完成标记必须是布尔值".to_string())?;
            Ok(("done".to_string(), b.to_string()))
        }
        "project_id" => {
            let n = value
                .as_i64()
                .ok_or_else(|| "目标项目必须是整数 id".to_string())?;
            if n < 0 {
                return Err(format!("目标项目 id 不能为负：{n}"));
            }
            Ok(("project_id".to_string(), serde_json::json!(n).to_string()))
        }
        _ => Err(format!("不支持编辑的字段：{field}（仅 title/due_date/done/project_id）")),
    }
}

// M3：移动/父级目标校验（同一函数两处用）——正数 id 且存在于本地镜像。
// 虚拟项目（id<=0，如 -2 My Open Tasks）与未知 id 一律拒绝（spec §5.3 Q5 裁定）。
pub fn validate_move_target(mirror: &Mirror, target: i64) -> Result<(), String> {
    if target <= 0 {
        return Err(format!("目标项目 id 必须为正数（0/负数/虚拟项目不可选）：{target}"));
    }
    let known = mirror
        .projects()
        .map_err(|e| e.to_string())?
        .iter()
        .any(|p| p.id == target);
    if !known {
        return Err(format!("目标项目不存在（本地镜像没有 id {target}），先刷新一次"));
    }
    Ok(())
}

#[tauri::command]
async fn edit_task(
    shared: tauri::State<'_, Arc<SharedApp>>,
    task_id: i64,
    field: String,
    value: serde_json::Value,
) -> Result<bool, String> {
    let (field, new_json) = parse_edit_value(&field, &value)?;
    let (mirror, old) = {
        let st = shared.lock().unwrap();
        let m = st
            .mirror
            .as_ref()
            .ok_or_else(|| "镜像未初始化".to_string())?
            .clone();
        let old = m.task_field_value(task_id, &field);
        (m, old)
    };
    let Some(old) = old else {
        return Err(format!("任务 {task_id} 不在本地镜像，无法编辑"));
    };
    if field == "project_id" {
        // M3：移动目标必须是镜像中存在的正数 id（拖拽/虚拟项目防线，Review Focus 2）
        let pid = value.as_i64().ok_or_else(|| "目标项目必须是整数 id".to_string())?;
        validate_move_target(&mirror, pid)?;
    }
    let ts = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    mirror
        .enqueue_edit(task_id, &field, old.as_deref(), &new_json, &ts)
        .map_err(|e| e.to_string())?;
    trigger_mirror(&shared); // 在线秒级推送；离线空转无副作用（spec Q4）
    Ok(true)
}

#[tauri::command]
fn discard_edits(shared: tauri::State<'_, Arc<SharedApp>>, task_id: i64) -> Result<usize, String> {
    let mirror = {
        let st = shared.lock().unwrap();
        st.mirror.as_ref().cloned()
    };
    let Some(m) = mirror else {
        return Err("镜像未初始化".to_string());
    };
    let ids: Vec<i64> = m.pending_ops_for_task(task_id).iter().map(|o| o.id).collect();
    let n = m.delete_ops(&ids);
    if n > 0 {
        trigger_mirror(&shared);
    }
    Ok(n)
}

// ---------- M3.1: 删除任务 / 右键呼出快录 ----------

// 在线删除任务（用户裁定：离线不允许，删前确认在 UI 层）。
// 2xx=已删；404=服务器本无此任务（他人已删）→ 本地照样清理；其余错误如实上抛。
#[tauri::command]
async fn delete_task(
    app: AppHandle,
    shared: tauri::State<'_, Arc<SharedApp>>,
    task_id: i64,
) -> Result<bool, String> {
    let data_dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let api = {
        let st = shared.lock().unwrap();
        st.api.as_ref().cloned()
    };
    let Some(api) = api else {
        return Err("离线无法删除任务（服务器未连接）".to_string());
    };
    let (mirror, title_hint) = {
        let st = shared.lock().unwrap();
        let m = st.mirror.as_ref().ok_or_else(|| "镜像未初始化".to_string())?.clone();
        let hint = m
            .task_row(task_id)
            .map(|r| r.title)
            .unwrap_or_else(|| format!("#{}", task_id));
        (m, hint)
    };
    let result = api.delete_task(task_id).await;
    let already_gone = matches!(&result, Err(e) if e.status == 404);
    if let Err(e) = &result {
        if !already_gone {
            return Err(e.to_string()); // 401/403/网络等：任务保留，不误删
        }
    }
    // 服务器已无此任务（无论刚删还是本无）：本地行＋op 一并清（M2 既有清理路径）
    mirror.delete_task_with_ops(task_id);
    trigger_mirror(&shared);
    boot_log(
        &data_dir,
        &format!(
            "delete task {} ({}): {}",
            task_id,
            &title_hint.chars().take(30).collect::<String>(),
            if already_gone { "server 404, local cleaned" } else { "deleted" }
        ),
    );
    Ok(true)
}

// 右键「增加任务」：显示＋聚焦快录窗（非 toggle：已可见时只聚焦），并广播预选项目。
// 预选一次三态：任务行右键=该任务所在项目；项目视图空白=当前选中项目；时间视图=无预选（默认）。
#[tauri::command]
fn open_quickadd(app: AppHandle, project_id: Option<i64>) -> Result<(), String> {
    if let Some(w) = app.get_webview_window("quickadd") {
        let _ = w.show();
        let _ = w.set_focus();
        if let Some(pid) = project_id {
            let _ = app.emit_to("quickadd", "capture-preset", pid);
        }
    }
    Ok(())
}

// ---------- M3 Task 6: 新建项目 / 录入候选项目 ----------

// 在线建项目（含子项目）；成功后立即拉回项目表（Q3 裁定：增量同步不拉项目，
// 普通 trigger_mirror 后新节点要等 ≤10 分钟全量才出现——必须 projects-only 刷新）。
// 离线/失败如实报错，绝不本地造假节点（反目标：本地不是第二真相源）。
#[tauri::command]
async fn create_project(
    app: AppHandle,
    shared: tauri::State<'_, Arc<SharedApp>>,
    title: String,
    parent_id: Option<i64>,
) -> Result<serde_json::Value, String> {
    let title = title.trim().to_string();
    if title.is_empty() {
        return Err("项目名称不能为空".to_string());
    }
    let data_dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let (api, mirror) = {
        let st = shared.lock().unwrap();
        match (&st.api, &st.mirror) {
            (Some(a), Some(m)) => (a.clone(), m.clone()),
            _ => return Err("服务器未配置或镜像未初始化".to_string()),
        }
    };
    if let Some(pid) = parent_id {
        validate_move_target(&mirror, pid)?; // 父级=正数且在镜像中（Review Focus 2/5）
    }
    let row = api
        .create_project(&title, parent_id)
        .await
        .map_err(|e| e.to_string())?;
    match refresh_projects_only(api.as_ref(), mirror.as_ref()).await {
        Ok(_) => {
            let _ = app.emit("mirror-updated", ()); // 树立即出现新节点
        }
        Err(e) => {
            // 建成功但刷新失败：下轮同步兜底，如实留痕
            boot_log(&data_dir, &format!("create_project: id={} refresh failed: {e}", row.id));
        }
    }
    boot_log(&data_dir, &format!("create_project: id={} {}", row.id, &title.chars().take(30).collect::<String>()));
    Ok(serde_json::json!({"id": row.id, "title": row.title}))
}

// 录入窗/建项目弹层的项目候选（轻 IPC，不复用 view_data）。
// 只收正数 id——虚拟项目（-2 My Open Tasks，镜像真实存在）不进任何选择入口（Q5 裁定）。
#[tauri::command]
fn capture_projects(shared: tauri::State<'_, Arc<SharedApp>>) -> serde_json::Value {
    let st = shared.lock().unwrap();
    let default_title = st
        .config
        .as_ref()
        .map(|c| c.default_project_title.clone())
        .unwrap_or_default();
    let projects: Vec<serde_json::Value> = st
        .mirror
        .as_ref()
        .map(|m| m.projects().unwrap_or_default())
        .unwrap_or_default()
        .iter()
        .filter(|p| p.id > 0)
        .map(|p| serde_json::json!({"id": p.id, "title": p.title, "parentId": p.parent_project_id}))
        .collect();
    serde_json::json!({"defaultTitle": default_title, "projects": projects})
}

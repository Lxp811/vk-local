# M1 本地镜像实施计划

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 只读镜像 Vikunja 未完成任务到本地 SQLite，托盘新入口「查看任务…」离线浏览（时间六组 / 按项目树两视图）。

**Architecture:** Rust 新增 `mirror.rs`（镜像存储＋同步引擎，独立 60s 定时任务＋触发通道，与补投完全解耦）；`api.rs` 扩展分页拉取；JS 新增 `ui/grouping.mjs`（可 node 测试的分组模块）与 `ui/view.html/js` 查看窗；`lib.rs` 布线（状态、命令、托盘项、事件）。

**Tech Stack:** 现有 Tauri 2 + rusqlite + reqwest 栈，零新依赖。

**Spec:** `docs/superpowers/specs/2026-12-10-m1-local-mirror-design.md`（已批准，含 builder 裁定）

## Global Constraints

- 只读镜像：镜像链路零写向服务器的请求；NAS 唯一写者（spec §二 反目标）
- 只镜像 `done = false`；`collect.js` 本体不动（remind 链共用），分组语义**移植**进可 node 测试模块
- 时区：dayKey 用 Asia/Shanghai 日历日；零日期 `0001-01-01` 视为无日期，**绝不落逾期组**
- 分页 `per_page=50` 循环拉全；`s=` 与 `filter=` 不同请求
- 镜像同步失败只更新自身状态，**不影响录入/补投**（spec 反目标）
- mirror 用独立连接打开同一 SQLite，写事务短平快（builder 裁定）
- IPC 形状冻结：`view_data → {tasks, pending, projects, lastSyncOk, lastSyncAt}`；`refresh_mirror → ()`
- 事件：同步成功后 emit `mirror-updated`（`core:event:default` 已在 core:default 内，无需新权限）
- TDD：Rust 先失败测试（`cargo test`），分组模块先失败测试（`node test/grouping.test.mjs`）
- 托盘菜单新增项文案：`查看任务…`

## Review Focus

1. **镜像失败波及主链路**：mirror 同步的任何 Err 必须被吞成状态记录，绝不向上传播打断补投循环——sync 引擎测试钉「sync 失败返回 Err 但 outbox 计数不受影响」由 lib.rs 结构保证（错误只在 mirror 任务内处理）
2. **待同步→镜像过渡**：flush sent 后任务从 pending 消失、出现在镜像；无双显示、无缝隙——view_data 合并逻辑＋grouping 测试钉
3. **零日期落错组**：`0001-01-01` 必须落「无日期」——grouping 测试钉（平移 collect 零日期用例）
4. **增量语法失败退化全量**：inc 请求报错→本轮自动走全量、且记住 inc 不支持——sync 引擎测试钉
5. **对账误删**：reconcile 的 keep 集合必须含本轮增量 UPSERT 过的行——sync 引擎测试钉

---

### Task 1: api.rs 扩展（分页拉取）

**Files:**
- Modify: `src-tauri/src/api.rs`

**Interfaces:**
- Produces: `pub struct TaskRow { id: i64, project_id: i64, title: String, due_date: Option<String>, updated: String }`；`pub struct ProjectRow { id: i64, title: String, parent_project_id: Option<i64> }`；`VikunjaApi<T: Transport>::list_tasks(&self, filter: &str) -> Result<Vec<TaskRow>, ApiError>`（分页循环 `page=1..` `per_page=50` 直到空页）、`list_projects(&self) -> Result<Vec<ProjectRow>, ApiError>`（同样分页）
- Consumes: 现有 `Transport::send(method, url, token, body)`（GET 无 body）

- [ ] **Step 1:** 失败测试（stub Transport）：①`list_tasks("done = false")` 服务端两页共 3 条 → 返回 3 条且第二次请求 URL 含 `page=2`；②任务 JSON 的 `due_date` 为 null → `TaskRow.due_date` 为 None；③`list_projects` 解析 `parent_project_id`（有/无两种行）
- [ ] **Step 2:** `cargo test list_` 确认失败 → 实现（reqwest `.query()` 拼参数自动 URL 编码；分页终止条件：返回条数 < 50 或空页）→ 通过
- [ ] **Step 3:** Commit `feat(m1): paginated task/project listing in api client`

### Task 2: mirror.rs 存储层

**Files:**
- Create: `src-tauri/src/mirror.rs`；Modify: `src-tauri/src/lib.rs`（`pub mod mirror;`）

**Interfaces:**
- Produces: `pub struct Mirror`（`Mutex<Option<Connection>>`，close 语义与 Outbox 相同）：
  - `open(path: &Path) -> rusqlite::Result<Self>`（建 spec §5.1 三表：mirror_tasks / mirror_projects(含 parent_project_id) / mirror_meta）
  - `upsert_tasks(&self, rows: &[api::TaskRow], fetched_at: &str) -> rusqlite::Result<()>`（INSERT OR REPLACE）
  - `replace_projects(&self, rows: &[api::ProjectRow]) -> rusqlite::Result<()>`（DELETE 全表＋批量 INSERT，单事务）
  - `reconcile(&self, keep_ids: &[i64]) -> rusqlite::Result<usize>`（删不在 keep 集的行，返回删除数）
  - `meta_get(&self, key: &str) -> Option<String>` / `meta_set(&self, key: &str, value: &str)`
  - `view_rows(&self) -> rusqlite::Result<Vec<ViewRow>>`，`ViewRow { id, project_id, title, due_date: Option<String>, project_title: Option<String> }`（LEFT JOIN mirror_projects）
- Consumes: Task 1 的 `api::TaskRow` / `api::ProjectRow`

- [ ] **Step 1:** 失败测试：①`upsert_tasks` 同 id 两次 → 1 行且字段取后者；②`replace_projects` 两次 → 第二次全量生效且含 parent_project_id 列值；③`reconcile` 删掉不在 keep 集的行、保留 keep 集行、返回删除数；④`view_rows` 的 project_title 对未知 project_id 为 None
- [ ] **Step 2:** `cargo test mirror` 失败 → 实现 → 通过
- [ ] **Step 3:** Commit `feat(m1): mirror store layer with reconcile`

### Task 3: mirror.rs 同步引擎

**Files:**
- Modify: `src-tauri/src/mirror.rs`

**Interfaces:**
- Consumes: Task 1 `list_tasks`/`list_projects`、Task 2 存储层
- Produces: `pub enum SyncMode { Full, Incremental }`；`pub fn decide_sync_mode(last_full_sync: Option<&str>, inc_supported: bool, now_unix: i64, full_interval_s: i64) -> SyncMode`（纯函数：无 last_full 或超 full_interval 或 !inc_supported → Full，否则 Incremental）；`pub struct SyncOutcome { mode: &'static str, upserted: usize, deleted: usize }`；`pub async fn sync_once<T: Transport>(api: &VikunjaApi<T>, mirror: &Mirror, now_unix: i64) -> Result<SyncOutcome, String>`
  - Full 路径：`list_tasks("done = false")` 全量 → upsert → reconcile(keep=本轮全部 id) → replace_projects → meta 写 `last_full_sync`/`last_inc_sync`=now、`inc_supported`="1"
  - Inc 路径：`filter = done = false && updated > {last_inc_sync}`（时间戳格式实现期实测，见 spec §5.6）→ upsert → meta `last_inc_sync`=now（**不跑 reconcile**）
  - Inc 请求 Err → 本轮自动转 Full，且 meta `inc_supported`="0"（之后 decide 恒 Full 直到重启重试）
- Consumes: Task 1/2 全部

- [ ] **Step 1:** 失败测试（stub api 直构 `VikunjaApi::new("http://x","t",stub)`）：①`decide_sync_mode` 纯函数四例：`(None,true,now,600)→Full`、`(Some( fresh),true,now,600)→Incremental`、`(Some(fresh),false,..)→Full`、`(Some(过期),true,..)→Full`；②首启 Full：stub 2 条任务＋1 项目 → mirror 表有 2 行、meta 有 last_full_sync、reconcile 生效（先预置一行多余行被删）；③inc_supported=false 时恒走 Full 路径（stub 记录 filter 参数断言）；④inc 请求失败 → 返回的 outcome 来自全量兜底且 meta inc_supported=0
- [ ] **Step 2:** `cargo test sync_once` / `cargo test decide` 失败 → 实现 → 通过
- [ ] **Step 3:** Commit `feat(m1): mirror sync engine with incremental fallback to full`

### Task 4: lib.rs 布线（状态/调度/命令/托盘/事件）

**Files:**
- Modify: `src-tauri/src/lib.rs`、`src-tauri/tauri.conf.json`（view 窗口）、`src-tauri/capabilities/default.json`（windows 数组加 "view"）

**Interfaces:**
- Produces:
  - `App` 新字段：`mirror: Option<Arc<Mirror>>`、`mirror_tx: Option<UnboundedSender<()>>`
  - `ensure_runtime_ready` 扩展：config 有 token 时 mirror 未开则 `Mirror::open(同 db 文件)`（setup 的 has_api 分支同样开）
  - 独立镜像任务：setup 无条件 spawn，`loop { select! { sleep(60s), mirror_rx.recv() } ; sync_mirror(app, shared) }`；`sync_mirror` 中 api/mirror 任一为 None 直接返回；成功后 emit `mirror-updated`；**任何 Err 只 eprintln＋记录，绝不向上传播**
  - 触发点：setup 末尾、`quick_add` mode=="sent" 分支、`save_config` Ok 分支、`refresh_mirror` 命令——统一 `mirror_tx.send(())`
  - 新命令：`view_data(shared) -> ViewData`（`{ tasks:[{id,title,dueDate,projectId,projectTitle}], pending:[{id,title,createdAt}], projects:[{id,title,parentId}], lastSyncOk: bool, lastSyncAt: Option<String> }`；lastSyncOk=meta `last_full_sync` 存在；pending 取自 outbox.queue() 全集）＋ `refresh_mirror(app, shared) -> Result<(), String>`
  - 托盘菜单「查看任务…」→ `show_view(app)`（get_webview_window("view") show+focus，模式同 show_settings）
- Consumes: Task 3 `sync_once`/`SyncOutcome`、Task 2 `Mirror`
- 触发语义：触发只是 `mirror_tx.send(())` 唤醒镜像任务（不重置 60s 睡眠节律以外的状态）

- [ ] **Step 1:** 布线实现（结构代码，单测覆盖不了 AppHandle 交互——boot 链验证代替）
- [ ] **Step 2:** `cargo test` 全绿（24 旧＋Task 1–3 新）＋ 杀安装版进程 → debug exe 实启：bootlog 走完 M2–M4，托盘菜单出现「查看任务…」，点击打开 view 窗（内容可先空/骨架）
- [ ] **Step 3:** Commit `feat(m1): shell wiring - mirror scheduler, view_data/refresh_mirror, tray entry`

### Task 5: 分组模块（node TDD）

**Files:**
- Create: `ui/grouping.mjs`、`test/grouping.test.mjs`

**Interfaces:**
- Produces: `export function dayKey(instant: string|Date): string`（Asia/Shanghai，YYYY-MM-DD）；`export function assembleView(mirrorTasks, pending, now) -> { pending:[], overdue:[], today:[], tomorrow:[], later:[], none:[] }`（六组、待同步组置顶；mirror 任务按 dayKey(due_date) 对比 dayKey(now) 落组；零日期 `0001-01-01` 起头→none 组）
- Consumes: 无（纯函数）

- [ ] **Step 1:** 失败测试（断言语义平移自 `test/collect.test.mjs`）：①逾期/今天/明天/以后/无日期各落各组；②零日期 `0001-01-01T00:00:00Z` → none 组（绝不进逾期）；③pending 原样进第一组且每条带 `pending: true` 标记；④due_date 为 null → none 组
- [ ] **Step 2:** `node test/grouping.test.mjs` 失败 → 实现 `ui/grouping.mjs` → 通过
- [ ] **Step 3:** Commit `feat(m1): view grouping module (ported collect semantics + pending group)`

### Task 6: 查看窗 UI

**Files:**
- Create: `ui/view.html`、`ui/view.js`
- Modify: `src-tauri/tauri.conf.json`（view 窗口：label "view"、title "vk-local 任务"、720×560、visible:false、resizable:true、decorations:true、url "view.html"）

**Interfaces:**
- Consumes: Task 4 `view_data`/`refresh_mirror` 命令＋`mirror-updated` 事件（`window.__TAURI__.event.listen`）；Task 5 `assembleView`
- Produces: 六组渲染（待同步组⏳前缀、每组头带计数）、按项目两段视图（左树右列表：树=顶级做根/子项目嵌套/空项目灰显 0 计数，点节点→右侧聚合该点全部后代任务）、顶栏（视图切换按钮、更新时间、刷新按钮带同步中反馈）

- [ ] **Step 1:** 实现 `ui/view.html`（顶栏＋两个视图容器）与 `ui/view.js`（load 时 invoke view_data → assembleView → 渲染；listen mirror-updated 重拉；刷新按钮 invoke refresh_mirror＋按钮置灰等事件）
- [ ] **Step 2:** 手动验证：托盘「查看任务…」打开；六组正确（含零日期落 none）；切按项目、点 个人研发 聚合含 vk-local；刷新按钮反馈；断网（可断 Tailscale）打开仍显示镜像＋明示更新时间
- [ ] **Step 3:** Commit `feat(m1): view window with dual views and freshness indicator`

### Task 7: 验收 V1–V9 ＋ 安装包收口

**Files:**
- Modify: `AGENTS.md`（M1 行更新为已交付＋查看入口说明）、`vk-local-需求文档.md`（状态行 M1 已交付）

- [ ] **Step 1:** 对照 spec V1–V9 逐项过（V1/V2/V3/V4/V5/V8/V9 手动；V6 已由 Task 3/4 结构＋测试保证；V7 代码检查）
- [ ] **Step 2:** `pnpm dist` 重出安装包（NSIS_PATH 在 PATH），确认产物
- [ ] **Step 3:** Commit `docs: M1 delivered - AGENTS.md and PRD status update`＋（可选）升级 version 号

# Electron → Tauri v2 迁移实施计划

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 把已交付的 M0（托盘＋`Alt+Shift+V` 秒记＋outbox 补投）从 Electron 平移到 Tauri v2，行为与数据零丢失，然后退役 Electron 资产。

**Architecture:** 核心逻辑全部 Rust 侧（config/api/outbox/flush + 壳层），JS 只留展示层（quick-add/settings 窗口）。HTTP 用 reqwest（隐藏 webview 定时器会被节流、webview fetch 撞 CORS，故补投循环必须在 Rust）。IPC 返回形状与 Electron 版逐字段一致，JS 界面只换桥不动逻辑。数据文件延续使用（首启从 `%APPDATA%\vk-local` 迁移拷贝到 `%APPDATA%\com.vk.local`）。

**Tech Stack:** Tauri 2.x + rusqlite(bundled) + reqwest(15s timeout) + tokio + tauri-plugin-single-instance + tauri-plugin-global-shortcut

**Spec:** `docs/adr/0001-tech-stack-electron-vs-tauri.md`（§7 已定案）；行为规格 = `vk-local-需求文档.md` F1–F9；语义规格 = 现有 `test/*.test.mjs` 与 `main.cjs`（迁移期间保持可跑，逐个退役）。

## Global Constraints

- 快捷键固定 `Alt+Shift+V`（M0 不做自定义）
- 默认项目 `Inbox/Ideas`；默认服务器 `http://100.82.46.2:3456`
- 401 文案**精确等于** `Vikunja 认证失败：检查 VIKUNJA_API_TOKEN`；403 文案原文见 `src/api.js`
- 补投语义：按 id 升序保序；一条失败即停本轮并 `markFailed`；`queue()` 返回非 sent 全集（含 failed）；**永不退出进程**
- 退避：`delay = min(60000 × 2^min(failureStreak,4), 600000)`；无积压时 60000s 轮询待命（即 60s）
- 触发时机：启动、每次录入后、设置保存后、有积压时按退避重试
- config.json 延续现状格式（`baseUrl`/`token`/`defaultProjectTitle`/`outboxDb`），读取时剥 UTF-8 BOM
- 数据连续性：现有 `%APPDATA%\vk-local\{config.json,outbox.db}` 首启拷贝到 `%APPDATA%\com.vk.local\` 后继续使用，**绝不丢已入队任务**
- IPC 返回形状与 `main.cjs` 完全一致（JS 界面只换桥不改逻辑）：`quick_add → {mode:'empty'|'queued'|'sent'|'error', taskId?, queue?, error?}`；`get_config → {baseUrl, defaultProjectTitle, hasToken}`；`save_config(patch) → {ok:true, projectId} | {ok:false, error}`；`counts → {queue, sent, failed}`
- TDD：每个 Rust 模块先写失败测试（`cargo test`），测试断言从对应 `test/*.test.mjs` 平移
- 退役 `src/api.js` 前必须 grep `remind/` 是否 import 它（QQ 提醒链路独立于本应用，若依赖则保留）

## Review Focus

1. **令牌过期/网络断**：任务必须留在队列、错误落到 `outbox.error` 可见、恢复后自动补投——flush 测试的「首条失败停轮」用例 + 录入流程「直投失败→queued」用例钉死
2. **config.json 带 BOM**（Set-Content 历史坑）：load 必须剥 BOM 后解析，config 测试钉死
3. **并发录入 vs 补投**：`quick_add` 直投与 flush 循环并发时不得双投同一条——outbox 以 `Mutex<Connection>` 串行化 + flush 前检查 status，集成路径手动验证
4. **重复投递**（服务器入库但响应丢失）：M0 明确接受重投，不去重——不得引入任何「看似聪明」的去重逻辑
5. **热键被占用**：注册失败不得崩溃（spike 曾 panic），降级为托盘菜单可开窗＋菜单标签提示——shell 启动路径处理 `register` Err

---

### Task 1: 仓库根 Tauri 化（脚手架就位、可编译空壳）

**Files:**
- Create: `src-tauri/Cargo.toml`、`src-tauri/tauri.conf.json`、`src-tauri/build.rs`、`src-tauri/src/main.rs`、`src-tauri/src/lib.rs`（空 run）、`src-tauri/capabilities/default.json`、`src-tauri/icons/`（从 `spike-tauri/src-tauri/icons/` 拷贝）
- Modify: `package.json`（devDeps 增 `@tauri-apps/cli`；scripts 增 `dev: tauri dev`、`dist: tauri build`）
- Modify: `.gitignore`（追加 `src-tauri/target/`）

**Interfaces:**
- Produces: 可 `cargo check` 通过的空壳；`tauri.conf.json` 关键值——`productName: "vk-local"`、`identifier: "com.vk.local"`、`frontendDist: "../ui"`、窗口表含 `quickadd`（380×160，frameless/alwaysOnTop/skipTaskbar/visible:false/resizable:false）与 `settings`（480×340，alwaysOnTop，visible:false）

- [ ] **Step 1:** 从 `spike-tauri` 拷贝脚手架骨架（不含 lib.rs 业务代码），按 Interfaces 改 `tauri.conf.json`；deps：`tauri(tray-icon)`、`tauri-plugin-global-shortcut`、`tauri-plugin-single-instance`、`rusqlite(bundled)`、`reqwest(blocking=false, json, rustls-tls)`、`tokio`、`serde/serde_json`
- [ ] **Step 2:** `pnpm install` 后 `pnpm tauri build --debug --no-bundle` 编译通过（此步覆盖 Cargo 依赖解析验证；约 3–5 分钟）
- [ ] **Step 3:** Commit `chore(tauri): scaffold src-tauri shell`

### Task 2: config.rs（含 BOM 防御）

**Files:**
- Create: `src-tauri/src/config.rs`
- Test: `src-tauri/src/config.rs` 内 `#[cfg(test)]`

**Interfaces:**
- Produces: `Config { base_url: String, token: Option<String>, default_project_title: String, outbox_db: Option<String> }`；`load(dir: &Path) -> Option<Config>`（文件缺失/坏 JSON → None；键缺失落默认值）；`save(dir: &Path, patch: &[(String, serde_json::Value)]) -> Config`（合并写、pretty JSON、父目录不存在则建）

- [ ] **Step 1:** 失败测试三个：①BOM 前缀的 `config.json` 能 load 出 token；②`load` 缺 `defaultProjectTitle` 键 → `Inbox/Ideas`；③`save` 在空目录上只 patch token → 返回的 Config 含默认 base_url 且文件落盘
- [ ] **Step 2:** `cargo test config` 确认失败 → 实现 → 通过
- [ ] **Step 3:** Commit `feat(tauri): port config module with BOM defense`

### Task 3: outbox.rs（rusqlite，语义平移）

**Files:**
- Create: `src-tauri/src/outbox.rs`
- Test: `src-tauri/src/outbox.rs` 内 `#[cfg(test)]`

**Interfaces:**
- Produces: `Outbox`（内部 `Mutex<Connection>`，WAL）：`open(path) -> Result<Self>`；`enqueue(&self, title: &str) -> i64`；`queue(&self) -> Vec<Row>`；`mark_sent(&self, id)`；`mark_failed(&self, id, error: &str)`；`counts(&self) -> Counts { queue, sent, failed }`。`Row { id, title, created_at, status, error }`。SCHEMA 与 `src/outbox.js` 逐字一致
- Consumes: 无

- [ ] **Step 1:** 失败测试四个（断言平移自 `test/outbox.test.mjs`，先读该文件取确切期望值）：入队自增 id / `queue` 按 id 升序且排除 sent / markSent 后从 queue 消失、counts 三计数正确 / markFailed 后仍在 queue 且带 error 文本
- [ ] **Step 2:** `cargo test outbox` 失败 → 实现 → 通过
- [ ] **Step 3:** Commit `feat(tauri): port outbox queue to rusqlite`

### Task 4: api.rs（reqwest + 友好错误文案）

**Files:**
- Create: `src-tauri/src/api.rs`
- Test: `src-tauri/src/api.rs` 内 `#[cfg(test)]`

**Interfaces:**
- Produces: `trait Transport { fn send(&self, method: &str, url: &str, body: Option<String>) -> Result<Resp, String> }`，`Resp { status: u16, body: String }`；`VikunjaApi<T: Transport>`：`new(base_url, token)`（生产构造走 `ReqwestTransport`，15s 超时）、`resolve_default_project(title) -> Result<i64, ApiError>`、`create_task(project_id, title) -> Result<i64, ApiError>`（返回服务器 task id）、`ApiError { status, message }`（`Display` 输出友好文案）
- 文案规格：401 → `Vikunja 认证失败：检查 VIKUNJA_API_TOKEN`（精确）；403 → `Vikunja 拒绝访问：令牌权限不够（需要 tasks/projects 读写）`；其余 → `Vikunja 请求失败 {method} {path} -> {status}`；有响应体时追加 `：{body前200字节}`

- [ ] **Step 1:** 失败测试四个（平移自 `test/api.test.mjs`，用 stub Transport）：①精确匹配 `Inbox/Ideas` 项目（列表含 `Inbox` 与 `Inbox/Ideas` 时选 id=3）；②`create_task` 发 `PUT {base}/api/v1/projects/3/tasks` 且 body `{"title":…}`，返回服务器 id；③401 → `err.to_string()` **精确等于**约定文案；④base_url 带尾斜杠 → 请求 URL 不出现 `//`
- [ ] **Step 2:** `cargo test api` 失败 → 实现 → 通过
- [ ] **Step 3:** Commit `feat(tauri): port Vikunja API client with friendly errors`

### Task 5: flush.rs（保序补投语义）

**Files:**
- Create: `src-tauri/src/flush.rs`
- Test: `src-tauri/src/flush.rs` 内 `#[cfg(test)]`

**Interfaces:**
- Consumes: Task 3 `Outbox`、Task 4 的 `VikunjaApi`（测试用 stub 实现 create_task）
- Produces: `struct FlushResult { flushed: usize, failed: usize, stopped: bool }`；`flush_once(outbox: &Outbox, api: &impl TaskCreator, project_id: i64) -> FlushResult`（trait `TaskCreator { fn create_task(&self, project_id: i64, title: &str) -> Result<i64, ApiError> }`，放 api.rs）

- [ ] **Step 1:** 失败测试四个，**逐条平移 `test/flush.test.mjs` 的断言**：空队列 `{0,0,false}` 且 api 未被调；两条全成功 `flushed=2` 且创建顺序保序；首条失败 → 该条 `failed` 带 error、次条仍 `pending`、`stopped=true`；401 文案落入 `error` 字段不外抛
- [ ] **Step 2:** `cargo test flush` 失败 → 实现 → 通过
- [ ] **Step 3:** Commit `feat(tauri): port order-preserving flush`

### Task 6: 壳层 lib.rs（托盘/热键/窗口/命令/调度器/数据迁移）

**Files:**
- Create/Modify: `src-tauri/src/lib.rs`、`src-tauri/src/schedule.rs`（纯函数抽出便于单测）
- Modify: `src-tauri/tauri.conf.json`（如窗口/权限需补）

**Interfaces:**
- Consumes: Task 2–5 全部
- Produces: 命令 `quick_add(title)`、`get_config()`、`save_config(patch)`、`counts()`（返回形状见 Global Constraints）；`next_delay_ms(failure_streak: u32, has_queue: bool) -> u64`（纯函数）；托盘菜单项标签与 `main.cjs` 一致（`快速记录 (Alt+Shift+V)` / `待同步: N（失败 M）` / `设置…` / `退出`）；托盘图标 `assets/tray.png`；单击托盘 = toggle 快录窗；热键注册失败 → 菜单标签改为 `快速记录（快捷键 Alt+Shift+V 被占用，点这里）`，不崩溃
- 数据迁移：setup 时若 `%APPDATA%\com.vk.local` 无 `config.json` 且 `%APPDATA%\vk-local` 存在 → 整目录拷贝（config.json + outbox.db）

- [ ] **Step 1:** `schedule.rs` 失败测试：`next_delay_ms(0,true)==60000`、`(1,true)==120000`、`(3,true)==480000`、`(4,true)==600000`（2^4=16 → 960000 被 600000 封顶——与 `Math.min(60000*2^min(n,4),600000)` 逐一对表）、`(0,false)==60000`
- [ ] **Step 2:** 实现调度器纯函数 → 测试过；实现壳层（托盘菜单 rebuild、热键注册失败降级、两窗口管理、单实例插件回调 toggle、命令四件套、tokio 调度任务：启动触发、录入后触发、设置保存后重建 api+解析项目+触发）
- [ ] **Step 3:** 手动启动验证（杀掉 spike 释放热键后 `pnpm tauri dev` 或直接跑 debug exe）：托盘出现、`Alt+Shift+V` 呼出、录入一条（有令牌时直投或 queued）、bootlog 等价日志新增
- [ ] **Step 4:** Commit `feat(tauri): shell wiring - tray/hotkey/windows/commands/scheduler`

### Task 7: UI 平移（bridge → invoke）

**Files:**
- Create: `ui/quick-add.html`、`ui/quick-add.js`、`ui/settings.html`、`ui/settings.js`（内容平移自根目录同名文件）
- Retire（此任务只移动不改删）: 根目录 `quick-add.html/js`、`settings.html/js` 原文件**先保留**，Task 8 统一删除

**Interfaces:**
- Consumes: Task 6 四命令，返回形状与 `window.vk` 桥完全一致
- Produces: `window.vk.submit/getConfig/saveConfig/counts` 四个薄壳函数改内部实现为 `invoke('quick_add',{title})` 等——**HTML/CSS/展示逻辑零改动**

- [ ] **Step 1:** 平移四个文件到 `ui/`，桥实现替换为 `@tauri-apps/api/core` 的 `invoke`（无打包器，用 `window.__TAURI__.core.invoke`，`withGlobalTauri: true`）
- [ ] **Step 2:** 手动验证：录入窗回车 → 在线显示 `✓ 已同步 #id` / 离线 `⏳ 本地待同步(n)`；设置窗保存→验证连接显示结果
- [ ] **Step 3:** Commit `feat(tauri): port quick-add and settings UI onto invoke bridge`

### Task 8: 对齐验收 + Electron 资产退役

**Files:**
- Delete: `main.cjs`、`preload.cjs`、`electron-builder.yml`、根 `quick-add.html/js`、`settings.html/js`、`src/outbox.js`、`src/flush.js`、`src/config.js`、`test/outbox|flush|config.test.mjs`
- 视 grep 结果保留或删除: `src/api.js`、`test/api.test.mjs`（**先 grep `remind/`**——若 `remind/loop.mjs` import 则两者保留，纯 node 脚本无害）
- Modify: `package.json`（移除 electron、electron-builder、better-sqlite3——若 api.test.mjs 保留则 better-sqlite3 仅剩 test 依赖，一并评估）、`AGENTS.md`（打包段落改 `pnpm tauri build`＋NSIS_PATH 坑、调试段落改 `pnpm tauri dev`、坑账加「热键独占：迁移过渡期新旧版不可并跑」）

**Interfaces:**
- Consumes: Task 1–7 全部
- Produces: PRD F1–F9 逐项对齐清单全绿；`node test/*.test.mjs`（保留者）与 `cargo test` 全绿

- [ ] **Step 1:** F1–F9 手动对齐清单逐项过（托盘常驻/热键/录入反馈/落盘/直投/补投/失败处理/设置/零日期防御——零日期逻辑在 collect.js 与 remind 链路，确认未受迁移影响即可）
- [ ] **Step 2:** grep `remind/` 依赖 → 按 Files 段退役文件 → 全部测试（node+cargo）绿
- [ ] **Step 3:** Commit `chore: retire Electron assets after Tauri parity`

### Task 9: Release 打包冒烟

**Files:**
- Modify: `AGENTS.md` 打包段（`pnpm dist` → `pnpm tauri build`；NSIS_PATH 用法）

- [ ] **Step 1:** `$env:NSIS_PATH` 指向既有目录后 `pnpm tauri build` → 产出 `vk-local_x.y.z_x64-setup.exe`，记录体积（预期 ≈2–3 MiB）
- [ ] **Step 2:** Commit `chore: release packaging via tauri build`

## 明确不做（本计划范围外）

- M1 本地镜像/查看界面（迁移完成后另立计划）
- 快捷键自定义、多项目选择、自动更新（PRD 非目标）
- 迁移期间对 M0 行为的任何"顺手改进"——平移以等义为唯一标准

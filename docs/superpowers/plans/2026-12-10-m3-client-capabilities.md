# M3 客户端能力补全 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 主页面可新建项目（含子项目）、快速录入可选目标项目、任务可拖拽换项目、右键菜单去除、托盘图标统一。

**Architecture:** 建项目/录入选项目/拖拽移动三条能力全部落在本项目既有骨架上：API 客户端加 `create_project`，outbox 行加 `project_id` 列（NULL=默认项目），拖拽复用 M2 editlog op 队列（新字段 `project_id`，合并/推送引擎按字段泛化扩展），UI 为原生 HTML/JS（弹层沿用 duePop 模式）。

**Tech Stack:** Tauri v2 + Rust（rusqlite/reqwest/chrono/serde_json）+ 原生 HTML/JS（零依赖）。

**Spec:** `docs/superpowers/specs/2026-12-10-m3-client-capabilities-design.md`（本计划从 spec 论证，执行者两份都读）。

## Global Constraints

- 改 Rust 代码前先杀 vk-local 进程（exe 被占用 → os error 5）；真机跑 debug exe 前先退出安装版（热键互斥）
- `ui/` 前端资源编译期嵌入：改 ui 后必须 `cargo build` 才生效
- 成功判定按 2xx 族（建任务返回 201）；错误文案沿用 `friendly_error` 约定（401/403 精确文案）
- 旧行为兼容是硬约束：旧 outbox 行（project_id=NULL）必须照旧投到默认项目
- 录入主链路（quick_add→outbox→flush）是产品命脉：flush 首失败停轮语义不变，唯一例外是本计划的 404 重定向
- NAS 是唯一真相源：绝不往 mirror_projects 手插本地项目行
- 测试直接 `cargo test`（在 `src-tauri/` 下）与 `node <testfile>` 跑（本机 node --test runner 模式被拦）
- 提交信息 `feat:/fix:/chore:` 前缀，每个可独立验收单元一提交
- live 探针/验收的测试任务与项目用 `vk-local 验收-` 前缀，用后即删

## Review Focus

1. **旧 outbox 行（project_id=NULL）**：升级后必须照旧投默认项目——期望行为与升级前完全一致。测试钉在 Task 2/3。
2. **虚拟项目 id=-2（My Open Tasks）**：镜像里真实存在——下拉、父级校验、项目树都必须过滤非正数 id，否则可选出毒行/建出必败子项目。测试钉在 Task 5/6/8。
3. **录入窗下拉粘住上次选择**：热键每次唤出必须重置为默认项目，否则静默错投。Task 7 手工验证钉住。
4. **毒行 404**：目标项目被删的补投行必须重定向默认项目且本轮继续，后续录入不得被永久楔死。测试钉在 Task 3。
5. **离线建项目**：点击后只见如实报错（连接失败文案），绝不出现本地假项目节点。Task 8 手工验证钉住。

---

### Task 1: live 探针（风险门，不写产品代码）

**Files:**
- Create: `scripts/m3-probe.mjs`（node 脚本；scripts/ 目录已有未跟踪内容，只加此文件不动邻居）

**Interfaces:**
- Produces: 四项探针结论（写入本文件末尾「探针结论」附录并随 Task 1 提交）。**探针 1 失败（POST /tasks/{id} 不支持改 project_id）→ 停止，回报用户，§5.5 回炉**。探针 3 失败同理（建项目端点形状不对 → 回炉 §5.3）。

- [ ] **Step 1: 写探针脚本**

Node fetch；token 读 `%APPDATA%/com.vk.local/config.json` 的 `token` 字段，base URL 读 `baseUrl`（无则用 `http://100.82.46.2:3456`）。每步打印 `PASS/FAIL: 说明`。流程：

1. 预检：GET `/api/v1/projects` 带 Bearer token，15s 超时；不通 → 打印 `SKIP: NAS 不可达` 退出码 2（执行者先做 Task 2–5，网络通了再回来跑本任务）
2. 建两个测试项目：`PUT /api/v1/projects` body `{"title":"vk-local 验收-探针A"}`、`{"title":"vk-local 验收-探针B","parent_project_id":<A 的 id>}`——记录状态码与回显的 id/parent_project_id 形状（探针 3）
3. 在 A 里建任务：`PUT /api/v1/projects/{A}/tasks` `{"title":"vk-local 验收-挪任务探针"}`
4. 挪任务：`POST /api/v1/tasks/{taskId}` body 全四字段 `{"title":原标题,"due_date":null,"done":false,"project_id":<B 的 id>}`——记录响应 `project_id` 是否为 B、GET 回读确认（探针 1）
5. 对照：同请求**省略** project_id 只发 title → GET 回读 project_id 是否仍是 B（探针 2，留档）
6. 毒行模拟：`PUT /api/v1/projects/999999999/tasks` → 记录状态码（探针 4，预期 404）
7. 清理：`DELETE /api/v1/tasks/{taskId}`、`DELETE /api/v1/projects/{B}`、`DELETE /api/v1/projects/{A}`，各记录状态码；GET 复查确认删净

- [ ] **Step 2: 跑探针**

Run: `node scripts/m3-probe.mjs`
Expected: 四项探针各打印 PASS/FAIL 与实测值；退出码 0

- [ ] **Step 3: 结论写入本计划文件「探针结论」附录**（逐项实测值：挪任务是否生效、省略语义、建项目回显形状、毒行状态码）

- [ ] **Step 4: Commit**

```bash
git add scripts/m3-probe.mjs docs/superpowers/plans/2026-12-10-m3-client-capabilities.md
git commit -m "chore(m3): live probe - task move/create-project/404 semantics"
```

---

### Task 2: outbox 加 project_id 列

**Files:**
- Modify: `src-tauri/src/outbox.rs`（SCHEMA、open 迁移、enqueue、Row、queue）
- Modify: `src-tauri/src/flush.rs:49`（capture_direct 内 enqueue 调用点——签名变化的最小编译修复）
- Modify: `src-tauri/src/lib.rs:408`（quick_add 内 enqueue 调用点——传 None）
- Test: `src-tauri/src/outbox.rs` tests 模块

**Interfaces:**
- Produces: `Outbox::enqueue(&self, title: &str, project_id: Option<i64>) -> i64`；`Outbox::Row` 新增字段 `pub project_id: Option<i64>`（serde camelCase → `projectId`）；`Outbox::clear_project(&self, id: i64)`（Task 3 用）

- [ ] **Step 1: 写失败测试**（outbox.rs tests）

```rust
#[test] fn enqueue_roundtrips_project_id() // enqueue("t", Some(7)) → queue()[0].project_id==Some(7)；enqueue("d", None) → None
#[test] fn legacy_rows_migrate_to_null_project() // 手工建无 project_id 列的旧表+插入旧行 → Outbox::open 迁移成功 → queue() 返回该行 project_id==None
```

- [ ] **Step 2: 跑测试确认失败**

Run: `cargo test enqueue_roundtrips_project_id legacy_rows_migrate_to_null_project`
Expected: 编译失败（enqueue 签名不符）

- [ ] **Step 3: 实现**

- open() 内 SCHEMA 执行后迁移：`PRAGMA table_info(outbox)` 查无 `project_id` 列则 `ALTER TABLE outbox ADD COLUMN project_id INTEGER`，失败用 `?` 上抛
- enqueue 加参数写入该列；Row/queue 带出；`clear_project`：`UPDATE outbox SET project_id = NULL WHERE id = ?1`
- 编译修复两个调用点：`capture_direct` 内 `ob.enqueue(title, Some(project_id))`；`lib.rs quick_add` 内 `ob.enqueue(&title, None)`

- [ ] **Step 4: 跑测试确认通过**

Run: `cargo test`
Expected: 全绿（含既有 flush/lib 测试）

- [ ] **Step 5: Commit**

```bash
git add src-tauri/src/outbox.rs src-tauri/src/flush.rs src-tauri/src/lib.rs
git commit -m "feat(m3): outbox rows carry target project_id (NULL=legacy default)"
```

---

### Task 3: flush 逐行投递＋404 重定向

**Files:**
- Modify: `src-tauri/src/flush.rs:16-39`（flush_once）
- Modify: `src-tauri/src/lib.rs`（try_flush_inner 调用点＋bootlog）
- Test: `src-tauri/src/flush.rs` tests 模块

**Interfaces:**
- Consumes: `Outbox::queue()`（行带 project_id）、`Outbox::clear_project(id)`（Task 2）
- Produces: `flush_once(outbox: &Outbox, api: &impl TaskCreator, default_project_id: i64) -> FlushResult`；`FlushResult` 新增 `pub retargeted: Vec<i64>`（被重定向的本地行 id）

- [ ] **Step 1: 写失败测试**（flush.rs tests；stub TaskCreator 需记录 `(project_id, title)` 调用对，新增行为「仅对指定 project_id 返回 404」）

```rust
#[tokio::test] async fn null_row_flushes_to_default() // 行 project_id=None → api 调用收到 default_project_id
#[tokio::test] async fn row_with_project_flushes_to_it() // 行 Some(9) → api 收到 9（default 是 3）
#[tokio::test] async fn project_404_retargets_to_default_and_continues() // 行1 Some(9)（404）、行2 None → 行1 重定向默认后投出、行2 照投，flushed==2，retargeted==[行1 id]，无 failed
#[tokio::test] async fn non_404_failure_stops_round_unchanged() // 401 → 停轮语义与旧一致（既有 pin 保持）
```

- [ ] **Step 2: 跑测试确认失败**

Run: `cargo test null_row_flushes_to_default project_404_retargets`
Expected: 编译失败（flush_once 签名）

- [ ] **Step 3: 实现 flush_once**

逐行 `pid = row.project_id.unwrap_or(default_project_id)`；`Err(e) if e.status == 404` → `outbox.clear_project(row.id)`、`retargeted.push(row.id)`、**立即以 default_project_id 重投同一行**（重投再失败走普通失败路径：mark_failed＋停轮）；其余错误照旧 mark_failed＋停轮。

- [ ] **Step 4: lib.rs 接线**

try_flush_inner：`flush_once(..., project_id)` → `flush_once(..., project_id)`（该变量此时就是默认项目 id，语义对齐）；`!r.retargeted.is_empty()` → bootlog `flush retargeted {} row(s) to default project: {:?}`。FlushResult 字面量构造点（含测试）补 `retargeted: vec![]`。

- [ ] **Step 5: 跑测试确认通过**

Run: `cargo test`
Expected: 全绿

- [ ] **Step 6: Commit**

```bash
git add src-tauri/src/flush.rs src-tauri/src/lib.rs
git commit -m "feat(m3): per-row flush target + 404 retarget to default (anti-wedge)"
```

---

### Task 4: mirror 引擎接受 project_id 字段

**Files:**
- Modify: `src-tauri/src/mirror.rs`（`field_value_of:1900`、`is_noop_edit:1381`、`task_field_value:1123`、`view_rows:168`、推送载荷 `2133-2151`）
- Test: `src-tauri/src/mirror.rs` tests 模块

**Interfaces:**
- Consumes: Task 2/3 无直接依赖；本任务是 op 引擎的字段泛化
- Produces: editlog 可入队/合并/推送 `field="project_id"`（new_value 为 JSON number 字符串，如 `"5"`）；`view_rows()` 对 project_id op 做 overlay（project_id 与 project_title 同步改）

- [ ] **Step 1: 写失败测试**

```rust
#[test] fn view_rows_overlay_applies_project_move() // 镜像行 task 5 project_id=3 + enqueue_edit(5,"project_id",Some("3"),"5") → view_rows 该行 project_id==5 且 project_title 为 5 号项目标题
#[test] fn field_value_of_reads_project_id() // field_value_of(&row, "project_id") == Some("3")
#[test] fn noop_project_move_filtered() // 拖回原项目（new==现值）→ push_task_ops 返回 Ok(0)，无 POST
#[tokio::test] async fn move_op_pushes_four_field_payload() // move op → POST body 含 "project_id": 5 且 title/due_date/done 照旧打底；成功后镜像行 project_id 更新为 5
#[tokio::test] async fn move_conflict_server_newer_drops_op() // 服务器 updated 更新且 project_id 不同 → op 丢弃、drop_details 留痕
```

- [ ] **Step 2: 跑测试确认失败**

Run: `cargo test view_rows_overlay_applies_project_move move_op_pushes_four_field`
Expected: 编译失败或断言失败

- [ ] **Step 3: 实现（五个点）**

- `field_value_of`：`"project_id" => Some(r.project_id.to_string())`
- `is_noop_edit`：`"project_id" => v.as_i64().map(|x| x == base.project_id).unwrap_or(false)`
- `task_field_value`：`"project_id"` 分支 `SELECT project_id` → `Some(Some(n.to_string()))`
- `view_rows` overlay：op 的 `field=="project_id"` → 解析 new_value 取 i64 覆盖 `row.project_id`，project_title 从项目 map 重查。**注意：先 `self.projects()` 取 `HashMap<i64,String>` 再进 `with_conn!`——conn 锁不可重入，锁内再调 self.projects() 会死锁**
- 推送载荷：`payload.insert("project_id", ov("project_id").unwrap_or(json!(base_row.project_id)))`（恒带，spec §5.2 裁定）

- [ ] **Step 4: 跑测试确认通过**

Run: `cargo test`
Expected: 全绿（既有 merge/push 测试不回归）

- [ ] **Step 5: Commit**

```bash
git add src-tauri/src/mirror.rs
git commit -m "feat(m3): editlog engine accepts project_id ops (overlay/merge/payload)"
```

---

### Task 5: api.create_project＋镜像 projects-only 刷新

**Files:**
- Modify: `src-tauri/src/api.rs`（新增 create_project）
- Modify: `src-tauri/src/mirror.rs`（新增 refresh_projects_only）
- Test: 两文件的 tests 模块

**Interfaces:**
- Produces: `VikunjaApi::create_project(&self, title: &str, parent_project_id: Option<i64>) -> Result<ProjectRow, ApiError>`（顶级传 None→body 发 `parent_project_id: 0`）；`refresh_projects_only(api: &VikunjaApi<T>, mirror: &Mirror) -> Result<usize, String>`（list_projects → replace_projects → Ok(项目数)，不动任务表与水位）

- [ ] **Step 1: 写失败测试**

```rust
// api.rs
#[tokio::test] async fn create_project_puts_title_and_parent() // PUT /api/v1/projects，body {"title":"x","parent_project_id":7}；回显 {"id":12,...} → ProjectRow{id:12}
#[tokio::test] async fn create_project_top_level_sends_zero_parent() // None → body parent_project_id == 0
#[tokio::test] async fn create_project_401_matches_convention() // 401 文案
// mirror.rs
#[tokio::test] async fn refresh_projects_only_replaces_table_without_touching_watermarks() // stub 两项目 → mirror_projects 两行；meta last_full_sync/last_inc_sync 不变；tasks 表不动
```

- [ ] **Step 2: 跑测试确认失败**

Run: `cargo test create_project refresh_projects_only`
Expected: 编译失败（方法不存在）

- [ ] **Step 3: 实现**

create_project 按 Interfaces 语义；2xx 族判定＋`friendly_error`。refresh_projects_only 是自由 async fn（模式同 m1 全量路径的项目段，只摘出来）。

- [ ] **Step 4: 跑测试确认通过**

Run: `cargo test`
Expected: 全绿

- [ ] **Step 5: Commit**

```bash
git add src-tauri/src/api.rs src-tauri/src/mirror.rs
git commit -m "feat(m3): create_project API + projects-only mirror refresh"
```

---

### Task 6: lib.rs IPC 命令面

**Files:**
- Modify: `src-tauri/src/lib.rs`（quick_add、新命令 create_project/capture_projects、edit_task 校验、parse_edit_value、view_data pending 行）
- Test: `src-tauri/src/lib.rs` tests 模块

**Interfaces:**
- Consumes: Task 2（enqueue 签名）、Task 5（create_project/refresh_projects_only）
- Produces（JS 侧 invoke 契约，Task 7/8 依赖）:
  - `quick_add { title: string, projectId?: number }` —— projectId 缺省=默认项目（行为同 M0）
  - `capture_projects() -> { defaultTitle: string, projects: [{id, title, parentId}] }`（**已过滤 id<=0 的虚拟项目**）
  - `create_project { title: string, parentId: number|null } -> { id, title }`，失败 reject 错误文案
  - `edit_task { taskId, field, value }` 的 field 新增 `"project_id"`（value=number），目标不存在/非正数时 reject
- Produces（Rust 侧）: `parse_edit_value("project_id", n)` → `("project_id", "5")`；`pub fn validate_move_target(mirror: &Mirror, target: i64) -> Result<(), String>`（target>0 且在 mirror_projects）

- [ ] **Step 1: 写失败测试**（lib.rs edit_value_tests＋新 mod）

```rust
// edit_value_tests 增补
parse_edit_value("project_id", json!(5))    == Ok(("project_id","5"))
parse_edit_value("project_id", json!(-1))   is Err   // 非负校验（spec §5.5）
parse_edit_value("project_id", json!(1.5)) / json!("5") / json!(null)  is Err
// validate_move_target（用 temp Mirror：projects=[{id:5,...}]）
validate_move_target(&m, 5)  is Ok
validate_move_target(&m, 0) / (-2) / (9)  is Err（文案含「目标项目不存在」或「必须为正数」）
```

- [ ] **Step 2: 跑测试确认失败**

Run: `cargo test parse_edit_value validate_move_target`
Expected: 编译失败

- [ ] **Step 3: 实现**

- `parse_edit_value` 加 `"project_id"` 分支（`as_i64` 且 `>= 0`，new_value=`json!(n).to_string()`）
- `quick_add` 加参数 `project_id: Option<i64>`：锁内取 `st.project_id`；`pid = project_id.or(st.project_id)`；`(Some(api), Some(pid))` → `capture_direct(..., pid, ...)`，否则 `ob.enqueue(&title, project_id)`（离线时显式目标也随行落库）；**补投触发条件改为 `result.mode == "queued"`**（替代旧 `project_id.is_none()` 判断，覆盖离线/未解析两况）
- 新命令 `create_project(app, shared, title: String, parent_id: Option<i64>)`：title trim 非空；`parent_id` Some 时先 `validate_move_target`（同一个校验函数，语义=正数＋存在于镜像）→ 锁内克隆 api（无 api → Err「未配置服务器」）→ `api.create_project` → 成功后 `refresh_projects_only(&api, &mirror)`（mirror 也从锁内克隆）→ `emit("mirror-updated", ())` → bootlog → Ok(json!({"id","title"}))；失败 Err(e.to_string())
- 新命令 `capture_projects`：锁内克隆 mirror＋config；`mirror.projects()` 过滤 `id > 0`；返回 json `{"defaultTitle": config.default_project_title, "projects": [...]}`
- `edit_task`：field=="project_id" 时先 `validate_move_target(mirror, value.as_i64())` 再入队
- `view_data` pending 行加 `projectId`（Row 序列化已有）＋ `projectTitle`（mirror.projects() 建 map 查询，None 留空）
- `invoke_handler` 注册两个新命令

- [ ] **Step 4: 跑测试确认通过**

Run: `cargo test`
Expected: 全绿

- [ ] **Step 5: Commit**

```bash
git add src-tauri/src/lib.rs
git commit -m "feat(m3): create_project/capture_projects IPC, quick_add target, move validation"
```

---

### Task 7: 录入窗目标项目下拉

**Files:**
- Modify: `ui/quick-add.html`（加 `<select id="p">`＋样式＋contextmenu 屏蔽一行）
- Modify: `ui/quick-add.js`（加载/重置/提交）

**Interfaces:**
- Consumes: Task 6 的 `capture_projects`/`quick_add` 契约

- [ ] **Step 1: quick-add.html**——input 下加 `<select id="p" autocomplete="off"></select>`；样式与 #t 同族（暗底、圆角、宽 100%、margin-top 8px）；body 加 contextmenu 屏蔽行（Task 10 统一冒烟三窗）

- [ ] **Step 2: quick-add.js**

- 启动与**每次窗口获得焦点**时：`invoke("capture_projects")` 重建选项——首项 `value=""` 文案 `默认 · ${defaultTitle}`；其余按树 DFS 缩进（子层前缀全角空格 `　`.repeat(depth)），`value=String(id)`
- 焦点钩子里重置 `select.value = ""`（Review Focus 3：每次唤出回默认）
- 提交：`projectId = select.value ? Number(select.value) : undefined` → `invoke("quick_add", { title, projectId })`；`sent` 成功文案带项目名（选中项的 label）

- [ ] **Step 3: 构建＋冒烟**

Run: 杀 vk-local 进程 → `cargo build` → 启动 `src-tauri\target\debug\vk-local.exe`
Expected: 热键唤出 → 下拉可见、首项「默认 · Inbox/Ideas」、含镜像项目树缩进、**无 My Open Tasks**；换选项目录入 → 状态行 `✓ 已同步`；NAS web 端核对任务落在所选项目

- [ ] **Step 4: Commit**

```bash
git add ui/quick-add.html ui/quick-add.js
git commit -m "feat(m3): quick-add target project dropdown (reset on focus)"
```

---

### Task 8: 主页面新建项目

**Files:**
- Modify: `ui/view.html`（新建项目弹层 HTML＋样式）
- Modify: `ui/view.js`（按钮/弹层逻辑/树过滤虚拟项目）
- Modify: `ui/view.html`（contextmenu 屏蔽一行，Task 10 的 view 部分）

**Interfaces:**
- Consumes: Task 6 的 `create_project`/`capture_projects`

- [ ] **Step 1: view.html**——#projTree 上方加「＋ 新建项目」按钮（`id="newProj"`，样式同 #bar button）；弹层 `#projPop`（duePop 模式：名称 input＋父项目 select＋保存/取消，样式复用 #duePop 族）；body 加 contextmenu 屏蔽行

- [ ] **Step 2: view.js**

- 「按项目」视图工具区渲染按钮；点击 → 弹层显示，父项目下拉：首项「顶级」value 0＋capture_projects 缩进列表，默认选中当前 selectedProject
- 保存 → `invoke("create_project", { title, parentId: 值==0 ? null : 值 })`；失败在弹层内嵌 span 显示错误文案（不 alert）；成功关弹层——树刷新靠既有 `mirror-updated` listener，无需手工插节点
- `projectChildren(null)` 过滤 `p.id > 0`（Review Focus 2：虚拟项目 -2 从树消失）
- 点击弹层外不关闭（模式同 duePop 的 mousedown 守卫——此处只有取消/保存两个出口）

- [ ] **Step 3: 构建＋冒烟**

Run: `cargo build` → debug exe
Expected: 「个人研发」选中 → ＋新建项目 → 名称「vk-local 测试项目」→ 保存 → 树上立即出现（父子关系正确，NAS web 复核）；离线场景（改 config baseUrl 指向坏地址）→ 弹层内报错、树无假节点；树上不再显示 My Open Tasks

- [ ] **Step 4: Commit**

```bash
git add ui/view.html ui/view.js
git commit -m "feat(m3): create project from view window (parent select, virtual filtered)"
```

---

### Task 9: 拖拽移动＋pending 行项目名

**Files:**
- Modify: `ui/view.js`（renderTaskItem draggable、树 drop 目标、saveEdit 复用）
- Modify: `ui/view.html`（drop 高亮样式）

**Interfaces:**
- Consumes: Task 6 的 `edit_task` project_id 契约；Task 4 的引擎（离线 overlay＋联网推送）

- [ ] **Step 1: renderTaskItem**——非 pending 行加 `draggable="true" data-id="…" data-project="…"`（time/proj 两视图共用；pending 行不加）

- [ ] **Step 2: 拖放**（#projTree 事件委托）

- dragstart：`e.dataTransfer.setData("text/plain", JSON.stringify({id: Number, projectId: Number}))`（从 dataset）
- dragover（.tree-label）：preventDefault＋加 `drop-hint` 类；dragleave/dragend 清除
- drop：目标 pid=`Number(label.dataset.id)`；与拖起 projectId 相同 → 忽略；否则 `saveEdit(id, "project_id", pid)`（既有函数，op 入队→pull→overlay 即显）
- view.html 样式：`.tree-label.drop-hint { outline: 1px dashed #4a72d6; background: #35406a; }`

- [ ] **Step 3: pending 行显示目标项目**（Task 6 已带 projectTitle）——`renderTaskItem` pending 分支：有 projectTitle 时显示 `⏳ 待同步 → ${projectTitle} · 记于 …`

- [ ] **Step 4: 构建＋冒烟**

Run: `cargo build` → debug exe
Expected: 项目视图拖任务到另一项目 → 立即出现在新项目（⏳ 标注）；在线 2s 内 NAS 复核已挪；拖回原项目无 op（NAS updated 不变）；拖错 → 「放弃本地修改」回滚；离线拖拽 → overlay 显示＋联网后推送

- [ ] **Step 5: Commit**

```bash
git add ui/view.js ui/view.html
git commit -m "feat(m3): drag task between projects (project_id op) + pending row target"
```

---

### Task 10: 壳层修正——右键菜单＋托盘图标

**Files:**
- Modify: `ui/view.html`、`ui/settings.html`（quick-add 的已在 Task 7 顺手完成）
- Modify: `src-tauri/src/lib.rs:614`（托盘 include_bytes）
- Delete: `assets/tray.png`

**Interfaces:** 无（独立壳层修正）

- [ ] **Step 1:** settings.html 加 `<script>document.addEventListener("contextmenu",e=>e.preventDefault());</script>`（quick-add 已在 Task 7、view 已在 Task 8 加过——本任务补齐第三窗并冒烟确认三窗全覆盖）

- [ ] **Step 2:** lib.rs `include_bytes!("../../assets/tray.png")` → `include_bytes!("../icons/32x32.png")`；grep 确认 tray.png 无其他引用后 `git rm assets/tray.png`

- [ ] **Step 3: 构建＋冒烟**

Run: `cargo build` → debug exe
Expected: 三窗右键均无菜单（输入框 Ctrl+V 仍可用）；托盘图标=黄蓝双环应用图标

- [ ] **Step 4: Commit**

```bash
git add ui/settings.html src-tauri/src/lib.rs
git commit -m "fix(m3): settings context menu suppressed, tray icon = app icon"
```

---

### Task 11: 版本、文档、真机验收

**Files:**
- Modify: `src-tauri/Cargo.toml`、`src-tauri/tauri.conf.json`（版本 0.2.0 → 0.3.0）
- Modify: `AGENTS.md`（决策表＋API 事实）
- Modify: `docs/superpowers/specs/2026-12-10-m3-client-capabilities-design.md`（状态行改已交付）

- [ ] **Step 1:** 版本号 0.3.0（Cargo.toml `version`、tauri.conf.json `version` 两处）

- [ ] **Step 2:** AGENTS.md——「项目身份」新决策行（北极星：后台 NAS＋自带 web 只在线；客户端=API 完全替代 web＋离线＋QQ 协同）；「默认项目」行改为「默认 Inbox/Ideas，可选其他项目（M3 起）」；「已验证 API 事实」补：POST /tasks/{id} 带 project_id 挪任务的实测语义＋省略语义、PUT /projects 建项目回显形状、毒行 404 状态码（以「探针结论」附录实测值为准）；M0–M2 摘要后补 M3 交付行

- [ ] **Step 3: 全量验证**

Run: `cargo test`（全绿）→ 杀安装版 → `cargo build` → debug exe 真机验收 spec §七清单：
建子项目→树刷新；录入换目标在线直投；离线选目标→outbox→联网补投到所选项目（NAS 复核）；拖拽换项目（在线秒推＋离线 overlay 联网推）；拖错放弃回滚；三窗右键无菜单；托盘=应用图标；bootlog M2–M4 走完

- [ ] **Step 4: Commit**

```bash
git add src-tauri/Cargo.toml src-tauri/tauri.conf.json AGENTS.md docs/superpowers/specs/2026-12-10-m3-client-capabilities-design.md
git commit -m "chore(m3): v0.3.0, decision table + API facts updated, delivered"
```

---

## 探针结论

（2026-12-11 实测，6/6 PASS，NAS v2.8.0）

1. **挪任务（探针 1）**：`POST /api/v1/tasks/{id}` 全四字段带 `project_id` → 200，响应回显 `project_id=新项目`，GET 回读确认已挪——**§5.5 风险门通过**
2. **省略语义（探针 2）**：同请求省略 `project_id` 只发 title → 项目不变（与 title 同语义，非 due_date 的清空语义）；载荷恒带四字段的策略维持
3. **建项目（探针 3）**：`PUT /api/v1/projects` → **201**（2xx 族判定已覆盖）；回显 `id`；**顶级回显 `parent_project_id: 0`**（非 null）；带 `parent_project_id: A` 建子项目回显 parent=A
4. **毒行（探针 4）**：`PUT /api/v1/projects/999999999/tasks` → **404**——§5.4 重定向语义的判定依据成立

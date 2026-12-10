# M2 双向同步实施计划

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 查看窗离线可编辑（完成/改期/改标题/放弃修改），本地 oplog 即时生效显示，联网后字段级三方合并推送到 NAS Vikunja。

**Architecture:** 新增 `editlog` op 表（与 outbox/mirror 同库）；`mirror.rs` 扩展折叠/合并纯函数与推送引擎；有 pending op 的同步轮次强制全量拉取（防盲推）→ merge → 逐 task POST 部分字段 → reconcile 豁免未推行；`lib.rs` 布线新命令；`view.html/js` 两视图共用可编辑条目渲染。

**Tech Stack:** 现有 Tauri 2 + rusqlite + reqwest + chrono，零新依赖。

**Spec:** `docs/superpowers/specs/2026-12-10-m2-bidirectional-sync-design.md`（已定稿，含 builder check 裁定与 live 探针事实；本计划与其同读）

## Global Constraints

- NAS Vikunja 是唯一真相源：推送前必须先拉取成功；拉取失败的轮次**绝不推送**
- 更新 API：`POST /api/v1/tasks/{id}`，成功判定 2xx 族；部分字段更新与 `due_date: null` 清除已 live 锤实（spec §八）
- 只镜像 `done = false`（M1 决策）；本地「完成」是 op，推送成功后该行随 reconcile 消失
- 字段白名单：`title` / `due_date` / `done`；title 空白拒绝；due_date 是 `YYYY-MM-DD` 或 null（Rust 侧换算 `<date>T00:00:00+08:00`）
- 冲突丢规则（每字段）：`S==base` 保留；`S==new` 丢弃；双向都改时间戳后者胜（平手归本地）；due_date 比较先 `norm_due()` 归一化（null ≡ 零日期占位）
- 丢弃/404 必须留痕（engine stderr 详情 + outcome 计数 + lib.rs bootlog）
- 同步引擎失败绝不波及录入/补投（M1 反目标延续）
- mirror_tasks 新增 `done` 列须带存量库迁移（`PRAGMA table_info` 检查后 ALTER）
- 分组零日期语义不动：`0001-01-01*` 落无日期组，绝不进逾期
- 时区：dayKey Asia/Shanghai；`s=` 与 `filter=` 不同请求；分页 per_page=50
- TDD：先失败测试后实现；每任务一提交，`feat:/fix:/chore:` 前缀
- **改 Rust 代码前先杀 vk-local 进程**（exe 占用 → os error 5）；跑测试不需

## Review Focus

1. **盲推覆盖远端**：pull 失败（含传输/5xx）的轮次绝不能推送——期望：op 原样保留、`Err` 返回 → Task 4 测试 `pull_failure_blocks_push`
2. **自家推送误杀轮内新编辑**：推送成功后未入快照的同字段 op 必须 rebase base → Task 4 测试 `push_rebases_ops_created_during_flight`（钉 V12）
3. **pending-op 轮漏拉旧远端改动**：增量水位会漏 `updated < 水位` 的改动 → 期望该轮 URL 无 `updated` 过滤 → Task 4 测试 `pending_ops_force_full_pull`
4. **冲突丢弃静默**：服务器胜的丢弃必须可观测 → Task 3 测试钉 verdict、Task 4 断言 outcome 计数与 stderr（人工验收 V2 对 bootlog）
5. **done 列迁移炸存量库**：老库无 done 列时 open 必须 ALTER 成功、数据不丢 → Task 2 测试 `open_migrates_done_column_for_legacy_db`

---

### Task 1: api.rs 更新任务端点

**Files:**
- Modify: `src-tauri/src/api.rs`（`TaskRow` 增加 `done: bool` 字段并同步所有构造点）

**Interfaces:**
- Produces:
  - `TaskRow` 新字段：`pub done: bool`（`v["done"].as_bool().unwrap_or(false)`；现有测试构造点全部补 `done: false`）
  - `pub trait TaskUpdater { fn update_task(&self, id: i64, payload: &serde_json::Value) -> impl Future<Output = Result<TaskRow, ApiError>> + Send; }`
  - `impl<T: Transport> TaskUpdater for VikunjaApi<T>`（固有方法转发，模式同 TaskCreator）
  - `impl<V: TaskUpdater + ?Sized> TaskUpdater for Arc<V>`（转发，模式同 lib.rs 现有 Arc<V> TaskCreator）
- Consumes: 现有 `Transport::send`（POST 带 JSON body）、`friendly_error`

- [ ] **Step 1:** 失败测试（api.rs tests 模块，复用 `Stub`/`ok`）：
  - `update_task_posts_partial_payload_and_parses_row`：stub 断言 method=="POST"、url==`http://x/api/v1/tasks/9`、body==`{"title":"B"}`；响应 `{"id":9,"project_id":3,"title":"B","due_date":"2026-12-20T00:00:00+08:00","done":false,"updated":"2026-12-10T07:00:00Z"}` → TaskRow 全字段吻合
  - `update_task_accepts_2xx_and_parses_zero_due`：响应 201＋`due_date:"0001-01-01T00:00:00Z"`、`done:true` → Ok，`done==true`
  - `update_task_404_maps_to_api_error`：stub 返回 404 → Err，status==404
  - `update_task_401_message_matches_convention`：401 → 文案 == `Vikunja 认证失败：检查 VIKUNJA_API_TOKEN`
- [ ] **Step 2:** `cargo test update_task` 确认失败 → 实现（固有方法 + trait + 两个 impl）→ 通过
- [ ] **Step 3:** 全量 `cargo test`（存量构造点编译错误逐一补 `done: false`）→ Commit `feat(m2): task update endpoint with TaskUpdater trait`

### Task 2: mirror.rs editlog 存储层 ＋ done 列迁移

**Files:**
- Modify: `src-tauri/src/mirror.rs`（SCHEMA、Mirror 方法、ViewRow）

**Interfaces:**
- Produces:
  - mirror_tasks 新列 `done INTEGER NOT NULL DEFAULT 0`；`Mirror::open` 迁移：`PRAGMA table_info(mirror_tasks)` 无 `done` 列时 `ALTER TABLE mirror_tasks ADD COLUMN done INTEGER NOT NULL DEFAULT 0`
  - `upsert_tasks` 写入 `done`（TaskRow.done）
  - `pub struct EditOp { id: i64, task_id: i64, field: String, old_value: Option<String>, new_value: String, created_at: String, error: Option<String> }`（全 pub）
  - `enqueue_edit(&self, task_id: i64, field: &str, old: Option<&str>, new_json: &str, ts: &str) -> rusqlite::Result<i64>`
  - `pending_ops(&self) -> rusqlite::Result<Vec<EditOp>>`（按 id 升序）
  - `pending_ops_for_task(&self, task_id: i64) -> Vec<EditOp>`
  - `delete_ops(&self, ids: &[i64]) -> usize`
  - `set_op_errors(&self, ids: &[i64], error: &str)`（错误标记，行保留）
  - `rebase_ops(&self, task_id: i64, field: &str, new_base: &str)`（同 task 同 field 全部 pending op 的 old_value ← new_base）
  - `delete_task_with_ops(&self, task_id: i64)`（404 清理：删 op ＋ 删 mirror_tasks 行）
  - `pending_task_ids(&self) -> Vec<i64>`
  - `task_field_value(&self, task_id: i64, field: &str) -> Option<Option<String>>`（外 None=任务不在镜像；done → 恒 Some("false")）
  - `ViewRow` 新字段 `edited: bool, done_pending: bool, done: bool`（serde camelCase 不变）
  - `view_rows(&self)` 扩展：读 editlog collapse 叠加（title/due_date 用最新 op new_value 覆盖显示值；`edited`=该 task 有任意 pending op；`done_pending`=行 done==1 或 pending done op new=="true"）
- Consumes: Task 1 `TaskRow.done`

- [ ] **Step 1:** 失败测试（mirror.rs tests 模块）：
  - `enqueue_and_pending_roundtrip_ordered`：两 task 各两条 op → pending_ops 按 id 升序全字段吻合
  - `open_migrates_done_column_for_legacy_db`：手工建 M1 旧 schema 表（无 done 列）→ `Mirror::open` 成功、ALTER 后列存在、原行保留
  - `view_rows_overlays_collapsed_edits_and_flags`：预置任务（title A, due X, done=0）→ 入 title→B、done→true 两条 op → view_rows 该行 title=="B"、edited、done_pending 全真；due_date 不受 done op 影响
  - `rebase_updates_old_value_of_remaining_ops`：同 task 同 field 两条 op → rebase 后两条 old_value 均为新 base（rebase 在删快照行**之后**调用，无例外集合）
  - `delete_task_with_ops_cleans_both`：op＋行共存 → 调用后 pending_ops 空、view_rows 无此行
  - `task_field_value_reads_mirror_row`：title/due_date 读行值；done 恒 "false"；未知 task → None
- [ ] **Step 2:** `cargo test mirror` 失败 → 实现 → 通过
- [ ] **Step 3:** Commit `feat(m2): editlog op store with done-column migration and view overlay`

### Task 3: 合并引擎纯函数

**Files:**
- Modify: `src-tauri/src/mirror.rs`（新 section「M2 合并引擎」）

**Interfaces:**
- Produces:
  - `pub struct FieldEdit { pub field: String, pub base: Option<String>, pub new: String, pub ts_unix: i64 }`
  - `pub struct TaskEdits { pub task_id: i64, pub oldest_ts_unix: i64, pub fields: Vec<FieldEdit> }`
  - `pub fn collapse_ops(ops: &[EditOp]) -> Vec<TaskEdits>`（按 task 分组；task 间按最老 op 时间升序；field 内 base=最老 old_value、new/ts=最新 op）
  - `pub fn norm_due(v: Option<&str>) -> String`（None 或 `0001-01-01` 起头 → 哨兵 `"~none~"`；其余原样）
  - `pub enum MergeVerdict { Keep, Drop }`
  - `pub fn merge_field(field: &str, base: Option<&str>, new: &str, ts_unix: i64, server_now: Option<&str>, server_updated_unix: i64) -> MergeVerdict`
    - due_date：`norm_due(base) == norm_due(server_now)` 等价判定；其余字段直接字符串等
    - 规则：S==base → Keep；S==new → Drop；皆非 → ts_unix >= server_updated_unix → Keep else Drop；server_now==None（任务不在本轮拉取）→ Keep（推送裁决 404）
    - server_updated 解析失败按 0（本地必胜）
- Consumes: Task 2 `EditOp`；chrono 解析（`DateTime::parse_from_rfc3339`，兼容秒级/纳秒/`+08:00`）

- [ ] **Step 1:** 失败测试（mirror.rs 新 `mod merge_tests`）：
  - `server_untouched_keeps_local_edit`：base=A, new=B, S=A → Keep
  - `server_converged_drops`：base=A, new=B, S=B → Drop
  - `server_newer_wins`：base=A, new=B, S=C, server_updated > ts → Drop
  - `local_newer_wins_and_tie_goes_local`：S=C, ts > server_updated → Keep；ts == server_updated → Keep
  - `due_null_and_zero_date_are_equivalent`：base=None, S="0001-01-01T00:00:00Z" → Keep（不误判冲突）；反向 S=None, base=零日期 → Keep
  - `absent_server_row_keeps_for_push_adjudication`：server_now=None → Keep
  - `collapse_groups_by_task_orders_fields_and_picks_base_new`：两 task 交错 op → 分组正确、task 序按最老 op、同 field base=最老 old、new=最新 new；不同 field 互不影响
  - `unparsable_server_updated_local_wins`：server_updated="garbage" → S≠base/new 时 Keep
- [ ] **Step 2:** `cargo test merge` 失败 → 实现 → 通过
- [ ] **Step 3:** Commit `feat(m2): per-field 3-way merge engine with due normalization`

### Task 4: sync_once 推送引擎

**Files:**
- Modify: `src-tauri/src/mirror.rs`（sync section）

**Interfaces:**
- Produces:
  - `SyncOutcome` 新字段：`pub pushed: usize, pub push_failed: Option<String>, pub dropped_conflicts: usize`
  - `pub async fn sync_once<T: Transport, U: TaskUpdater>(api: &VikunjaApi<T>, updater: &U, mirror: &Mirror, now_unix: i64) -> Result<SyncOutcome, String>`（M1 调用点签名升级；`VikunjaApi<T>` 自身即 TaskUpdater，lib.rs 两参传同一 api）
  - 内部 `async fn push_task_ops<U: TaskUpdater>(updater: &U, mirror: &Mirror, task_id: i64, edits: &[FieldEdit], snapshot_ids: &[i64]) -> Result<usize, PushErr>`；`enum PushErr { Gone(String), Retry(String) }`
    - 步骤：重读 pending → 按快照∩仍存过滤字段 → 载荷空则 Ok(0) → POST `{"title":…,"due_date":…,"done":…}`（值即各 field 最新 new_value 的 JSON）→ 成功：delete_ops(快照∩仍存)、逐 field rebase_ops(task, field, 响应值字符串)、upsert 响应行 → 404 → `delete_task_with_ops` ＋ Err(Gone)；其余 → set_op_errors ＋ Err(Retry(msg))
- Consumes: Task 1–3 全部；M1 既有 full/inc 路径

- [ ] **Step 1:** 失败测试（mirror.rs sync tests 扩展；stub Transport ＋ 独立 `StubUpdater`）：
  - `pending_ops_force_full_pull`：预置 fresh last_full＋op 一条 → 该轮 tasks URL **不含** `updated`，且 updater 收到 POST
  - `push_success_updates_row_deletes_ops`：title op（base A→new B），server 值 A → POST body `{"title":"B"}`；成功后 op 清零、镜像行 title=="B"、行 updated==响应值；outcome.pushed==1
  - `conflict_server_newer_drops_without_post`：op ts=NOW-3600，拉取行 updated=NOW、title=C → 无 POST、op 删除、行 title=="C"、outcome.dropped_conflicts==1
  - `conflict_local_newer_pushes`：op ts=NOW＋3600，S=C → POST 发生、body title==op new
  - `converged_field_dropped_no_post`：S==new → op 删除、无 POST、pushed==0
  - `push_404_drops_ops_and_row`：updater 恒 404 → `delete_task_with_ops` 生效（op 空、行无）、不重试、push_failed None（Gone 不是失败）
  - `push_401_keeps_ops_stops_round`：两 task 各有 op，updater 恒 401 → 第一个 task 后停止、两 task op 俱在、push_failed==Some(含"认证失败")、outcome 无 panic
  - `pull_failure_blocks_push`：stub transport 对 tasks 返回 Err(500) → sync_once==Err、updater **零调用**
  - `reconcile_exempts_pending_and_pushed_rows`：拉取缺行 X（有未推 op）→ reconcile 后 X 行仍在；推送成功行（响应 done=true）在本轮不被误删（keep 集 ∪ 推送成功 id）→ 行保留且 done==1
  - `push_rebases_ops_created_during_flight`：直接调 `push_task_ops`——快照 op1(A→B)，库中另有同 field op2(A→C, ts 较新) → POST 后 op2.old_value=="B"（rebase）；再 `pending_ops_for_task` 仍含 op2
  - `push_rereads_pending_before_post`：调 `push_task_ops` 前手动 delete 掉快照 op → Ok(0)、updater 零调用
- [ ] **Step 2:** `cargo test sync_once` / `cargo test push` 确认失败 → 实现（M1 路径沿用；pending 非空走全量＋merge＋push＋exempt reconcile；首个 Retry 停轮）→ 通过；**旧 M1 sync 测试签名升级后全绿**
- [ ] **Step 3:** Commit `feat(m2): push engine - merge verdicts, partial POST, rebase, 404/401 handling`

### Task 5: lib.rs 布线（命令/轮次契约/退出 checkpoint）

**Files:**
- Modify: `src-tauri/src/lib.rs`；`src-tauri/src/outbox.rs`（checkpoint）

**Interfaces:**
- Produces:
  - `pub fn parse_edit_value(field: &str, value: &serde_json::Value) -> Result<(String, String), String>`——返回 (field, new_value_json)；title：trim 后非空字符串→JSON string；due_date：null→`"null"`、字符串 `^\d{4}-\d{2}-\d{2}$`→`"<date>T00:00:00+08:00"` JSON string；done：bool→`"true"/"false"`；其余 Err(中文提示)
  - `#[tauri::command] async fn edit_task(shared, app, task_id: i64, field: String, value: serde_json::Value) -> Result<bool, String>`：parse → mirror 存在性检查（`task_field_value`；done 的 old 用行存在性＋"false"）→ enqueue_edit(now_iso) → trigger_mirror → Ok(true)；镜像无此行 Err("任务不在本地镜像…")
  - `#[tauri::command] fn discard_edits(shared, app, task_id: i64) -> Result<usize, String>`：mirror.pending_ops_for_task 逐条 delete → trigger_mirror → 返回丢弃数
  - `view_data`：tasks 行含 `edited/donePending/done`；顶层 `lastSyncError: Option<String>`（meta last_sync_error 非空才 Some）
  - `sync_mirror`：`sync_once(api.as_ref(), api.as_ref(), mirror.as_ref(), now)`；Ok→emit `mirror-updated`（push_failed 亦发）；push_failed Some→bootlog；Err→bootlog（现状）
  - `Outbox::close` 改为先 `PRAGMA wal_checkpoint(TRUNCATE)` 再 Drop 连接；托盘 quit 分支：`outbox.close()`＋`mirror.close()` 后 `app.exit(0)`
  - `invoke_handler` 注册新命令
- Consumes: Task 2/4 全部

- [ ] **Step 1:** 失败测试：
  - lib.rs：`parse_edit_value` 表驱动（title 正常/空白拒绝、due_date null/合法日期/非法格式拒绝、done true/false、未知 field Err）
  - outbox.rs：`close_checkpoints_wal`：入队一条→close→`-wal` 文件不存在或 0 字节→reopen 数据完好
- [ ] **Step 2:** `cargo test parse_edit_value` / `cargo test close_checkpoints` 失败 → 实现布线（命令逻辑薄、委托 mirror.rs）→ 通过
- [ ] **Step 3:** `cargo test` 全绿 → debug exe 实启冒烟（杀安装版→`src-tauri\target\debug\vk-local.exe`）：bootlog M2–M4 走完、托盘在 → Commit `feat(m2): edit/discard/view commands, sync contract, WAL checkpoint on quit`

### Task 6: 查看窗 UI（编辑控件＋排序＋已完成组）

**Files:**
- Modify: `ui/view.html`、`ui/view.js`、`ui/grouping.mjs`、`test/grouping.test.mjs`

**Interfaces:**
- Produces:
  - `grouping.mjs`：`assembleView` 返回新增 `done: []` 组（任务带 `donePending` 标记入组，置于 pending 组之后；其余组语义不变）；**组内排序**：dated 组按 `dayKey(dueDate)` 升序、同日按 title；none 组按 title（zh locale）；pending 组按 createdAt 升序
  - `view.js`：`renderTaskItem(t, ctx)` 单一渲染函数（两视图共用）——checkbox（checked=row.done||donePending，disabled=disabled 由组决定）、标题 span（点击→内联 input，Enter/失焦保存→`edit_task(taskId,"title",v)`；Esc 还原）、due chip（点击→popover：`<input type="date">`＋清除＋取消；保存→`edit_task(taskId,"due_date",v|null)`）、⏳ 未同步 badge（edited）、放弃本地修改链接（edited 行）→`discard_edits(taskId)`
  - syncinfo：`data.lastSyncError` 非空 → stale 样式显示错误文本
- Consumes: Task 5 命令形状；Task 5 view_data 新字段

- [ ] **Step 1:** 失败测试（test/grouping.test.mjs）：
  - `today_group_sorts_by_due_then_title`：同组 due 12-01/12-05 乱序输入 → 输出升序；同日两件按 title
  - `none_group_sorts_by_title`：无日期组按 title zh locale 升序
  - `done_pending_tasks_form_done_group_after_pending`：donePending 任务落 `done` 组且组序 pending→done→overdue…；该任务不再出现在其它组
  - `edited_tasks_stay_in_due_groups`：edited（非 donePending）任务仍按 due 落组、标记透传
- [ ] **Step 2:** `node test/grouping.test.mjs` 失败 → 实现 grouping → 通过
- [ ] **Step 3:** 实现 view.html（popover/date 控件样式）与 view.js（共用渲染＋事件＋edit/discard invoke＋syncinfo 错误行）
- [ ] **Step 4:** debug exe 冒烟：视图渲染、编辑控件出现、离线（断 Tailscale）打开可编辑 → Commit `feat(m2): editable view items with done group, due popover, sort`

### Task 7: M1 minors 捡拾（独立小提交）

**Files:**
- Modify: `src-tauri/src/config.rs`、`src-tauri/src/lib.rs`、`ui/index.html`、`ui/view.html`

- [ ] **Step 1:** config 守护＋写盘报错（一提交）：
  - 失败测试：`load_normalizes_empty_values`（token "" → None；base_url/default_project_title "" → 默认）；`save_write_failure_is_reported`（`config.json` 位置是目录 → save 返回 Err）
  - 实现：`load`/`save` 归一化空串；`config::save -> Result<Config, String>`；lib.rs save_config 映射 `SaveResult{ok:false, error:写盘失败}`；`cargo test config` → Commit `fix(m1): config empty-value guards and write-failure reporting`
- [ ] **Step 2:** 托盘 tooltip 热键提示＋占位页＋view.html 相对引用（一提交）：
  - rebuild_tray：`!hotkey_ok` 时 tooltip 追加「（热键 Alt+Shift+V 被占用，用菜单入口）」；ui/index.html 换一句真实说明；view.html `src="/view.js"` → `src="./view.js"`
  - `cargo test` 全绿＋实启看 tooltip → Commit `chore(m1): tooltip hotkey hint, index.html real content, view asset path`
- [ ] **Step 3:** flush 本地 id 补齐＋直投失败测试（一提交）：
  - `FlushResult` 增加 `sent_pairs: Vec<(i64, i64)>`（local_id, server_id）；try_flush_inner 有内容时 bootlog 一行
  - 失败测试（flush.rs）：`flush_result_reports_local_server_pairs`（两条成功 → 两对 (local, server) 按序；首条失败 → sent_pairs 空、flushed==0）→ 实现；`cargo test flush`
  - 失败 streak 双计疑点：代码核查 try_flush_inner/scheduler 两路 +1 是否真实重复（ flushing 标志串行化下应只 +1/轮）——**实锤才修**，核查结论写进提交说明或 AGENTS.md
  - Commit `fix(m1): flush result carries local ids; direct-fail path note`
- [ ] **Step 4:** 核查结论与「不做」清单落 AGENTS.md（「M1 遗留小项」清单刷新：已捡/核实不修/仍遗留）

### Task 8: 验收 V1–V12 ＋ 回归 ＋ 文档收口

**Files:**
- Modify: `AGENTS.md`、`vk-local-需求文档.md`、`src-tauri/tauri.conf.json`（version 0.2.0）

- [ ] **Step 1:** 全套测试：`cargo test`＋`node test/api.test.mjs && node test/collect.test.mjs && node test/grouping.test.mjs`（沙箱下逐文件跑，不用 --test runner）全绿
- [ ] **Step 2:** live 验收（真机 `http://100.82.46.2:3456`，测试任务 `vk-local 验收-M2-` 前缀，**用后即删**；断网用改 config baseUrl 坏端口模拟，记忆库已有该手法）：
  - V1 断网编辑三字段→⏳→恢复→推送→NAS Web 可见
  - V2 冲突-服务器胜（curl 后改同字段，本地 op 时间戳早于它）→ op 丢弃＋显示服务器值＋bootlog 痕迹
  - V3 冲突-本地胜（本地编辑晚于服务器改动）→ 推送覆盖
  - V4 双字段合并（离线改 title，服务器改 due_date）
  - V5 清除 due_date → 服务器回零日期
  - V6 完成→已完成组→推送→视图消失；pending 窗口反悔
  - V7 删服务器任务后 op 推送 → 404 清理
  - V8 401（坏 token）→ op 保留＋视图错误文本；换回 token 自动推出
  - V9 回归：录入/补投/六组/项目树；M1 全套行为不变
  - V10 编辑交互（两视图）；V11 minors（排序/tooltip/守护）；V12 rebase 场景（轮内编辑）
  - 全程 bootlog 检查丢弃/失败痕迹
- [ ] **Step 3:** 清理测试任务（node:sqlite 查 outbox2.db 核对＋API 删除）；`pnpm dist` 出 0.2.0 安装包
- [ ] **Step 4:** AGENTS.md（M2 行已交付、API 事实补 POST 部分更新/null/404、开发驱动更新）、PRD 状态行；Commit `docs: M2 delivered - AGENTS/PRD status, verified API facts`；version 0.2.0 一并提交

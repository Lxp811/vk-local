# M3 客户端能力补全（建项目 / 录入选项目 / 拖拽移动 / 壳层修正）设计文档

| 项 | 内容 |
|---|---|
| 日期 | 2026-12-10 |
| 状态 | 已实现，待真机验收（2026-12-11；用户批准后实施，builder check 5 项裁定并入 §5.2/§5.3/§5.4；final review C1/I1/I2 已修复——真机验收清单见实施计划 §Task 11，待用户复核后改「已交付」） |
| 前置 | M0–M2 已交付（录入/补投、只读镜像+独立同步、双向同步可写镜像）；本设计基于 Tauri 架构与 M2 代码现状 |
| 关联 | `docs/superpowers/specs/2026-12-10-m2-bidirectional-sync-design.md`（其非目标「项目移动 / 新建项目」在本档清偿）、`docs/adr/0001-tech-stack-electron-vs-tauri.md` |

## 一、意图与为什么

**项目身份重新确定（用户 2026-12-10）**：后台在 NAS，自带 web 前端（只能在线）；vk-local 客户端的定位是——通过后台 API **完全替代自带 web**（在线能力对齐），同时叠加离线使用、与 QQ 机器人协同等 web 做不到的能力。这是项目的北极星，后续里程碑按需逐步对齐 web 能力。

M3 是对齐的第一步，把「管理」能力补进来。现状：主页面的项目树是纯只读镜像（想建个子项目只能去 NAS Web 端）；快速录入目标写死 `Inbox/Ideas`（想换个项目记都不行）；M2 的编辑 op 队列明确拒绝 `project_id`（任务记错了地方没法挪）。M2 非目标里挂着的「新建项目 / 项目移动」在本档清偿。另有两项壳层修正：WebView2 默认右键菜单去除、托盘图标与应用图标统一（现为 Electron 时代占位图）。

## 二、目标 / 非目标 / 反目标

**目标**
- G1 「按项目」视图可新建项目：名称＋父级（默认当前选中项目，可改顶级），在线直建服务器（`PUT /api/v1/projects`），成功后镜像拉回、树即刷新
- G2 快速录入可选目标项目：录入窗加项目下拉（树形缩进，数据来自本地镜像，离线可用），默认仍是 `Inbox/Ideas`；所选目标随任务落 outbox，联网补投到所选项目
- G3 按项目视图拖拽任务到树上其它项目：走 `editlog` 的 `project_id` op，离线可移（覆盖显示）、联网推送（与 M2 合并引擎同一套规则）、拖错可「放弃本地修改」回滚
- G4 三窗统一压掉 WebView2 默认右键菜单
- G5 托盘图标换用应用图标（与安装包/开始菜单一致）

**非目标**（本阶段不做）
- 离线新建项目（在线才允许；离线点新建如实报错。离线建项目队列列为后续档候选，见 §四）
- 任务删除 / 项目删除 / 项目改名 / 描述 / 标签 / 子任务 / 附件等其余 web 能力（后续档按需）
- 按时间视图的拖拽（时间视图没有树可放）
- 已完成任务的移动（视图只显示未完成，自然触发不到）

**反目标**（出现即失败）
- 本地变第二真相源（M2 延续）：建项目绝不本地造假节点混进镜像树——镜像的 `mirror_projects` 每轮全量替换自服务器，只信 API 响应
- 把右键菜单改成自定义内容（用户定死：即使后续需要，入口位置也不是右键——去除，不是替换）
- 改动 enqueue/flush 波及录入主链路的旧行为：旧 outbox 行（无项目列值）必须照旧投到默认项目

## 三、约束

- API 事实（勿凭记忆）：`PUT /api/v1/projects` 可带 `parent_project_id`（已验证）。**`POST /api/v1/tasks/{id}` 能否直接改 `project_id` 挪任务未验证——M3 第一任务是 live 探针（风险门），不支持则本设计 §5.5 回炉**
- `done = false` 只镜像未完成任务（M1 决策沿用）；视图里拖不到已完成任务
- 时区约定不变：due_date 上海零点；新增的 project_id 是纯整数 id，无时区问题
- 同库不同表不变：outbox / editlog / mirror 表同 SQLite、Mirror 独立连接
- 录入主链路（quick_add → outbox → flush）是产品命脉，改动必须带兼容测试钉住旧行为
- UI 零依赖（原生 HTML/JS）；弹层沿用 duePop 模式；`ui/` 改动需重新 `cargo build` 才生效（编译期嵌入）
- 改 Rust 前先杀 vk-local 进程（os error 5）；真机验收前先退出安装版（热键互斥）

## 四、方案

**建项目的离线取舍（考虑过两个）**

| 方案 | 取舍 | 结论 |
|---|---|---|
| **A. 在线才允许建项目** | 镜像的项目表每轮全量替换，本地造节点必被冲掉；要离线建就得加第二条 op 队列＋树上挂待同步假节点＋推送时本地→服务器父子 id 映射——machinery 翻一倍，换来一个低频动作 | **选定**。离线点新建如实报错；B 列为后续档候选（若实际使用中真出现离线建项目需求再上） |
| B. 离线排队建（像任务一样记 op 联网补建） | 完整对齐离线体验，但复杂度显著；且离线时往新项目里记任务这个组合本身可以等 | 否决（暂） |

**快速录入选项目的形式**：原生 `<select>`（树形缩进标签）vs 输入＋自动补全——选原生 select：380px 小窗、键盘流、零依赖，够用。

**拖拽落点**：仅「按项目」视图（左树即拖放目标）；「按时间」视图不启用。

## 五、设计

### 5.1 数据模型变更

```sql
-- outbox 迁移（幂等，启动时执行）
ALTER TABLE outbox ADD COLUMN project_id INTEGER;   -- NULL = 默认项目（旧行兼容）
```

- `outbox.rs`：迁移用 `PRAGMA table_info` 检查列存在再 ALTER；ALTER 失败如实上抛（M2 deferred minor 先例）。`enqueue(title, project_id: Option<i64>)`；`Row` 加 `project_id: Option<i64>`
- `editlog` 复用，不改表：`field='project_id'`，`new_value` 为 JSON number

### 5.2 API 新增（api.rs）

- `create_project(title, parent_project_id: Option<i64>) -> ProjectRow`：`PUT /api/v1/projects`，body `{title, parent_project_id}`（顶级=0，实测顶级项目 parent 是 0 非 null）；2xx 族判定；解析响应 id/title/parent_project_id
- `update_task` 推送载荷从全三字段扩为**全四字段**：`title` / `due_date` / `done` / `project_id`（op 覆盖否则镜像行打底）。**裁定（builder check Q4）**：无论探针结果如何，载荷恒带 `project_id`（镜像行打底）——端点有按字段异化的省略语义先例（省略 `due_date`＝显式清空），「仅在有 op 时携带」的备选在省略＝清空/报错的实测下会误伤普通编辑，不采用；探针仍实测「省略是否=不变」留档但不再决定载荷策略

### 5.3 新建项目（view 窗 + IPC）

- 「按项目」视图树顶加「＋ 新建项目」按钮 → 弹层（duePop 模式）：名称 input＋父项目 select（默认当前选中项目；可选「顶级」）
- IPC `create_project(title, parent_id: Option<i64>)`：命令层校验（标题非空；parent_id 必须存在于镜像，0=顶级，**且必须为正数 id——排除虚拟项目**）→ `api.create_project` → 成功后**不等下一轮全量**：`mirror.rs` 新增轻量 `refresh_projects_only`（`GET /api/v1/projects` → `replace_projects`）→ emit `mirror-updated`，树立即出现新节点
- **裁定（builder check Q3）**：增量路径不拉项目（`m1_sync_inner` 增量只 upsert_tasks），普通 `trigger_mirror` 后新项目要等下次全量（≤10 分钟）才出现在树里——所以建项目成功路径必须带 projects-only 刷新，不整轮全量（不拉全部任务）
- 不做同名兄弟校验：服务器允许同名，QQ 秘书重复项目树事故的根因是秘书解析 bug（只判 null），不是重名
- **裁定（builder check Q5）**：虚拟项目（id=-2 My Open Tasks，镜像里真实存在）必须从新入口过滤——`capture_projects()` 列表、建项目父级校验都只收**正数 id**；view 树渲染顺带同样过滤（现状它会以空根节点混在树上，一并清掉）
- 快录下拉与建项目弹层共用一个轻 IPC `capture_projects()`（从镜像读 id/title/parentId 列表、过滤非正数 id，JS 按树缩进渲染），不复用重量级的 `view_data`

### 5.4 快速录入选目标（quick-add 窗 + outbox/flush）

- `quick-add.html`：标题输入下方加 `<select>`；`quick-add.js` 提交时 `invoke("quick_add", { title, projectId })`（默认项=不带 projectId）
- `quick_add` 命令加 `project_id: Option<i64>`：在线直投 `capture_direct(pid)`；离线 `enqueue(title, Some(pid))`
- `flush_once` 改 per-row 投递：queue() 带出 project_id，行值为 NULL 时用 default_pid（即现行为）；其余失败语义不变（首失败停轮、退避）
- `view_data` 的 pending 行带出目标项目名，显示「⏳ 待同步 → 项目名」（join mirror_projects）
- **裁定（builder check Q1）**：离线所选项目在服务器被删 → `PUT /projects/{已删id}/tasks` 404 → **该行重定向到默认项目**（project_id 置 NULL）并 bootlog 记录、本轮继续处理后续行——不采用「失败保留重试」：flush 首失败停轮×失败行按 id 序排头，一条毒行会**永久楔死录入主链路**（后续所有录入永远投不出去、且无任何 UI 可清）；也不采用「404 丢行」：丢行=任务标题永久丢失，违反 outbox 绝不丢录入的精神。重定向语义与 M2「404→丢弃」对齐（服务端事实说了算），但保留任务本身
- **裁定（builder check Q2）**：录入窗项目下拉**每次唤出重置为默认**（`onFocusChanged` 已有重聚焦钩子，顺带重置 select）——不持久化上次选择：秒记工具的默认态必须是 Inbox/Ideas，粘住上次目标=静默错投风险（用户忘了上次选过），代价只是批量录入同一项目时多点一下（拖拽上线后可事后挪）

### 5.5 拖拽移动（project_id op，风险门在 §八）

- `parse_edit_value` 加 `"project_id"`：JSON number、非负整数，否则拒绝
- `edit_task` 命令层校验目标项目存在于 `mirror_projects`（parse 是纯函数不碰库，校验放命令层）
- `view_rows` overlay：`project_id` op 覆盖 `row.project_id`，`project_title` 按 overlay 后的 id 重查镜像项目表——聚合视图（`aggregateTasks` 按projectId 过滤）随之把任务显示到新项目下
- `is_noop_edit` 加 project_id 分支（值相等 → 推送时跳过）；前端拖放时也先比对（拖回当前项目不产生 op）
- 推送载荷四字段（§5.2）；「服务器已完成 → 编辑让位」守卫维持现状
- UI：项目视图 `.item`（非 pending 行）`draggable=true`；`.tree-label` 接 dragover/drop 并高亮；drop → `saveEdit(id, "project_id", pid)`。拖错的回滚走通用「放弃本地修改」（删除该任务全部 pending op，M2 语义不变）

### 5.6 右键菜单去除

- 三个窗口 html 各加一行：`document.addEventListener("contextmenu", e => e.preventDefault())`
- 副作用接受：输入框右键粘贴消失（Ctrl+V 不受影响）
- 决策记档：vk-local 的功能入口永远不放右键菜单（用户定死）

### 5.7 托盘图标统一

- `lib.rs` 托盘 `include_bytes!("../../assets/tray.png")` → `include_bytes!("../icons/32x32.png")`（与安装包同源的应用图标）
- `assets/tray.png` 引用清空后从仓库删除（git 历史可查）

## 六、AGENTS.md 决策表更新（M3 交付时）

- 新增「项目身份」行：后台 NAS＋自带 web 只在线；客户端=API 完全替代 web＋离线＋QQ 协同（北极星）
- 「默认项目」行改：录入目标**默认** `Inbox/Ideas`，可选其他项目（M3 起）
- 交付后补 M3 摘要行

## 七、测试与验收

- **TDD**（惯例）：Rust 单测——outbox 迁移与旧行兼容、flush per-row（NULL→默认、带值→所选项目）、`parse_edit_value` project_id 矩阵、view_rows overlay、is_noop、四字段载荷、create_project stub 路由；node 测试面不变（grouping.mjs 不动）
- **live 探针（第一任务，风险门）**：
  1. `POST /api/v1/tasks/{id}` 带 `project_id:X` → 任务是否真的挪动、响应回显 project_id？
  2. 同请求**省略** project_id → 项目不变（对照，留档；载荷策略已定恒带，不依赖此项）
  3. `PUT /api/v1/projects` `{title, parent_project_id}` → 2xx？回显形状？
  4. `PUT /api/v1/projects/{不存在的id}/tasks` → 状态码（预期 404，§5.4 重定向语义的判定依据）
  - 测试任务/项目用 `vk-local 验收-` 前缀，用后即删（惯例）
- **真机验收清单**：个人研发下建子项目→树刷新；录入窗换目标在线直投；离线选目标→outbox→联网补投到所选项目；拖拽换项目（在线秒推＋离线覆盖显示联网后推送）；拖错放弃本地修改回滚；三窗右键无菜单；托盘图标=应用图标
- 验收前照例：杀安装版、debug exe 实启、bootlog M2–M4 走完

## 八、风险与未决

- **最大风险（风险门）**：`POST /api/v1/tasks/{id}` 不接受 project_id → §5.5/§5.2 回炉（备选：查 v2.8 是否有专用 move 端点；探针半小时内有结论）。载荷策略不受探针影响（§5.2 裁定恒带四字段）
- capture_projects 数据源是镜像：从未同步过的新会话下拉只有默认项（可接受——先点一次刷新）
- 建项目离线点击要等 15s 超时才见错（接受；后续档可加在线预检）
- 毒行重定向（§5.4 Q1 裁定）只处理 404 类；非 404 失败（5xx/网络）维持失败保留重试＋首失败停轮——重定向是「服务器判定目标不存在」的事实收敛，不是失败兜底

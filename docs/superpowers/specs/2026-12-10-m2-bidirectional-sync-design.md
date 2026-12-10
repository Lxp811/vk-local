# M2 双向同步（离线编辑）设计文档

| 项 | 内容 |
|---|---|
| 日期 | 2026-12-10 |
| 状态 | 用户授权免审（2026-12-10 用户明确「全程自主推进、只做最后人工审核」；本文档所有「裁定」均为 Claude 的决策，最终人工审核时逐条核） |
| 前置 | M1 已交付（只读镜像 + 独立同步引擎）；本设计基于 Tauri 架构与 M1 代码现状 |
| 关联 | `vk-local-需求文档.md` M2 定义（「离线可编辑/完成/改期，联网双向同步，按 updated 逐字段合并」）、`docs/superpowers/specs/2026-12-10-m1-local-mirror-design.md` |

## 一、意图与为什么

M0 解决「记」，M1 解决「看」——但离线时对看到的东西无能为力：想改个到期日、完成一条任务、修正标题，只能等回家开 NAS Web 端。M2 把镜像从只读升级为**可写镜像**：离线编辑本地立即可见（覆盖显示），联网后经合并引擎推送服务器；服务器侧的变化继续拉下来。NAS 仍是唯一真相源——本地写只在「服务器还没说话」的窗口内领先，一旦服务器有更新数据，合并规则说了算。

## 二、目标 / 非目标 / 反目标

**目标**
- G1 查看窗任务条目可编辑：完成勾选、到期日修改/清除、标题内联编辑、放弃本地修改
- G2 编辑本地立即生效显示（⏳ 未同步标注），落 `editlog` 操作队列，崩溃不丢
- G3 同步引擎双向：拉取（增量/全量，沿用 M1）→ 字段级三方合并 → 推送幸存 op（`POST /api/v1/tasks/{id}`）→ 对账
- G4 冲突规则（每字段）：base==服务器现值 → 推本地；服务器现值==本地新值 → 丢弃 op；双向都改 → 时间戳后者胜（平手归本地）；被丢弃的编辑必须留日志痕迹
- G5 失败容忍：有未推送 op 的同步轮次强制全量拉取（拉取失败则本轮不推送——绝不盲推）；推送失败 op 保留重试；404（任务已删）→ 丢 op 清行；401 → op 保留、错误可见
- G6 M1 遗留 minors 顺手捡（组内排序、退出 WAL checkpoint、config 空串守护、配置写盘失败报错、托盘 tooltip 热键提示等，见 §七）

**非目标**（本阶段不做）
- 任务删除（服务器与本地都不做）
- 项目移动 / 新建项目 / 描述 / 标签 / 子任务等其它字段
- 已完成任务的镜像与浏览（沿用 M1 决策：推送完成后任务从视图消失，历史去 NAS Web 看）
- 多设备 / 多人协调；编辑历史 UI / 冲突日志 UI

**反目标**（出现即失败）
- 本地状态变第二真相源：推送前必须先拉取新服务器态；镜像表内容永远以最近一次拉取/推送响应为准
- 同步引擎任何失败波及录入 / 补投主链路（M1 反目标延续）
- 静默丢编辑：冲突丢弃、404 丢弃都必须落 bootlog

## 三、约束

- Vikunja v2.8 API：更新任务 `POST /api/v1/tasks/{id}`（已验证事实）；部分字段更新与 `due_date: null` 清除语义已 live 锤实（见 §八 探针补充事实）
- `done = false` 只镜像未完成任务（M1 决策沿用）；本地的「完成」是一条待推 op，不是本地镜像的 done 列
- 时区：到期日编辑值按上海零点约定存 `<YYYY-MM-DD> T00:00:00+08:00`（与服务器数据同形）
- 同库不同表：`editlog` 与 outbox / mirror 表同 SQLite；Mirror 独立连接模式不变
- 同步引擎独立于补投循环、失败完全解耦（M1 架构不变）
- 单用户单机：时钟以 NTP 为准，接受秒级偏差；比较精度 unix 秒

## 四、方案（考虑过三个）

| 方案 | 取舍 | 结论 |
|---|---|---|
| **a) 字段级 oplog（editlog 表）+ 三方合并** | 编辑即 op 行；镜像表保持纯服务器态；合并逻辑是纯函数、可穷举测试；重试=不删 op | **选定** |
| b) 直写镜像表 + 脏标记/影子列 | 单表显示简单，但拉取 upsert 与本地编辑在同表交织、base 值还是要影子列存——等于方案 a 加浑浊的职责混合 | 放弃 |
| c) 无 oplog、同步时对账差异 | 「期望状态」离线必须持久化在某处，那本身就是 oplog；方案不成立 | 否决 |

## 五、设计

### 5.1 数据模型（同库新表）

```sql
CREATE TABLE IF NOT EXISTS editlog (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  task_id INTEGER NOT NULL,      -- Vikunja 任务 id（镜像行存在才有 op）
  field TEXT NOT NULL,           -- 'title' | 'due_date' | 'done'
  old_value TEXT,                -- base：编辑时镜像里的值（NULL=原值即 NULL；rebase 可前移）
  new_value TEXT NOT NULL,       -- JSON 编码（字符串/布尔/null——null 与空串不混淆）
  created_at TEXT NOT NULL,      -- 本地 RFC3339（UTC）
  error TEXT                     -- 最近一次推送失败原因（成功后行被删除，无 sent 态）
);
CREATE INDEX IF NOT EXISTS idx_editlog_task ON editlog(task_id, field);
```

（builder check 裁定：推送成功即删行，「pending/sent 状态列」永远只有 pending 一种取值——状态列整个去掉，行存在即 pending。）

mirror_tasks / mirror_projects / mirror_meta 不动。`view_data` 的合并显示由 Rust 侧 join editlog 得出（JS 只渲染）。

### 5.2 合并引擎（纯函数，重点测试面）

对每个有 pending op 的 (task_id, field)：

- **collapse**：同字段多条 pending op 折叠为一组——`base` = 最老 op 的 old_value，`new` = 最新 op 的 new_value，`ts` = 最新 op 的 created_at
- **merge**（S = 本轮拉取到的服务器现值，无此行则跳过 merge 直接进推送裁决）：
  1. `S == base` → 保留 op（远端没动 → 推本地新值）
  2. `S == new` → 丢弃 op（远端已收敛到同值；不推）
  3. 其余（双向都改）→ `cmp(本地 ts, 服务器 updated)`：本地 ≥ 服务器 → 保留（推）；本地 < 服务器 → **丢弃**（服务器胜），bootlog 记录字段/旧值/新值/服务器值
  - 时间平手归本地（用户意图优先）；双方转 unix 秒比较
  - **due_date 归一化**：比较前双方过 `norm_due()`——`null` 与零日期占位 `0001-01-01*` 同归「无日期」哨兵（builder check 指出：两种表示在历史镜像行里都可能出现，直接字符串比较会假性冲突）
- merge 输入输出都是值类型，全矩阵单测钉死（含 base/new/S 相等的退化情形）

### 5.2a 轮内并发编辑（builder check Q1 的真 bug 裁定）

快照窗口内的两个坑，推送路径各加一步：

- **rebase（防自家推送误杀新编辑）**：某 task 推送成功后，该 task/同字段上所有**未入本轮快照**的 pending op，其 `old_value`（base）前移为刚推送的值。否则下一轮 merge 会把自家推送造成的服务器 `updated` bump 当成「远端也改了」，按时间戳把用户轮内新编辑丢弃。rebase 后下一轮 `S == base` → 正常推送用户最新值。
- **推送前重读（防并发 discard 空推）**：POST 前按快照 op id 重读该 task 的 pending op，快照里已被 `discard_edits` 删掉的字段不进载荷；全部被删则跳过该 task 的 POST。
- 配套测试：①推送成功＋轮内新 op → 下一轮推的是新值（不是被丢弃）；②推送前重读时 op 已被删 → 该字段不进载荷。

### 5.3 同步轮次（`sync_once` 扩展）

```
有 pending op？
├─ 是 → 强制全量拉取（D3：增量水位会漏较老远端改动，盲推=覆盖没见过的状态）
│   1. 全量拉 tasks+projects → upsert（服务器态保鲜）
│   2. 取本轮 op 快照（含 op id）→ merge（5.2）→ 幸存 op 按 task 分组
│   3. 逐 task：POST 前重读该 task pending op（并发 discard 生效，5.2a）→
│      POST 部分字段载荷 → 成功：删快照中已推 op + rebase 未入快照的同字段 op（5.2a）
│      + 用响应体更新镜像行
│   4. reconcile keep = 本轮全量 id ∪ {仍有 pending op 的行}（D6）
│   └─ 失败分叉：拉取失败→本轮到此为止不推送；推送 404→丢 op+删行+bootlog；
│      401/403/传输→op 保留、last_sync_error 可见；其余 4xx/5xx→op 保留下轮重试
└─ 否 → M1 原路径不变（增量优先、退化全量）
```

- **为什么强制全量**：增量 `updated > 水位` 拉不到比水位老的远端改动；若在旧镜像行上做 merge，`S==base` 误判为「远端没动」→ 盲推覆盖。单用户数据量全量就几页，代价可忽略。
- **推送顺序**：按 task 最老 op 时间排序；每 task 一次请求合并其全部幸存字段
- **成功后镜像行更新**用推送响应体（含服务器新 `updated`）——下轮增量重拉同任务是幂等 upsert，无害
- **轮次契约（builder check Q2 裁定）**：
  - `SyncOutcome` 增加 `pushed: usize`、`push_failed: Option<String>`
  - 拉取失败 = `Err`（写 last_sync_error、不发 `mirror-updated`，视图维持 stale 提示）
  - 拉取/合并成功但推送失败 = `Ok(push_failed=Some)`：照发 `mirror-updated`——视图同轮刷新出「服务器胜」的合并值＋错误文本（V2/V8 同轮成立的条件）
  - 全成 = `Ok(push_failed=None)`，清 last_sync_error
- 编辑与同步并发：merge 只看本轮开始时的 op 快照，轮内新 op 经 rebase 机制（5.2a）下轮正确处理；无锁扩展（沿用 Mutex 连接模式）

### 5.4 API 扩展（`api.rs`）

- `update_task(&self, id: i64, payload: &serde_json::Value) -> Result<TaskRow, ApiError>`：`POST /api/v1/tasks/{id}`，2xx 判定、响应体解析回 TaskRow（沿用 friendly_error / Transport stub 模式）
- 新 trait `TaskUpdater`（镜像 `TaskCreator` 模式）供 sync 引擎 stub 测试

### 5.5 编辑录入（`mirror.rs` + `lib.rs` 命令）

- `enqueue_edit(task_id, field, old, new_json)`：镜像行存在才接受；old 取镜像现值（即 base）
- IPC：
  - `edit_task(taskId, field, value)`：field ∈ title/due_date/done；value 按字段校验类型（title 空白拒绝、due_date 合法 `YYYY-MM-DD` 或 null、done 布尔）；→ 入队后**立即触发同步**（builder check Q4：在线秒级到达 NAS；离线空转无副作用；不做防抖——单用户保存节奏、轮次串行天然合并）
  - `discard_edits(taskId)`：删该任务全部 pending op → 显示回落到服务器镜像值；同样触发同步（刷新合并显示）
  - `view_data`：tasks 行新增 `edited`（有 pending op）、`donePending`（pending done=true）、字段值已按 collapse 叠加；**顶层新增 `lastSyncError: Option<String>`**（builder check Q2：视图显示具体错误文本，如 401 约定文案）
- due_date 编辑值换算：UI `<input type="date">` 的 `YYYY-MM-DD` → `T00:00:00+08:00` 上海零点；清空 → null（服务器清除语义已锤实）

### 5.6 查看窗 UI（`ui/view.html/js`）

- 条目控件（**两个视图共用同一任务条目渲染函数**——builder check Q3：项目视图同样可编辑，只写一套事件逻辑）：完成 checkbox（done op）、标题点击内联输入（Enter 存 / Esc 取消 / 失焦取消）、到期日 chip 点击弹出日期输入＋清除按钮
- pending 编辑行：⏳＋「未同步」淡色；「放弃本地修改」入口（仅 pending 行）
- 时间视图新增组「已完成（待同步）」（置于待同步组之后）：done=true pending 的行，勾选态灰显
- 项目视图：donePending 行灰显勾选、照常聚合；编辑控件与时间视图相同
- 顶栏 syncinfo：正常/更新时间之外，`lastSyncError` 非空时显示错误文本（stale 样式，如「推送失败：Vikunja 认证失败：…」）
- 交互纪律：所有编辑本地即时反馈（不等网络）；同步完成 `mirror-updated` 后自然刷新

### 5.7 交给实现者的

- Rust 折叠/合并函数的命名与模块切分（合并在 mirror.rs 内新增 section）
- UI 视觉细节（弹层定位、焦点管理）
- due_date 清除后的镜像行表示：推送响应回零日期占位字符串，按服务器原样存（与 M1 一致，显示层零日期处理已有）

## 六、验收（V 系列，live 实测：测试任务 `vk-local 验收-` 前缀，用后即删）

| # | 验收 |
|---|---|
| V1 | 断网（坏 baseUrl）编辑标题/改期/完成 → 视图即时显示新值＋⏳；恢复联网自动推送；NAS Web 可见新值 |
| V2 | 冲突-服务器胜：本地 op 之后服务器再改同字段 → 推送轮丢弃本地 op、显示服务器值、bootlog 有丢弃记录 |
| V3 | 冲突-本地胜：本地编辑晚于服务器改动 → 本地值推送成功覆盖服务器 |
| V4 | 无冲突双字段：离线改 title、服务器改 due_date → 合并后两边都生效（逐字段不互相覆盖） |
| V5 | 清除到期日：null 语义 live 验证；回退方案生效即算过 |
| V6 | 完成：pending 窗口可反悔（取消勾选→op 折叠）；推送后任务从视图消失、服务器 done=true |
| V7 | 404：op 指向已被服务器删除的任务 → op 丢弃、镜像行清理、无无限重试 |
| V8 | 401：op 保留不丢、**具体错误文本**在视图 syncinfo 可见；换 token 后自动推出去 |
| V9 | 回归：录入/补投/六组/项目树全部照旧；全套 cargo + node 测试绿 |
| V10 | 编辑交互：两步内改期（时间视图＋项目视图都可编辑）；Esc 无半截状态；离线打开视图可编辑 |
| V11 | minors：组内 due 排序生效；退出 WAL checkpoint 收缩 -wal 文件；config 空串守护；tooltip 热键提示 |
| V12 | 轮内并发编辑：推送在途再编辑同字段 → 下一轮推的是用户新值（rebase 生效，不被自家推送误杀）；推送前重读时 op 已被 discard → 不推该字段 |

## 七、M1 遗留 minors 捡拾清单（独立小提交，逐项可弃）

1. 时间组内任务按 due 排序（grouping.mjs ＋ node 测试）✅ 计划内
2. 退出 checkpoint WAL（quit 路径显式 `PRAGMA wal_checkpoint(TRUNCATE)`）✅
3. config 空串/null 守护（base_url/default_project_title 空串→默认值；token 空串→None）✅
4. 配置写盘失败如实报错（config::save 返回 Result；save_config 透传）✅
5. 托盘 tooltip 增加热键占用提示（rebuild_tray 顺带）✅
6. view.html `/view.js` 资源引用风格统一 ✅
7. ui/index.html 占位文字换成一句说明（托盘应用无主窗口）✅
8. 失败 streak 双计：先核实是否真实存在，实锤才修 ⏳
9. 补投 sent 返回丢本地 id：flush 结果补本地 id（日志用）⏳
10. 直投失败路径组件级测试：提取可测核心 ⏳

## 八、风险与回退

| 风险 | 回退 |
|---|---|
| ~~POST 部分字段不生效~~ | **已锤实（2026-12-10 live 探针）**：只发 `{title}` / `{due_date}` / `{done}` 各自独立生效，双字段单请求亦生效；无需回退 |
| ~~due_date 清除 null 不生效~~ | **已锤实（同上）**：`due_date: null` 清除生效，服务器回显零日期占位 `0001-01-01T00:00:00Z`（与 M1 存储表示一致） |
| POST 响应体形状与预期不符 | 只信响应体里的 id/updated，其余字段下轮拉取修正 |
| 本地时钟偏差导致误判胜负 | 单机 NTP 环境接受；平手归本地的规则兜底用户意图 |

**Live 探针补充事实（2026-12-10，v2.8.0 实测）**
- 无到期日任务的 `due_date` 是字符串 `0001-01-01T00:00:00Z`（非 null）——merge 的 base/S 比较两侧同表示，无特殊分支
- 列表/更新响应的 `updated` 秒级精度（`2026-12-10T07:08:34Z`）；merge 按 unix 秒比较，平手归本地
- `POST /api/v1/tasks/{不存在id}` → 404（op 丢弃路径判定成立）；`DELETE /api/v1/tasks/{id}` → 200

## 九、开发流程约定

- TDD：合并引擎全矩阵先测后写；sync_once 新路径用 stub Transport＋TaskUpdater 双桩；grouping 排序 node 测试
- 每个可独立验收单元一提交（minors 拾取单独提交，不与同步引擎混）
- 完成后全套 cargo test ＋ node test/*.test.mjs ＋ live V 系列验收

# M1 本地镜像（离线查看）设计文档

| 项 | 内容 |
|---|---|
| 日期 | 2026-12-10 |
| 状态 | 待用户批准 |
| 前置 | M0 已交付并迁 Tauri（ADR-0001 Accepted）；本设计基于 Tauri 架构 |
| 关联 | `vk-local-需求文档.md` M1 定义、`docs/superpowers/specs/2026-12-04-vk-local-m0-design.md` |

## 一、意图与为什么

M0 解决了「记」：任何网络下 `Alt+Shift+V` 秒记。但只能记不能看——出差、通勤、服务器抖动时想翻任务清单（现在该干嘛、某个项目有什么）无门。M1 把任务**只读镜像**到本地 SQLite，离线可浏览；NAS 仍是唯一写者，镜像永不回写。

## 二、目标 / 非目标 / 反目标

**目标**
- G1 托盘菜单新增「查看任务…」，打开查看窗（新窗口，约 720×560，可调大小）
- G2 默认视图：到期日分组清单——**待同步 / 逾期 / 今天 / 明天 / 以后 / 无日期 六组**（语义复用 `src/collect.js` 的 dayKey/groupTasks：Asia/Shanghai 日历日、零日期 `0001-01-01` 视为无日期）；「待同步」组 = outbox 里未投出的任务置顶（⏳ 标注），离线刚记的任务立即可见（用户 2026-12-10 确认，覆盖 builder 默认的「不显示」方案）
- G3 顶栏切换「按时间 / 按项目」：按项目视图 = 左侧项目树（顶级分区做根、子项目嵌套、空项目灰显带 0 计数）＋右侧任务列表；**点父项目 = 聚合它和全部子项目的任务**（用户 2026-12-10 确认）
- G4 新鲜度可见：顶栏「镜像更新于 HH:mm」＋手动刷新按钮；离线时明示本地镜像时间
- G5 镜像自动保鲜：启动时、录入成功（直投 sent）后、调度器 60s 轮询中顺带增量同步、手动刷新
- G6 只读：界面无任何编辑入口；镜像表永不产生回写服务器的请求

**非目标**（本阶段不做）
- 离线编辑 / 完成 / 改期（→ M2 双向同步）
- 看板视图（→ 有真实需要再立项）
- 搜索（`s=` 与 `filter=` 不能同请求，做搜索要独立通道，值不了当）
- 任务详情页：条目级信息 = 标题 + 到期日 + 项目名，不做点开详情

**反目标**（出现即失败）
- 镜像变成第二真相源：任何写路径指向服务器表
- 镜像同步失败影响录入/补投主链路（必须完全解耦）
- 查看动作链路超过两步（托盘 → 看）

## 三、约束

- Vikunja v2.8 API：`GET /api/v1/tasks` 分页 `per_page=50`、`filter`（如 `done = false`）、`s=` 与 `filter=` 不能同请求；项目列表 `GET /api/v1/projects`
- `done = false` 只镜像未完成任务（决策：已完成任务不镜像——清单语义、数据量可控、避免无限增长；要看历史去 NAS Web 端）
- 时区：到期日显示必须走日历日换算（UTC 截断会偏一天，实战踩过）
- 数据落同一 SQLite（`%APPDATA%\com.vk.local`），镜像表与 outbox 表同库不同表
- 架构边界：Rust 负责拉取与入库（mirror.rs），JS 展示层负责分组与渲染（view.js 内移植 collect.js 分组语义；collect.js 本体不动，remind 链共用）

## 四、方案（考虑过三个）

| 方案 | 取舍 | 结论 |
|---|---|---|
| a) 到期日分组清单为默认 + b) 按项目切换 | 一屏答「现在该干嘛」；同份镜像两种分组，增量成本小 | **选定**（用户 2026-12-10 确认「按推荐」） |
| 纯按项目树浏览 | 翻清单要先知道去哪个项目看，多一步 | 放弃（保留为切换视图） |
| 看板（项目做列） | 列数随项目数走，窄屏挤；M1 无编辑拖拽意义 | 推迟到 M2 后 |

## 五、设计

### 5.1 数据模型（同一 SQLite，新表）

```sql
CREATE TABLE IF NOT EXISTS mirror_tasks (
  id INTEGER PRIMARY KEY,            -- Vikunja 任务 id
  project_id INTEGER NOT NULL,
  title TEXT NOT NULL,
  due_date TEXT,                     -- 原样存 API 值（含零日期占位），显示层解释
  updated TEXT NOT NULL,             -- Vikunja updated 时间戳
  fetched_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS mirror_projects (
  id INTEGER PRIMARY KEY,
  title TEXT NOT NULL,
  parent_project_id INTEGER          -- NULL = 顶级（builder 检查补：层级必须镜像）
);
CREATE TABLE IF NOT EXISTS mirror_meta (
  key TEXT PRIMARY KEY,              -- 'last_full_sync' | 'last_inc_sync'
  value TEXT NOT NULL
);
```

### 5.2 同步引擎（Rust，`mirror.rs`）

- **增量**：`filter=done = false && updated > {last_inc_sync}` 分页拉取 → UPSERT。updated 过滤语法实现期实测（v2.8 filter 日期比较格式），**退化路径 = 全量拉取**（语法不认就走全量，正确性不受影响）
- **全量对账**：`filter=done = false` 全量分页 → 与本地镜像 diff（幂等覆盖 + 删除本地多出的行，覆盖「任务被完成/删除后增量拉不到」的缺口）。触发：首启（无镜像时）、每 10 分钟一次兜底
- 项目清单：`GET /api/v1/projects` 全量覆盖 `mirror_projects`（每轮同步顺带）
- 同步引擎独立于补投循环（builder 裁定：补投退避会把 tick 拉长到 10 分钟）：独立 60s 定时任务 ＋ 触发通道（启动、录入 sent 后、save_config 成功、手动刷新）；触发只唤醒，不重置退避
- **失败完全解耦**：mirror 同步任何错误只更新自身状态（供界面显示「同步失败于 xx:xx」），不影响 outbox 补投、不影响录入返回
- 记录 `last_sync_ok` + 时间戳（mirror_meta），界面读取

### 5.3 API 扩展（`api.rs`）

- `list_tasks(filter: &str) -> Result<Vec<serde_json::Value>, ApiError>`：分页循环拉全
- `list_projects() -> Result<Vec<(i64, String, Option<i64>)>, ApiError>`（id / title / parent_project_id）
- 沿用 Transport trait（测试注入 stub），测试平移分页聚合与 filter 拼接

### 5.4 查看窗（`ui/view.html/js`）

- 新静态窗口 `label: "view"`（720×560，可 resize，有关闭拦截——复用 M0 的 C2 修复模式）
- 托盘菜单第三项「查看任务…」→ show + focus
- `invoke("view_data")` 返回 `{tasks:[...], pending:[{id,title,createdAt,queue}], projects:[{id,title,parentId}], lastSyncOk, lastSyncAt}`——`pending` = outbox 未投出任务（待同步组数据源）；`projects` 供按项目树渲染（含 parentId）
- 顶栏：视图切换（按时间/按项目）＋「更新于 HH:mm」＋刷新按钮（`invoke("refresh_mirror")` 触发同步，完成后 `mirror-updated` 事件推新数据）
- Rust 侧同步完成 → emit `mirror-updated` → view 窗口监听刷新（`core:event:default` 权限已有）
- 条目显示：标题（主）＋ 到期日（辅，如「12-15」/「今天」组内不重复标）＋ 项目名（辅）；待同步组条目带 ⏳
- **过渡语义**：任务 flush sent 后，下一轮 mirror 同步把它带进镜像；从「待同步」组消失、按其到期日落入时间分组——不得双显示、不得出现「既不在待同步也不在镜像」的缝隙（必测点）

### 5.5 验收（V 系列）

| # | 验收 |
|---|---|
| V1 | 托盘「查看任务…」两步内打开查看窗 |
| V2 | 默认按时间五组；零日期任务落「无日期」组、绝不出现在逾期组 |
| V3 | 切换「按项目」：顶级项目 → 任务，项目名正确 |
| V4 | 顶栏可见镜像更新时间；刷新按钮可点、有反馈 |
| V5 | 断网打开查看窗：本地镜像照常显示（离线可用） |
| V6 | 镜像同步失败：录入与补投完全不受影响（托盘待同步数照常） |
| V7 | 全窗无编辑入口；镜像表无任何写向服务器的路径 |
| V8 | 待同步组过渡：断网记录→出现在待同步组（⏳）；联网补投+同步后→从待同步消失、落入正确时间组；全程无双显示无缝隙 |
| V9 | 按项目视图：`个人研发` 节点显示聚合任务（含子项目 `vk-local` 的）；空项目灰显带 0 计数 |

### 5.6 交给实现者的

- 增量过滤语法实测与退化路径开关；镜像表索引；窗口视觉细节；`mirror-updated` 事件去抖；分组边界（今天/明天跨零点瞬间的时区行为沿用 collect.js 语义）

## 六、开发流程约定

- TDD：mirror.rs / api.rs 扩展先测后写；分页聚合、UPSERT 幂等、对账删除、分组语义（view.js 移植版跑 node 测试）为必测点
- 每个可独立验收单元一提交；完成后跑全套（cargo + node）

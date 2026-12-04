# vk-local — 项目记忆与工作约定

> 本文件是项目的「对话记忆」：背景、已定决策、环境事实、踩坑与约定。
> 新会话/新协作者先读这里，再读 `docs/superpowers/specs/` 下的设计文档。

## 项目是什么

**支持本地模式的 Vikunja 客户端**（Windows 优先）。解决：公司与家之间 Tailscale 走德国中继
（实测 340ms+、直连未建立），公司里连家里的 NAS Vikunja 很难用——但「记任务」必须不受网络影响。

- **M0（当前阶段）**：托盘＋全局快捷键（默认 `Alt+Shift+V`）秒记 → 在线直投 NAS，断网进本地
  SQLite 收件箱（outbox），60s 轮询自动补投。设计文档：`docs/superpowers/specs/2026-12-04-vk-local-m0-design.md`
- **M1（后续）**：本地只读镜像，离线能看
- **M2（远期）**：双向同步，完整 local-first（同步引擎按 `updated` 逐字段合并）

## 已定决策（不要重新讨论）

| 决策 | 内容 |
|---|---|
| 技术栈 | Electron + better-sqlite3（JS/Node 生态） |
| M0 范围 | 只做「记」：托盘/快捷键/录入窗/outbox 补投；不做离线查看（M1）、不做离线编辑（M2） |
| 真相源 | **NAS Vikunja 是唯一权威**，本地 outbox 只是待发队列，绝不变成第二真相源 |
| 默认项目 | 录入目标固定 `Inbox/Ideas`（与 pm CLI、QQ 秘书同一约定） |
| 重复投递 | M0 接受极端情况重投一条（服务器入库但响应丢失），不去重 |
| 快捷键 | 固定 `Alt+Shift+V`（M0 不做自定义） |
| **禁止事项** | **禁止用 Syncthing 同步任何 SQLite 文件**：运行中库文件同步 = 损坏/冲突副本/数据分裂（三次论证过，见设计文档与对话记录）。本地↔服务器只走 REST API |
| 打包 | M0 用 `pnpm start` 日常跑；稳定后 electron-builder |

## 环境事实

| 项 | 值 |
|---|---|
| 服务器 | `http://100.82.46.2:3456`（家里 NEC8 NAS，fnOS/Debian 12，Docker 28.5.2） |
| 网络 | 依赖 Tailscale（公司→家当前 relay nue ~340ms；直连未建立）；**离线是常态输入** |
| Vikunja 版本 | v2.8.0，镜像固定 `vikunja/vikunja:v2.8.0`，端口只绑 Tailscale IP |
| CORS | 已实测放行桌面应用来源 `http://127.0.0.1:45735`（v2.8 默认即含） |
| API 令牌 | 30 天有效，在 Vikunja 设置→API 令牌 创建；配置存 `%APPDATA%/vk-local/config.json`，**不入 git** |
| 账号 | 用户 2026-12-03 注册的唯一账号 |

## 已验证的 Vikunja API 事实（v2.8.0，勿凭记忆）

- 建项目 `PUT /api/v1/projects`（**可带 parent_project_id**，vk-local=id 5、个人研发=id 2）；建任务 `PUT /api/v1/projects/{id}/tasks`；**更新任务 `POST /api/v1/tasks/{id}`**
- 列任务 `GET /api/v1/tasks`（v2.8 没有 `/tasks/all`），参数 `filter`（如 `done = false`）、`s`（搜索）、`page`/`per_page=50`
- `s=` 与 `filter=` 官方明确不能同请求组合
- due 日期约定存 `<YYYY-MM-DD> T00:00:00+08:00`（上海零点）；**显示**要用日历日换算（UTC 截断会偏一天，踩过）
- 401 的约定文案：`Vikunja 认证失败：检查 VIKUNJA_API_TOKEN`
- CORS 响应头已含桌面来源；`Inbox/Ideas` 是标题含斜杠的单一项目（解析时全路径精确匹配优先）
- **pwsh 5.1 调 curl.exe 传 JSON 会吞内嵌双引号**（服务器收到 `{title:x}` 这种非法 JSON，报 Invalid model 2004）——body 里的引号必须写成 `\"`（如 `-d '{\"title\":\"x\"}'`），或者干脆用 Node fetch 发请求

## 可复用代码

- 参考实现（同作者、已 TDD、真机验证）：`E:\001_program_code\258_Ai_work\004_AI_Work\vikunja-pm\secretary\pm\src\api.mjs`
  ——REST 客户端/错误文案/日期换算直接精简移植
- QQ 秘书（NAS 上）可查本项目的任务：私聊「好好工作」→「vk-local 做到哪了 / 我 vk-local 记过什么」

## 工作方式约定

- TDD：先写失败测试再实现；测试直接 `node <testfile>` 跑（本机 `node --test` 的 runner 模式会被沙箱/权限拦）
- 提交纪律：每个可独立验收的单元一提交，信息用 `feat:/fix:/docs:/chore:` 前缀
- 本仓库路径含空格，脚本引用路径一律加引号
- 进展随手同步：关键节点让 QQ 秘书记一条（项目 `个人研发/vk-local`）

# vk-local M0（离线收件箱）设计文档

日期：2026-12-04
状态：待批准
规模：小项目（M0 一档，天级）；M1/M2 为后续阶梯，不在本档

## 意图与为什么

公司与家之间 Tailscale 走德国中继（实测 340ms+，直连未建立），公司里连 NAS 上的 Vikunja 很难用。
但「记任务」不该受网络影响——做一个**支持本地模式的 Vikunja 客户端**：本地有 SQLite 收件箱，
断网时照记不误，联网自动补投 NAS。这是该客户端的第一档（M0），M1（只读镜像）M2（双向同步）为后续阶梯。

顺带：这本身就是「用 Vikunja 管理个人开发」的第一个项目——设计、计划、任务全部进 `个人研发/vk-local`，QQ 秘书随时记进展。

## 目标

- Windows 托盘应用：系统托盘图标＋全局快捷键（默认 `Alt+Shift+V`）呼出快速录入窗
- 录入窗回车即建任务，目标项目固定 `Inbox/Ideas`（与 pm/秘书同约定）
- 在线：立即经 REST API 建任务（`PUT /api/v1/projects/{id}/tasks`）
- 断网/超时：任务进本地 SQLite outbox（title、created_at、status）；启动时＋每 60s（有积压时）自动按序补投；成功标记 `sent`
- 托盘菜单：待同步条数、打开录入窗、设置、退出
- 首次运行/托盘菜单「设置」：填服务器地址（默认 `http://100.82.46.2:3456`）＋ API 令牌（令牌 30 天轮换，设置窗可随时换）

## 非目标（M0 明确不做）

- 离线查看任何已有任务（M1）、离线编辑/完成/改期（M2）
- 本地库与服务器库的文件级同步（正路是 API 同步引擎，M2 的事）
- 重复投递的去重保证：极端情况（服务器已入库但响应丢失）可能重投一条——M0 接受并在文档注明
- 快捷键自定义、多项目选择（后续档）
- 打包安装器（M0 用 `pnpm start` 日常跑，稳定后 electron-builder）

## 反目标

- 静默丢任务：补投失败必须有托盘可见的积压计数，日志留痕
- 把 outbox 变成第二真相源：NAS Vikunja 永远是唯一权威，本地只是待发队列

## 约束

- 技术栈：Electron＋better-sqlite3（用户已验证的 JS/Node 生态）
- 凭据：令牌存本地配置（`%APPDATA%/vk-local/`），不入任何 git
- 已验证的 API 事实直接复用：建任务 `PUT /api/v1/projects/{id}/tasks`、due 存 `+08:00` ISO、401 文案、CORS 已放行桌面来源
- 公司网络：API 不可达是**常态输入**，不是异常（整条 outbox 链路就是为此设计）

## 方案对比（已选定）

| 方案 | 结论 |
|---|---|
| A：M0 离线收件箱起步（Electron） | **选定**——先吃到结果，同步引擎后啃 |
| B：直接 M2 双向 local-first | 同步引擎数周起，风险最高，推后 |
| 本地 server＋Syncthing 同步 SQLite | **否决**：运行中库文件同步会损坏/冲突副本，数据分裂 |

## 设计（已定的部分）

- 三个模块：`main`（托盘/快捷键/窗口/补投循环）、`renderer`（录入窗 UI）、`outbox`（SQLite 队列＋状态机）
- outbox 表：`outbox(id, title, created_at, status[pending|sent|failed], sent_at, error)`；补投按 id 升序
- 补投循环：add 时触发一次；每 60s 检查有 pending 才发；连续失败退避（60s→120s→…封顶 10min）
- API 客户端从 `vikunja-pm/src/api.mjs` 精简移植（同一套端点与 401 文案，不改语义）
- 配置存 `%APPDATA%/vk-local/config.json`（url、token、default_project_id 启动时解析一次）

## 留给构建者

- Electron 窗口细节（尺寸/置顶/失焦自动隐藏）
- 全局快捷键注册失败的降级提示
- better-sqlite3 的 electron-rebuild 具体版本匹配
- 补投的并发与幂等细节（M0 单线程顺序投递即可）

## 规模

小项目：设计、计划、任务进 `个人研发/vk-local`；实现预计天级。项目名 `vk-local`（可改名，批准时说）。

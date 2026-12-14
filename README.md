# vk-local

支持本地模式的 Vikunja 客户端（Windows 优先）。
Tauri v2 + rusqlite + 原生 HTML/JS，安装包约 3 MB，专用内存约 37 MB，冷启动 ≤ 1.1s。

## ⭐ 2026-12-14 起：日常使用推荐 [Vicu](https://github.com/rendyhd/Vicu)

> **推荐标注**：经过一轮真机对照试用（记录见 [docs/vicu-trial-checklist.md](docs/vicu-trial-checklist.md)），
> 日常任务管理建议直接使用开源的 **[Vicu](https://github.com/rendyhd/Vicu)**（MIT 协议，Windows/macOS/Linux/Android/iOS）：
> 托盘＋全局热键快记、离线队列补投、字段级防覆盖同步、自然语言解析、提醒/循环任务/子任务、移动端，
> 成熟度和打磨程度都远超本项目。
>
> 两者的数据层完全兼容——都直接对接 Vikunja 服务器 REST API，可与 QQ 机器人等自动化生态并存。
>
> **vk-local 的价值**转为：Tauri v2 轻量化的工程实践（37 MB 内存 / 3 MB 安装包 vs Electron 一个量级的差距）、
> 离线优先架构参考（outbox 补投队列、editlog 三方合并、毒行重定向）、以及全中文界面。
> 项目不再按客户端产品线演进，仓库保留作实验田与参考实现。

## 项目是什么

**解决一个具体痛点**：公司与家之间靠 Tailscale 组网（中继 ~340ms、直连未建立），公司里连家里 NAS 上的
Vikunja 很难用——但「记任务」必须不受网络影响。

- **M0 秒记**：托盘＋全局快捷键（`Alt+Shift+V`）秒记 → 在线直投 NAS，断网进本地 SQLite 收件箱（outbox），60s 轮询自动补投
- **M1 离线镜像**：本地只读镜像，离线浏览任务（按时间六组 / 按项目树聚合），独立同步任务（增量优先、失败退化全量）
- **M2 双向同步**：离线可编辑（完成/改期/改标题），editlog op 队列，每字段三方合并（base vs 本地新值 vs 服务器现值），有未推 op 强制全量拉取绝不盲推
- **M3 客户端能力**：新建项目（含子项目）、快录可选目标项目、任务拖拽换项目（离线可移联网推送）、任务删除（仅在线＋确认）
- **M3.1 右键菜单**：任务行右键＝增加/删除任务，空白右键＝增加任务
- **M3.2 To Do 化界面**：常驻侧栏（智能清单＋项目树）、日期分区、⏳ 待同步分区沉底、底部常驻添加框

## 架构要点

- **真相源唯一**：NAS 上的 Vikunja 是唯一权威，本地 outbox 只是待发队列，绝不变成第二真相源
- **本地↔服务器只走 REST API**，不同步数据库文件
- **离线是常态输入**：录入/浏览/编辑全部离线可用，联网自动收敛
- **只推改动字段**：`POST /api/v1/tasks/{id}` 载荷带全字段，但 op 队列保证只覆盖本地真实改过的字段（实测过 Vikunja 的 due_date 省略即清空、project_id 省略即不变等语义）
- Windows 坑账：Tauri 的 `dragDropEnabled:false` 才能让 HTML5 拖放在 WebView2 生效（详见 AGENTS.md）

## 开发

```bash
pnpm install --ignore-scripts   # better-sqlite3 的 gyp 脚本在本机必失败，prebuilds 已随包
pnpm dev                        # tauri dev
pnpm dist                       # tauri build → NSIS 安装包（需 NSIS_PATH 指向 makensis.exe 所在目录）
cd src-tauri && cargo test      # Rust 测试
node test/*.mjs                 # 前端/逻辑测试
```

环境前提、踩坑记录与已验证的 Vikunja v2.8.0 API 事实，见 [AGENTS.md](AGENTS.md)（本仓库的对话记忆/工作约定）。

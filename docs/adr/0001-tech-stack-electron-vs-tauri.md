# ADR-0001 技术栈选型：Electron 续用 vs 轻量壳迁移

| 项 | 内容 |
|---|---|
| 状态 | **提议（Proposed）**——待 spike 实测数据定案，见 §6 决策规则 |
| 日期 | 2026-12-09 |
| 决策人 | 用户（单用户个人项目） |
| 触发 | 用户要扩展界面到「查看」——M0 只能添加任务不能看，M1（本地镜像/离线查看）被提前拉上日程；M1 UI 投入前必须先定栈 |
| 关联 | `vk-local-需求文档.md`（PRD）、`docs/superpowers/specs/2026-12-04-vk-local-m0-design.md` |

## 1. 背景

M0 已于 2026-12-09 交付（Electron + better-sqlite3，20/20 测试绿，真机启动实证）。PRD 原计划「M0 实战两周攒痛点再启动 M1」，但用户现在就需要「能看」，M1 提前。

同时用户对 Electron 的结构性重量不满：托盘常驻即开启，Chromium 多进程是硬开销（典型 100–250MB），安装包 124MB（实测），且 node 生态摩擦已被坑账记录在案（junction / gyp / dist 下载 / .bin shims）。

**为什么现在必须决策**：M1 的查看界面是本项目第一笔真正的 UI 投入。若先在 Electron 上写完再换栈，渲染层（HTML/JS）虽可平移，数据层和窗口接线要重做；若先 spike 再写，只多花约 1 小时。**硬约束：M1 UI 第一行代码之前必须完成本 ADR 定案。**

## 2. 候选方案对比

| 方案 | 本质 | 常驻内存（典型） | 安装包 | 现有资产保留度 | 主要代价 |
|---|---|---|---|---|---|
| Electron（现状） | 自带 Chromium | 100–250MB | 124MB（实测） | — | 「重」是结构性的，配置调不掉 |
| **Tauri v2** | Rust 壳 + 系统 WebView2（Win11 内置） | ~50–120MB | 3–10MB | **高**（见 §3） | 壳层 Rust：托盘/热键/SQLite 有官方插件，手写 Rust 少；踩坑时调试掉进 Rust 地界 |
| Wails v3（Go） | Go 壳 + WebView2 | ~50–120MB | ~10MB | 中：前端复用，outbox/api 逻辑需搬进 Go 重写 | 逻辑 Go 重写；tray/hotkey 生态弱半档 |
| C#（WinForms/WPF） | 原生 | ~30–80MB（最轻） | 5–100MB | 低：全重写，断掉与 QQ 秘书的 JS 共享线 | 全重写（M0 级别，约数天） |

已评估并排除：NW.js（同 Electron 重量级）、Neutralino（托盘支持不成熟）、Python/Qt（打包摩擦大）、Flutter 桌面（tray/hotkey 生态弱）、AHK（撑不起 M1 看板与 M2 同步引擎）。

**公平性备注**：坑账里最痛的「静默秒退」 saga 不是 Electron 的锅（低完整性标签对任何 exe 一视同仁）；真正记在 Electron 头上的只有 node 工具链摩擦，且已驯服（`pnpm install --ignore-scripts`）。

## 3. 现有资产盘点（迁移成本核算）

| 资产 | 迁 Tauri | 迁 C# |
|---|---|---|
| 5 个测试文件 / 20 测试（纯 JS 逻辑：outbox 保序、collect、flush、api、config） | **原样保留**（逻辑住 JS 模块，webview 加载） | 全部重写 |
| `api.mjs` 移植成果（REST 客户端/错误文案/零日期防御，与 QQ 秘书共享） | **原样保留**（JS 在 webview 跑） | 重写并从此双份维护 |
| quick-add / settings 界面（HTML/JS） | 直接复用 | 重写（WPF 布局体系） |
| main.cjs 壳层（托盘/热键/窗口/better-sqlite3 接线） | 重写（换 Rust 插件胶水，几十行级） | 重写 |
| better-sqlite3 直连（同步落盘语义 F4） | 换 tauri-plugin-sql（Rust 侧 rusqlite，同步语义保得住） | Microsoft.Data.Sqlite（等价） |

**关键分层结论**：渲染层（列表/看板 HTML/JS）在 Electron 与 Tauri 之间可平移——若用户需要提前动工「查看」界面，渲染层可先写，几乎零浪费；**数据层（镜像抓取→SQLite）是栈相关的薄层，等定案再写**。

## 4. 方案判定（分析结论，待 spike 证实/证伪）

- **留 Electron**：零迁移成本，M1 立即开工；重量照旧，用户已表达不满。
- **Tauri v2**：内存约砍半、安装包砍到零头、JS 资产高保留——「Electron 但轻」的标准答案，**首选迁移目标**。风险：WebView2 仍是浏览器引擎（不会轻到 C# 的 30MB 量级）；Rust 边角坑调试慢一拍。
- **Wails**：仅当用户偏好 Go 或 Tauri spike 暴露硬伤时回看。
- **C#**：最轻但全重写；仅当 Tauri spike 证明不合格（§6 门槛不达标）才回看。

## 5. Spike 验证方案（约 1 小时搭骨架 + 半天挂机实测）

**目标**：用实测数字替代 §2 的典型区间，回答「Tauri 是否够轻且够用」。

**骨架内容**（最小可测，不接真 Vikunja）：
1. `cargo tauri new`（或 npm create tauri-app）空项目
2. 托盘图标 + 右键菜单（托盘 / v2 核心内置 TrayIcon）
3. 全局热键 `Alt+Shift+V` 呼出无边框置顶小窗、失焦自动隐藏（global-shortcut 插件）
4. tauri-plugin-sql 开 SQLite 库、建 outbox 同构表、插一条/查一条（验证同步落盘语义）
5. `tauri build` 出 NSIS 安装包

**前置**：Rust 工具链（rustup + msvc target）；WebView2 Runtime（Win11 内置）；本机 VS 18 Enterprise 存在但 node-gyp 不识别——Rust 工具链不受影响，仅记录。

**测量项**（与 Electron 版同场景对比，Electron 侧数据实战期一并采集）：

| # | 测量项 | 采集方法 |
|---|---|---|
| M1 | 挂机 30 分钟内存 | 任务管理器/`Get-Process`，托盘静置+小窗隐藏态 |
| M2 | 冷启动到托盘可用 | 手表/日志戳，各测 3 次 |
| M3 | 热键呼出到可输入 | 手表，PRD 指标 ≤2s 含输入 |
| M4 | 安装包体积 | `tauri build` 产物 |
| M5 | 行为顺滑度 | 失焦隐藏、置顶、热键不与其他应用冲突——主观但必须记录 |

## 6. 决策规则（预登记，防事后合理化）

- **迁 Tauri**：M1 内存 ≤ Electron 同场景 60%，且 M3 ≤ 2s，且 M5 无硬伤
- **留 Electron**：以上任一不达标，或 spike 投入超过一天仍不顺
- 定案后本节填入数据与结论，状态改 **Accepted**；AGENTS.md 决策表同步更新
- 无论结果如何，M1 渲染层（HTML/JS）均可先行开发（见 §3 分层结论）；数据层等定案

## 7. 决策记录

（待 spike 完成后填写：日期、测量数据表、结论、迁移计划或关闭理由）

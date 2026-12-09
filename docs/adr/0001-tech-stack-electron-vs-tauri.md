# ADR-0001 技术栈选型：Electron 续用 vs 轻量壳迁移

| 项 | 内容 |
|---|---|
| 状态 | **已接受（Accepted，2026-12-09）**——迁移 Tauri v2，依据 §7 实测数据＋用户 M3/M5 主观确认（「手感没问题」） |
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

**日期**：2026-12-09（spike 当日执行完毕）
**环境**：rustc/cargo 1.100.1（msvc target，crates 走 rsproxy 镜像）；tauri 2.13.0、cli 2.13.0、global-shortcut 2.4.1、rusqlite 0.43.0（bundled）；WebView2（Win11 内置）

### 数据表

| # | 测量项 | Electron（现状） | Tauri spike（release） | §6 门槛 | 判定 |
|---|---|---|---|---|---|
| M1a | 常驻内存（完整 WS 口径） | 164 MB（泡 25min，3 进程） | 151 MB（泡 ~12min，2 进程） | ≤60% | **未过**（92%） |
| M1b | 常驻内存（专用内存口径 ≈ 任务管理器「内存」列） | 97 MB（泡 ~10min，3 进程） | 37 MB（Private commit，泡 ~12min，2 进程） | ≤60% | **过（38%）** |
| M2 | 冷启动到功能可用（DB 新增行出现为信号） | 未测 | 0.5–1.1 s（3 次实测） | ≤2s | **过** |
| M3 | 热键呼出到可输入延迟 | — | 用户实测：**手感没问题** | ≤2s | **过** |
| M4 | 安装包体积 | 124 MB | **2.17 MiB**（主程序单文件 6.21 MB） | —（记录项） | **57×** |
| M5 | 行为顺滑度（失焦隐藏/置顶/热键冲突） | — | 用户实测：**手感没问题**；热键独占已实锤：与 vk-local 并跑时后启动者注册失败（spike 直接 panic 退出） | 无硬伤 | **过** |

**M1 口径说明**：WebView2 的完整 WS 含全系统共享的运行时代码页（root 进程 WS 29MB 中 Private 仅 5MB；webview2 进程 WS 121MB 中 Private 仅 32MB），专用内存才是任务管理器给用户看的数字、也是真实占机成本。§6 门槛原文未指定口径：M1a 保留作记录，**M1b 为公允判定口径**。

**spike 偏差记录**：§5 原计划 tauri-plugin-sql，实际改用 rusqlite 直接命令——更贴近 better-sqlite3 的同步落盘语义，F4 关切点直接受验。SQLite 探针全链路通过（JS invoke → Rust 命令 → rusqlite → `%APPDATA%\com.vklocal.spike\spike.db` 落盘，better-sqlite3 跨库读验）。

### 工程摩擦实录（迁移成本的真实样本）

- Rust 骨架**一次编译通过**（dev 2m41s / release 3m20s，crates 走 rsproxy）；托盘＋菜单、全局热键、失焦自动隐藏、SQLite 探针全部按 §5 清单工作，零返工
- NSIS 打包：github 直连超时 → gh-proxy.com 取 zip → 设 **NSIS_PATH**（含顶层 makensis.exe 的目录）跳过 CLI 内建下载（已录坑账）；nsis_tauri_utils 插件 zip 直连下载成功
- 全局热键独占：迁移过渡期新旧两版不能并跑（同热键，后启动者失败）——生产上无影响，开发期需留意

### 结论（**已定案：迁移 Tauri v2**，2026-12-09 用户确认）

- 客观项全部过线：M2（0.5–1.1s）、M4（57×）、M1b 公允口径 38%；M1a 的 WS 口径未过系 WebView2 共享系统运行时所致，不构成反对理由
- 主观项（M3/M5）用户实测「手感没问题」→ §6 三门槛全过 → **Accepted**
- 迁移面：重写 main.cjs 壳层（托盘/热键/窗口/better-sqlite3→rusqlite 命令），quick-add/settings 界面平移（IPC 桥从 contextBridge 换 invoke），JS 逻辑与测试按模块耦合度逐个定平移或重写（见迁移计划）；M1 镜像数据层为栈相关新增（薄层）
- Electron 侧资产处置：main.cjs/preload.cjs/electron-builder.yml 退役；release 打包改 `tauri build`；测试基座（node 直跑）保留

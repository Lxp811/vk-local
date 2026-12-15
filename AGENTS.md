# vk-local — 项目记忆与工作约定

> 本文件是项目的「对话记忆」：背景、已定决策、环境事实、踩坑与约定。
> 新会话/新协作者先读这里，再读 `docs/superpowers/specs/` 下的设计文档。

## 项目是什么

**支持本地模式的 Vikunja 客户端**（Windows 优先）。解决：公司与家之间 Tailscale 走德国中继
（实测 340ms+、直连未建立），公司里连家里的 NAS Vikunja 很难用——但「记任务」必须不受网络影响。

- **M0（已交付，2026-12-09）**：托盘＋全局快捷键（默认 `Alt+Shift+V`）秒记 → 在线直投 NAS，断网进本地
  SQLite 收件箱（outbox），60s 轮询自动补投。设计文档：`docs/superpowers/specs/2026-12-04-vk-local-m0-design.md`
- **M1（已交付，2026-12-10）**：本地只读镜像，托盘「查看任务…」离线浏览——按时间六组（待同步⏳/逾期/今天/明天/以后/无日期）或按项目树（父项目聚合后代）。独立 60s 同步任务（增量优先、语法失败退化全量、每 600s 全量对账），失败不影响录入补投。设计文档：`docs/superpowers/specs/2026-12-10-m1-local-mirror-design.md`
- **M2（已交付，2026-12-10）**：双向同步——查看窗离线可编辑（完成/改期/改标题/放弃修改），本地 editlog op 队列秒级生效显示；同步引擎每字段三方合并（base vs 本地新值 vs 服务器现值，时间戳后者胜、2s 内偏差归本地），有未推 op 强制全量拉取（绝不盲推），`POST /api/v1/tasks/{id}` 全三字段推送（省略 due_date＝显式清空——实测）。设计文档：`docs/superpowers/specs/2026-12-10-m2-bidirectional-sync-design.md`
- **M3（已交付，2026-12-11 真机验收全过）**：客户端能力补全——主页面新建项目（含子项目，在线直建＋projects-only 即时刷新树）；快速录入可选目标项目（树形缩进下拉、每次唤出回默认、outbox 行带 project_id、目标被删 404 自动重定向默认项目防楔死）；任务拖拽换项目（editlog `project_id` op，离线可移联网推送、拖错可放弃回滚；**Windows 下 view 窗 `dragDropEnabled:false`——HTML5 拖放的前置开关，Tauri 坑账见下**）；WebView2 右键菜单三窗去除；托盘图标统一为应用图标。设计文档：`docs/superpowers/specs/2026-12-10-m3-client-capabilities-design.md`
- **M3.1（已交付，2026-12-11 用户验收通过）**：右键菜单与任务删除——任务行右键＝增加任务＋删除任务、空白右键＝增加任务（呼出快录窗＋预选项目）；删除仅在线＋确认（服务器不可恢复）；右键高亮待删项。设计文档：`docs/superpowers/specs/2026-12-11-m31-context-delete-design.md`
- **M3.2（已实现 2026-12-11，真机验收待用户复核）**：view 窗 To Do 化——双标签退役，常驻侧栏（我的一天/计划内/全部＋项目树＋「＋」新建项目）、蓝渐变头图、日期分区、⏳（琥珀）/已完成（划线）沉底分区、底部常驻「＋ 添加任务」（项目视图=当前项目、智能清单=默认项目）；view_data 加 defaultProjectId；grouping.mjs 未动（七组全用）。主题明暗延后（用户裁定优先级不高），重要/已完成智能清单/搜索延后（镜像无 done 行无 priority）。设计文档：`docs/superpowers/specs/2026-12-11-m32-todo-style-view-design.md`

## 已定决策（不要重新讨论）

| 决策 | 内容 |
|---|---|
| **项目身份（2026-12-10 重新确定，北极星）** | 后台在 NAS，自带 web 前端（只能在线）；vk-local 客户端＝通过后台 API **完全替代自带 web**（在线能力对齐），同时叠加离线使用、与 QQ 机器人协同等 web 做不到的能力。后续里程碑按需逐步对齐 web 能力 |
| 技术栈 | **迁移定案（2026-12-09，[ADR-0001](docs/adr/0001-tech-stack-electron-vs-tauri.md) Accepted）**：Electron → Tauri v2 + rusqlite。spike 全门槛过线（专用内存 37 vs 97MB、安装包 2.17MiB vs 124MB、冷启动 ≤1.1s，用户确认手感）。迁移进行中：壳层重写（托盘/热键/窗口/SQLite→rusqlite 命令）、界面平移（contextBridge→invoke）、JS 逻辑按耦合度逐模块定去留。Electron 坑账行保留作历史参考 |
| M0 范围 | 只做「记」：托盘/快捷键/录入窗/outbox 补投；不做离线查看（M1）、不做离线编辑（M2） |
| 真相源 | **NAS Vikunja 是唯一权威**，本地 outbox 只是待发队列，绝不变成第二真相源 |
| 默认项目 | 录入目标**默认** `Inbox/Ideas`（与 pm CLI、QQ 秘书同一约定）；M3 起快速录入可选其他项目，但**每次唤出录入窗回默认**（防静默错投） |
| 重复投递 | M0 接受极端情况重投一条（服务器入库但响应丢失），不去重 |
| 右键入口（2026-12-11 修订） | 原「功能入口永不放右键」**由用户修订**：view 窗右键＝自定义上下文菜单（增加任务/删除任务，按上下文显隐）；原生 WebView2 菜单保持屏蔽；quick-add/settings 仍无右键菜单 |
| 任务删除（M3.1 起） | 仅在线允许（离线报错不误删）；删前 `confirm` 确认（Vikunja 服务器不可恢复）；`DELETE /api/v1/tasks/{id}` 404＝服务器本无此任务→照常清本地行＋op |
| 快捷键 | 固定 `Alt+Shift+V`（M0 不做自定义） |
| **禁止事项** | **禁止用 Syncthing 同步任何 SQLite 文件**：运行中库文件同步 = 损坏/冲突副本/数据分裂（三次论证过，见设计文档与对话记录）。本地↔服务器只走 REST API |
| 打包 | 日常跑：托盘常驻的 `src-tauri\target\debug\vk-local.exe`（或 `pnpm dev`）；安装包 `pnpm dist`（tauri build → NSIS） |
| **Vicu 接棒（2026-12-14）** | Vicu（MIT，github.com/rendyhd/Vicu，已装 3.0.0 于 `D:\001_program_exe\Vicu`）真机试用对照明显占优（清单与结论：`docs/vicu-trial-checklist.md`）；**日常主力让位 Vicu**，README 已标注推荐，vk-local 转实验田/参考实现（Tauri 轻量化、离线优先架构）。Vicu 与 vk-local/QQ 秘书同走服务器 API、无缝并存；Vicu 默认热键与本项目相同（Alt+Shift+V），并行时改掉一个。甘特/看板类规划视图仍走 Vikunja 自带 web（AGPL，只参考思路） |

## 环境事实

| 项 | 值 |
|---|---|
| 服务器 | `http://100.82.46.2:3456`（家里 NEC8 NAS，fnOS/Debian 12，Docker 28.5.2） |
| 网络 | 依赖 Tailscale（公司→家当前 relay nue ~340ms；直连未建立）；**离线是常态输入** |
| Vikunja 版本 | v2.8.0，镜像固定 `vikunja/vikunja:v2.8.0`，端口只绑 Tailscale IP |
| CORS | 已实测放行桌面应用来源 `http://127.0.0.1:45735`（v2.8 默认即含） |
| API 令牌 | 30 天有效，在 Vikunja 设置→API 令牌 创建；配置存 `%APPDATA%/com.vk.local/config.json`（2026-12-09 Tauri 版首启自动从旧 `%APPDATA%/vk-local` 迁移），**不入 git** |
| 账号 | 用户 2026-12-03 注册的唯一账号 |
| 项目位置 | 2026-12-09 迁至 `E:\001_program_code\000_personal\002_Vikunja`（robocopy 复制，git 历史完整，无空格路径）。**迁出原因**：旧树 `E:\001_program_code\258_Ai_work` 带可继承低完整性标签（见坑账），本项目从此树普通权限启动会静默秒退；新树经实测无标签、普通权限写 %APPDATA% 正常。**旧项目目录与 C 盘 dev-sync 残留（%LOCALAPPDATA%\vk-local-run）已于同日删除**（删前核验：git 干净、HEAD 为新树祖先、零未迁移文件）；旧树根及其标签未动（该树非本项目管辖，DSH 已于 2026-12-09 退出本项目）。迁移后需 `pnpm install --ignore-scripts` 补完安装（junction 重建＋.bin shims；直接 pnpm install 会被 better-sqlite3 gyp 失败中断，见坑账） |
| 开发/调试（Tauri 版） | `pnpm dev`（= tauri dev，需 cargo 在 PATH）；debug exe 直跑：`src-tauri\target\debug\vk-local.exe`。前端资源在编译期嵌入（`ui/` 改动要重新 `cargo build` 才生效）。launch.json 仅存 node 测试入口＋tauri dev 运行项（Electron 的 app-debug 配方随 Electron 退役）。**改 Rust 代码先杀 vk-local 进程再 build**（exe 被占用 → os error 5）。旧 Electron 排障知识（electron.CMD/.bin shims/install.js/ELECTRON_MIRROR）见 git 历史与坑账 |
| 日常驱动 | **2026-12-15 起＝Vicu**（`D:\001_program_exe\Vicu`，自启待用户在应用设置开启）。**vk-local 安装版已于 2026-12-15 卸载**（`Alt+Shift+V` 让给 Vicu；数据 `%APPDATA%\com.vk.local` 保留；实验田＝git 仓库）。跑 debug 版与 Vicu 热键互斥，先退 Vicu。个人生活节奏与工具分工宪法：Obsidian 库 `生活日志\节奏与工具分工.md`（双机 Syncthing 同步） |
| Rust 工具链（2026-12-09 装） | rustup 装在 `%USERPROFILE%\.cargo`（rustc/cargo 1.100.1，stable-msvc）；rustup 与 crates 均走镜像（rustup 时设 `RUSTUP_DIST_SERVER=https://rsproxy.cn`，`~/.cargo/config.toml` 里 crates.io 换 rsproxy-sparse）。**VS 18 Enterprise 的 MSVC rustc 认得**（vswhere 带 `VC.Tools` 过滤可查；node-gyp 认不出是它自己老）。crates.io API 国内不通，查版本用 rsproxy sparse 索引 `https://rsproxy.cn/index/<前2>/<次2>/<crate名>` |
| spike-tauri/ | ADR-0001 的 Tauri 验证骨架（gitignore 不入库），包含 rusqlite 探针＋托盘/热键/失焦隐藏全套。**运行时独占 `Alt+Shift+V`**，与 vk-local 不能并跑；M3/M5 主观测试完托盘菜单退出即可 |
| 调试日志 | 应用 bootlog 在 `%APPDATA%/com.vk.local/bootlog.txt`（M2 setup→M3 config→M4 ready 三步）；仓库根 `*.txt`、`*.log` 一律不入库（.gitignore 通配），历史探针输出留磁盘即可 |
| GitHub 发布（2026-12-14） | 仓库 `https://github.com/Lxp811/vk-local`（推前审计过：HEAD＋全部 108 历史提交无 token/JWT/Bearer 字面量，config.json/.env 从未入库）。推送凭据走 GCM（身份 Lxp811）。**git 直连 GitHub 可用（2026-12-15 实测 push 成功）**；曾配 scoped 代理 `127.0.0.1:7892` 已撤——代理软件关闭时它反而断链，直连为主，若哪天直连超时再设 `git config --global http.https://github.com.proxy http://127.0.0.1:7892`。仓库建仓时疑似私有（公开与否在 GitHub Settings 确认）；提交身份是 QQ 邮箱（李小朋 <2420726721@qq.com>），**公开仓库会暴露邮箱**——要公开前先决定是否接受/改 noreply |

## 已验证的 Vikunja API 事实（v2.8.0，勿凭记忆）

- 建项目 `PUT /api/v1/projects`（**可带 parent_project_id**，vk-local=id 5、个人研发=id 2；2026-12-11 探针实锤：返回 **201**、回显 id，顶级回显 `parent_project_id: 0` 非 null）；建任务 `PUT /api/v1/projects/{id}/tasks`；**更新任务 `POST /api/v1/tasks/{id}`**。vk-local 项目（id 5）2026-12-15 结项归档（is_archived=true，9 任务全 done、零在途；反悔＝is_archived:false）；**项目更新 POST 部分字段实测会 412，要先 GET 全量字段合并回写**
- **建任务返回 201 Created（非 200）**（2026-12-10 验收实测）：成功判定必须按 2xx 族——`status != 200` 判定会把成功当失败，补投循环无限重投（曾实锤堆出重复任务）
- 列任务 `GET /api/v1/tasks`（v2.8 没有 `/tasks/all`），参数 `filter`（如 `done = false`）、`s`（搜索）、`page`/`per_page=50`；tasks 端点分页正常（超界页返回 `[]`）
- **列项目 `GET /api/v1/projects` 的虚拟项目 My Open Tasks（id=-2）每页都混入**（2026-12-10 实测 page=2/3 均返回 `[-2]`，空页永不出现）——分页终止必须用「当页不满 per_page」＋按 id 去重，**不能用空页终止**（曾实锤导致翻满 200 页、UNIQUE 炸库、全量同步永失败）
- `s=` 与 `filter=` 官方明确不能同请求组合
- **顶级项目 parent_project_id 是 0 而非 null**（GET /projects 实测；树构建 null/0 都视作根）。2026-12-10 QQ 秘书端因只判 null 而解析必 miss → ensure 整棵重建 个人研发/vk-local（重复项目树事故）——vk-local 应用侧无责（从不创建项目），服务器已清理：M2 记录（task 45）移回 id 2/5 老树后删除 id 7/8。秘书修复在 vikunja-pm 4e585eb（isRoot 同时接受 null/0，测试钉住 0 形状）。**NAS 上部署的秘书副本需同步此修复，否则还会复发**
- **更新任务 `POST /api/v1/tasks/{id}` 部分字段语义（2026-12-10 实测）**：只发 `title`/`done` 各自生效、双字段单请求亦生效；**但省略 `due_date` = 显式清空**（其它字段省略不变）——推送载荷必须带全三字段（镜像行打底＋op 覆盖）。`due_date: null` 清除生效，服务器回显零日期占位；`+08:00` 值会被服务器归一化为 UTC `Z` 存储
- **`POST /api/v1/tasks/{id}` 带 `project_id` = 挪任务（2026-12-11 探针实锤）**：全四字段单请求生效、响应回显新 project_id、GET 复核已挪；**省略 project_id = 项目不变**（与 title 同语义，非 due_date 的清空语义）——M3 推送载荷恒带四字段
- **向不存在的项目建任务 `PUT /api/v1/projects/{不存在id}/tasks` → 404**（2026-12-11 探针实锤）——flush 据此做毒行重定向（改投默认项目，防楔死录入主链路）
- **服务器时钟略快于本机（2026-12-10 验收实锤）**：本地刚做的编辑在同秒比较中会被判负丢弃——合并引擎带 2s 偏差容忍窗（本地 ts+2s ≥ 服务器 updated 即本地胜）
- `POST /api/v1/tasks/{不存在id}` → 404；`DELETE /api/v1/tasks/{id}` → 200（客户端 404 = 丢 op 清镜像行并落 bootlog）
- due 日期约定存 `<YYYY-MM-DD> T00:00:00+08:00`（上海零点）；**显示**要用日历日换算（UTC 截断会偏一天，踩过）
- 401 的约定文案：`Vikunja 认证失败：检查 VIKUNJA_API_TOKEN`
- CORS 响应头已含桌面来源；`Inbox/Ideas` 是标题含斜杠的单一项目（解析时全路径精确匹配优先）
- **pwsh 5.1 调 curl.exe 传 JSON 会吞内嵌双引号**（服务器收到 `{title:x}` 这种非法 JSON，报 Invalid model 2004）——body 里的引号必须写成 `\"`（如 `-d '{\"title\":\"x\"}'`），或者干脆用 Node fetch 发请求

## 环境坑账（2026-12-04 打包实战补录，代价都很真实）

| 坑 | 事实与对策 |
|---|---|
| **E: 卷禁跑真 Electron（历史结论，已废弃）** | 2026-12-04 曾记录 E: 卷上 electron.exe（GUI）秒崩 0xc0000005，对策是 dev-sync 复制到 C:/D: 运行。2026-12-08 查明真因是旧树低完整性标签（见下行），与盘无关；新树无标签，E: 直接跑正常（F5 实证）。dev-sync 机制随之于 2026-12-09 退役删除 |
| **真因：工作区带低完整性标签（2026-12-08 因果验证）** | 不是 E: 卷的问题：`E:\001_program_code\258_Ai_work` 带可继承的**低完整性标签**（`icacls` 可见 `Mandatory Label\Low Mandatory Level:(OI)(CI)(NW)`；来源未证实，推测是某代理沙箱 pin 可写目录时打的，同处还有一条 `S-1-4-…` 写权限 ACE），其下所有 exe 都继承。**普通权限启动带低完整性标签的 exe → 进程被降为 Low 完整性 → 写不了 %APPDATA% 等中完整性位置**（EPERM / 拒绝访问 0x5）→ `requestSingleInstanceLock()` 建 lockfile 失败 → `app.quit()` → **退出码 0、零输出、bootlog 不新增**。管理员启动的进程未见降级（15:53 管理员 VS Code 下同一份 exe 正常写入 userData）；同一份 exe 复制到 C:/D:（无标签）后普通权限也正常——这才是"dev-sync 运行副本放 C:/D:"有效的原因，12-04 记的 0xc0000005 秒崩多半同源。验证：给 C: 副本打 Low 标签即复现，改回 Medium 即恢复。**已用实验排除：Defender（CFA 关、无 ASR、MPLog 无记录）、深信服、联想/微软电脑管家——别再往安全软件方向查。** → 对策（均未实施，待定）：① 调试用管理员 VS Code（已实证）；② 运行副本放 C:/D:（VSCode 可用 `ELECTRON_OVERRIDE_DIST_PATH` 指过去）；③ `icacls "E:\001_program_code\258_Ai_work" /setintegritylevel (OI)(CI)M` 重设标签（若沙箱依赖该标签写工作区，需重新 pin）。**2026-12-09 已按①→迁移落地**：项目迁至 `E:\001_program_code\000_personal\002_Vikunja`（无标签树，普通权限实证可写 %APPDATA%），同日旧项目目录删除。DSH 已退出本项目；旧树根标签未重置（该树非本项目管辖；若整个 `258_Ai_work` 也不再经 DSH 使用，可 `icacls "E:\001_program_code\258_Ai_work" /setintegritylevel (OI)(CI)M` 重置） |
| **pnpm 顶层是 junction** | `node_modules\electron`、`better-sqlite3` 都是 junction；Copy-Item 复制链接会产出残缺副本 → 用 `(Get-Item $link).Target` / `Resolve-Path` 解析到 .pnpm 真实路径再复制。junction 存**绝对路径**，整个 node_modules 不能跨位置复制——换目录后跑 `pnpm install` 重 link |
| **pnpm install 报 better-sqlite3 gyp 失败 = 脚本无害，但会中断安装** | postinstall 的 node-gyp 编译在本机必失败（无 Visual Studio），但 v13 的 npm 包自带全平台 prebuilds（`prebuilds/win32-x64.node` 等 8 个随包分发），运行时 node-gyp-build 直接加载。**别把脚本报错当安装成功**：脚本失败使 pnpm install 非零退出，`.bin`（electron.CMD 等 shims）与 `.modules.yaml` 不生成 → F5（runtimeExecutable 指向 electron.CMD）和 `pnpm start` 全挂（2026-12-09 迁移后实证）。对策：`pnpm install --ignore-scripts` 补完安装（prebuilds 已随包、electron dist 已在 .pnpm 内，脚本本来无必要）。验收 = 测试套件绿 ＋ `node_modules\.bin\electron.CMD` 存在 ＋ 应用实启（bootlog 新增 whenReady→initOutbox） |
| **Tauri CLI 打包 NSIS：github 下载必超时** | `tauri build` 首次要下 `nsis-3.13.zip`（binary-releases）与 nsis_tauri_utils.zip，前者国内直连死超时。对策：① zip 经 `https://gh-proxy.com/https://github.com/...` 前缀代理取回（ghfast.top 反而不通）；② 解压到任意目录，**设环境变量 `NSIS_PATH` 指向含顶层 `makensis.exe` 的目录**（如 `%LOCALAPPDATA%\tauri\NSIS\nsis-3.13`），CLI 即跳过内建下载（`%LOCALAPPDATA%\tauri\NSIS\` 下预铺文件无效——CLI 只认 NSIS_PATH，这是从 cli 的 .node 二进制扫字面量验证的）。nsis_tauri_utils.zip 实测可直连。查 Tauri CLI 行为可扫 `cli.win32-x64-msvc.node` 二进制字符串（比猜源码路径快） |
| **全局热键独占（迁移过渡期）** | `Alt+Shift+V` 是 Windows 全局独占热键：旧 Electron 版与 Tauri 版**不能同时运行**，后启动者 register 失败（Tauri 版降级为菜单入口不崩溃；spike 曾直接 panic）。切换开发/日常实例前先退出另一个。合成 keybd_event 热键实测**不触发** RegisterHotKey 注册的快捷键，自动化测试别走这条路 |
| **--no-sandbox 与 --enable-logging** | 本机无控制台启动 electron 必需这两个参数（托盘/GPU 初始化＋日志句柄为空的崩溃）；日常用户双击安装版则不需要 |
| **Tauri Windows HTML5 拖放（M3 审查实锤）** | 窗口配置 `dragDropEnabled` 默认 true 时，Tauri 用自家文件专用 drop handler 替换 WebView2 的 OLE drop target（wry 对非文件数据一律 DROPEFFECT_NONE）——前端 HTML5 拖放永远收不到 drop，拖了只显示 🚫。对策：用 HTML5 拖放的窗口必须配 `"dragDropEnabled": false`（M3 已加 view 窗）＋ document 级 dragover/drop preventDefault（防外部文件拖入触发 webview 导航） |
| **package.json 的 name 决定 userData** | name 错了配置和数据库就到别的目录去了（name="p" 时配置在 %APPDATA%\p）。必须为 `vk-local` |
| **首运行 userData 目录不存在** | better-sqlite3 开库前必须 `fs.mkdirSync(userData, {recursive:true})` |
| **pwsh -File 按 ANSI 读无 BOM UTF-8** | 脚本里的中文字符串会吃掉引号炸解析器 → dev-sync.ps1 全 ASCII |
| **VS Code 单实例：管理员启动被转交** | VS Code 已在运行时再"以管理员身份运行"，新进程只把窗口转交给已运行的实例（`%APPDATA%\Code\code.lock`）后退出，新窗口仍是普通权限，F5 的调试对象没有提权。→ 先关闭全部 VS Code 窗口再管理员启动；自查：在该窗口的集成终端跑 `whoami /groups \| findstr Mandatory`（High 才是管理员） |
| **排查"启动秒退"** | ① 先看 `icacls <exe>` 有无 Mandatory Label，再看进程完整性级别（node 模式下 `child_process.execSync('whoami /groups')`）；② `--enable-logging=stderr` 能让 Chromium 把 `Lock file can not be created` 打出来（默认在控制台里是静默的）；③ 带 `--inspect-brk` 启动的进程"存活"只是暂停在首行，不能当启动成功证据；④ PowerShell 工具命令里写中文会撞上上面那条 ANSI 解析坑 |

## 打包与安装

- `pnpm dist`（= `tauri build`）→ `src-tauri\target\release\bundle\nsis\vk-local_x.x.x_x64-setup.exe`（NSIS，约 2–3 MiB）
- 打包前提：设 `NSIS_PATH` 指向含顶层 makensis.exe 的目录（见坑账 Tauri NSIS 行）；cargo 在 PATH
- **推荐安装位置**：`D:\001_program_exe\vk-local`（安装时可自选目录）
- 2026-12-09 起 Electron 打包链（electron-builder.yml / ELECTRON_MIRROR / ELECTRON_BUILDER_BINARIES_MIRROR）随 Electron 退役作废，git 历史可查

## M1 遗留小项处置结果（2026-12-10 M2 顺手捡拾完毕；深审 deferred minors 亦于验收后当日清偿）

- ✅ 深审 deferred minors 清偿（7f0de0a…84a5a7a）：项目视图排序零日期沉底；due 瞬时等价（+08:00≡Z）；空操作编辑跳过 POST；推送响应异常（title 空）保留重试；双字段单请求＋5xx 不推测试钉；ALTER 迁移失败如实上抛；退出路径 meta 访容错；Cargo.toml 版本对齐 0.2.0；mirror.rs 头注释更新；syncinfo 文案覆盖双失败。未做：两轮 rebase 集成测试（单测＋live V12 已覆盖，刻意省略）

- ✅ 已捡：补投 sent 带本地 id（flush 结果 `(local,server)` 对＋bootlog）；config 空串/null 守护；配置写盘失败如实报错；退出 checkpoint WAL（quit 路径显式 close）；`ui/index.html` 真实说明；view.html 相对引用；组内排序（due 升序/同日按 title/none 按 title/pending 按 createdAt）；托盘 tooltip 热键占用提示；直投失败组件级测试（capture_direct 抽取）
- ✅ 核实不修：失败 streak「双计」——不实。try_flush_inner 唯一 +1 位点，手动/调度并发由 flushing 标志串行化，两轮失败 +2 是两轮真实计数
- ⚠️ 仍遗留：outbox open 失败静默（托盘在但录入必败——开库失败的错误只进 bootlog，无托盘提示）；时间组内「按 due 排序」在单一日历日组内不可观察，实际收益在项目视图列表（已按 due 排序）

## 可复用代码

- 参考实现（同作者、已 TDD、真机验证）：`E:\001_program_code\258_Ai_work\004_AI_Work\vikunja-pm\secretary\pm\src\api.mjs`
  ——REST 客户端/错误文案/日期换算直接精简移植
- QQ 秘书（NAS 上）可查本项目的任务：私聊「好好工作」→「vk-local 做到哪了 / 我 vk-local 记过什么」

## 工作方式约定

- TDD：先写失败测试再实现；测试直接 `node <testfile>` 跑（本机 `node --test` 的 runner 模式会被沙箱/权限拦）
- 提交纪律：每个可独立验收的单元一提交，信息用 `feat:/fix:/docs:/chore:` 前缀
- 历史路径含空格（旧位置），脚本引用路径一律加引号的习惯保留（现路径 `000_personal\002_Vikunja` 无空格，加引号无害）
- 进展随手同步：关键节点让 QQ 秘书记一条（项目 `个人研发/vk-local`）

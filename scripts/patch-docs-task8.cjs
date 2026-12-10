// Task 8 docs：AGENTS.md + PRD 状态更新
const fs = require("fs");
const path = require("path");
const root = path.resolve(__dirname, "..");
let fail = (x) => { console.error("PATCH FAIL: " + x); process.exit(1); };

let a = fs.readFileSync(path.join(root, "AGENTS.md"), "utf8").replace(/\r\n/g, "\n");

// 1. M2 行 → 已交付
const oldM2 = "- **M2（远期）**：双向同步，完整 local-first（同步引擎按 `updated` 逐字段合并）";
const newM2 = "- **M2（已交付，2026-12-10）**：双向同步——查看窗离线可编辑（完成/改期/改标题/放弃修改），本地 editlog op 队列秒级生效显示；同步引擎每字段三方合并（base vs 本地新值 vs 服务器现值，时间戳后者胜、2s 内偏差归本地），有未推 op 强制全量拉取（绝不盲推），`POST /api/v1/tasks/{id}` 全三字段推送（省略 due_date＝显式清空——实测）。设计文档：`docs/superpowers/specs/2026-12-10-m2-bidirectional-sync-design.md`";
if (!a.includes(oldM2)) fail("m2-line");
a = a.replace(oldM2, newM2);

// 2. API 事实补录
const oldFacts = "- `s=` 与 `filter=` 官方明确不能同请求组合";
const newFacts = `- \`s=\` 与 \`filter=\` 官方明确不能同请求组合
- **更新任务 \`POST /api/v1/tasks/{id}\` 部分字段语义（2026-12-10 实测）**：只发 \`title\`/\`done\` 各自生效、双字段单请求亦生效；**但省略 \`due_date\` = 显式清空**（其它字段省略不变）——推送载荷必须带全三字段（镜像行打底＋op 覆盖）。\`due_date: null\` 清除生效，服务器回显零日期占位；\`+08:00\` 值会被服务器归一化为 UTC \`Z\` 存储
- **服务器时钟略快于本机（2026-12-10 验收实锤）**：本地刚做的编辑在同秒比较中会被判负丢弃——合并引擎带 2s 偏差容忍窗（本地 ts+2s ≥ 服务器 updated 即本地胜）
- \`POST /api/v1/tasks/{不存在id}\` → 404；\`DELETE /api/v1/tasks/{id}\` → 200（客户端 404 = 丢 op 清镜像行并落 bootlog）`;
if (!a.includes(oldFacts)) fail("facts");
a = a.replace(oldFacts, newFacts);

// 3. 日常驱动行补 0.2.0
const oldDaily = "**安装版**：`D:\\001_program_exe\\vk-local\\vk-local.exe`（2026-12-10 装 v0.1.0 Tauri 版，桌面＋开始菜单快捷方式；数据同 `%APPDATA%\\com.vk.local`）。旧 Electron 安装（`D:\\001_program_exe\\VikunjaClient\\vk-local`）已于同日卸载。开发时跑 debug 版前先退出安装版（热键互斥）";
const newDaily = "**安装版**：`D:\\001_program_exe\\vk-local\\vk-local.exe`（2026-12-10 装 v0.1.0 Tauri 版，桌面＋开始菜单快捷方式；数据同 `%APPDATA%\\com.vk.local`）。**v0.2.0（M2）安装包已出**：`src-tauri\\target\\release\\bundle\\nsis\\vk-local_0.2.0_x64-setup.exe`，待人工审核后安装。旧 Electron 安装（`D:\\001_program_exe\\VikunjaClient\\vk-local`）已于同日卸载。开发时跑 debug 版前先退出安装版（热键互斥）";
if (!a.includes(oldDaily)) fail("daily");
a = a.replace(oldDaily, newDaily);

// 4. M1 遗留小项清单刷新
const oldMinors = `## M1 遗留小项（2026-12-10 验收审查延期的 minors，不阻塞；M2 顺手可捡）

- 健壮性：补投 sent 返回丢本地 id（结果对不上具体 outbox 行）；config 空串/null 边界未守护；配置写盘失败仍报保存成功；outbox open 失败静默（托盘在但录入必败）；退出不 checkpoint WAL；失败 streak 双计（手动触发与调度两路都 +1）；直投失败路径无组件级测试
- 界面：\`ui/index.html\` 仍是占位文字；view.html 资源引用路径表述不一致（风格）；时间组内任务未按 due 排序
- 热键被占用无气泡提示（仅菜单入口降级）
- 验收时已把原清单里的「status!=200 vs 2xx」升级为真 bug 修复（d3a4e4f），不在本清单`;
const newMinors = `## M1 遗留小项处置结果（2026-12-10 M2 顺手捡拾完毕）

- ✅ 已捡：补投 sent 带本地 id（flush 结果 \`(local,server)\` 对＋bootlog）；config 空串/null 守护；配置写盘失败如实报错；退出 checkpoint WAL（quit 路径显式 close）；\`ui/index.html\` 真实说明；view.html 相对引用；组内排序（due 升序/同日按 title/none 按 title/pending 按 createdAt）；托盘 tooltip 热键占用提示；直投失败组件级测试（capture_direct 抽取）
- ✅ 核实不修：失败 streak「双计」——不实。try_flush_inner 唯一 +1 位点，手动/调度并发由 flushing 标志串行化，两轮失败 +2 是两轮真实计数
- ⚠️ 仍遗留：outbox open 失败静默（托盘在但录入必败——开库失败的错误只进 bootlog，无托盘提示）；时间组内「按 due 排序」在单一日历日组内不可观察，实际收益在项目视图列表（已按 due 排序）`;
if (!a.includes(oldMinors)) fail("minors");
a = a.replace(oldMinors, newMinors);

fs.writeFileSync(path.join(root, "AGENTS.md"), a);

let p = fs.readFileSync(path.join(root, "vk-local-需求文档.md"), "utf8").replace(/\r\n/g, "\n");
const oldStatus = "| 状态 | M0 已交付（2026-12-09，Tauri 版）；M1 已交付（2026-12-10，本地镜像/离线查看） |";
const newStatus = "| 状态 | M0 已交付（2026-12-09，Tauri 版）；M1 已交付（2026-12-10，本地镜像/离线查看）；M2 已交付（2026-12-10，双向同步/离线编辑，待人工审核后安装 0.2.0） |";
if (!p.includes(oldStatus)) fail("prd-status");
p = p.replace(oldStatus, newStatus);
fs.writeFileSync(path.join(root, "vk-local-需求文档.md"), p);

console.log("docs patched");

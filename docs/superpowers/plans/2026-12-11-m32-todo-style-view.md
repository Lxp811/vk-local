# M3.2 view 窗 To Do 化 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** view 窗从「双标签＋致密暗列表」重排为 Microsoft To Do 形态：常驻侧栏（智能清单＋项目树）、渐变头图、日期分区、⏳/已完成沉底、底部常驻添加框；M1–M3.1 全部交互平移保留。

**Architecture:** 纯前端重排（view.html/view.js 重写）＋ view_data 加一个字段；grouping.mjs（node 测试面）不动，assembleView 七组全用作分区。所有 IPC 契约不变（quick_add/edit_task/delete_task/create_project/capture_projects/open_quickadd 原样）。

**Tech Stack:** 原生 HTML/CSS/JS（零依赖，编译期嵌入，改 ui 需重新 cargo build）。

**Spec:** `docs/superpowers/specs/2026-12-11-m32-todo-style-view-design.md`（验收真相 = 定案 mockup 暗色图：`.superpowers/brainstorm/702-1796968981/content/recommend-form-theme.html`）

## Global Constraints

- 改 Rust 前杀 vk-local 进程；`ui/` 改动要重新 `cargo build` 才生效
- **不许吞用户输入**：底部添加框 `#addInput` 必须活在重渲染区（#taskList）之外，`render()` 只重建 `#taskList`/侧栏计数/band 文案（沿用 M2 的 title-input defer 守卫防内联编辑被打断）
- M1–M3.1 交互语义一概不变：编辑即 op、404 重定向、右键菜单上下文、删除确认、拖拽 no-op 判定
- 分区顺序与配色以 mockup 为准（日期分区 → ⏳ 琥珀 → 已完成 ✓ 划线淡显）
- 测试：`cargo test --manifest-path src-tauri/Cargo.toml` 全绿；`node --check ui/view.js ui/quick-add.js`；grouping.mjs 既有 node 测试不动
- 提交 `feat(m3.2)/fix(m3.2)/chore(m3.2)` 前缀

## Review Focus

1. **离线完成不蒸发**：已完成（待同步）分区在所有视图可见、划线淡显，「放弃本地修改」撤销入口可达——M2 行为回归线
2. **⏳ 行归属**：projectId=null 的行（离线默认目标）经 defaultProjectId 归入默认项目节点；未解析时只在智能清单 ⏳ 区可见（绝不静默丢失）
3. **添加框不吞字**：render() 重建 #taskList 期间 #addInput 焦点与内容不受扰（常驻区外置）
4. **拖拽目标迁移**：drop 目标全部在侧栏树节点上；拖到智能清单区无效且无残留高亮
5. **mockup 对照**：侧栏宽/头图/分区顺序/圆勾/行距按定案图；双标签彻底消失

---

### Task 1: view_data 加 defaultProjectId

**Files:**
- Modify: `src-tauri/src/lib.rs`（ViewData 结构 + view_data 命令）
- Test: `src-tauri/src/lib.rs`（新增 mod view_data_tests）

**Interfaces:**
- Produces: `view_data` 返回值新增 `"defaultProjectId": number|null`（serde camelCase，值 = App.project_id 即已解析默认项目；未解析 = null）。Task 2 的 ⏳ 归属路由依赖此字段。

- [ ] **Step 1: 写失败测试**

```rust
#[cfg(test)]
mod view_data_tests {
    use super::*;
    // ViewData 序列化必须带 defaultProjectId（camelCase）——前端 ⏳ 归属路由的契约
    #[test]
    fn view_data_serializes_default_project_id() {
        let vd = ViewData { tasks: vec![], pending: vec![], projects: vec![], last_sync_ok: true, last_sync_at: None, last_sync_error: None, default_project_id: Some(5) };
        let v = serde_json::to_value(&vd).unwrap();
        assert_eq!(v["defaultProjectId"], serde_json::json!(5));
        let vd2 = ViewData { default_project_id: None, ..其他字段同上 };
        assert!(serde_json::to_value(&vd2).unwrap()["defaultProjectId"].is_null());
    }
}
```

- [ ] **Step 2: 跑测试确认失败** — `cargo test view_data_serializes` → 编译失败（无此字段）

- [ ] **Step 3: 实现** — ViewData 加 `pub default_project_id: Option<i64>`；view_data 命令的每个构造点填 `default_project_id: st.project_id`（ early-return 分支填 None）

- [ ] **Step 4: 跑测试确认通过** — `cargo test` 全绿

- [ ] **Step 5: Commit** — `git add src-tauri/src/lib.rs && git commit -m "feat(m3.2): view_data exposes defaultProjectId"`

### Task 2: view.html 骨架重写＋样式＋窗口尺寸

**Files:**
- Modify: `ui/view.html`（body 骨架与全部样式重写；duePop/projPop/ctxMenu 三个弹层原样平移）
- Modify: `src-tauri/tauri.conf.json`（view 窗 width 860 / height 620）

**Interfaces:**
- Produces（Task 3 的 JS 绑定契约，id 不可改名）: `#side`（含 `#smartNav` 三个 `button.nav-item[data-view]`、项目区头 `#addProj` 按钮、`#projTree`）、`#band`（`#bandTitle` `#bandSub` `#syncinfo` `#refresh`）、`#taskList`（重渲染区）、`#addBar>#addInput`（常驻区）。弹层 id 不变：`#duePop/#projPop/#ctxMenu` 及其内部 id 全保留。
- Produces（样式类，暗色家族）: `body`=1e2430；侧栏=171c26；nav 选中=2b3852/9cc0ff；band 渐变蓝（`.band-myday/.band-planned/.band-all` 三档）；分区标题类 `.sec-sec`（逾期红/今天绿/其余灰/`.sec-pend` 琥珀）；任务行 `.tdo-row`+圆勾 `.tdo-chk(.on)`+划线淡显 `.done`；⏳ 行复用 pending-item 语汇但琥珀化。

- [ ] **Step 1: 重写 view.html**——按 spec §三 ASCII 骨架：侧栏（vk-local 标题、智能清单三项、项目区头＋＋按钮、projTree 容器）＋主区（band＋taskList＋addBar）＋三弹层原样内联；样式按 Interfaces 类名重写（圆勾 17px、行距放宽、hover 淡底、分区标题小号大写风）；保留 `contextmenu` preventDefault 行
- [ ] **Step 2: tauri.conf.json** view 窗 860×620
- [ ] **Step 3: 验证** — `cargo build --manifest-path src-tauri/Cargo.toml` 成功（此时 view.js 还是旧逻辑，允许渲染残缺，只验证嵌入编译不炸）
- [ ] **Step 4: Commit** — `git commit -m "feat(m3.2): view.html To Do skeleton + dark To Do styles"`

### Task 3: view.js 渲染重排（核心）

**Files:**
- Modify: `ui/view.js`（渲染层重排；既有交互回调平移）

**Interfaces:**
- Consumes: Task 1 的 `defaultProjectId`；Task 2 的全部 id/class 契约；grouping.mjs `assembleView`（七组：pending/done/overdue/today/tomorrow/later/none）不变
- Produces: 选择状态 `sel = {kind:"smart", id:"myday"|"planned","all"} | {kind:"proj", id:number}`（默认 myday）；渲染函数 `renderSidebar/renderBand/renderList`；分区路由规则（见 Step 1）

- [ ] **Step 1: 状态与路由**——`sel` 替换旧 `view/selectedProject` 双变量。分区路由（唯一事实来源）：
  - `myday`：日期分区取 groups.overdue+groups.today；⏳=全部 pending；done=groups.done
  - `planned`：日期分区=overdue/today/tomorrow/later/none；⏳=全部 pending；done=groups.done
  - `all`：全部未完成**平铺**（sortDueTitle，项目名进 meta）＋⏳＋done
  - `proj`：aggregateTasks(sel.id) 子树（sortDueTitle）＋⏳=pending 中 `projectId∈子树 || (projectId==null && data.defaultProjectId∈子树)` ＋done=groups.done 中同子树过滤
  - 每视图分区顺序：日期分区 → ⏳（琥珀）→ 已完成（划线淡显）
- [ ] **Step 2: renderSidebar**——智能清单三项（icon+名+计数：myday=overdue+today 行数，planned=日期分区总数，all=全部未完成数；⏳/done 不计入）＋项目树（现 renderTree 平移，selected 高亮改按 sel）；`#projTree` 的 click 选中、dragover/drop/dragleave 委托**原样保留**（drop 目标即侧栏节点）
- [ ] **Step 3: renderBand/renderList**——band 按 spec 视图表（标题/副行/渐变类/refresh+syncinfo 驻右）；renderList 只重建 `#taskList`（renderTaskItem 平移，meta 规则：myday/planned 带 「📅 日期 · 项目名」，proj 视图不带项目名）；`renderDeferred` 守卫（.title-input 编辑中跳过）沿用
- [ ] **Step 4: 添加框**——`#addInput` keydown Enter（isComposing 守卫）→ `invoke("quick_add", {title, projectId: sel.kind==="proj" ? sel.id : undefined})` → 清空 → `pull()`（离线也立即见 ⏳ 行）；placeholder「＋ 添加任务，回车即记」
- [ ] **Step 5: 事件平移核对**——`$("main")` click/change 委托改挂 `#taskList`（done-chk/due-chip/discard-link/task-title 选择器不变）；contextmenu 的 `inList` 判据改 `#taskList`；openProjPop 由 `#addProj` 触发，父级默认=`sel.kind==="proj" ? sel.id : "0"`；`pull/listen(mirror-updated)/refresh` 逻辑不动
- [ ] **Step 6: 验证** — `node --check ui/view.js`；`cargo build --manifest-path src-tauri/Cargo.toml`；grouping.mjs 既有 node 测试跑一遍保持全绿
- [ ] **Step 7: Commit** — `git commit -m "feat(m3.2): view.js To Do render pipeline (sidebar/band/sections/add bar)"`

### Task 4: 真机验收＋收尾

**Files:**
- Modify: `docs/superpowers/specs/2026-12-11-m32-todo-style-view-design.md`（状态行）
- Modify: `AGENTS.md`（M3.2 行）、版本 `0.3.2`（Cargo.toml/tauri.conf.json）

- [ ] **Step 1: 全套件** — `cargo test` 全绿（grouping node 测试不回归）
- [ ] **Step 2: debug exe 对照 mockup 验收**——Review Focus 1–5 逐条＋spec §七清单（侧栏三项内容/项目树聚合/⏳琥珀沉底/已完成分区撤销可达/添加框在线直投+离线入队/拖拽到侧栏节点/右键菜单/内联编辑/改期/完成/删除不回归/860×620 不破版）
- [ ] **Step 3: 文档收尾**——spec 状态改已交付、AGENTS.md 补 M3.2 行、版本 0.3.2
- [ ] **Step 4: Commit + 打包** — `git commit -m "chore(m3.2): v0.3.2 delivered"` → `pnpm dist` → 静默安装 → 交给用户复核

# 根目录清污与文件管理规范化 实施计划

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 清理根目录垃圾文件、加固 .gitignore、收编调试配置，使 git status 在调试开始前干净且不再积累噪音。

**Architecture:** 纯文件/git 操作＋一处 dev-sync.ps1 排除逻辑改动＋AGENTS.md 文档补录。不移动任何代码文件，不改打包配置与 JS 代码。

**Tech Stack:** git、PowerShell 5.1（dev-sync.ps1）

**Spec:** `docs/superpowers/specs/2026-12-08-root-cleanup-design.md`

## Global Constraints

- dev-sync.ps1 保持 ASCII-only（pwsh -File 按 ANSI 读无 BOM UTF-8，中文会炸解析器）
- 不移动/不修改任何代码文件（main.cjs、preload.cjs、UI 文件、electron-builder.yml）
- `bootlog.txt`、`electron-dist/` 保留在磁盘，仅从 git 视野消失
- 仓库路径含空格，命令中路径加引号
- 提交纪律：每单元一提交，`feat:/fix:/docs:/chore:` 前缀；提交信息结尾加 `Co-Authored-By: Claude Code <noreply@anthropic.com>`
- 设计文档写的「一个 chore 提交」按项目提交纪律细化为多个前缀提交（docs/chore/fix 各归其位），此为已定偏差

## Review Focus

按影响排序的未覆盖失败模式（每行的验证命令已放入对应任务的步骤）：

1. `*.txt` 通配误伤未来合法 .txt 文档 → 期望：需要入库时加 `!例外` 行；Task 2 用 `git check-ignore` 钉住 bootlog.txt 被忽略且磁盘仍在。
2. dev-sync 通配过滤误伤（未来合法 .txt 资源被排除出运行目录）→ 期望：run 目录含全部应用文件；Task 4 实跑后逐项检查产物。
3. dev-sync 编辑破坏 ASCII-only 约束 → 期望：无任何非 ASCII 字节；Task 4 用 grep 验证。
4. electron-dist 被误删或误入库 → 期望：磁盘存在且被忽略；Task 2 双重验证。
5. .gitignore 重写后编码变化（去 BOM）导致忽略规则失效 → 期望：bootlog.txt 从 git status 消失；Task 2 验证。

---

### Task 1: 提交设计文档与实施计划

**Files:**
- Commit: `docs/superpowers/specs/2026-12-08-root-cleanup-design.md`（已存在）
- Commit: `docs/superpowers/plans/2026-12-08-root-cleanup.md`（本文件）

- [ ] **Step 1: 提交两份文档**

```bash
cd "e:/001_program_code/258_Ai_work/001_Vikunja_exe"
git add docs/superpowers/specs/2026-12-08-root-cleanup-design.md docs/superpowers/plans/2026-12-08-root-cleanup.md
git commit -m "docs: root-cleanup spec and implementation plan" -m "Co-Authored-By: Claude Code <noreply@anthropic.com>"
```

- [ ] **Step 2: 验证提交成功**

Run: `git log --oneline -1`
Expected: 最新提交为 `docs: root-cleanup spec and implementation plan`

---

### Task 2: .gitignore 加固＋根目录垃圾清理

**Files:**
- Modify: `.gitignore`（整文件重写）
- Delete (tracked): `boot-err.txt`、`err.txt`、`out.txt`、`package.json.bak`
- Delete (untracked): `perr.txt`、`perr2.txt`、`perr3.txt`

**Interfaces:**
- Produces: 忽略规则 `*.txt`、`*.log`、`electron-dist/`——后续任务的 git status 验证都依赖它生效

- [ ] **Step 1: 重写 .gitignore**（Write 工具整文件替换，无 BOM）

```gitignore
node_modules/
dist/
release/
electron-dist/
.env
*.log
*.txt
```

- [ ] **Step 2: 删除已跟踪垃圾**

```bash
cd "e:/001_program_code/258_Ai_work/001_Vikunja_exe"
git rm boot-err.txt err.txt out.txt package.json.bak
```

Expected: 4 个文件删除并进入暂存区

- [ ] **Step 3: 删除未跟踪垃圾**

```bash
cd "e:/001_program_code/258_Ai_work/001_Vikunja_exe"
rm perr.txt perr2.txt perr3.txt
```

- [ ] **Step 4: 验证忽略规则生效且证据未丢**

```bash
cd "e:/001_program_code/258_Ai_work/001_Vikunja_exe"
git status --porcelain
git check-ignore bootlog.txt electron-dist && ls bootlog.txt && ls electron-dist/electron.exe
```

Expected: porcelain 输出只含 `.gitignore` 修改、4 个 `D` 删除，唯一 `??` 条目为 `.vscode/`（由 Task 3 收编）；check-ignore 输出两个路径；bootlog.txt 与 electron.exe 磁盘仍存在

- [ ] **Step 5: 提交**

```bash
cd "e:/001_program_code/258_Ai_work/001_Vikunja_exe"
git add .gitignore
git commit -m "chore: remove root junk files, harden .gitignore" -m "Co-Authored-By: Claude Code <noreply@anthropic.com>"
```

---

### Task 3: 收编调试配置 .vscode/launch.json

**Files:**
- Commit: `.vscode/launch.json`（已存在，今天新建的调试入口）

**Interfaces:**
- Consumes: `.gitignore` 不含 `.vscode` 规则（Task 2 产物）
- Produces: launch.json 入库，`app-debug`/`test-*` 六个调试配置受版本控制

- [ ] **Step 1: 提交**

```bash
cd "e:/001_program_code/258_Ai_work/001_Vikunja_exe"
git add .vscode/launch.json
git commit -m "chore: track .vscode/launch.json debug config" -m "Co-Authored-By: Claude Code <noreply@anthropic.com>"
```

- [ ] **Step 2: 验证**

Run: `git ls-files .vscode`
Expected: 输出 `.vscode/launch.json`

---

### Task 4: dev-sync.ps1 排除名单瘦身＋实跑验证

**Files:**
- Modify: `dev-sync.ps1:18-21`（排除名单）与 `dev-sync.ps1:32`（过滤逻辑）

**Interfaces:**
- Consumes: Task 2 的 `*.txt`/`*.log` 语义（脚本内自行实现通配，与 .gitignore 无运行时耦合）
- Produces: 排除逻辑 = 目录名单（`node_modules` `.git` `.superpowers` `release` `.vscode`）＋通配（`*.txt` `*.log`）；`$keepNames` 不变

- [ ] **Step 1: 修改排除名单（18-21 行区域）**

```powershell
$keepNames = @('electron-dist', 'node_modules')
$excludeNames = @('node_modules', '.git', '.superpowers', 'release', '.vscode')
$excludePatterns = @('*.txt', '*.log')
```

- [ ] **Step 2: 修改同步过滤逻辑（32 行 foreach）**

```powershell
foreach ($item in (Get-ChildItem $src -Force | Where-Object {
  $n = $_.Name
  ($n -notin $excludeNames) -and (@($excludePatterns | Where-Object { $n -like $_ }).Count -eq 0)
})) {
  Copy-Item $item.FullName (Join-Path $run $item.Name) -Recurse -Force -ErrorAction SilentlyContinue
}
```

- [ ] **Step 3: 验证 ASCII-only**

```bash
cd "e:/001_program_code/258_Ai_work/001_Vikunja_exe"
grep -nP '[^\x00-\x7F]' dev-sync.ps1 || echo ASCII-OK
```

Expected: `ASCII-OK`（无任何非 ASCII 输出行）

- [ ] **Step 4: 实跑同步（不带 -Launch）**

Run: `powershell -File dev-sync.ps1`（timeout ≥ 5 分钟，需复制 ~250MB electron-dist）
Expected: stdout 末行为 `synced -> C:\Users\24207\AppData\Local\vk-local-run\run-<时间戳>` 且无报错

- [ ] **Step 5: 检查 run 目录产物**

用上一步打印的路径（下称 `<run>`）：

```bash
ls "C:/Users/24207/AppData/Local/vk-local-run/<run>"
```

Expected: 含 `main.cjs`、`preload.cjs`、`src`、`assets`、`remind`、`test`、`docs`、`tools`、`package.json`、`electron-dist`、`node_modules`；**不含**任何 `*.txt`、`*.log`、`.vscode`、`.git`、`release`

- [ ] **Step 6: 提交**

```bash
cd "e:/001_program_code/258_Ai_work/001_Vikunja_exe"
git add dev-sync.ps1
git commit -m "fix(dev-sync): wildcard log excludes, skip .vscode in sync" -m "Co-Authored-By: Claude Code <noreply@anthropic.com>"
```

---

### Task 5: AGENTS.md 补录＋终验

**Files:**
- Modify: `AGENTS.md`（环境事实表，追加两行）

**Interfaces:**
- Consumes: Task 2-4 的既成事实（规则与行为），仅做文档记录

- [ ] **Step 1: 在「环境事实」表 `| 账号 |` 行之后追加两行**

```markdown
| electron-dist/ | 仓库根的 electron 运行副本，VSCode 调试配置 app-debug（.vscode/launch.json）依赖；勿删，.gitignore 已忽略不入库 |
| 调试日志 | 根目录 `*.txt`、`*.log` 一律不入库（.gitignore 通配），探针输出（如 bootlog.txt）留磁盘即可 |
```

- [ ] **Step 2: 提交**

```bash
cd "e:/001_program_code/258_Ai_work/001_Vikunja_exe"
git add AGENTS.md
git commit -m "docs: record electron-dist and debug-log conventions in AGENTS.md" -m "Co-Authored-By: Claude Code <noreply@anthropic.com>"
```

- [ ] **Step 3: 终验（对照设计文档验收标准）**

```bash
cd "e:/001_program_code/258_Ai_work/001_Vikunja_exe"
git status --porcelain; echo "---"; git ls-files | grep -E '\.txt$|\.bak$'; echo "---"; ls bootlog.txt electron-dist/electron.exe
```

Expected: porcelain 输出为空（工作树全净）；ls-files 过滤无输出（垃圾已不在库）；bootlog.txt 与 electron.exe 磁盘仍在

---

## Self-Review 记录

- 规格覆盖：设计「已定的做法」5 条 → Task 2（做法1/2）、Task 3（做法3）、Task 4（做法4）、Task 5（做法5）；验收 3 条 → 各任务验证步骤＋Task 5 Step 3。无缺口。
- 步骤唯一性：每步只写一件事（一条命令或一段确定内容），无 TBD/含糊措辞。
- 命名一致性：`excludeNames`/`excludePatterns`/`keepNames` 与现脚本变量命名风格一致；`.vscode` 出现于 Task 4 名单且 Task 3 已入库，语义不冲突（入库≠同步到运行目录）。
- 比例：计划约 190 行 vs 设计 60 行，改动本身多为命令，符合粒度要求。

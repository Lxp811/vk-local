# 根目录清污与文件管理规范化（设计）

日期：2026-12-08 ｜ 状态：待批准 ｜ 规模：小改动

## 意图与为什么

下一步是调试程序。先把文件管理规范化：消除 git status 噪音、防止 250MB
electron 运行副本误入库、把调试入口配置（.vscode/launch.json）收进版本库。
干净的工作树让调试期间产生的日志/改动一目了然。

## 目标

- git status 只反映真实改动，不出现调试日志和构建副本
- 调试配置（launch.json）入库，不怕丢
- dev-sync.ps1 排除名单与实际文件状况一致

## 非目标

- 不移动任何代码文件（main.cjs/preload/UI 平铺在根目录维持现状）
- 不改打包配置（electron-builder.yml）、不改任何 JS 代码

## 反目标

- 不删 `bootlog.txt`（2026-12-08 启动探针输出，是调试的证据）
- 不删 `electron-dist/`（launch.json `app-debug` 依赖它）

## 约束

- dev-sync.ps1 保持 ASCII-only（pwsh -File ANSI 读取坑）
- 本仓库路径含空格，脚本引用路径加引号

## 方案（已选定 A）

- **A. 清污＋加固 .gitignore（选定）**：不动物理结构，只删垃圾、补忽略规则、
  收编调试配置。打包/dev-sync/调试零风险，立即可开始调试。
- **B. 目录重组（否决）**：UI 文件挪进 renderer/ 等。要动 package.json main、
  electron-builder.yml、main.cjs 相对路径，且需重新验证打包——调试前不值得。

## 已定的做法

1. **.gitignore 加固**：新增 `electron-dist/`、`*.txt`（通配替代 `perr*.txt`，
   一并覆盖未来一切调试日志）；保留 `*.log`。
2. **删垃圾**：`git rm` 已跟踪的 `boot-err.txt`、`err.txt`、`out.txt`、
   `package.json.bak`；直接删除未跟踪的 `perr.txt`、`perr2.txt`、`perr3.txt`。
   `bootlog.txt` 留在磁盘（被 `*.txt` 覆盖后不再出现在 git status）。
3. **收编调试配置**：提交 `.vscode/launch.json`。
4. **dev-sync.ps1 瘦身**：排除名单从逐个文件名改为 `*.txt` / `*.log` 通配，
   防止未来新日志名再漏。改完跑一次 `powershell -File dev-sync.ps1`
   （不带 -Launch）验证同步产物正确（有 main.cjs/src/electron-dist，无 *.txt）。
5. **AGENTS.md 补两条环境事实**：electron-dist/ 是 app-debug 的运行副本
   （勿删、不入库）；调试日志 *.txt/*.log 一律不入库。

## 验收（运行验证，非单元测试）

- `git status` 干净（无未跟踪残留）
- `git ls-files` 不再含上列垃圾文件
- `dev-sync.ps1` 跑通且 run 目录内容正确

## 提交

一个提交：`chore: clean root junk, harden .gitignore, track debug config`

# 开发同步脚本：把源码同步到 D 盘运行目录并（可选）启动。
# 背景：E: 卷上真 Electron 模式会秒死（C/D 正常，疑似卷级过滤驱动），仓库又在 E:，
# 所以运行副本放 D:\vk-local-run。注意：robocopy 在本环境对 D: 目标会 ERROR 5，
# 因此用 Copy-Item 实现镜像。用法：
#   powershell -File dev-sync.ps1          # 只同步
#   powershell -File dev-sync.ps1 -Launch  # 同步并启动
param([switch]$Launch)
$ErrorActionPreference = 'Stop'
$src = $PSScriptRoot
$run = 'D:\vk-local-run'
$excludeNames = @('node_modules', '.git', '.superpowers', 'release',
  'perr.txt', 'perr2.txt', 'perr3.txt', 'boot-err.txt', 'out.txt', 'electron-debug.log')

# 1. 清空运行目录顶层，整树复制源码（排除依赖与杂物）
New-Item -ItemType Directory -Force -Path $run | Out-Null
Get-ChildItem $run -Force -EA SilentlyContinue | Remove-Item -Recurse -Force
foreach ($item in (Get-ChildItem $src -Force | Where-Object { $_.Name -notin $excludeNames })) {
  Copy-Item $item.FullName (Join-Path $run $item.Name) -Recurse -Force
}

# 2. electron 二进制（只复制 dist，运行时不走 npm 布局）
Remove-Item "$run\electron-dist" -Recurse -Force -ErrorAction SilentlyContinue
Copy-Item "$src\node_modules\electron\dist" "$run\electron-dist" -Recurse -Force

# 3. better-sqlite3（v13 自带全平台 prebuilds，无需 rebuild；复制用解析后的真实路径）
New-Item -ItemType Directory -Force -Path "$run\node_modules" | Out-Null
$bsReal = (Resolve-Path "$src\node_modules\better-sqlite3").Path
Remove-Item "$run\node_modules\better-sqlite3" -Recurse -Force -ErrorAction SilentlyContinue
Copy-Item $bsReal "$run\node_modules\better-sqlite3" -Recurse -Force

Write-Output "synced -> $run"

if ($Launch) {
  Remove-Item Env:\ELECTRON_RUN_AS_NODE -ErrorAction SilentlyContinue
  # 必须用绝对路径的 app 目录：相对 '.' + 工作目录组合会让 electron 静默 exit 0
  # --no-sandbox：本机环境下托盘/GPU 初始化需要它
  # 注意：路径变量直接传（pwsh 自动处理空格），不要手动包引号——字面引号会导致闪退 0
  # --enable-logging 必须带：无控制台启动时 stderr 句柄为空，Chromium 日志初始化会静默崩进程
  Start-Process -FilePath "$run\electron-dist\electron.exe" -ArgumentList $run, '--no-sandbox', '--enable-logging' -WorkingDirectory $run
  Write-Output 'launched'
}

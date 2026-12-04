# Dev sync: mirror repo source to D:\vk-local-run and (optionally) launch.
# WHY D:: real Electron dies instantly when executed from the E: volume (native
# 0xc0000005, WER-confirmed); C:/D: are fine. WHY Copy-Item: robocopy gets
# ERROR 5 against D: targets in this environment.
# WHY ASCII-only: powershell -File reads BOM-less UTF-8 as ANSI, Chinese
# strings break the parser. Keep this file ASCII-only.
# Usage: powershell -File dev-sync.ps1 [-Launch]
param([switch]$Launch)
$ErrorActionPreference = 'Stop'
$src = $PSScriptRoot
$run = 'D:\vk-local-run'
$excludeNames = @('node_modules', '.git', '.superpowers', 'release',
  'perr.txt', 'perr2.txt', 'perr3.txt', 'boot-err.txt', 'out.txt',
  'electron-debug.log', 'elog.txt', 'bootlog.txt')

# 1. wipe run dir top-level, copy source tree
New-Item -ItemType Directory -Force -Path $run | Out-Null
Get-ChildItem $run -Force -ErrorAction SilentlyContinue | Remove-Item -Recurse -Force
foreach ($item in (Get-ChildItem $src -Force | Where-Object { $_.Name -notin $excludeNames })) {
  Copy-Item $item.FullName (Join-Path $run $item.Name) -Recurse -Force
}

# 2. electron binary (dist only; runtime does not use npm layout)
New-Item -ItemType Directory -Force -Path "$run\electron-dist" | Out-Null
Copy-Item "$src\node_modules\electron\dist\*" "$run\electron-dist" -Recurse -Force

# 3. better-sqlite3 (v13 ships napi prebuilds for all platforms; no rebuild)
New-Item -ItemType Directory -Force -Path "$run\node_modules" | Out-Null
$bsReal = (Resolve-Path "$src\node_modules\better-sqlite3").Path
Copy-Item $bsReal "$run\node_modules\better-sqlite3" -Recurse -Force

Write-Output "synced -> $run"

if ($Launch) {
  Remove-Item Env:\ELECTRON_RUN_AS_NODE -ErrorAction SilentlyContinue
  # AV real-time scan needs time on the freshly copied 250MB binary
  Write-Output "waiting 10s for AV scan settle..."
  Start-Sleep 10
  $ok = $false
  for ($i = 1; $i -le 3 -and -not $ok; $i++) {
    # absolute app path required: relative '.' + working dir combo exits 0 silently
    # --no-sandbox: tray/GPU init needs it here; --enable-logging: logging init
    # crashes the process when stderr handle is empty on console-less launch
    $p = Start-Process -FilePath "$run\electron-dist\electron.exe" -ArgumentList $run, '--no-sandbox', '--enable-logging' -PassThru -WorkingDirectory $run
    Start-Sleep 10
    if (-not $p.HasExited) {
      $ok = $true
      Write-Output "launched (pid $($p.Id), attempt $i)"
    } else {
      Write-Output "attempt $i exited immediately (scan not settled?), retry in 30s"
      Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
      Start-Sleep 30
    }
  }
  if (-not $ok) { Write-Output 'all 3 attempts failed: wait 1 min, rerun powershell -File dev-sync.ps1 -Launch' }
}

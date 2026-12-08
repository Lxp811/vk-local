# Dev sync: mirror repo source to D:\vk-local-run and (optionally) launch.
# WHY D:: real Electron dies instantly when executed from the E: volume (native
# 0xc0000005, WER-confirmed); C:/D: are fine. WHY Copy-Item: robocopy gets
# ERROR 5 against D: targets in this environment.
# WHY ASCII-only: powershell -File reads BOM-less UTF-8 as ANSI, Chinese
# strings break the parser. Keep this file ASCII-only.
# NOTE: every Remove/Copy uses -EA SilentlyContinue (EAP=Stop would terminate
# on locked files left by a just-killed electron); electron-dist is excluded
# from step 1 (single copy in step 2, verified below).
# Usage: powershell -File dev-sync.ps1 [-Launch]
param([switch]$Launch)
$ErrorActionPreference = 'Stop'
$src = $PSScriptRoot
# Fresh dir per launch: the DSH sandbox broker pins used dirs (2nd launch
# crashes); never reuse a dir. Hardcoded base - do NOT rely on env vars
# (LOCALAPPDATA is empty in the spawned powershell child on this machine).
$run = Join-Path 'C:\Users\24207\AppData\Local' "vk-local-run\run-$(Get-Date -Format yyyyMMddHHmmss)"
$keepNames = @('node_modules')
$excludeNames = @('node_modules', '.git', '.superpowers', 'release', '.vscode', 'electron-dist')
$excludePatterns = @('*.txt', '*.log')

# 0. kill stray electron (its children release files asynchronously)
Get-Process electron -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
Start-Sleep 3

# 1. sync source tree (keep electron-dist + node_modules)
New-Item -ItemType Directory -Force -Path $run | Out-Null
Get-ChildItem $run -Force -ErrorAction SilentlyContinue |
  Where-Object { $_.Name -notin $keepNames } |
  Remove-Item -Recurse -Force -ErrorAction SilentlyContinue
foreach ($item in (Get-ChildItem $src -Force | Where-Object {
  $n = $_.Name
  ($n -notin $excludeNames) -and (@($excludePatterns | Where-Object { $n -like $_ }).Count -eq 0)
})) {
  Copy-Item $item.FullName (Join-Path $run $item.Name) -Recurse -Force -ErrorAction SilentlyContinue
}

# 2. electron binary: copy the REAL dir (pnpm top-level entries are junctions;
#    Copy-Item on a junction produces a broken partial copy - robocopy-style
#    real-content copy required)
function Resolve-RealPath($link) {
  $i = Get-Item $link -ErrorAction Stop
  if ($i.LinkType -and $i.Target) {
    $t = $i.Target
    if ($t -is [array]) { $t = $t[0] }
    return $t
  }
  return $i.FullName
}
$elecReal = Resolve-RealPath (Join-Path $src 'node_modules\electron')
# source: repo-root electron-dist is the known-good runtime (launch.json
# app-debug uses the same dir; the pnpm pkg may lack dist/ when its
# postinstall download was skipped), pnpm pkg dist is the fresh-clone fallback
$elecSrc = if (Test-Path (Join-Path $src 'electron-dist\electron.exe')) {
  Join-Path $src 'electron-dist'
} else {
  Join-Path $elecReal 'dist'
}
Remove-Item "$run\electron-dist" -Recurse -Force -ErrorAction SilentlyContinue
Copy-Item $elecSrc "$run\electron-dist" -Recurse -Force -ErrorAction SilentlyContinue
# -EA SilentlyContinue above must not hide a missing runtime: fail loudly instead
if (-not (Test-Path "$run\electron-dist\electron.exe")) {
  throw "electron runtime missing after copy (src=$elecSrc)"
}

# 3. better-sqlite3 (v13 ships napi prebuilds for all platforms; no rebuild)
New-Item -ItemType Directory -Force -Path "$run\node_modules" | Out-Null
$bsReal = Resolve-RealPath (Join-Path $src 'node_modules\better-sqlite3')
Copy-Item $bsReal "$run\node_modules\better-sqlite3" -Recurse -Force -ErrorAction SilentlyContinue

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

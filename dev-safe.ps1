# Launches SimFleet as the TEST ENVIRONMENT, next to the main (installed)
# instance, without mixing data with it. See src-tauri/src/test_env.rs.
#
# SIMFLEET_SAFE_MODE turns the test environment on and SKIPS single-instance
#                    (which is why it opens even while the main app runs).
#
# Every shared resource has its own test space:
#   · Data (database, logs, temp): %LOCALAPPDATA%\SimFleet-Pruebas\data
#     (marked with ENTORNO_DE_PRUEBAS.txt; the main app refuses to open it)
#   · WebView2 (localStorage/cookies): <data>\webview2
#   · Google Drive: msfs-addons-data.PRUEBAS.json  · Supabase: *_test tables
#   · Autostart: "SimFleet Pruebas"  · Clips: Videos\SimFleet Landings - PRUEBAS
# NOT isolated (on purpose): the real Community folder, SimConnect and Discord.
# To test batch switching (Focus, sets) without touching the real folder:
#   $env:SIMFLEET_COMMUNITY_DIR = "<folder with a copy without content>"
# To let the launch flow really open the sim: $env:SIMFLEET_REAL_SIM = "1"
#
# SimConnect (FlightBook / Best Landings) is ON by default.
# Usage:  .\dev-safe.ps1                 (SimConnect on)
#         .\dev-safe.ps1 -NoSimConnect   (no second SimConnect client;
#                                         -SinSimConnect still works)
param([Alias("NoSimConnect")][switch]$SinSimConnect)

$env:SIMFLEET_SAFE_MODE = "1"
if ($SinSimConnect) { $env:SIMFLEET_DISABLE_WATCHER = "1" } else { Remove-Item Env:SIMFLEET_DISABLE_WATCHER -ErrorAction SilentlyContinue }
# rustup installs cargo here; the terminal may not have it on PATH yet.
$cargoBin = Join-Path $env:USERPROFILE ".cargo\bin"
if ((Test-Path $cargoBin) -and ($env:PATH -notlike "*$cargoBin*")) { $env:PATH = "$cargoBin;$env:PATH" }

$state = if ($SinSimConnect) { "SimConnect OFF" } else { "SimConnect ON" }
Write-Host "==> SimFleet TEST ENVIRONMENT ($state) — data in $env:LOCALAPPDATA\SimFleet-Pruebas\data" -ForegroundColor Yellow
Set-Location $PSScriptRoot
npm run tauri dev

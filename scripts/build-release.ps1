# Clean RELEASE build of SimFleet.
#
# Why: every build leaves artifacts in src-tauri/target (deps/ with old hashes,
# 2 GB+ .lib/.pdb files, bundles); over many builds that adds up to TENS of
# GB. This script deletes the old artifacts BEFORE building (ALWAYS keeping
# the data/ folders with the database), builds the NSIS installer and keeps
# ONLY this version's installer.
#
# Usage:  powershell -File scripts/build-release.ps1
# (Development builds with `npm run tauri dev` don't use it: they keep the
#  incremental cache to build fast.)

$ErrorActionPreference = "Stop"
$root = Split-Path $PSScriptRoot -Parent
Push-Location $root
try {
    Write-Host "→ Cleaning old artifacts (keeping data/)..." -ForegroundColor Cyan
    # Deletes target_check if an ad-hoc check left it.
    Remove-Item "$root/src-tauri/target_check" -Recurse -Force -ErrorAction SilentlyContinue
    # In each target/ profile, deletes everything EXCEPT the data/ folder (database + settings).
    Get-ChildItem "$root/src-tauri/target" -Directory -ErrorAction SilentlyContinue | ForEach-Object {
        Get-ChildItem $_.FullName -Force -ErrorAction SilentlyContinue |
            Where-Object { $_.Name -ne "data" } |
            Remove-Item -Recurse -Force -ErrorAction SilentlyContinue
    }

    Write-Host "→ Building the NSIS installer..." -ForegroundColor Cyan
    npm run tauri:build -- --bundles nsis

    $nsis = "$root/src-tauri/target/release/bundle/nsis"
    $latest = Get-ChildItem "$nsis/*_x64-setup.exe" -ErrorAction SilentlyContinue |
        Sort-Object LastWriteTime -Descending | Select-Object -First 1
    # Deletes older installers, keeps only the newest.
    Get-ChildItem "$nsis/*_x64-setup.exe" -ErrorAction SilentlyContinue |
        Where-Object { $_.FullName -ne $latest.FullName } |
        Remove-Item -Force -ErrorAction SilentlyContinue

    if ($latest) {
        Write-Host "✓ Installer: $($latest.FullName)" -ForegroundColor Green
    }
}
finally {
    Pop-Location
}

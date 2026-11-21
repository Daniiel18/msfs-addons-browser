# Clean RELEASE build of SimFleet.
#
# Why: every build leaves artifacts in src-tauri/target (deps/ with old hashes,
# 2 GB+ .lib/.pdb files, bundles); over many builds that adds up to TENS of
# GB. This script deletes the old artifacts BEFORE building (ALWAYS keeping
# the data/ folders with the database), builds the NSIS installer and keeps
# ONLY this version's installer.
#
# It also bundles the real OurAirports list for this build (the repository
# keeps only its header, put back afterwards) and writes SHA256SUMS.txt next
# to the installer for scripts\publish-release.ps1.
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

    # Offline-first airports: the release ships the full dataset.
    $airports = "$root/src-tauri/resources/airports.csv"
    Write-Host "→ Downloading the OurAirports dataset..." -ForegroundColor Cyan
    Invoke-WebRequest "https://davidmegginson.github.io/ourairports-data/airports.csv" `
        -OutFile $airports -UseBasicParsing
    if ((Get-Item $airports).Length -lt 1MB -or -not (((Get-Content $airports -TotalCount 1) -replace '"', '') -like 'id,ident,type,name*')) {
        throw "The downloaded airports.csv does not look like the OurAirports dataset"
    }

    Write-Host "→ Building the NSIS installer..." -ForegroundColor Cyan
    npm run tauri:build -- --bundles nsis
    if ($LASTEXITCODE -ne 0) { throw "tauri build failed ($LASTEXITCODE)" }

    $nsis = "$root/src-tauri/target/release/bundle/nsis"
    $latest = Get-ChildItem "$nsis/*_x64-setup.exe" -ErrorAction SilentlyContinue |
        Sort-Object LastWriteTime -Descending | Select-Object -First 1
    # Deletes older installers, keeps only the newest.
    Get-ChildItem "$nsis/*_x64-setup.exe" -ErrorAction SilentlyContinue |
        Where-Object { $_.FullName -ne $latest.FullName } |
        Remove-Item -Force -ErrorAction SilentlyContinue

    if ($latest) {
        # The checksum the release publishes (the app's updater checks the one
        # GitHub computes; this file is for people downloading by hand).
        $hash = (Get-FileHash -Algorithm SHA256 $latest.FullName).Hash.ToLower()
        [System.IO.File]::WriteAllText((Join-Path $nsis "SHA256SUMS.txt"), "$hash  $($latest.Name)`n")
        Write-Host "✓ Installer: $($latest.FullName)" -ForegroundColor Green
        Write-Host "✓ SHA-256:   $hash" -ForegroundColor Green
    }
}
finally {
    # The repository keeps only the header of airports.csv.
    git -C $root checkout -- src-tauri/resources/airports.csv
    Pop-Location
}

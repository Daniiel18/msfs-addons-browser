# Publishes a built release as a DRAFT to both public repositories: the
# installer, SHA256SUMS.txt and the notes of this version from CHANGELOG.md.
# Nothing becomes public until the owner reviews each draft on GitHub and
# presses Publish there.
#
# Two repositories because installed copies look for updates in different
# places: 9.2 and later read Daniiel18/SimFleet, while 8.x, 9.0 and 9.1 read
# Daniiel18/msfs-addons-browser (its latest release, first .exe asset).
#
# Usage:  powershell -File scripts\publish-release.ps1
# Needs:  the GitHub CLI (gh), signed in with access to both repositories,
#         and a build of the current version from scripts\build-release.ps1.
param([string[]]$Repos = @("Daniiel18/SimFleet", "Daniiel18/msfs-addons-browser"))

$ErrorActionPreference = "Stop"
$root = Split-Path $PSScriptRoot -Parent

# The three version files must agree.
$version = (Get-Content "$root/package.json" -Raw | ConvertFrom-Json).version
$tauri = (Get-Content "$root/src-tauri/tauri.conf.json" -Raw | ConvertFrom-Json).version
$cargo = (Select-String -Path "$root/src-tauri/Cargo.toml" -Pattern '^version = "(.+)"' |
    Select-Object -First 1).Matches[0].Groups[1].Value
if ($version -ne $tauri -or $version -ne $cargo) {
    throw "Version files disagree: package.json $version, tauri.conf.json $tauri, Cargo.toml $cargo"
}

$nsis = "$root/src-tauri/target/release/bundle/nsis"
$installer = Join-Path $nsis "SimFleet_${version}_x64-setup.exe"
$sums = Join-Path $nsis "SHA256SUMS.txt"
if (-not (Test-Path $installer)) { throw "No installer for $version ($installer): run scripts\build-release.ps1 first" }
if (-not (Test-Path $sums)) { throw "SHA256SUMS.txt is missing next to the installer" }

# The checksum file must describe this very installer.
$hash = (Get-FileHash -Algorithm SHA256 $installer).Hash.ToLower()
if (-not (Select-String -Path $sums -SimpleMatch $hash -Quiet)) {
    throw "SHA256SUMS.txt does not match $installer"
}

# Release notes: this version's CHANGELOG section.
$changelog = Get-Content "$root/CHANGELOG.md" -Raw
$pattern = "(?ms)^## \[" + [regex]::Escape($version) + "\][^\n]*\n(.*?)(?=^## \[|\z)"
$section = [regex]::Match($changelog, $pattern)
if (-not $section.Success) { throw "CHANGELOG.md has no section for $version" }
$notes = Join-Path ([System.IO.Path]::GetTempPath()) "simfleet-notes-$version.md"
Set-Content -Path $notes -Value $section.Groups[1].Value.Trim() -Encoding UTF8

try {
    foreach ($Repo in $Repos) {
        gh release create "v$version" $installer $sums --repo $Repo --draft `
            --title "SimFleet v$version" --notes-file $notes
        if ($LASTEXITCODE -ne 0) { throw "gh release create failed in $Repo ($LASTEXITCODE)" }
        Write-Host "Draft release v$version created in $Repo. Review it on GitHub and publish it there." -ForegroundColor Green
    }
}
finally {
    Remove-Item $notes -ErrorAction SilentlyContinue
}

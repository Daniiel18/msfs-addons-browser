use std::path::PathBuf;

use crate::updater::{self, UpdateInfo};
use crate::AppState;

/// (v3.4.0) Resolves a cache directory for the installer, guaranteed
/// OUTSIDE the install folder.
///
/// **Why it matters**: in `lib.rs:init_state` we redirect `TEMP`/`TMP` to the
/// portable data dir (`<exe_dir>/data/temp/`) so that drag-drop /
/// extraction temp files do not pollute the OS `%TEMP%`.
/// BUT that means `std::env::temp_dir()` now points INSIDE the
/// install dir. When running the setup, NSIS usually cleans/overwrites
/// files in the install dir → it can clobber the installer itself
/// mid-execution. Result observed by the user: "it freezes,
/// the real installation never finishes" (v3.3.0 log).
///
/// (v3.25.0) This dir also hosts the **update orchestrator** (.ps1)
/// and its log: it has to live on a disk/dir that the installer does NOT touch,
/// because the user installs SimFleet in `D:\...\AppData\Local\SimFleet`
/// (D: drive!) and the TEMP inherited by the helper pointed inside that
/// folder; NSIS deletes/replaces it mid-install and the log/script
/// disappeared (that is why the relaunches failed silently).
///
/// Strategy (in order of preference):
///   1. `%LOCALAPPDATA%\SimFleet\updater-cache\`: user-scoped, outside
///      the install dir, writable without admin.
///   2. `%USERPROFILE%\AppData\Local\SimFleet\updater-cache\`: fallback
///      when `LOCALAPPDATA` is not exposed (rare on modern
///      Windows but defensive).
///   3. `%TEMP%` (the overridden one): last resort.
fn updater_cache_dir() -> PathBuf {
    let candidates = [
        std::env::var_os("LOCALAPPDATA")
            .map(|s| PathBuf::from(s).join("SimFleet").join("updater-cache")),
        std::env::var_os("USERPROFILE").map(|s| {
            PathBuf::from(s)
                .join("AppData")
                .join("Local")
                .join("SimFleet")
                .join("updater-cache")
        }),
    ];
    for opt in candidates.into_iter().flatten() {
        if std::fs::create_dir_all(&opt).is_ok() {
            // Write test: if the dir exists but we cannot
            // write (odd perms), we try the next one.
            let probe = opt.join(".write-probe");
            if std::fs::write(&probe, b"").is_ok() {
                let _ = std::fs::remove_file(&probe);
                return opt;
            }
        }
    }
    // Last resort: the overridden TEMP. Even with the install
    // dir bug, the system starts the setup and NSIS often
    // does complete the installation. Better than crashing.
    std::env::temp_dir()
}

/// Calls the GitHub Releases check and returns `None` if there is
/// nothing new (or if the query failed silently). Designed to be
/// invoked at app startup; the UI shows the banner only if
/// we return `Some`.
/// Are we in a LOCAL development build (not a real installation)?
/// In that case we do NOT offer updates: the NSIS installer replaces the exe
/// in the REGISTERED install path, never a binary running from
/// `target\debug` or `target\release`. So "Install" never updates
/// that binary and the banner reappears on every startup: the infinite loop
/// the user reported ("no matter how many times I hit install it shows up again").
/// Only real installations can self-update.
///
/// To test the update flow from a local build: export
/// `SIMFLEET_FORCE_UPDATE_CHECK=1`.
fn is_local_dev_build() -> bool {
    if std::env::var_os("SIMFLEET_FORCE_UPDATE_CHECK").is_some() {
        return false;
    }
    if cfg!(debug_assertions) {
        return true;
    }
    if let Ok(exe) = std::env::current_exe() {
        let p = exe.to_string_lossy().to_lowercase().replace('\\', "/");
        if p.contains("/target/debug/") || p.contains("/target/release/") {
            return true;
        }
    }
    false
}

#[tauri::command]
pub async fn check_for_update(
    state: tauri::State<'_, AppState>,
) -> Result<Option<UpdateInfo>, String> {
    if is_local_dev_build() {
        tracing::info!(
            target: "updater",
            "local development build (target/ or debug) — update check skipped to avoid the 'pending update' loop; use SIMFLEET_FORCE_UPDATE_CHECK=1 to force it"
        );
        return Ok(None);
    }
    match updater::check_latest(&state.http).await {
        Ok(info) => Ok(info),
        Err(e) => {
            // Network errors must not turn red in the UI; we already log.
            tracing::warn!("updater: check failed: {e:#}");
            Ok(None)
        }
    }
}

/// Progress report emitted by the `install_update` command. The
/// frontend listens to it on the `updater://progress` event to show
/// a bar while the setup downloads.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProgress {
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
}

/// Downloads the release installer and delegates EVERYTHING else to a
/// **single orchestrator process** (detached PowerShell). Then it closes
/// the app so the installer can replace the `.exe` on disk.
///
/// (v3.25.0) **Relaunch rewrite**: before, we launched the
/// NSIS installer and, in parallel, a helper that guessed with
/// timestamps when it had finished. That failed for 3 root causes
/// confirmed with the user's logs:
///   1. The app is installed in `D:\...\AppData\Local\SimFleet`, but
///      the helper looked for the exe in hardcoded `C:` paths
///      (`%LOCALAPPDATA%\Programs\...`) that do not exist.
///   2. The helper inherited the `TEMP` redirected to the portable data dir
///      (INSIDE the install dir on D:) and wrote its log/temp files there;
///      NSIS deletes that folder mid-install, so the log never
///      reached disk (it appeared "nonexistent") and there was no way to
///      diagnose.
///   3. Launching installer + helper in parallel = race: the helper could
///      open the OLD exe right when NSIS killed it.
///
/// The new orchestrator solves all 3:
///   · It lives and logs in `updater-cache` (C:, outside the install dir).
///   · It receives the real `current_exe()` (authority, whether C: or D:) + the PID.
///   · It is SEQUENTIAL with real waits: it waits for the app to close →
///     runs the installer with `-Wait` → confirms the exe ended up at the
///     new version → relaunches it and brings it to the front.
#[tauri::command]
pub async fn install_update(
    asset_url: String,
    auto_restart: Option<bool>,
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let auto_restart = auto_restart.unwrap_or(true);
    tracing::info!(
        target: "updater",
        "install_update requested: {} (auto_restart={})",
        asset_url, auto_restart
    );

    // (v7 fix, security) Defense in depth: we only download/execute
    // assets hosted on GitHub. `asset_url` comes from the frontend; without this
    // host validation, a URL to another domain (compromised or
    // redirected release/asset) would end in SILENT (/S) execution of an
    // arbitrary binary after closing the app. (The ideal, verifying SHA-256/signature,
    // requires publishing the hash in the release; this is the self-contained minimum.)
    let host_ok = tauri::Url::parse(&asset_url)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.to_ascii_lowercase()))
        .map(|h| h == "github.com" || h.ends_with(".githubusercontent.com"))
        .unwrap_or(false);
    if !host_ok {
        tracing::error!(target: "updater", "asset_url with UNTRUSTED host: {asset_url}");
        return Err(crate::tr!("updater.urlNotGithub"));
    }

    // The installer runs only if it matches the SHA-256 GitHub published for
    // it. The expected value comes from the release read by the backend (the
    // latest release is read again when this session has not seen it yet).
    let mut expected = updater::expected_sha256(&asset_url);
    if expected.is_none() {
        let _ = updater::check_latest(&state.http).await;
        expected = updater::expected_sha256(&asset_url);
    }
    let Some(expected) = expected else {
        tracing::error!(target: "updater", "no published SHA-256 for {asset_url}: not installed");
        return Err(crate::tr!("updater.noChecksum"));
    };

    let resp = state
        .http
        .get(&asset_url)
        .header("User-Agent", "SimFleet/updater")
        .send()
        .await
        .map_err(|e| {
            tracing::error!(target: "updater", "GET asset failed: {e:#}");
            crate::tr!("updater.downloadFailed", e = e)
        })?;
    if !resp.status().is_success() {
        return Err(crate::tr!("updater.downloadFailedHttp", status = resp.status()));
    }
    let total_bytes = resp.content_length();

    let ext = pick_installer_extension(&asset_url);
    let cache_dir = updater_cache_dir();
    let installer_path = cache_dir.join(format!("SimFleet-update.{ext}"));
    // Delete the previous version if left over from an earlier attempt.
    let _ = std::fs::remove_file(&installer_path);
    tracing::debug!(
        target: "updater",
        "installer cache dir = {} (outside the install dir)",
        cache_dir.display()
    );

    let mut file = tokio::fs::File::create(&installer_path).await.map_err(|e| {
        tracing::error!(target: "updater", "create temp failed: {e}");
        crate::tr!("updater.tempCreateFailed", e = e)
    })?;

    use futures_util::StreamExt;
    use sha2::Digest;
    use tokio::io::AsyncWriteExt;
    let mut stream = resp.bytes_stream();
    let mut downloaded: u64 = 0;
    let mut hasher = sha2::Sha256::new();
    while let Some(chunk_res) = stream.next().await {
        let chunk = chunk_res.map_err(|e| {
            tracing::error!(target: "updater", "stream chunk failed: {e}");
            crate::tr!("updater.downloadInterrupted", e = e)
        })?;
        file.write_all(&chunk).await.map_err(|e| {
            tracing::error!(target: "updater", "write chunk failed: {e}");
            crate::tr!("updater.chunkWriteFailed", e = e)
        })?;
        hasher.update(&chunk);
        downloaded += chunk.len() as u64;

        // Emit progress. If it fails, it is not fatal: we only lose a tick.
        let _ = tauri::Emitter::emit(
            &app,
            "updater://progress",
            UpdateProgress {
                downloaded_bytes: downloaded,
                total_bytes,
            },
        );
    }
    file.flush().await.map_err(|e| e.to_string())?;
    drop(file);
    let actual = format!("{:x}", hasher.finalize());
    if actual != expected {
        tracing::error!(
            target: "updater",
            "SHA-256 mismatch for {asset_url}: expected {expected}, got {actual}; installer deleted"
        );
        let _ = std::fs::remove_file(&installer_path);
        return Err(crate::tr!("updater.checksumMismatch"));
    }
    tracing::info!(target: "updater", "installer SHA-256 verified ({actual})");
    tracing::info!(
        target: "updater",
        "download complete ({} bytes) → {}",
        downloaded,
        installer_path.display()
    );

    // AUTHORITATIVE path of the exe to relaunch: the one running RIGHT NOW.
    // It resolves correctly regardless of the drive (C: or D:) because it comes
    // from `std::env::current_exe()`, not from guessed paths.
    let current_exe = std::env::current_exe().map_err(|e| {
        tracing::error!(target: "updater", "current_exe failed: {e}");
        crate::tr!("updater.currentExeFailed", e = e)
    })?;
    let exe_str = current_exe.to_string_lossy().into_owned();
    let exe_clean = exe_str
        .strip_prefix(r"\\?\")
        .unwrap_or(&exe_str)
        .to_string();

    // Launch the orchestrator (install + wait + relaunch) in a single
    // detached process. It logs to `cache_dir\relaunch.log`.
    launch_update_orchestrator(
        &cache_dir,
        &installer_path,
        ext,
        &exe_clean,
        std::process::id(),
        env!("CARGO_PKG_VERSION"),
        auto_restart,
    )
    .map_err(|e| {
        tracing::error!(target: "updater", "could not launch the orchestrator: {e}");
        crate::tr!("updater.launchInstallerFailed", e = e)
    })?;
    tracing::info!(
        target: "updater",
        "orquestador de update lanzado (exe={}, pid={}, auto_restart={})",
        exe_clean,
        std::process::id(),
        auto_restart
    );

    // Short margin for the orchestrator to start and register the PID
    // before we close. Then we close to release the .exe lock.
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    tracing::info!(target: "updater", "exit(0) — el orquestador instala y relanza");
    app.exit(0);
    Ok(())
}

/// Writes an orchestrator `.ps1` script in `cache_dir` and launches it
/// detached. The script:
///   1. Waits for the app's process (`$AppPid`) to end.
///   2. Runs the installer and **waits** for it to finish (`-Wait`).
///   3. Verifies (poll) that the exe ended up at the new version / rewritten.
///   4. Launches the new exe and brings it to the front.
///
/// It logs each step to `cache_dir\relaunch.log` (C:, stable). It is launched with
/// `-EncodedCommand` (immune to a restrictive ExecutionPolicy via GPO) and with
/// stdin/stdout/stderr to **null**; without this PowerShell inherits the invalid
/// handles of the GUI app (no console) and DIES when initializing its streams
/// (the process was created but died before executing; that was the cause of
/// the relaunch failing on any machine). It survives `exit(0)` with
/// `CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW`. `TEMP`/`TMP` → `cache_dir`
/// (the inherited one pointed to the install dir on D:, which NSIS deletes).
#[cfg(target_os = "windows")]
fn launch_update_orchestrator(
    cache_dir: &PathBuf,
    installer: &PathBuf,
    ext: &str,
    exe_path: &str,
    app_pid: u32,
    old_version: &str,
    auto_restart: bool,
) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    // (v3.27.0) WITHOUT DETACHED_PROCESS: combined with CREATE_NO_WINDOW it broke
    // the startup of powershell.exe (the process was created but died before
    // executing, not even leaving a log). CREATE_NO_WINDOW already hides it; the child
    // survives exit(0) because Windows does not kill children when the parent closes.
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let log_path = cache_dir.join("relaunch.log");
    let script_path = cache_dir.join("simfleet-update.ps1");

    // Escaping for single-quoted PowerShell strings: ' → ''.
    let esc = |s: &str| s.replace('\'', "''");
    let installer_s = esc(&installer.to_string_lossy());
    let exe_s = esc(exe_path);
    let log_s = esc(&log_path.to_string_lossy());
    let old_s = esc(old_version);
    let relaunch_lit = if auto_restart { "$true" } else { "$false" };

    // Values baked in as PowerShell variables at the start of the script;
    // avoids the fragile quoting of passing args to `-File`.
    let script = format!(
        r#"$ErrorActionPreference = 'Continue'
$AppPid = {pid}
$Installer = '{installer}'
$Ext = '{ext}'
$ExePath = '{exe}'
$OldVer = '{old}'
$Relaunch = {relaunch}
$LogPath = '{log}'

function Log($m) {{
  try {{ "$(Get-Date -Format o) [updater] $m" | Add-Content -LiteralPath $LogPath -ErrorAction SilentlyContinue }} catch {{ }}
}}
Log ("=== orchestrator start pid={{0}} ext={{1}} exe='{{2}}' oldVer={{3}} relaunch={{4}}" -f $AppPid, $Ext, $ExePath, $OldVer, $Relaunch)

# 1) Wait for the app to close (it releases the lock on the .exe).
$deadline = (Get-Date).AddSeconds(30)
while ((Get-Date) -lt $deadline) {{
  if (-not (Get-Process -Id $AppPid -ErrorAction SilentlyContinue)) {{ break }}
  Start-Sleep -Milliseconds 300
}}
if (Get-Process -Id $AppPid -ErrorAction SilentlyContinue) {{
  Log 'WARN: the app is still alive after 30s; continuing anyway'
}} else {{
  Log 'app closed'
}}

# 2) Run the installer and WAIT for it to finish.
$startInstall = Get-Date
try {{
  if ($Ext -eq 'msi') {{
    $proc = Start-Process 'msiexec.exe' -ArgumentList @('/i', ('"' + $Installer + '"'), '/quiet', '/norestart') -Wait -PassThru -ErrorAction Stop
  }} else {{
    $proc = Start-Process -FilePath $Installer -ArgumentList '/S' -Wait -PassThru -ErrorAction Stop
  }}
  Log ("installer finished exitCode={{0}}" -f $proc.ExitCode)
}} catch {{
  Log ("ERROR starting the installer: {{0}}" -f $_)
}}

if (-not $Relaunch) {{
  Log 'relaunch turned off by the user; done'
  return
}}

# 3) Confirm the exe is now the NEW version (or was rewritten). NSIS
#    sometimes returns from -Wait before releasing the file, or relaunches
#    itself; this poll covers both cases.
function NormVer($v) {{
  if (-not $v) {{ return '' }}
  $p = ($v.ToString().Trim() -split '\.')
  if ($p.Count -ge 3) {{ return ($p[0..2] -join '.') }}
  return $v.ToString().Trim()
}}
$oldNorm = NormVer $OldVer
$waitExe = (Get-Date).AddSeconds(90)
$ready = $false
while ((Get-Date) -lt $waitExe) {{
  if (Test-Path -LiteralPath $ExePath) {{
    try {{
      $item = Get-Item -LiteralPath $ExePath -ErrorAction Stop
      $verNorm = NormVer $item.VersionInfo.ProductVersion
      $isNew = ($verNorm -ne '' -and $oldNorm -ne '' -and $verNorm -ne $oldNorm)
      $isFresh = ($item.LastWriteTime -gt $startInstall)
      if ($isNew -or $isFresh) {{
        $ready = $true
        Log ("exe ready ver='{{0}}' old='{{1}}' fresh={{2}}" -f $verNorm, $oldNorm, $isFresh)
        break
      }}
    }} catch {{ Log ("error get-item: {{0}}" -f $_) }}
  }}
  Start-Sleep -Milliseconds 500
}}
if (-not $ready) {{ Log 'WARN: the updated exe was not detected within 90s; launching anyway' }}

# settle: give NSIS 1.5s to release the lock on the freshly written file.
Start-Sleep -Milliseconds 1500

# 4) Launch the new exe. Candidates: the original path + the registry's
#    InstallLocation (in case the folder changed).
$targets = New-Object System.Collections.Generic.List[string]
$targets.Add($ExePath)
try {{
  $unKeys = @(
    'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall',
    'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall',
    'HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall'
  )
  foreach ($base in $unKeys) {{
    if (Test-Path $base) {{
      Get-ChildItem $base -ErrorAction SilentlyContinue | ForEach-Object {{
        $pp = Get-ItemProperty $_.PSPath -ErrorAction SilentlyContinue
        if ($pp -and $pp.DisplayName -eq 'SimFleet' -and $pp.InstallLocation) {{
          $loc = $pp.InstallLocation.Trim().Trim('"')
          $cand = Join-Path $loc 'simfleet.exe'
          if (-not $targets.Contains($cand)) {{ $targets.Add($cand) }}
        }}
      }}
    }}
  }}
}} catch {{ Log ("registry fallback failed: {{0}}" -f $_) }}

$launched = $null
foreach ($t in $targets) {{
  if (Test-Path -LiteralPath $t) {{
    try {{
      $np = Start-Process -FilePath $t -PassThru -ErrorAction Stop
      $launched = $np
      Log ("relaunched '{{0}}' pid={{1}}" -f $t, $np.Id)
      break
    }} catch {{ Log ("failed to launch '{{0}}': {{1}}" -f $t, $_) }}
  }} else {{
    Log ("candidate does not exist: '{{0}}'" -f $t)
  }}
}}

if ($launched -ne $null) {{
  # Bring the window to the front (without this it may open behind others).
  Start-Sleep -Seconds 2
  try {{
    Add-Type -AssemblyName Microsoft.VisualBasic -ErrorAction SilentlyContinue
    [Microsoft.VisualBasic.Interaction]::AppActivate($launched.Id) | Out-Null
    Log ("foreground OK pid={{0}}" -f $launched.Id)
  }} catch {{
    Log ("foreground failed pid={{0}}: {{1}}" -f $launched.Id, $_)
  }}
}} else {{
  Log 'ERROR: no candidate could be relaunched'
}}
Log '=== orchestrator end'
"#,
        pid = app_pid,
        installer = installer_s,
        ext = ext,
        exe = exe_s,
        old = old_s,
        relaunch = relaunch_lit,
        log = log_s,
    );

    // Write the script to disk (backup + manual diagnosis).
    std::fs::write(&script_path, &script)?;

    // (v3.27.0) Launch via -EncodedCommand (base64 of UTF-16LE) instead of
    // -File: immune to a restrictive ExecutionPolicy via GPO (other
    // users' machines) and to any encoding/BOM problem of the .ps1.
    let encoded = {
        use base64::Engine;
        let utf16: Vec<u8> = script
            .encode_utf16()
            .flat_map(|u| u.to_le_bytes())
            .collect();
        base64::engine::general_purpose::STANDARD.encode(utf16)
    };

    let mut cmd = std::process::Command::new("powershell");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-EncodedCommand",
    ])
    .arg(&encoded)
    // Override of the inherited TEMP (it pointed to the install dir on D:, which NSIS
    // deletes). cache_dir lives in C:\…\SimFleet\updater-cache, stable.
    .env("TEMP", cache_dir)
    .env("TMP", cache_dir)
    // CRITICAL: null on all 3 streams. SimFleet is a GUI app with no console;
    // without this PowerShell inherits invalid handles and dies when initializing.
    .stdin(std::process::Stdio::null())
    .stdout(std::process::Stdio::null())
    .stderr(std::process::Stdio::null())
    .creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
    cmd.spawn().map(|_| ())
}

#[cfg(not(target_os = "windows"))]
fn launch_update_orchestrator(
    _cache_dir: &PathBuf,
    _installer: &PathBuf,
    _ext: &str,
    _exe_path: &str,
    _app_pid: u32,
    _old_version: &str,
    _auto_restart: bool,
) -> std::io::Result<()> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        crate::tr!("updater.autoInstallWindowsOnly"),
    ))
}

/// (04/12) The version to go back to: the newest published release older
/// than the installed one (none → the button says so).
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RollbackInfo {
    pub available: bool,
    pub version: String,
    pub release_url: String,
}

#[tauri::command]
pub async fn check_rollback(
    state: tauri::State<'_, AppState>,
) -> Result<RollbackInfo, String> {
    let found = updater::fetch_previous_release(&state.http, env!("CARGO_PKG_VERSION"))
        .await
        .map_err(|e| {
            tracing::warn!(target: "updater", "rollback check failed: {e:#}");
            crate::tr!("updater.rollbackFetchFailed")
        })?;
    Ok(match found {
        Some((tag, release_url, _)) => RollbackInfo { available: true, version: tag, release_url },
        None => RollbackInfo { available: false, version: String::new(), release_url: String::new() },
    })
}

#[tauri::command]
pub async fn rollback_to_previous(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let (tag, _release_url, asset_url) =
        updater::fetch_previous_release(&state.http, env!("CARGO_PKG_VERSION"))
            .await
            .map_err(|e| {
                tracing::error!(target: "updater", "rollback fetch failed: {e:#}");
                crate::tr!("updater.rollbackFetchFailed")
            })?
            .ok_or_else(|| crate::tr!("updater.rollbackNotFound"))?;
    tracing::info!(target: "updater", "rollback → {tag}: {asset_url}");
    install_update(asset_url, Some(true), app, state).await
}

fn pick_installer_extension(url: &str) -> &'static str {
    let lower = url.to_lowercase();
    if lower.ends_with(".msi") {
        "msi"
    } else if lower.ends_with(".msix") || lower.ends_with(".msixbundle") {
        "msix"
    } else {
        "exe"
    }
}

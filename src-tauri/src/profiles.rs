//! (05/12) One data profile per SimFleet account on this PC.
//!
//! The data folder (`<root>`) keeps what belongs to the PC: the licence
//! session (`license.bin`), logs, temp files and this registry
//! (`profiles.json`). An account's own data (database, landing clips,
//! downloads, Drive link, pilot name, photo, friends) lives in its profile:
//!
//! - the account that owned the data before profiles existed (the "owner")
//!   keeps using `<root>` itself, so nothing is moved;
//! - any other account gets `<root>/accounts/<user id>`, empty at first.
//!
//! Signing in with another account switches the profile and restarts the
//! app. Signing back in with the first one brings its data back. Nothing is
//! ever deleted here.
//!
//! The owner is decided once, the first time an account is seen after the
//! update: the pilot whose crew identity (or, failing that, licence e-mail)
//! matches the one recorded in `<root>`'s database; a `<root>` with nothing
//! to compare goes to the first account.

use std::path::{Path, PathBuf};
use std::time::Duration;

use once_cell::sync::OnceCell;
use serde::{Deserialize, Serialize};

static ROOT: OnceCell<PathBuf> = OnceCell::new();

/// Records the PC's data folder (once, at startup).
pub fn set_root(root: &Path) {
    let _ = ROOT.set(root.to_path_buf());
}

/// The PC's data folder, once known.
pub fn root() -> Option<&'static Path> {
    ROOT.get().map(PathBuf::as_path)
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Registry {
    /// Account whose data is `<root>` itself.
    pub owner: Option<String>,
    /// Account of the profile in use (kept while signed out).
    pub active: Option<String>,
}

fn registry_path(root: &Path) -> PathBuf {
    root.join("profiles.json")
}

pub fn load(root: &Path) -> Registry {
    std::fs::read(registry_path(root))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn save(root: &Path, reg: &Registry) {
    let path = registry_path(root);
    let tmp = path.with_extension("json.tmp");
    let ok = serde_json::to_vec_pretty(reg)
        .ok()
        .and_then(|b| std::fs::write(&tmp, b).ok())
        .and_then(|_| std::fs::rename(&tmp, &path).ok());
    if ok.is_none() {
        tracing::error!(target: "profiles", "could not save {}", path.display());
    }
}

/// A user id as a folder name (they are UUIDs; anything else is dropped).
fn folder_name(user: &str) -> String {
    user.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect()
}

/// The data folder of `user` (None: nobody signed in yet → `<root>`).
pub fn dir_of(root: &Path, reg: &Registry, user: Option<&str>) -> PathBuf {
    match user {
        None => root.to_path_buf(),
        Some(u) if reg.owner.as_deref() == Some(u) => root.to_path_buf(),
        Some(u) => root.join("accounts").join(folder_name(u)),
    }
}

/// Whether the account (`my_identity`, `my_email`) owns the data already in
/// `<root>`, whose database recorded `root_identity` / `root_email`.
/// `root_has_db == false`: there is nothing to own, the account takes it.
pub fn owns_root(
    root_has_db: bool,
    root_identity: Option<&str>,
    root_email: Option<&str>,
    my_identity: Option<&str>,
    my_email: Option<&str>,
) -> bool {
    if !root_has_db {
        return true;
    }
    if let (Some(r), Some(m)) = (root_identity, my_identity) {
        return r == m;
    }
    if let (Some(r), Some(m)) = (root_email, my_email) {
        return r.eq_ignore_ascii_case(m);
    }
    true
}

/// Crew identity and licence e-mail recorded in `<root>`'s database.
async fn root_marks(root: &Path) -> Option<(Option<String>, Option<String>)> {
    use sqlx::sqlite::SqliteConnectOptions;
    use sqlx::ConnectOptions;
    let path = root.join("msfs-addons.db");
    if !path.is_file() {
        return None;
    }
    let mut conn = match SqliteConnectOptions::new().filename(&path).read_only(true).connect().await {
        Ok(c) => c,
        // Unreadable: treat it as data someone owns, compared by nothing.
        Err(_) => return Some((None, None)),
    };
    let id = sqlx::query_scalar::<_, String>("SELECT value FROM settings WHERE key = 'crew_identity'")
        .fetch_optional(&mut conn)
        .await
        .ok()
        .flatten()
        .filter(|s| !s.trim().is_empty());
    let email = sqlx::query_scalar::<_, String>("SELECT value FROM settings WHERE key = 'license_email'")
        .fetch_optional(&mut conn)
        .await
        .ok()
        .flatten()
        .filter(|s| !s.trim().is_empty());
    Some((id, email))
}

/// The signed-in pilot's crew identity, asked to the server (short timeout).
async fn my_identity(root: &Path) -> Option<String> {
    let call = crate::pilot_name::rpc(root, "crew_get", serde_json::json!({}));
    match tokio::time::timeout(Duration::from_secs(8), call).await {
        Ok(Ok(v)) => v.get("identity").and_then(|i| i.as_str()).map(str::to_string),
        _ => None,
    }
}

/// Decides, once, whether `user` owns `<root>`'s data.
async fn claim_if_unowned(root: &Path, reg: &mut Registry, user: &str, email: Option<&str>) {
    if reg.owner.is_some() {
        return;
    }
    let owns = match root_marks(root).await {
        None => true,
        Some((root_id, root_email)) => {
            let mine = if root_id.is_some() { my_identity(root).await } else { None };
            owns_root(true, root_id.as_deref(), root_email.as_deref(), mine.as_deref(), email)
        }
    };
    tracing::info!(target: "profiles", "account {user}: owner of this PC's existing data = {owns}");
    if owns {
        reg.owner = Some(user.to_string());
    }
}

/// Startup: the profile folder of the signed-in account (or of the last one).
pub async fn resolve(root: &Path) -> PathBuf {
    let mut reg = load(root);
    let account = crate::licensing::stored_account();
    let user = account.as_ref().map(|a| a.0.clone()).or_else(|| reg.active.clone());
    let Some(user) = user else { return root.to_path_buf() };
    let email = account.as_ref().and_then(|a| a.1.clone());
    claim_if_unowned(root, &mut reg, &user, email.as_deref()).await;
    reg.active = Some(user.clone());
    save(root, &reg);
    let dir = dir_of(root, &reg, Some(&user));
    if let Err(e) = std::fs::create_dir_all(&dir) {
        tracing::error!(target: "profiles", "creating {}: {e}", dir.display());
    }
    tracing::info!(target: "profiles", "profile in use: {}", dir.display());
    dir
}

/// After a sign-in: the profile folder of the account that just signed in.
/// The caller restarts the app when it differs from the one in use.
pub async fn after_sign_in(user: &str, email: Option<&str>) -> Option<PathBuf> {
    let root = root()?;
    let mut reg = load(root);
    claim_if_unowned(root, &mut reg, user, email).await;
    reg.active = Some(user.to_string());
    save(root, &reg);
    let dir = dir_of(root, &reg, Some(user));
    let _ = std::fs::create_dir_all(&dir);
    Some(dir)
}

/// The signed-in account (user id of the stored lease).
pub fn current_account() -> Option<String> {
    crate::licensing::stored_account().map(|a| a.0)
}

/// Whether `user` owns this PC's original data (`<root>`).
pub fn is_owner(user: &str) -> bool {
    root().map(|r| load(r).owner.as_deref() == Some(user)).unwrap_or(false)
}

/// Closes the app and opens it again once this process is gone. Not
/// `AppHandle::restart`: that starts the new copy while this one still runs,
/// and the single-instance guard (or the WebView2 profile still in use) can
/// make the new copy quit at once, leaving no app open.
pub fn relaunch(app: &tauri::AppHandle) {
    let spawned = (|| -> std::io::Result<()> {
        let exe = std::env::current_exe()?;
        let script = format!(
            "Wait-Process -Id {pid} -ErrorAction SilentlyContinue; Start-Sleep -Milliseconds 500; Start-Process -FilePath '{exe}'",
            pid = std::process::id(),
            exe = exe.display().to_string().replace('\'', "''"),
        );
        let mut cmd = std::process::Command::new("powershell.exe");
        cmd.args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", &script]);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
            // Outside any job of the parent (so it outlives this process);
            // a job that forbids breaking away gets a plain child instead.
            if cmd.creation_flags(CREATE_NO_WINDOW | CREATE_BREAKAWAY_FROM_JOB).spawn().is_ok() {
                return Ok(());
            }
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        cmd.spawn().map(|_| ())
    })();
    match spawned {
        Ok(()) => app.exit(0),
        Err(e) => {
            tracing::error!(target: "profiles", "relaunch helper failed ({e}); restarting directly");
            app.restart();
        }
    }
}

/// Which profile the interface runs on: "" for `<root>`'s owner, else the
/// account id. The interface keeps its own saved state per profile.
#[tauri::command]
pub fn profile_id(state: tauri::State<'_, crate::AppState>) -> String {
    match root() {
        Some(r) if r != state.data_dir.as_path() => {
            state.data_dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
        }
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owner_keeps_root_and_others_get_their_own_folder() {
        let root = Path::new("C:/data");
        let reg = Registry { owner: Some("main".into()), active: None };
        assert_eq!(dir_of(root, &reg, Some("main")), root);
        assert_eq!(dir_of(root, &reg, None), root);
        assert_eq!(dir_of(root, &reg, Some("ab-12")), root.join("accounts").join("ab-12"));
        // A malformed id can't climb out of accounts/.
        assert_eq!(dir_of(root, &reg, Some("../x")), root.join("accounts").join("x"));
    }

    #[test]
    fn the_identity_recorded_in_the_data_decides_the_owner() {
        // The reported case: the database says "daniel", the e-mail was
        // overwritten by a second account's sign-in.
        assert!(owns_root(true, Some("daniel"), Some("tester@x"), Some("daniel"), Some("main@x")));
        assert!(!owns_root(true, Some("daniel"), Some("tester@x"), Some("uuid-tester"), Some("tester@x")));
        // Offline: the e-mail decides.
        assert!(owns_root(true, Some("daniel"), Some("Main@x"), None, Some("main@x")));
        assert!(!owns_root(true, None, Some("main@x"), None, Some("other@x")));
        // Nothing to compare, or no data at all: the first account takes it.
        assert!(owns_root(true, None, None, Some("x"), None));
        assert!(owns_root(false, Some("daniel"), None, Some("x"), None));
    }
}

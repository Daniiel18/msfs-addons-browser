//! Copies of the user's own files that SimFleet is about to overwrite outside
//! its data folder: GSX profiles and aircraft configs. The old file goes to
//! `<data>/backups/<kind>/<YYYYmmdd-HHMMSS>/<name>` before the new one takes
//! its place, so an install never loses the user's version.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

static ROOT: OnceLock<PathBuf> = OnceLock::new();

/// Called once at startup with SimFleet's data folder.
pub fn init(data_dir: &Path) {
    let _ = ROOT.set(data_dir.join("backups"));
}

/// Copies `src` over `dest`. When `dest` exists with other content, a copy
/// of it is kept first; if that copy cannot be made, `dest` stays as it was.
pub fn copy_over(src: &Path, dest: &Path, kind: &str) -> std::io::Result<()> {
    copy_over_in(ROOT.get().map(PathBuf::as_path), src, dest, kind).map(|_| ())
}

/// [`copy_over`] with the backup root given; returns where the old file went.
fn copy_over_in(root: Option<&Path>, src: &Path, dest: &Path, kind: &str) -> std::io::Result<Option<PathBuf>> {
    let kept = if dest.is_file() && !same_content(src, dest) {
        let root = root.ok_or_else(|| std::io::Error::other("the backup folder is not set"))?;
        let to = free_slot(&root.join(kind), dest.file_name().unwrap_or_default());
        std::fs::create_dir_all(to.parent().unwrap_or(root))?;
        std::fs::copy(dest, &to)?;
        tracing::info!(target: "backup", "{} kept in {}", dest.display(), to.display());
        Some(to)
    } else {
        None
    };
    std::fs::copy(src, dest)?;
    Ok(kept)
}

/// `<kind>/<YYYYmmdd-HHMMSS>/<name>`, or `<stamp>-2`, `-3`… when that second
/// already holds a file of that name (two versions dropped together).
fn free_slot(kind_dir: &Path, name: &std::ffi::OsStr) -> PathBuf {
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
    let mut n = 1;
    loop {
        let dir = if n == 1 { kind_dir.join(&stamp) } else { kind_dir.join(format!("{stamp}-{n}")) };
        let to = dir.join(name);
        if !to.exists() {
            return to;
        }
        n += 1;
    }
}

fn same_content(a: &Path, b: &Path) -> bool {
    matches!((std::fs::read(a), std::fs::read(b)), (Ok(x), Ok(y)) if x == y)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_users_file_is_kept_before_it_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let backups = dir.path().join("backups");
        let new = dir.path().join("new.ini");
        let dest = dir.path().join("KJFK.ini");
        std::fs::write(&new, "new").unwrap();
        std::fs::write(&dest, "mine").unwrap();

        let kept = copy_over_in(Some(&backups), &new, &dest, "gsx-profiles").unwrap().expect("a copy");
        assert_eq!(std::fs::read_to_string(&dest).unwrap(), "new");
        assert_eq!(std::fs::read_to_string(&kept).unwrap(), "mine");
        assert!(kept.starts_with(backups.join("gsx-profiles")));

        // The same file again: nothing to keep.
        assert_eq!(copy_over_in(Some(&backups), &new, &dest, "gsx-profiles").unwrap(), None);
        // A file that was not there: nothing to keep, no backup folder needed.
        let fresh = dir.path().join("EGLL.ini");
        assert_eq!(copy_over_in(None, &new, &fresh, "gsx-profiles").unwrap(), None);
        assert_eq!(std::fs::read_to_string(&fresh).unwrap(), "new");
    }

    #[test]
    fn two_backups_in_the_same_second_keep_both_files() {
        let dir = tempfile::tempdir().unwrap();
        let backups = dir.path().join("backups");
        let dest = dir.path().join("KJFK.ini");
        let (v1, v2) = (dir.path().join("v1.ini"), dir.path().join("v2.ini"));
        std::fs::write(&dest, "mine").unwrap();
        std::fs::write(&v1, "v1").unwrap();
        std::fs::write(&v2, "v2").unwrap();
        let first = copy_over_in(Some(&backups), &v1, &dest, "gsx-profiles").unwrap().unwrap();
        let second = copy_over_in(Some(&backups), &v2, &dest, "gsx-profiles").unwrap().unwrap();
        assert_ne!(first, second);
        assert_eq!(std::fs::read_to_string(&first).unwrap(), "mine");
        assert_eq!(std::fs::read_to_string(&second).unwrap(), "v1");
    }

    #[test]
    fn without_a_backup_folder_the_users_file_is_not_touched() {
        let dir = tempfile::tempdir().unwrap();
        let new = dir.path().join("new.ini");
        let dest = dir.path().join("KJFK.ini");
        std::fs::write(&new, "new").unwrap();
        std::fs::write(&dest, "mine").unwrap();
        assert!(copy_over_in(None, &new, &dest, "gsx-profiles").is_err());
        assert_eq!(std::fs::read_to_string(&dest).unwrap(), "mine");
    }
}

//! Adrenalin's statistics database (`RGStats.db`): from here it recovers the
//! game's executable on every launch. It is opened with `winsqlite3.dll`, the
//! SQLite copy that Windows ships (same as the script), without touching the journal
//! mode or anything else in the database.

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::Path;
use std::sync::OnceLock;

use anyhow::{anyhow, bail, Context};

use super::report::Report;
use super::Sim;

/// Suffix for the path of a "ghost" record that occupies the real path.
pub const GHOST_SUFFIX: &str = ".duplicado-sin-steamid";

type Db = *mut c_void;
type Stmt = *mut c_void;

struct Api {
    _lib: libloading::Library,
    open_v2: unsafe extern "system" fn(*const c_char, *mut Db, c_int, *const c_char) -> c_int,
    close: unsafe extern "system" fn(Db) -> c_int,
    prepare_v2: unsafe extern "system" fn(Db, *const c_char, c_int, *mut Stmt, *mut *const c_char) -> c_int,
    step: unsafe extern "system" fn(Stmt) -> c_int,
    finalize: unsafe extern "system" fn(Stmt) -> c_int,
    column_count: unsafe extern "system" fn(Stmt) -> c_int,
    column_text: unsafe extern "system" fn(Stmt, c_int) -> *const u8,
    column_bytes: unsafe extern "system" fn(Stmt, c_int) -> c_int,
    bind_int64: unsafe extern "system" fn(Stmt, c_int, i64) -> c_int,
    bind_text: unsafe extern "system" fn(Stmt, c_int, *const c_char, c_int, isize) -> c_int,
    errmsg: unsafe extern "system" fn(Db) -> *const c_char,
}

const SQLITE_OK: c_int = 0;
const SQLITE_ROW: c_int = 100;
const SQLITE_DONE: c_int = 101;
const SQLITE_OPEN_READWRITE: c_int = 0x2;
/// The string is copied when bound.
const SQLITE_TRANSIENT: isize = -1;

fn api() -> anyhow::Result<&'static Api> {
    static API: OnceLock<Result<Api, String>> = OnceLock::new();
    API.get_or_init(|| load().map_err(|e| format!("{e:#}"))).as_ref().map_err(|e| anyhow!("{e}"))
}

fn load() -> anyhow::Result<Api> {
    let system = std::env::var_os("SystemRoot").map(std::path::PathBuf::from).unwrap_or_else(|| r"C:\Windows".into());
    let path = system.join("System32").join("winsqlite3.dll");
    // SAFETY: system library; each symbol is declared with its sqlite3.h signature.
    unsafe {
        let lib = libloading::Library::new(&path).with_context(|| format!("could not load {}", path.display()))?;
        macro_rules! sym {
            ($name:literal) => {
                *lib.get(concat!($name, "\0").as_bytes()).with_context(|| format!("{} missing from winsqlite3", $name))?
            };
        }
        Ok(Api {
            open_v2: sym!("sqlite3_open_v2"),
            close: sym!("sqlite3_close"),
            prepare_v2: sym!("sqlite3_prepare_v2"),
            step: sym!("sqlite3_step"),
            finalize: sym!("sqlite3_finalize"),
            column_count: sym!("sqlite3_column_count"),
            column_text: sym!("sqlite3_column_text"),
            column_bytes: sym!("sqlite3_column_bytes"),
            bind_int64: sym!("sqlite3_bind_int64"),
            bind_text: sym!("sqlite3_bind_text"),
            errmsg: sym!("sqlite3_errmsg"),
            _lib: lib,
        })
    }
}

pub enum Arg<'a> {
    Int(i64),
    Text(&'a str),
}

/// An open database (closed when dropped).
pub struct Sqlite {
    api: &'static Api,
    db: Db,
}

impl Sqlite {
    /// Opens a database that already exists (never creates it).
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        let api = api()?;
        let c = CString::new(path.to_string_lossy().as_bytes()).context("path contains a null character")?;
        let mut db: Db = std::ptr::null_mut();
        // SAFETY: `c` lives for the duration of the call; `db` is filled in by SQLite.
        let rc = unsafe { (api.open_v2)(c.as_ptr(), &mut db, SQLITE_OPEN_READWRITE, std::ptr::null()) };
        let me = Sqlite { api, db };
        if rc != SQLITE_OK {
            let detail = if db.is_null() { format!("code {rc}") } else { me.error() };
            bail!("could not open {}: {detail}", path.display());
        }
        Ok(me)
    }

    fn error(&self) -> String {
        // SAFETY: `db` is a valid connection; the text is from SQLite.
        unsafe {
            let p = (self.api.errmsg)(self.db);
            if p.is_null() {
                "error de SQLite".into()
            } else {
                CStr::from_ptr(p).to_string_lossy().into_owned()
            }
        }
    }

    /// Runs `sql` and returns the rows as text (`None` = NULL).
    pub fn query(&self, sql: &str, args: &[Arg]) -> anyhow::Result<Vec<Vec<Option<String>>>> {
        let api = self.api;
        let c = CString::new(sql)?;
        let mut st: Stmt = std::ptr::null_mut();
        // SAFETY: valid connection; the statement is finalized below no matter what.
        if unsafe { (api.prepare_v2)(self.db, c.as_ptr(), -1, &mut st, std::ptr::null_mut()) } != SQLITE_OK {
            bail!(self.error());
        }
        struct Fin(&'static Api, Stmt);
        impl Drop for Fin {
            fn drop(&mut self) {
                // SAFETY: statement prepared by `prepare_v2`.
                unsafe { (self.0.finalize)(self.1) };
            }
        }
        let _fin = Fin(api, st);
        let texts: Vec<CString> = args
            .iter()
            .map(|a| match a {
                Arg::Text(t) => CString::new(*t).unwrap_or_default(),
                Arg::Int(_) => CString::default(),
            })
            .collect();
        for (i, a) in args.iter().enumerate() {
            let n = i as c_int + 1;
            // SAFETY: SQLite copies the text (SQLITE_TRANSIENT).
            let rc = unsafe {
                match a {
                    Arg::Int(v) => (api.bind_int64)(st, n, *v),
                    Arg::Text(_) => (api.bind_text)(st, n, texts[i].as_ptr(), -1, SQLITE_TRANSIENT),
                }
            };
            if rc != SQLITE_OK {
                bail!(self.error());
            }
        }
        let mut rows = Vec::new();
        loop {
            // SAFETY: valid statement.
            match unsafe { (api.step)(st) } {
                SQLITE_ROW => {
                    let n = unsafe { (api.column_count)(st) };
                    let row = (0..n)
                        .map(|c| unsafe {
                            let p = (api.column_text)(st, c);
                            (!p.is_null()).then(|| {
                                let len = (api.column_bytes)(st, c).max(0) as usize;
                                String::from_utf8_lossy(std::slice::from_raw_parts(p, len)).into_owned()
                            })
                        })
                        .collect();
                    rows.push(row);
                }
                SQLITE_DONE => return Ok(rows),
                _ => bail!(self.error()),
            }
        }
    }

    pub fn exec(&self, sql: &str, args: &[Arg]) -> anyhow::Result<()> {
        self.query(sql, args).map(|_| ())
    }
}

impl Drop for Sqlite {
    fn drop(&mut self) {
        // SAFETY: connection opened by `open`; all its statements were already finalized.
        unsafe { (self.api.close)(self.db) };
    }
}

/// With Adrenalin open, its files are locked for a few instants each
/// time it writes them.
pub fn copy_with_retries(from: &Path, to: &Path) -> bool {
    for i in 0..15 {
        if std::fs::copy(from, to).is_ok() {
            return true;
        }
        if i < 14 {
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
    }
    false
}

fn cell(row: &[Option<String>], i: usize) -> String {
    row.get(i).cloned().flatten().unwrap_or_default()
}

/// Repair-Estadisticas: checks (and with `apply`, fixes) the game's row. A
/// "ghost" record without a Steam ID can occupy the real path (unique index):
/// its path is changed, it is not deleted.
pub fn review(path: &Path, sim: &Sim, apply: bool, rep: &mut Report) {
    if !path.is_file() {
        rep.info("adr.stats.none", &[]);
        return;
    }
    let temp = (!apply).then(|| std::env::temp_dir().join(format!("RGStats-simulacion-{}.db", uuid::Uuid::new_v4())));
    if let Some(t) = &temp {
        if !copy_with_retries(path, t) {
            let _ = std::fs::remove_file(t);
            rep.warn("adr.stats.busy", &[]);
            return;
        }
    }
    let result = check(temp.as_deref().unwrap_or(path), sim, apply, rep);
    if let Some(t) = &temp {
        let _ = std::fs::remove_file(t);
    }
    if let Err(e) = result {
        rep.warn("adr.stats.error", &[("e", &format!("{e:#}"))]);
    }
}

fn check(path: &Path, sim: &Sim, apply: bool, rep: &mut Report) -> anyhow::Result<()> {
    let db = Sqlite::open(path)?;
    let rows = db.query("SELECT GameID, ExePath, Title FROM InstalledGames WHERE SteamID = ?", &[Arg::Int(sim.steam_id)])?;
    let Some(first) = rows.first() else {
        rep.ok("adr.stats.noRow", &[]);
        return Ok(());
    };
    let id: i64 = cell(first, 0).parse().context("GameID")?;
    let exe = cell(first, 1);
    if super::library::same_path(&exe, &sim.exe_path) {
        rep.ok("adr.stats.ok", &[("exe", &sim.exe_path)]);
        return Ok(());
    }
    rep.info("adr.stats.pointsTo", &[("title", &cell(first, 2)), ("exe", &exe)]);

    let ghosts = db.query(
        "SELECT GameID, SteamID, Title FROM InstalledGames WHERE ExePath = ? COLLATE NOCASE AND GameID <> ?",
        &[Arg::Text(&sim.exe_path), Arg::Int(id)],
    )?;
    for g in &ghosts {
        if cell(g, 1) != "-1" {
            rep.fail("adr.stats.otherGame", &[("id", &cell(g, 1))]);
            return Ok(());
        }
        rep.info("adr.stats.ghost", &[("title", &cell(g, 2))]);
    }
    if !apply {
        let key = if ghosts.is_empty() { "adr.stats.would" } else { "adr.stats.wouldGhost" };
        rep.would(key, &[("exe", &sim.exe_path)]);
        return Ok(());
    }

    db.exec("BEGIN IMMEDIATE", &[])?;
    let tx = (|| -> anyhow::Result<()> {
        for g in &ghosts {
            let gid: i64 = cell(g, 0).parse().context("GameID")?;
            let mut moved = format!("{}{GHOST_SUFFIX}", sim.exe_path);
            let taken = db.query("SELECT COUNT(*) FROM InstalledGames WHERE ExePath = ? COLLATE NOCASE", &[Arg::Text(&moved)])?;
            if taken.first().map(|r| cell(r, 0)).as_deref() != Some("0") {
                moved.push_str(&format!("-{gid}"));
            }
            db.exec("UPDATE InstalledGames SET ExePath = ? WHERE GameID = ?", &[Arg::Text(&moved), Arg::Int(gid)])?;
        }
        db.exec("UPDATE InstalledGames SET ExePath = ? WHERE GameID = ?", &[Arg::Text(&sim.exe_path), Arg::Int(id)])?;
        db.exec("COMMIT", &[])
    })();
    if let Err(e) = tx {
        let _ = db.exec("ROLLBACK", &[]);
        return Err(e);
    }
    let integrity = db.query("PRAGMA integrity_check", &[])?.first().map(|r| cell(r, 0)).unwrap_or_default();
    if integrity != "ok" {
        rep.fail("adr.stats.integrity", &[("r", &integrity)]);
        return Ok(());
    }
    rep.done("adr.stats.done", &[("exe", &sim.exe_path)]);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adrenalin::library::tests::sim;
    use crate::adrenalin::report::Kind;

    const SCHEMA: &str = "CREATE TABLE InstalledGames('GameID' INTEGER PRIMARY KEY, 'ExePath' VARCHAR NOT NULL COLLATE NOCASE, 'Title' VARCHAR NOT NULL COLLATE NOCASE, 'SteamID' INTEGER NOT NULL, 'UplayID' INTEGER NOT NULL, 'OriginID' INTEGER NOT NULL, 'PlayTotal' INTEGER NOT NULL, UNIQUE ('ExePath', 'SteamID', 'UplayID', 'OriginID'))";

    /// New database: created with the test `sqlite3_open_v2` (CREATE).
    fn new_db(path: &Path, rows: &[(i64, &str, &str, i64)]) {
        let api = api().unwrap();
        let c = CString::new(path.to_string_lossy().as_bytes()).unwrap();
        let mut db: Db = std::ptr::null_mut();
        assert_eq!(unsafe { (api.open_v2)(c.as_ptr(), &mut db, 0x2 | 0x4, std::ptr::null()) }, 0);
        let s = Sqlite { api, db };
        s.exec(SCHEMA, &[]).unwrap();
        for (id, exe, title, steam) in rows {
            s.exec(
                "INSERT INTO InstalledGames VALUES (?, ?, ?, ?, -1, -1, 0)",
                &[Arg::Int(*id), Arg::Text(exe), Arg::Text(title), Arg::Int(*steam)],
            )
            .unwrap();
        }
    }

    fn exe_of(path: &Path, id: i64) -> String {
        let db = Sqlite::open(path).unwrap();
        cell(&db.query("SELECT ExePath FROM InstalledGames WHERE GameID = ?", &[Arg::Int(id)]).unwrap()[0], 0)
    }

    #[test]
    fn wrong_row_and_ghost_are_fixed() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("RGStats.db");
        let real = sim().exe_path;
        new_db(
            &p,
            &[
                (5, r"C:\XboxGames\FlightSimulator2024.exe", "Microsoft Flight Simulator 2024", 2537590),
                (9, &real.to_uppercase(), "FlightSimulator2024", -1),
                (10, &format!("{real}{GHOST_SUFFIX}"), "Viejo", -1),
            ],
        );
        let mut rep = Report::default();
        review(&p, &sim(), false, &mut rep);
        assert_eq!(rep.keys(Kind::Would), ["adr.stats.wouldGhost"]);
        assert_eq!(exe_of(&p, 5), r"C:\XboxGames\FlightSimulator2024.exe", "the review does not write");

        let mut rep = Report::default();
        review(&p, &sim(), true, &mut rep);
        assert_eq!(rep.keys(Kind::Done), ["adr.stats.done"], "{:?}", rep.lines);
        assert_eq!(exe_of(&p, 5), real);
        assert_eq!(exe_of(&p, 9), format!("{real}{GHOST_SUFFIX}-9"));
        assert_eq!(exe_of(&p, 10), format!("{real}{GHOST_SUFFIX}"));

        let mut rep = Report::default();
        review(&p, &sim(), false, &mut rep);
        assert_eq!(rep.keys(Kind::Ok), ["adr.stats.ok"]);
    }

    #[test]
    fn another_steam_game_on_the_path_stops_it() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("RGStats.db");
        new_db(&p, &[(5, r"C:\x.exe", "MSFS", 2537590), (6, &sim().exe_path, "Otro", 1250410)]);
        let mut rep = Report::default();
        review(&p, &sim(), true, &mut rep);
        assert_eq!(rep.keys(Kind::Fail), ["adr.stats.otherGame"]);
        assert_eq!(exe_of(&p, 5), r"C:\x.exe");
    }

    #[test]
    fn missing_or_without_row() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("RGStats.db");
        let mut rep = Report::default();
        review(&p, &sim(), true, &mut rep);
        assert_eq!(rep.keys(Kind::Info), ["adr.stats.none"]);
        assert!(!p.exists(), "it is not created");
        new_db(&p, &[(1, r"C:\otro.exe", "Otro", 123)]);
        let mut rep = Report::default();
        review(&p, &sim(), false, &mut rep);
        assert_eq!(rep.keys(Kind::Ok), ["adr.stats.noRow"]);
    }

    /// `ADR_COPIAS=<folder>`: the real copy is read the same as with the script.
    #[test]
    #[ignore]
    fn real_copy_is_read() {
        let dir = std::path::PathBuf::from(std::env::var("ADR_COPIAS").unwrap());
        let mut rep = Report::default();
        review(&dir.join("RGStats.db"), &sim(), false, &mut rep);
        eprintln!("{:?}", rep.lines);
        assert_eq!(rep.keys(Kind::Ok), ["adr.stats.ok"]);
    }
}

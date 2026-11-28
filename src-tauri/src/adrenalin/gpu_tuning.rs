//! (28/11) The GPU's Performance › Tuning in Adrenalin (manual frequency and
//! voltage, power limit, VRAM, fan curve and Zero RPM): saved with «Save my
//! settings» in `Documentos\Arreglo-Adrenalin\ajuste-gpu.json` and put back by
//! every check if Adrenalin loses them (it resets them to default after an
//! unexpected shutdown, and a driver update starts from default too).
//!
//! It goes through ADLX, AMD's official API (`adlx.rs`), in a child process
//! (`simfleet.exe --simfleet-adlx`): if the driver misbehaves, only that
//! process ends; SimFleet just notes «could not check the GPU now».
//!
//! Driver updates: the values are MHz, mV, % and °C, so they still mean the
//! same with a new driver. Before setting one, it is checked against the
//! limits the driver reports *now*; a value outside them is skipped with a
//! warning, never forced. Nothing is touched while a driver is being
//! installed (the checks skip that hour).

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::report::Report;
use super::{Mode, Paths};

pub const FILE: &str = "ajuste-gpu.json";
const PREVIOUS: &str = "ajuste-gpu-anterior.json";
/// First argument of the child process that talks to ADLX.
pub const HELPER_FLAG: &str = "--simfleet-adlx";
/// The driver now has a curve with a different number of points.
pub const CURVE_SIZE_CHANGED: i32 = -3;
const HELPER_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Range {
    pub min: i32,
    pub max: i32,
    pub step: i32,
}

impl Range {
    fn contains(&self, v: i32) -> bool {
        // Some drivers report an empty range for a value they don't limit.
        self.min > self.max || (self.min..=self.max).contains(&v)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Gfx {
    /// MHz.
    pub min: i32,
    pub max: i32,
    /// mV.
    pub voltage: i32,
    #[serde(default)]
    pub min_range: Option<Range>,
    #[serde(default)]
    pub max_range: Option<Range>,
    #[serde(default)]
    pub voltage_range: Option<Range>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Power {
    /// % over or under the card's default.
    pub limit: i32,
    #[serde(default)]
    pub range: Option<Range>,
    #[serde(default)]
    pub tdc: Option<i32>,
    #[serde(default)]
    pub tdc_range: Option<Range>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Vram {
    /// MHz.
    pub max: i32,
    #[serde(default)]
    pub range: Option<Range>,
    /// `ADLX_MEMORYTIMING_DESCRIPTION` (0 = default … 5).
    #[serde(default)]
    pub timing: Option<i32>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FanPoint {
    /// °C.
    pub temp: i32,
    /// %.
    pub speed: i32,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Fan {
    pub points: Vec<FanPoint>,
    #[serde(default)]
    pub speed_range: Option<Range>,
    #[serde(default)]
    pub temp_range: Option<Range>,
    #[serde(default)]
    pub zero_rpm: Option<bool>,
}

/// What ADLX says about one graphics card.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct GpuState {
    /// Position in ADLX's list right now (it is not used to recognise the card).
    #[serde(default)]
    pub index: u32,
    pub name: String,
    #[serde(default)]
    pub device_id: String,
    #[serde(default)]
    pub revision_id: String,
    #[serde(default)]
    pub sub_system_id: String,
    #[serde(default)]
    pub sub_system_vendor_id: String,
    #[serde(default)]
    pub discrete: bool,
    #[serde(default)]
    pub at_factory: Option<bool>,
    /// Quiet, Balanced, Rage… when one is active.
    #[serde(default)]
    pub preset: Option<String>,
    /// Undervolt GPU, Overclock GPU or Overclock VRAM when active.
    #[serde(default)]
    pub auto_tuning: Option<String>,
    #[serde(default)]
    pub gfx: Option<Gfx>,
    #[serde(default)]
    pub power: Option<Power>,
    #[serde(default)]
    pub vram: Option<Vram>,
    #[serde(default)]
    pub fan: Option<Fan>,
}

impl GpuState {
    /// The same card (model and board maker), whatever its place in the list.
    fn same_card(&self, o: &GpuState) -> bool {
        let norm = |s: &str| s.trim().to_ascii_lowercase();
        norm(&self.name) == norm(&o.name)
            && norm(&self.device_id) == norm(&o.device_id)
            && norm(&self.sub_system_id) == norm(&o.sub_system_id)
            && norm(&self.sub_system_vendor_id) == norm(&o.sub_system_vendor_id)
    }

    fn tunable(&self) -> bool {
        self.gfx.is_some() || self.power.is_some() || self.vram.is_some() || self.fan.is_some()
    }
}

/// `ajuste-gpu.json`.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Saved {
    pub version: u32,
    /// Local time, «2026-11-28 06:13» (like the MSFS profiles).
    pub date: String,
    /// AMD cards and their driver when it was saved (or last confirmed).
    pub drivers: Vec<String>,
    #[serde(default)]
    pub adlx: String,
    pub gpus: Vec<GpuState>,
    /// (28/11) The card model when this is SimFleet's recommended tuning
    /// (`preset_target`), not one the pilot saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    /// When the checks found that Adrenalin had lost it (RFC 3339, last
    /// `LOSS_WINDOW_DAYS` days): the crash guard.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub losses: Vec<String>,
    /// The last time it was applied and read back as it should (RFC 3339).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restored: Option<String>,
    /// The guard stopped putting it back; saving again clears it.
    #[serde(default)]
    pub paused: bool,
}

pub enum Load {
    Missing,
    Damaged,
    Ok(Box<Saved>),
}

pub fn path(paths: &Paths) -> PathBuf {
    paths.fix_dir.join(FILE)
}

pub fn load(path: &Path) -> Load {
    let Ok(bytes) = std::fs::read(path) else { return Load::Missing };
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
    match serde_json::from_slice::<Saved>(bytes) {
        Ok(s) if !s.gpus.is_empty() => Load::Ok(Box::new(s)),
        _ => Load::Damaged,
    }
}

/// Writes through a temporary file: a cut in the middle never leaves it half written.
fn write(path: &Path, saved: &Saved) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(saved).map_err(std::io::Error::other)?)?;
    std::fs::rename(&tmp, path)
}

/// What the Settings panel shows.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedInfo {
    pub date: String,
    pub cards: Vec<String>,
    /// The recommended tuning's card model, if it is that one.
    pub preset: Option<String>,
    pub paused: bool,
}

pub fn saved_info(fix_dir: &Path) -> Option<SavedInfo> {
    match load(&fix_dir.join(FILE)) {
        Load::Ok(s) => Some(SavedInfo {
            date: s.date.clone(),
            cards: s.gpus.iter().map(|g| g.name.clone()).collect(),
            preset: s.preset.clone(),
            paused: s.paused,
        }),
        _ => None,
    }
}

fn same_drivers(a: &[String], b: &[String]) -> bool {
    a.join("; ").to_lowercase() == b.join("; ").to_lowercase()
}

// ---------------------------------------------------------------- Differences

/// One value to set in the child process.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Step {
    pub gpu: u32,
    pub what: String,
    #[serde(default)]
    pub value: i32,
    #[serde(default)]
    pub points: Vec<FanPoint>,
}

/// A saved value that cannot be put back now.
#[derive(Debug, Clone, PartialEq)]
pub enum Issue {
    /// Outside the limits the driver reports now.
    OutOfRange { what: &'static str, value: String, range: Range },
    /// The driver no longer offers that setting on this card.
    Gone { what: &'static str },
}

#[derive(Debug, Default)]
pub struct Diff {
    /// What to set, with the current and the saved value as text.
    pub steps: Vec<(Step, String, String)>,
    pub issues: Vec<Issue>,
}

fn unit(what: &str) -> &'static str {
    match what {
        "gfxMin" | "gfxMax" | "vramMax" => " MHz",
        "gfxVoltage" => " mV",
        "powerLimit" | "tdcLimit" => " %",
        _ => "",
    }
}

fn curve_text(points: &[FanPoint]) -> String {
    points.iter().map(|p| format!("{}°C {}%", p.temp, p.speed)).collect::<Vec<_>>().join(" · ")
}

fn on_off(on: bool) -> String {
    crate::i18n::tr(if on { "adr.on" } else { "adr.off" })
}

impl Diff {
    fn value(&mut self, gpu: u32, what: &'static str, now: i32, saved: i32, range: Option<&Range>) {
        if now == saved {
            return;
        }
        if let Some(r) = range.filter(|r| !r.contains(saved)) {
            self.issues.push(Issue::OutOfRange { what, value: format!("{saved}{}", unit(what)), range: *r });
            return;
        }
        let u = unit(what);
        self.steps.push((
            Step { gpu, what: what.into(), value: saved, points: Vec::new() },
            format!("{now}{u}"),
            format!("{saved}{u}"),
        ));
    }
}

/// What has to change on `now` to be as `saved`, in a safe order.
pub fn diff(saved: &GpuState, now: &GpuState) -> Diff {
    let mut d = Diff::default();
    let gpu = now.index;

    // The fans first: with ADLX, a fan change can reset the rest of the
    // manual tuning, so voltage and power go after it.
    if let Some(sf) = &saved.fan {
        match &now.fan {
            None => d.issues.push(Issue::Gone { what: "fanCurve" }),
            Some(nf) => {
                if sf.points != nf.points {
                    let bad = sf.points.iter().find_map(|p| {
                        if let Some(r) = nf.temp_range.filter(|r| !r.contains(p.temp)) {
                            return Some((format!("{}°C", p.temp), r));
                        }
                        nf.speed_range.filter(|r| !r.contains(p.speed)).map(|r| (format!("{}%", p.speed), r))
                    });
                    if sf.points.len() != nf.points.len() {
                        d.issues.push(Issue::Gone { what: "fanCurve" });
                    } else if let Some((value, range)) = bad {
                        d.issues.push(Issue::OutOfRange { what: "fanCurve", value, range });
                    } else {
                        d.steps.push((
                            Step { gpu, what: "fanCurve".into(), value: 0, points: sf.points.clone() },
                            curve_text(&nf.points),
                            curve_text(&sf.points),
                        ));
                    }
                }
                if let Some(sz) = sf.zero_rpm {
                    match nf.zero_rpm {
                        None => d.issues.push(Issue::Gone { what: "zeroRpm" }),
                        Some(nz) if nz != sz => d.steps.push((
                            Step { gpu, what: "zeroRpm".into(), value: sz as i32, points: Vec::new() },
                            on_off(nz),
                            on_off(sz),
                        )),
                        Some(_) => {}
                    }
                }
            }
        }
    }
    if let Some(sp) = &saved.power {
        match &now.power {
            None => d.issues.push(Issue::Gone { what: "powerLimit" }),
            Some(np) => {
                d.value(gpu, "powerLimit", np.limit, sp.limit, np.range.as_ref());
                if let Some(st) = sp.tdc {
                    match np.tdc {
                        None => d.issues.push(Issue::Gone { what: "tdcLimit" }),
                        Some(nt) => d.value(gpu, "tdcLimit", nt, st, np.tdc_range.as_ref()),
                    }
                }
            }
        }
    }

    if let Some(sg) = &saved.gfx {
        match &now.gfx {
            None => d.issues.push(Issue::Gone { what: "gfxMax" }),
            Some(ng) => {
                // The minimum may never end up above the maximum: if the saved
                // maximum is below the current minimum, the minimum goes first.
                let min_first = sg.max < ng.min;
                if min_first {
                    d.value(gpu, "gfxMin", ng.min, sg.min, ng.min_range.as_ref());
                }
                d.value(gpu, "gfxMax", ng.max, sg.max, ng.max_range.as_ref());
                if !min_first {
                    d.value(gpu, "gfxMin", ng.min, sg.min, ng.min_range.as_ref());
                }
                d.value(gpu, "gfxVoltage", ng.voltage, sg.voltage, ng.voltage_range.as_ref());
            }
        }
    }

    if let Some(sv) = &saved.vram {
        match &now.vram {
            None => d.issues.push(Issue::Gone { what: "vramMax" }),
            Some(nv) => {
                d.value(gpu, "vramMax", nv.max, sv.max, nv.range.as_ref());
                if let Some(st) = sv.timing {
                    match nv.timing {
                        None => d.issues.push(Issue::Gone { what: "vramTiming" }),
                        Some(nt) => d.value(gpu, "vramTiming", nt, st, Some(&Range { min: 0, max: 5, step: 1 })),
                    }
                }
            }
        }
    }

    d
}

fn label(what: &str) -> String {
    crate::i18n::tr(&format!("adr.gpu.what.{what}"))
}

fn report_issues(issues: &[Issue], rep: &mut Report) {
    for i in issues {
        match i {
            Issue::OutOfRange { what, value, range } => rep.warn(
                "adr.gpu.outOfRange",
                &[
                    ("what", &label(what)),
                    ("value", value),
                    ("min", &range.min.to_string()),
                    ("max", &range.max.to_string()),
                ],
            ),
            Issue::Gone { what } => rep.warn("adr.gpu.gone", &[("what", &label(what))]),
        }
    }
}

// ---------------------------------------------------------------- Child process

#[derive(Serialize, Deserialize, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    /// "read" or "apply".
    pub action: String,
    #[serde(default)]
    pub steps: Vec<Step>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StepResult {
    pub gpu: u32,
    pub what: String,
    pub code: i32,
    #[serde(default)]
    pub bad_point: i32,
}

#[derive(Serialize, Deserialize, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Response {
    pub ok: bool,
    #[serde(default)]
    pub error: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub gpus: Vec<GpuState>,
    #[serde(default)]
    pub results: Vec<StepResult>,
}

/// What the child process does with an open ADLX session.
pub(crate) fn serve(adlx: &super::adlx::Adlx, req: &Request) -> Response {
    let mut results = Vec::new();
    if req.action == "apply" {
        for s in &req.steps {
            let (code, bad_point) = if s.what == "fanCurve" {
                adlx.set_curve(s.gpu as usize, &s.points)
            } else {
                (adlx.set(s.gpu as usize, &s.what, s.value), -1)
            };
            results.push(StepResult { gpu: s.gpu, what: s.what.clone(), code, bad_point });
        }
        // The driver applies them right away; a moment before reading them back.
        std::thread::sleep(Duration::from_millis(500));
    }
    Response { ok: true, error: String::new(), version: adlx.version.clone(), gpus: adlx.read_all(), results }
}

/// Entry of the child process: `simfleet.exe --simfleet-adlx <in.json> <out.json>`.
/// `None` if SimFleet was not started that way.
pub fn helper_main() -> Option<i32> {
    let args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    if args.get(1).map(|a| a == HELPER_FLAG) != Some(true) {
        return None;
    }
    let (Some(input), Some(output)) = (args.get(2), args.get(3)) else { return Some(2) };
    let resp = std::panic::catch_unwind(|| {
        let req: Request = match std::fs::read(input).ok().and_then(|b| serde_json::from_slice(&b).ok()) {
            Some(r) => r,
            None => return Response { error: "request".into(), ..Default::default() },
        };
        match super::adlx::Adlx::open() {
            Ok(adlx) => serve(&adlx, &req),
            Err(e) => Response { error: e, ..Default::default() },
        }
    })
    .unwrap_or_else(|_| Response { error: "panic".into(), ..Default::default() });
    let ok = std::fs::write(output, serde_json::to_vec(&resp).unwrap_or_default()).is_ok();
    Some(if ok { 0 } else { 1 })
}

/// Runs the child process and waits for its answer (at most a minute).
fn call(req: &Request) -> Result<Response, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let base = std::env::temp_dir().join(format!("simfleet-adlx-{}", uuid::Uuid::new_v4()));
    let input = base.with_extension("in.json");
    let output = base.with_extension("out.json");
    let cleanup = || {
        let _ = std::fs::remove_file(&input);
        let _ = std::fs::remove_file(&output);
    };
    std::fs::write(&input, serde_json::to_vec(req).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let mut cmd = std::process::Command::new(exe);
    cmd.arg(HELPER_FLAG).arg(&input).arg(&output);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            cleanup();
            return Err(e.to_string());
        }
    };
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None) if start.elapsed() < HELPER_TIMEOUT => std::thread::sleep(Duration::from_millis(200)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let resp = std::fs::read(&output).ok().and_then(|b| serde_json::from_slice::<Response>(&b).ok());
    cleanup();
    let Some(status) = status else { return Err(crate::tr!("adr.gpu.timeout")) };
    match resp {
        Some(r) if r.ok => Ok(r),
        Some(r) => Err(r.error),
        None => Err(crate::tr!("adr.gpu.crashed", code = status.code().map_or("?".into(), |c| c.to_string()))),
    }
}

// ---------------------------------------------------------------- Save and check

/// What one card has, as lines for the report.
fn summary(g: &GpuState, rep: &mut Report) {
    if let Some(x) = &g.gfx {
        rep.info(
            "adr.gpu.sum.gfx",
            &[("min", &x.min.to_string()), ("max", &x.max.to_string()), ("v", &x.voltage.to_string())],
        );
    }
    if let Some(p) = &g.power {
        rep.info("adr.gpu.sum.power", &[("p", &format!("{:+}", p.limit))]);
    }
    if let Some(v) = &g.vram {
        rep.info("adr.gpu.sum.vram", &[("max", &v.max.to_string())]);
    }
    if let Some(f) = &g.fan {
        rep.info("adr.gpu.sum.fan", &[("curve", &curve_text(&f.points))]);
        if let Some(z) = f.zero_rpm {
            rep.info("adr.gpu.sum.zeroRpm", &[("state", &on_off(z))]);
        }
    }
}

/// Saves the tuning the cards have now. `true` if it was saved.
pub fn save(paths: &Paths, drivers: &Result<Vec<String>, String>, rep: &mut Report) -> bool {
    rep.step("adr.gpu.saveStep", &[]);
    if paths.mode == Mode::Sandbox {
        rep.info("adr.gpu.sandbox", &[]);
        return true;
    }
    if let Some(p) = super::system::driver_busy() {
        rep.fail("adr.gpu.driverBusy", &[("p", &p)]);
        return false;
    }
    let resp = match call(&Request { action: "read".into(), steps: Vec::new() }) {
        Ok(r) => r,
        Err(e) => {
            rep.fail("adr.gpu.saveFailed", &[("e", &e)]);
            return false;
        }
    };
    let gpus: Vec<GpuState> = resp.gpus.into_iter().filter(GpuState::tunable).collect();
    if gpus.is_empty() {
        rep.fail("adr.gpu.noTuning", &[]);
        return false;
    }
    let saved = Saved {
        version: 1,
        date: chrono::Local::now().format("%Y-%m-%d %H:%M").to_string(),
        drivers: drivers.as_ref().cloned().unwrap_or_default(),
        adlx: resp.version,
        gpus,
        ..Default::default()
    };
    let file = path(paths);
    let _ = std::fs::copy(&file, paths.fix_dir.join(PREVIOUS));
    if let Err(e) = write(&file, &saved) {
        rep.fail("adr.error", &[("e", &e.to_string())]);
        return false;
    }
    rep.done("adr.gpu.saved", &[("dir", &paths.fix_dir.display().to_string())]);
    for g in &saved.gpus {
        rep.info("adr.gpu.card", &[("name", &g.name)]);
        summary(g, rep);
        if let Some(a) = &g.auto_tuning {
            rep.warn("adr.gpu.autoTuning", &[("mode", &crate::i18n::tr(&format!("adr.gpu.auto.{a}")))]);
        }
        if g.at_factory == Some(true) {
            rep.info("adr.gpu.atFactory", &[]);
        }
    }
    true
}

/// Adrenalin lost the tuning: the card is back at factory values (what it
/// does after "Default performance tuning settings have been restored" and
/// with a new driver). Unknown counts as not lost: nothing is overwritten
/// on a guess.
fn lost(now: &GpuState) -> bool {
    now.at_factory == Some(true)
}

/// What the check of the tuning found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Nothing saved, nothing to compare or it could not be read now.
    Nothing,
    Same,
    /// It differs, but this mode does not touch anything.
    Would,
    Restored,
    /// It was set, but something did not stay.
    Partial,
}

/// Compares the tuning with the saved one and, with `apply`, puts it back.
/// It never closes Adrenalin: ADLX changes it live.
pub fn review(paths: &Paths, drivers: &Result<Vec<String>, String>, apply: bool, rep: &mut Report) -> Outcome {
    rep.step("adr.step.gpu", &[]);
    let file = path(paths);
    let mut saved = match load(&file) {
        Load::Missing => {
            rep.info("adr.gpu.none", &[]);
            return Outcome::Nothing;
        }
        Load::Damaged => {
            rep.warn("adr.gpu.damaged", &[]);
            return Outcome::Nothing;
        }
        Load::Ok(s) => s,
    };
    if paths.mode == Mode::Sandbox {
        rep.info("adr.gpu.sandbox", &[]);
        return Outcome::Nothing;
    }
    if saved.paused {
        rep.warn("adr.gpu.paused", &[("date", &saved.date)]);
        return Outcome::Nothing;
    }
    if let Some(p) = super::system::driver_busy() {
        rep.info("adr.gpu.driverBusy", &[("p", &p)]);
        return Outcome::Nothing;
    }
    let now = match call(&Request { action: "read".into(), steps: Vec::new() }) {
        Ok(r) => r.gpus,
        Err(e) => {
            rep.info("adr.gpu.unavailable", &[("e", &e)]);
            return Outcome::Nothing;
        }
    };
    let driver_changed = drivers.as_ref().is_ok_and(|d| !d.is_empty() && !same_drivers(d, &saved.drivers));
    if driver_changed {
        rep.info("adr.gpu.driverChanged", &[("date", &saved.date)]);
    }

    // Cards whose tuning Adrenalin lost (positions in `saved.gpus`).
    let mut lost_cards: Vec<usize> = Vec::new();
    let mut clean = true;
    for (i, s) in saved.gpus.iter().enumerate() {
        let Some(n) = now.iter().find(|n| n.same_card(s)) else {
            rep.warn("adr.gpu.cardMissing", &[("name", &s.name)]);
            clean = false;
            continue;
        };
        if let Some(a) = &s.auto_tuning {
            rep.info("adr.gpu.autoTuning", &[("mode", &crate::i18n::tr(&format!("adr.gpu.auto.{a}")))]);
        }
        let d = diff(s, n);
        report_issues(&d.issues, rep);
        clean &= d.issues.is_empty();
        if d.steps.is_empty() {
            rep.ok("adr.gpu.same", &[("name", &s.name), ("date", &saved.date)]);
            continue;
        }
        for (step, from, to) in &d.steps {
            rep.info("adr.gpu.differs", &[("what", &label(&step.what)), ("from", from), ("to", to)]);
        }
        // Only a tuning Adrenalin lost is put back: after an unexpected
        // shutdown or a driver update it is back at factory values. Anything
        // else is a change the pilot made on purpose, and it is left alone.
        if !lost(n) {
            rep.info("adr.gpu.changedByUser", &[("name", &n.name)]);
            clean = false;
            continue;
        }
        rep.info("adr.gpu.lostToDefault", &[("name", &n.name)]);
        lost_cards.push(i);
    }

    let adopt = |saved: &mut Saved, rep: &mut Report| {
        // The new driver keeps the tuning: from now on it is the reference.
        if let (true, Ok(d)) = (driver_changed && apply, drivers) {
            saved.drivers = d.clone();
            if write(&file, saved).is_ok() {
                rep.ok("adr.gpu.driverAdopted", &[]);
            }
        }
    };

    if lost_cards.is_empty() {
        if clean {
            adopt(&mut saved, rep);
        }
        return Outcome::Same;
    }
    if !apply {
        rep.info("adr.gpu.would", &[("date", &saved.date)]);
        return Outcome::Would;
    }

    // Crash guard: a tuning that keeps getting lost may be what brings the
    // PC down, so it is not put back blindly every hour.
    match guard(&mut saved, &lost_cards, chrono::Local::now().fixed_offset()) {
        Guard::Restore => {}
        Guard::StepBack(v) => rep.warn("adr.gpu.stepBack", &[("v", &v.to_string())]),
        Guard::Pause => {
            saved.paused = true;
            let _ = write(&file, &saved);
            let key = if saved.preset.is_some() { "adr.gpu.pausedPreset" } else { "adr.gpu.pausedOwn" };
            rep.warn(key, &[("n", &saved.losses.len().to_string()), ("days", &LOSS_WINDOW_DAYS.to_string())]);
            return Outcome::Partial;
        }
    }
    if let Err(e) = write(&file, &saved) {
        rep.info("adr.gpu.guardNotSaved", &[("e", &e.to_string())]);
    }

    let plan: Vec<Step> = lost_cards
        .iter()
        .filter_map(|&i| {
            let s = &saved.gpus[i];
            now.iter().find(|n| n.same_card(s)).map(|n| diff(s, n).steps.into_iter().map(|(st, _, _)| st))
        })
        .flatten()
        .collect();

    let resp = match call(&Request { action: "apply".into(), steps: plan }) {
        Ok(r) => r,
        Err(e) => {
            rep.warn("adr.gpu.applyFailed", &[("e", &e)]);
            return Outcome::Partial;
        }
    };
    for r in resp.results.iter().filter(|r| !super::adlx::succeeded(r.code)) {
        let mut e = super::adlx::code_text(r.code);
        if r.code == CURVE_SIZE_CHANGED {
            e = crate::i18n::tr("adr.gpu.code.curveSize");
        } else if r.bad_point >= 0 {
            e = format!("{e} (P{})", r.bad_point + 1);
        }
        rep.warn("adr.gpu.setFailed", &[("what", &label(&r.what)), ("e", &e)]);
    }

    // What the driver has now, read back by the same process.
    let mut left = Vec::new();
    for &i in &lost_cards {
        let s = &saved.gpus[i];
        if let Some(n) = resp.gpus.iter().find(|n| n.same_card(s)) {
            left.extend(diff(s, n).steps.into_iter().map(|(st, _, to)| (st.what, to)));
        }
    }
    if left.is_empty() {
        rep.done("adr.gpu.restored", &[("date", &saved.date)]);
        saved.restored = Some(chrono::Local::now().to_rfc3339());
        let _ = write(&file, &saved);
        if clean {
            adopt(&mut saved, rep);
        }
        Outcome::Restored
    } else {
        let list: Vec<String> = left.iter().map(|(what, to)| format!("{} ({to})", label(what))).collect();
        rep.warn("adr.gpu.notHeld", &[("list", &list.join(", "))]);
        Outcome::Partial
    }
}

// ---------------------------------------------------------------- Crash guard

/// How far back the losses count.
pub const LOSS_WINDOW_DAYS: i64 = 7;
/// Losses of the pilot's own tuning before it stops. More than for the
/// recommended one: power cuts also make Adrenalin reset it.
const OWN_LOSSES: usize = 3;
/// How much the recommended voltage goes up after its first loss.
const STEP_BACK_MV: i32 = 25;

#[derive(Debug, PartialEq, Eq)]
pub enum Guard {
    Restore,
    /// The recommended voltage went up to this many mV.
    StepBack(i32),
    Pause,
}

/// Records the loss and decides. A loss counts only if the tuning had been
/// put back since the previous one: a retry after a failed restore is not a
/// new crash.
pub fn guard(saved: &mut Saved, lost_cards: &[usize], now: chrono::DateTime<chrono::FixedOffset>) -> Guard {
    let parse = |t: &str| chrono::DateTime::parse_from_rfc3339(t).ok();
    let window = chrono::Duration::days(LOSS_WINDOW_DAYS);
    saved.losses.retain(|t| parse(t).is_some_and(|t| now - t < window));
    let last_loss = saved.losses.last().and_then(|t| parse(t));
    let restored = saved.restored.as_deref().and_then(parse);
    let new_loss = match (last_loss, restored) {
        (None, _) => true,
        (Some(l), Some(r)) => r > l,
        (Some(_), None) => false,
    };
    if new_loss {
        saved.losses.push(now.to_rfc3339());
    }
    let n = saved.losses.len();
    if saved.preset.is_none() {
        return if n >= OWN_LOSSES { Guard::Pause } else { Guard::Restore };
    }
    if n >= 2 {
        return Guard::Pause;
    }
    if !new_loss {
        return Guard::Restore;
    }
    // The first loss of the recommended tuning: a little more voltage.
    let mut highest = 0;
    for &i in lost_cards {
        let Some(g) = saved.gpus.get_mut(i).and_then(|c| c.gfx.as_mut()) else { continue };
        let factory = g.voltage_range.filter(|r| r.min <= r.max).map(|r| r.max);
        let v = g.voltage + STEP_BACK_MV;
        if factory.is_some_and(|f| v >= f) {
            // Back at factory voltage: nothing left to try.
            return Guard::Pause;
        }
        g.voltage = v;
        highest = highest.max(v);
    }
    if highest == 0 {
        Guard::Restore
    } else {
        Guard::StepBack(highest)
    }
}

// ---------------------------------------------------------------- Recommended tuning

/// (28/11) A cautious starting tuning for any AMD card with manual tuning,
/// from the community's guides (there is no official one):
///  · voltage 50 mV under the factory value: the safe end of what is
///    reported for the RX 6000 and 7000 (absolute mV) and the RX 9000 (an
///    offset, where factory is 0); the same subtraction works for both;
///  · power limit at the driver's maximum, which the guides agree on;
///  · a fan curve that is about 60–65 % at 70 °C and 85 % at 82 °C, well
///    before the 110 °C junction limit, with Zero RPM off;
///  · clocks and VRAM at factory: there is no agreed value for them.
/// Every value is clamped to the limits the driver reports on that card.
pub const PRESET_UNDERVOLT_MV: i32 = 50;
pub const PRESET_FAN_CURVE: [FanPoint; 5] = [
    FanPoint { temp: 35, speed: 25 },
    FanPoint { temp: 50, speed: 35 },
    FanPoint { temp: 60, speed: 48 },
    FanPoint { temp: 70, speed: 65 },
    FanPoint { temp: 82, speed: 85 },
];

/// «AMD  Radeon RX 7800 XT» → «radeon rx 7800 xt»: what «don't ask again» records.
fn model_key(name: &str) -> String {
    let k = name.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    k.strip_prefix("amd ").map(str::to_string).unwrap_or(k)
}

/// The card as it would be with the recommended tuning. Only lowers the
/// voltage and raises the power limit, never the other way round.
pub fn preset_target(now: &GpuState) -> GpuState {
    let valid = |r: &Option<Range>| r.filter(|r| r.min <= r.max);
    let mut t = now.clone();
    if let Some(g) = t.gfx.as_mut() {
        let want = g.voltage - PRESET_UNDERVOLT_MV;
        let v = valid(&g.voltage_range).map_or(want, |r| want.clamp(r.min, r.max));
        if v < g.voltage {
            g.voltage = v;
        }
    }
    if let Some(pw) = t.power.as_mut() {
        if let Some(r) = valid(&pw.range) {
            if r.max > pw.limit {
                pw.limit = r.max;
            }
        }
    }
    if let Some(f) = t.fan.as_mut() {
        // Only when the driver's curve has the same number of points.
        if f.points.len() == PRESET_FAN_CURVE.len() {
            let speed = valid(&f.speed_range);
            let temp = valid(&f.temp_range);
            f.points = PRESET_FAN_CURVE
                .iter()
                .map(|p| FanPoint {
                    temp: temp.map_or(p.temp, |r| p.temp.clamp(r.min, r.max)),
                    speed: speed.map_or(p.speed, |r| p.speed.clamp(r.min, r.max)),
                })
                .collect();
        }
        if f.zero_rpm.is_some() {
            f.zero_rpm = Some(false);
        }
    }
    t
}

/// What the first-time question shows.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Offer {
    pub card: String,
    /// `model_key` of the card: what «don't ask again» records.
    pub model: String,
    /// `None` when the card's voltage can't be tuned (RX 6000: other API).
    pub voltage_from: Option<i32>,
    pub voltage: Option<i32>,
    pub power_from: Option<i32>,
    pub power: Option<i32>,
    /// The fan curve that will be set, if it changes.
    pub fan_curve: Vec<FanPoint>,
    pub zero_rpm_off: bool,
}

/// The offer for one card read now: any AMD card on factory values (it has
/// no tuning of its own) with something to change.
pub fn offer_for(g: &GpuState) -> Option<Offer> {
    if !lost(g) || !g.tunable() {
        return None;
    }
    let t = preset_target(g);
    if diff(&t, g).steps.is_empty() {
        return None;
    }
    let changed = |a: Option<i32>, b: Option<i32>| if a != b { b } else { None };
    let volt = |s: &GpuState| s.gfx.as_ref().map(|x| x.voltage);
    let pow = |s: &GpuState| s.power.as_ref().map(|x| x.limit);
    let curve = |s: &GpuState| s.fan.as_ref().map(|f| f.points.clone()).unwrap_or_default();
    let zero = |s: &GpuState| s.fan.as_ref().and_then(|f| f.zero_rpm);
    let voltage = changed(volt(g), volt(&t));
    let power = changed(pow(g), pow(&t));
    Some(Offer {
        card: g.name.split_whitespace().collect::<Vec<_>>().join(" "),
        model: model_key(&g.name),
        voltage_from: voltage.and(volt(g)),
        voltage,
        power_from: power.and(pow(g)),
        power,
        fan_curve: if curve(&t) != curve(g) { curve(&t) } else { Vec::new() },
        zero_rpm_off: zero(g) == Some(true) && zero(&t) == Some(false),
    })
}

/// The recommended tuning to offer on this PC, if any: only with the real
/// Adrenalin, no tuning saved yet and the driver not being installed.
pub fn offer(paths: &Paths) -> Option<Offer> {
    if paths.mode != Mode::Real || !paths.installed() || !matches!(load(&path(paths)), Load::Missing) {
        return None;
    }
    if super::system::driver_busy().is_some() {
        return None;
    }
    let resp = call(&Request { action: "read".into(), steps: Vec::new() }).ok()?;
    resp.gpus.iter().find_map(offer_for)
}

/// Applies the recommended tuning to the card `model` and saves it, so the
/// checks keep it. `true` if the driver holds it.
pub fn apply_preset(paths: &Paths, model: &str, drivers: &Result<Vec<String>, String>, rep: &mut Report) -> bool {
    rep.step("adr.gpu.presetStep", &[]);
    if paths.mode != Mode::Real {
        rep.fail("adr.save.readOnly", &[]);
        return false;
    }
    if let Some(p) = super::system::driver_busy() {
        rep.fail("adr.gpu.driverBusy", &[("p", &p)]);
        return false;
    }
    let now = match call(&Request { action: "read".into(), steps: Vec::new() }) {
        Ok(r) => r.gpus,
        Err(e) => {
            rep.fail("adr.gpu.saveFailed", &[("e", &e)]);
            return false;
        }
    };
    let Some(card) = now.iter().find(|g| model_key(&g.name) == model && g.tunable()) else {
        rep.fail("adr.gpu.presetNoCard", &[]);
        return false;
    };
    let target = preset_target(card);
    let d = diff(&target, card);
    report_issues(&d.issues, rep);
    for (step, from, to) in &d.steps {
        rep.info("adr.gpu.differs", &[("what", &label(&step.what)), ("from", from), ("to", to)]);
    }
    let resp = match call(&Request { action: "apply".into(), steps: d.steps.into_iter().map(|(s, _, _)| s).collect() }) {
        Ok(r) => r,
        Err(e) => {
            rep.fail("adr.gpu.applyFailed", &[("e", &e)]);
            return false;
        }
    };
    for r in resp.results.iter().filter(|r| !super::adlx::succeeded(r.code)) {
        rep.warn("adr.gpu.setFailed", &[("what", &label(&r.what)), ("e", &super::adlx::code_text(r.code))]);
    }
    let held = resp.gpus.iter().find(|n| n.same_card(card)).is_some_and(|n| diff(&target, n).steps.is_empty());
    if !held {
        rep.fail("adr.gpu.presetNotHeld", &[]);
        return false;
    }
    let saved = Saved {
        version: 1,
        date: chrono::Local::now().format("%Y-%m-%d %H:%M").to_string(),
        drivers: drivers.as_ref().cloned().unwrap_or_default(),
        adlx: resp.version,
        gpus: resp.gpus.into_iter().filter(GpuState::tunable).collect(),
        preset: Some(card.name.clone()),
        restored: Some(chrono::Local::now().to_rfc3339()),
        ..Default::default()
    };
    if let Err(e) = write(&path(paths), &saved) {
        rep.fail("adr.error", &[("e", &e.to_string())]);
        return false;
    }
    rep.done("adr.gpu.presetApplied", &[("name", &card.name)]);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn card() -> GpuState {
        GpuState {
            index: 0,
            name: "AMD Radeon RX 7800 XT".into(),
            device_id: "747E".into(),
            revision_id: "C8".into(),
            sub_system_id: "2401".into(),
            sub_system_vendor_id: "1458".into(),
            discrete: true,
            at_factory: Some(false),
            preset: None,
            auto_tuning: None,
            gfx: Some(Gfx {
                min: 500,
                max: 2485,
                voltage: 1100,
                min_range: Some(Range { min: 500, max: 3000, step: 1 }),
                max_range: Some(Range { min: 500, max: 3000, step: 1 }),
                voltage_range: Some(Range { min: 700, max: 1150, step: 5 }),
            }),
            power: Some(Power { limit: -10, range: Some(Range { min: -10, max: 15, step: 1 }), tdc: None, tdc_range: None }),
            vram: Some(Vram { max: 2438, range: Some(Range { min: 2400, max: 2700, step: 1 }), timing: Some(0) }),
            fan: Some(Fan {
                points: vec![
                    FanPoint { temp: 30, speed: 20 },
                    FanPoint { temp: 45, speed: 29 },
                    FanPoint { temp: 61, speed: 52 },
                    FanPoint { temp: 72, speed: 68 },
                    FanPoint { temp: 80, speed: 100 },
                ],
                speed_range: Some(Range { min: 15, max: 100, step: 1 }),
                temp_range: Some(Range { min: 25, max: 100, step: 1 }),
                zero_rpm: Some(false),
            }),
        }
    }

    /// What Adrenalin leaves after «Default performance tuning settings have been restored».
    pub fn factory() -> GpuState {
        let mut g = card();
        g.index = 1;
        g.at_factory = Some(true);
        g.gfx.as_mut().unwrap().max = 2565;
        g.gfx.as_mut().unwrap().voltage = 1150;
        g.power.as_mut().unwrap().limit = 0;
        let f = g.fan.as_mut().unwrap();
        f.points = vec![
            FanPoint { temp: 40, speed: 15 },
            FanPoint { temp: 55, speed: 25 },
            FanPoint { temp: 70, speed: 40 },
            FanPoint { temp: 85, speed: 60 },
            FanPoint { temp: 95, speed: 100 },
        ];
        f.zero_rpm = Some(true);
        g
    }

    #[test]
    fn same_tuning_has_no_steps() {
        let d = diff(&card(), &card());
        assert!(d.steps.is_empty() && d.issues.is_empty());
    }

    #[test]
    fn lost_tuning_is_planned_on_the_current_index() {
        let d = diff(&card(), &factory());
        let whats: Vec<&str> = d.steps.iter().map(|(s, _, _)| s.what.as_str()).collect();
        // The fans first (a fan change can reset the rest), then power and clocks.
        assert_eq!(whats, ["fanCurve", "zeroRpm", "powerLimit", "gfxMax", "gfxVoltage"]);
        assert!(d.steps.iter().all(|(s, _, _)| s.gpu == 1));
        assert!(d.issues.is_empty());
        let (curve, from, to) = &d.steps[0];
        assert_eq!(curve.points, card().fan.unwrap().points);
        assert!(from.starts_with("40°C 15%") && to.starts_with("30°C 20%"));
        assert_eq!(d.steps[1].0.value, 0);
    }

    #[test]
    fn min_goes_first_when_the_max_drops_below_it() {
        let mut saved = card();
        let mut now = card();
        saved.gfx.as_mut().unwrap().min = 600;
        saved.gfx.as_mut().unwrap().max = 900;
        now.gfx.as_mut().unwrap().min = 1000;
        let whats: Vec<String> = diff(&saved, &now).steps.into_iter().map(|(s, _, _)| s.what).collect();
        assert_eq!(whats, ["gfxMin", "gfxMax"]);
    }

    /// A new driver with other limits: what no longer fits is skipped, the rest goes on.
    #[test]
    fn new_driver_limits_skip_only_what_does_not_fit() {
        let mut now = factory();
        now.gfx.as_mut().unwrap().voltage_range = Some(Range { min: 1110, max: 1150, step: 5 });
        now.fan.as_mut().unwrap().speed_range = Some(Range { min: 25, max: 100, step: 1 });
        let d = diff(&card(), &now);
        let whats: Vec<&str> = d.steps.iter().map(|(s, _, _)| s.what.as_str()).collect();
        assert_eq!(whats, ["zeroRpm", "powerLimit", "gfxMax"]);
        assert_eq!(d.issues.len(), 2);
        assert!(matches!(d.issues[0], Issue::OutOfRange { what: "fanCurve", .. }));
        assert!(matches!(d.issues[1], Issue::OutOfRange { what: "gfxVoltage", .. }));
    }

    #[test]
    fn missing_settings_and_other_curve_sizes_are_reported_not_forced() {
        let mut now = factory();
        now.power = None;
        now.fan.as_mut().unwrap().points.pop();
        now.fan.as_mut().unwrap().zero_rpm = None;
        let d = diff(&card(), &now);
        assert_eq!(
            d.issues,
            [Issue::Gone { what: "fanCurve" }, Issue::Gone { what: "zeroRpm" }, Issue::Gone { what: "powerLimit" }]
        );
        assert!(d.steps.iter().all(|(s, _, _)| s.what != "fanCurve"));
    }

    #[test]
    fn empty_ranges_do_not_block() {
        let mut now = factory();
        now.power.as_mut().unwrap().range = Some(Range { min: 0, max: -1, step: 0 });
        assert!(diff(&card(), &now).steps.iter().any(|(s, _, _)| s.what == "powerLimit"));
    }

    /// Only a card back at factory values counts as lost; a pilot's own
    /// change (or an unknown state) is never overwritten.
    #[test]
    fn only_factory_values_count_as_lost() {
        assert!(lost(&factory()));
        let mut own = factory();
        own.at_factory = Some(false);
        assert!(!lost(&own));
        own.at_factory = None;
        assert!(!lost(&own));
    }

    fn xtx_at_factory() -> GpuState {
        let mut g = factory();
        g.name = "AMD Radeon RX 7900 XTX".into();
        g.device_id = "744C".into();
        g
    }

    /// Any AMD card: voltage 50 mV down, power to the driver's maximum,
    /// the recommended fan curve with Zero RPM off; clocks and VRAM untouched.
    #[test]
    fn preset_works_on_any_amd_card_within_its_limits() {
        let now = xtx_at_factory();
        let t = preset_target(&now);
        assert_eq!(t.gfx.as_ref().unwrap().voltage, 1100);
        assert_eq!(t.power.as_ref().unwrap().limit, 15);
        assert_eq!(t.fan.as_ref().unwrap().points, PRESET_FAN_CURVE);
        assert_eq!(t.fan.as_ref().unwrap().zero_rpm, Some(false));
        assert_eq!(t.vram, now.vram);
        assert_eq!(t.gfx.as_ref().unwrap().max, now.gfx.as_ref().unwrap().max);
        // An RX 9000 (offset: factory 0, range −200…0) and a stricter driver.
        let mut rdna4 = xtx_at_factory();
        rdna4.name = "AMD Radeon RX 9070 XT".into();
        let g = rdna4.gfx.as_mut().unwrap();
        g.voltage = 0;
        g.voltage_range = Some(Range { min: -200, max: 0, step: 1 });
        rdna4.power.as_mut().unwrap().range = Some(Range { min: -30, max: 10, step: 1 });
        rdna4.fan.as_mut().unwrap().speed_range = Some(Range { min: 30, max: 100, step: 1 });
        let t = preset_target(&rdna4);
        assert_eq!(t.gfx.as_ref().unwrap().voltage, -50);
        assert_eq!(t.power.as_ref().unwrap().limit, 10);
        assert_eq!(t.fan.as_ref().unwrap().points[0], FanPoint { temp: 35, speed: 30 });
        // An RX 6000 (no voltage through this API) still gets power and fans.
        let mut rdna2 = xtx_at_factory();
        rdna2.gfx = None;
        let t = preset_target(&rdna2);
        assert!(t.gfx.is_none());
        assert_eq!(t.power.as_ref().unwrap().limit, 15);
        // A curve with another number of points is left alone.
        let mut other = xtx_at_factory();
        other.fan.as_mut().unwrap().points.pop();
        assert_eq!(preset_target(&other).fan.unwrap().points, other.fan.unwrap().points);
    }

    #[test]
    fn offer_for_any_amd_card_at_factory() {
        let o = offer_for(&xtx_at_factory()).unwrap();
        assert_eq!((o.voltage_from, o.voltage, o.power_from, o.power), (Some(1150), Some(1100), Some(0), Some(15)));
        assert_eq!(o.fan_curve, PRESET_FAN_CURVE);
        assert!(o.zero_rpm_off);
        assert_eq!(o.model, "radeon rx 7900 xtx");
        let mut unknown = xtx_at_factory();
        unknown.name = "AMD  Radeon RX 6600".into();
        assert_eq!(offer_for(&unknown).unwrap().model, "radeon rx 6600");
        // Its own tuning (not at factory): nothing is offered.
        let mut own = xtx_at_factory();
        own.at_factory = Some(false);
        assert!(offer_for(&own).is_none());
    }

    fn at(s: &str) -> chrono::DateTime<chrono::FixedOffset> {
        chrono::DateTime::parse_from_rfc3339(s).unwrap()
    }

    fn preset_saved() -> Saved {
        let mut g = xtx_at_factory();
        g.gfx.as_mut().unwrap().voltage = 1100;
        Saved {
            version: 1,
            gpus: vec![g],
            preset: Some("AMD Radeon RX 7900 XTX".into()),
            restored: Some("2026-11-28T10:00:00-04:00".into()),
            ..Default::default()
        }
    }

    /// Recommended tuning: first loss → +25 mV; lost again → paused.
    #[test]
    fn guard_steps_back_then_pauses_the_preset() {
        let mut s = preset_saved();
        assert_eq!(guard(&mut s, &[0], at("2026-11-28T12:00:00-04:00")), Guard::StepBack(1125));
        assert_eq!(s.gpus[0].gfx.as_ref().unwrap().voltage, 1125);
        // The restore failed (not restored since): retrying is not a new loss.
        assert_eq!(guard(&mut s, &[0], at("2026-11-28T13:00:00-04:00")), Guard::Restore);
        assert_eq!(s.losses.len(), 1);
        s.restored = Some("2026-11-28T14:00:00-04:00".into());
        assert_eq!(guard(&mut s, &[0], at("2026-11-29T09:00:00-04:00")), Guard::Pause);
    }

    #[test]
    fn guard_pauses_when_the_step_back_reaches_factory_voltage() {
        let mut s = preset_saved();
        s.gpus[0].gfx.as_mut().unwrap().voltage = 1130;
        assert_eq!(guard(&mut s, &[0], at("2026-11-28T12:00:00-04:00")), Guard::Pause);
    }

    /// The pilot's own tuning: put back twice, paused at the third loss in a
    /// week; older losses don't count.
    #[test]
    fn guard_tolerates_two_losses_of_your_own_tuning() {
        let mut s = Saved { version: 1, gpus: vec![card()], ..Default::default() };
        let t = |s: &mut Saved, when: &str| {
            let g = guard(s, &[0], at(when));
            s.restored = Some(at(when).checked_add_signed(chrono::Duration::minutes(1)).unwrap().to_rfc3339());
            g
        };
        assert_eq!(t(&mut s, "2026-11-01T12:00:00-04:00"), Guard::Restore);
        assert_eq!(t(&mut s, "2026-11-20T12:00:00-04:00"), Guard::Restore);
        assert_eq!(s.losses.len(), 1, "the one from 1/11 expired");
        assert_eq!(t(&mut s, "2026-11-22T12:00:00-04:00"), Guard::Restore);
        assert_eq!(t(&mut s, "2026-11-23T12:00:00-04:00"), Guard::Pause);
        assert_eq!(s.gpus[0], card(), "own values are never changed");
    }

    #[test]
    fn cards_are_matched_by_model_not_position() {
        let mut other = card();
        other.index = 3;
        assert!(card().same_card(&other));
        other.sub_system_vendor_id = "1DA2".into();
        assert!(!card().same_card(&other));
    }

    #[test]
    fn saved_file_round_trips_and_damage_is_detected() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join(FILE);
        assert!(matches!(load(&p), Load::Missing));
        let s = Saved { version: 1, date: "2026-11-28 06:13".into(), drivers: vec!["x|1".into()], adlx: "1.4".into(), gpus: vec![card()], ..Default::default() };
        write(&p, &s).unwrap();
        let Load::Ok(back) = load(&p) else { panic!("load") };
        assert_eq!(*back, s);
        assert!(!p.with_extension("json.tmp").exists());
        std::fs::write(&p, b"\0\0\0").unwrap();
        assert!(matches!(load(&p), Load::Damaged));
        // An older file without the optional fields still loads.
        std::fs::write(&p, br#"{"version":1,"date":"d","drivers":[],"gpus":[{"name":"n","fan":{"points":[{"temp":30,"speed":20}]}}]}"#).unwrap();
        assert!(matches!(load(&p), Load::Ok(_)));
    }
}

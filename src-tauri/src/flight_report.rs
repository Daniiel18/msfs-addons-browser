//! (v4.19.0) **Per-flight log** — a single text file for each
//! finished flight, with ALL the raw metrics (track sample by
//! sample: lights, flaps, gear, speeds, phases…) plus the result
//! of the Flight Evaluation, to audit whether the evaluator is doing
//! its job well (the user's request).
//!
//! File name: `{ORIGIN}-{DESTINATION}-{CALLSIGN}.log` (the user's
//! example: `MDSD-KFLL-JBU7877.log`). If the callsign does not exist, flight_number
//! is used and as a last resort `FLIGHT<id>`. If a file with that name
//! already exists from ANOTHER flight (same route + callsign flown
//! twice), `-<id>` is appended to keep a unique log per flight;
//! re-evaluating the SAME flight overwrites its own file.
//!
//! Location: `<data>/logs/flights/` — alongside the `simfleet.*.log` files.
//!
//! It only READS from the DB (load_context) and writes the file: it does not touch the
//! finish_flight flow nor the FPM/touchdown capture.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use crate::scoring::{load_context, FlightContext, ScoreReport, TrackSample};

/// Mark on the file's first line — it serves to recognize whether an
/// existing file belongs to this same flight (→ overwrite) or to
/// another with the same name (→ append a suffix).
fn header_marker(flight_id: i64) -> String {
    format!("# SimFleet Flight Report — flight #{flight_id}")
}

/// Sanitizes a name component: only alphanumeric ASCII, in
/// uppercase. It avoids `/ \ : * ? " < > |` and spaces.
fn clean(part: &str) -> String {
    part.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_uppercase()
}

fn base_name(ctx: &FlightContext) -> String {
    let orig = ctx
        .origin_icao
        .as_deref()
        .map(clean)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "UNK".into());
    let dest = ctx
        .destination_icao
        .as_deref()
        .map(clean)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "UNK".into());
    let ident = ctx
        .callsign
        .as_deref()
        .map(clean)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            ctx.flight_number
                .as_deref()
                .map(clean)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_else(|| format!("FLIGHT{}", ctx.flight_id));
    format!("{orig}-{dest}-{ident}")
}

/// Resolves the file's final path handling name collisions
/// between different flights.
fn resolve_path(dir: &Path, ctx: &FlightContext) -> PathBuf {
    let base = base_name(ctx);
    let candidate = dir.join(format!("{base}.log"));
    if !candidate.exists() {
        return candidate;
    }
    // Does the existing file belong to THIS flight? (re-score → overwrite).
    let marker = header_marker(ctx.flight_id);
    if let Ok(text) = std::fs::read_to_string(&candidate) {
        if text.lines().next() == Some(marker.as_str()) {
            return candidate;
        }
    }
    dir.join(format!("{base}-{}.log", ctx.flight_id))
}

fn opt_i64(v: Option<i64>) -> String {
    v.map(|x| x.to_string()).unwrap_or_else(|| "-".into())
}

fn opt_f1(v: Option<f64>) -> String {
    v.map(|x| format!("{x:.1}")).unwrap_or_else(|| "-".into())
}

fn opt_bool(v: Option<bool>) -> &'static str {
    match v {
        Some(true) => "1",
        Some(false) => "0",
        None => "-",
    }
}

fn sample_line(s: &TrackSample) -> String {
    format!(
        "{ts}  {phase:<16} {lat:>10.5} {lon:>11.5}  alt={alt:>6} gs={gs:>4} ias={ias:>4} vs={vs:>6}  pitch={pitch:>5} bank={bank:>6} g={g:>4}  flaps={flaps:>3}% gear={gear} spoil={spoil:>3}%  nav={nav} bcn={bcn} taxi={taxi} land={land} strb={strb}  pbrk={pbrk} xpdr={xpdr} n1={n1} stall={stall}",
        ts = s.ts,
        phase = s.scoring_phase.as_deref().unwrap_or("-"),
        lat = s.lat,
        lon = s.lon,
        alt = opt_i64(s.alt_ft),
        gs = opt_i64(s.gs_kt),
        ias = opt_i64(s.ias_kt),
        vs = opt_i64(s.vs_fpm),
        pitch = opt_f1(s.pitch_deg),
        bank = opt_f1(s.bank_deg),
        g = opt_f1(s.g_force),
        flaps = opt_i64(s.flaps_pct),
        gear = match s.gear_down {
            Some(true) => "DN",
            Some(false) => "UP",
            None => "-",
        },
        spoil = opt_i64(s.spoilers_pct),
        nav = opt_bool(s.light_nav),
        bcn = opt_bool(s.light_beacon),
        taxi = opt_bool(s.light_taxi),
        land = opt_bool(s.light_landing),
        strb = opt_bool(s.light_strobe),
        pbrk = opt_bool(s.parking_brake),
        xpdr = opt_i64(s.transponder_code),
        n1 = opt_f1(s.eng_n1_max),
        stall = opt_bool(s.stall_warning),
    )
}

/// Writes the flight's full report. Returns the path written.
pub async fn write_flight_report(
    pool: &sqlx::SqlitePool,
    flight_id: i64,
    report: &ScoreReport,
    data_dir: &Path,
) -> anyhow::Result<PathBuf> {
    let ctx = load_context(pool, flight_id).await?;

    let dir = data_dir.join("logs").join("flights");
    std::fs::create_dir_all(&dir)?;
    let path = resolve_path(&dir, &ctx);

    let mut out = String::with_capacity(64 * 1024 + ctx.track.len() * 220);
    let _ = writeln!(out, "{}", header_marker(flight_id));
    let _ = writeln!(
        out,
        "# Generado: {}",
        chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ")
    );
    let _ = writeln!(out, "{}", "=".repeat(78));
    let _ = writeln!(
        out,
        "Ruta:        {} -> {}",
        ctx.origin_icao.as_deref().unwrap_or("?"),
        ctx.destination_icao.as_deref().unwrap_or("?"),
    );
    let _ = writeln!(
        out,
        "Vuelo:       callsign={} flight_number={} airline={}",
        ctx.callsign.as_deref().unwrap_or("-"),
        ctx.flight_number.as_deref().unwrap_or("-"),
        ctx.airline_icao.as_deref().unwrap_or("-"),
    );
    let _ = writeln!(
        out,
        "Aeronave:    {} ({})",
        ctx.aircraft_atc_type.as_deref().unwrap_or("-"),
        ctx.aircraft_title.as_deref().unwrap_or("-"),
    );
    let _ = writeln!(
        out,
        "Tiempos:     started={} ended={} flight_time_s={}",
        ctx.started_at,
        ctx.ended_at.as_deref().unwrap_or("-"),
        opt_i64(ctx.flight_time_s),
    );
    let _ = writeln!(
        out,
        "Métricas:    distance_nm={} max_alt_ft={} max_gs_kt={} landing_fpm={}",
        ctx.distance_nm
            .map(|d| format!("{d:.0}"))
            .unwrap_or_else(|| "-".into()),
        opt_i64(ctx.max_altitude_ft),
        opt_i64(ctx.max_ground_speed_kt),
        opt_i64(ctx.landing_fpm),
    );
    let _ = writeln!(
        out,
        "Estado:      {} · arrival_gate={}",
        ctx.status,
        ctx.arrival_gate.as_deref().unwrap_or("-"),
    );

    // ---- Fases ------------------------------------------------------
    let _ = writeln!(out, "\n## FASES ({} registradas)", ctx.phases.len());
    for p in &ctx.phases {
        let _ = writeln!(
            out,
            "  {:<16} {} -> {}",
            p.phase,
            p.entered_at,
            p.exited_at.as_deref().unwrap_or("(abierta)"),
        );
    }

    // ---- Flight Evaluation ------------------------------------------
    let _ = writeln!(
        out,
        "\n## FLIGHT EVALUATION — {}/{} ({:.0}%) grade {}",
        report.total, report.max, report.percentage, report.grade
    );
    let mut last_phase = String::new();
    for item in &report.items {
        if item.phase != last_phase {
            let _ = writeln!(out, "  [{}]", item.phase);
            last_phase = item.phase.clone();
        }
        let mark = match item.status.as_str() {
            "done" => "PASS",
            "missed" => "FAIL",
            _ => "N/A ",
        };
        let _ = writeln!(
            out,
            "    {mark} {:<38} evidence={}",
            item.rule_id, item.evidence
        );
    }

    // ---- Track sample a sample --------------------------------------
    let _ = writeln!(
        out,
        "\n## TRACK ({} samples — luces: 1=on 0=off '-'=sin dato)",
        ctx.track.len()
    );
    for s in &ctx.track {
        let _ = writeln!(out, "{}", sample_line(s));
    }

    std::fs::write(&path, out)?;
    prune(&dir, KEEP_REPORTS);
    Ok(path)
}

/// How many flight reports stay in `logs/flights` (newest first).
const KEEP_REPORTS: usize = 200;

/// Deletes the oldest `.log` reports beyond `keep`.
fn prune(dir: &Path, keep: usize) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut reports: Vec<(std::time::SystemTime, PathBuf)> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("log")))
        .filter_map(|p| Some((std::fs::metadata(&p).ok()?.modified().ok()?, p)))
        .collect();
    if reports.len() <= keep {
        return;
    }
    reports.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, old) in reports.into_iter().skip(keep) {
        let _ = std::fs::remove_file(old);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_newest_reports_stay() {
        let dir = tempfile::tempdir().unwrap();
        let now = std::time::SystemTime::now();
        for i in 0..5u64 {
            let p = dir.path().join(format!("R{i}.log"));
            std::fs::write(&p, "x").unwrap();
            let f = std::fs::File::options().write(true).open(&p).unwrap();
            f.set_modified(now - std::time::Duration::from_secs(100 - i)).unwrap();
        }
        std::fs::write(dir.path().join("notes.txt"), "kept").unwrap();
        prune(dir.path(), 3);
        let mut left: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left, ["R2.log", "R3.log", "R4.log", "notes.txt"]);
    }
}

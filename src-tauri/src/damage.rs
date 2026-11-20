//! (v3.26.0 — P7.10) Damage analyzer / "forced flight".
//!
//! MSFS 2020 does NOT expose structural damage nor gear/flap failure through
//! SimConnect (that is exclusive to MSFS 2024). What it DOES expose and we use
//! as a proxy for mistreatment of the aircraft, captured per track sample:
//!   · OVERSPEED WARNING    → flew above Vmo/Mmo.
//!   · WARNING OIL PRESSURE  → oil pressure out of range (engine damage).
//!   · STALL WARNING         → entered a stall (migration 031).
//!   · G FORCE               → structural over-G (already in g_force).
//!
//! The verdict summarizes the flight as CLEAN / FORCED / DAMAGED:
//!   · clean   — no warnings and G within the normal range.
//!   · forced  — transient warnings or high G (near the limit).
//!   · damaged — sustained oil failure, sustained overspeed or
//!               G outside the structural limits (>+3.0 / <-1.0).
//!   · no_data — the flight did not capture this data (old / VAS imports):
//!               it is not penalized, only reported.

use serde::Serialize;
use sqlx::SqlitePool;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DamageReport {
    /// "clean" | "forced" | "damaged" | "no_data".
    pub verdict: String,
    /// false when the flight captured none of this data.
    pub has_data: bool,
    pub overspeed_samples: i64,
    pub stall_samples: i64,
    pub oil_press_samples: i64,
    pub max_g: Option<f64>,
    pub min_g: Option<f64>,
    /// i18n keys of the reasons (the frontend translates them).
    pub reasons: Vec<String>,
}

/// Analyzes a flight's track and returns the damage verdict.
pub async fn analyze(pool: &SqlitePool, flight_id: i64) -> anyhow::Result<DamageReport> {
    let rows = sqlx::query_as::<_, (Option<f64>, Option<i64>, Option<i64>, Option<i64>)>(
        r#"
        SELECT g_force, overspeed_warning, oil_press_warning, stall_warning
        FROM flight_log_track
        WHERE flight_id = ?1
        ORDER BY ts ASC, id ASC
        "#,
    )
    .bind(flight_id)
    .fetch_all(pool)
    .await?;

    let mut overspeed = 0i64;
    let mut oil = 0i64;
    let mut stall = 0i64;
    let mut max_g: Option<f64> = None;
    let mut min_g: Option<f64> = None;
    let mut any_warn_col = false;
    let mut any_g = false;

    for (g, ov, op, st) in &rows {
        if let Some(g) = g {
            if g.is_finite() {
                any_g = true;
                max_g = Some(max_g.map_or(*g, |m: f64| m.max(*g)));
                min_g = Some(min_g.map_or(*g, |m: f64| m.min(*g)));
            }
        }
        if let Some(v) = ov {
            any_warn_col = true;
            if *v != 0 {
                overspeed += 1;
            }
        }
        if let Some(v) = op {
            any_warn_col = true;
            if *v != 0 {
                oil += 1;
            }
        }
        if let Some(v) = st {
            any_warn_col = true;
            if *v != 0 {
                stall += 1;
            }
        }
    }

    let has_data = any_warn_col || any_g;
    if !has_data {
        return Ok(DamageReport {
            verdict: "no_data".into(),
            has_data: false,
            overspeed_samples: 0,
            stall_samples: 0,
            oil_press_samples: 0,
            max_g: None,
            min_g: None,
            reasons: vec![],
        });
    }

    let mut reasons: Vec<String> = Vec::new();
    let mut damaged = false;
    let mut forced = false;

    // Oil pressure: system failure. Sustained (>=3 samples ~30s)
    // = damage; a one-off blip = warning (forced).
    if oil >= 3 {
        damaged = true;
        reasons.push("fb.damage.reason.oil_press".into());
    } else if oil >= 1 {
        forced = true;
        reasons.push("fb.damage.reason.oil_press_brief".into());
    }

    // Overspeed. Sustained (>=6 samples ~60s) = structural damage; a
    // one-off warning = forced.
    if overspeed >= 6 {
        damaged = true;
        reasons.push("fb.damage.reason.overspeed_sustained".into());
    } else if overspeed >= 1 {
        forced = true;
        reasons.push("fb.damage.reason.overspeed".into());
    }

    // Stall. It always counts as forced.
    if stall >= 3 {
        forced = true;
        reasons.push("fb.damage.reason.stall".into());
    } else if stall >= 1 {
        forced = true;
        reasons.push("fb.damage.reason.stall_brief".into());
    }

    // G-force. Typical transport limits: +2.5 / -1.0 g. Above
    // with margin = structural damage.
    if let Some(mx) = max_g {
        if mx > 3.0 {
            damaged = true;
            reasons.push("fb.damage.reason.overg".into());
        } else if mx > 2.5 {
            forced = true;
            reasons.push("fb.damage.reason.high_g".into());
        }
    }
    if let Some(mn) = min_g {
        if mn < -1.0 {
            damaged = true;
            reasons.push("fb.damage.reason.neg_overg".into());
        } else if mn < 0.0 {
            forced = true;
            reasons.push("fb.damage.reason.neg_g".into());
        }
    }

    let verdict = if damaged {
        "damaged"
    } else if forced {
        "forced"
    } else {
        "clean"
    };

    Ok(DamageReport {
        verdict: verdict.into(),
        has_data: true,
        overspeed_samples: overspeed,
        stall_samples: stall,
        oil_press_samples: oil,
        max_g,
        min_g,
        reasons,
    })
}

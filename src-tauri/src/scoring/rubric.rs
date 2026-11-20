//! Rubric — defines the rules that make up the score. Each rule
//! has a stable id, a visible label, the phase it belongs to, a weight
//! (`points_max`) and an evaluator (closure).
//!
//! The rule is evaluated against `FlightContext`. The result is a
//! `ScoreItem` with points earned, passed/failed, severity and evidence
//! (JSON with the observed values that triggered the verdict).
//!
//! ## Design (v3.7.0 — Phase O)
//!
//! The rubric was rewritten entirely to align with the scoring
//! rubric of VAS (Virtual Airline System) platforms — the
//! format the user receives in their VA after uploading a flight via
//! ACARS. The idea is that **what SimFleet computes internally
//! matches what the airline will see** on its own website.
//!
//! 13 phases, ~35 rules, total max ≈ 2115 points:
//!
//! | Phase            | Pts  | Rules |
//! |------------------|------|--------|
//! | General          | 590  | pitch±20, bank30, g_force2, overspeed, stall, max_alt |
//! | Pre-Departure    | 300  | parking_brake, engines_off, flaps_up, spoilers_up, ample_time |
//! | Pushback         | 160  | nav_light, beacon_light, doors, engines_off_at_start |
//! | Taxi-Out         |  80  | speed≤30, flaps_set, transponder, taxi_light |
//! | Take-Off         |  55  | landing_light, strobe, pitch≤15 |
//! | Take-Off Accel   | 105  | gear_up, ias≤250 |
//! | Initial Climb    |  40  | flaps_retracted, landing_light_off_10k |
//! | Cruise           | 120  | gear_up, landing_light_off, flaps_up, doors_closed |
//! | Initial Approach |  85  | pitch≥-15, flaps_deployed, ias≤200, landing_light |
//! | Final Approach   | 260  | pitch≥-15, flaps, gear_down, spoilers_armed, ias≤250 |
//! | Landing          |  50  | vs≤1000fpm |
//! | Taxi-In          |  80  | landing_light_off, speed≤30, flaps_retracted, taxi_light |
//! | Arrived          | 190  | parking_brake, flaps_up, spoilers_up, engines_off |
//!
//! ## Skipped rules (v3.7.0)
//!
//! For flights imported from VAS-ACARS, fields such as `light_*`,
//! `pitch_deg`, `bank_deg`, etc. are left NULL — the ACARS .bin does not
//! export them. The evaluators detect the absence and return
//! `severity = "skipped"` with `points_max = 0` (not `rule.points_max`).
//!
//! The loop in `score_flight` now sums `item.points_max` (not the rule's),
//! so skipped rules do not inflate the denominator and the score %
//! stays meaningful even with partial data.
//!
//! For SimConnect flights, **all** fields are populated — the
//! watcher captures the VAS-aligned simvars (LIGHT NAV / TAXI / etc.)
//! per sample and persists them in `flight_log_track`.
//!
//! ## Grade derived from the %:
//! · A ≥ 95%, B ≥ 85%, C ≥ 70%, D ≥ 50%, F < 50%

use serde_json::json;

use super::{FlightContext, ScoreItem, TrackSample};

#[allow(dead_code)] // Variants kept for completeness even if not all referenced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    General,
    PreDeparture,
    Pushback,
    TaxiOut,
    Takeoff,
    TakeoffAccel,
    InitialClimb,
    Climb,
    Cruise,
    Descent,
    InitialApproach,
    FinalApproach,
    Approach, // legacy alias — kept for backwards-compat with old score_items
    Landing,
    TaxiIn,
    Arrived,
}

impl Phase {
    pub fn as_str(&self) -> &'static str {
        match self {
            Phase::General => "general",
            Phase::PreDeparture => "pre_departure",
            Phase::Pushback => "pushback",
            Phase::TaxiOut => "taxi_out",
            Phase::Takeoff => "takeoff",
            Phase::TakeoffAccel => "takeoff_accel",
            Phase::InitialClimb => "initial_climb",
            Phase::Climb => "climb",
            Phase::Cruise => "cruise",
            Phase::Descent => "descent",
            Phase::InitialApproach => "initial_approach",
            Phase::FinalApproach => "final_approach",
            Phase::Approach => "approach",
            Phase::Landing => "landing",
            Phase::TaxiIn => "taxi_in",
            Phase::Arrived => "arrived",
        }
    }
}

/// (v4.1.0) Canonical chronological order of a phase (string) for the
/// checklist-style presentation. Persisted phases used to be read
/// `ORDER BY phase` (alphabetical) → "approach" came out on top and "taxi"
/// at the bottom. This maps each phase name to its real flight index;
/// `general` (limits for the whole flight) goes last. Unknown → 99.
pub fn phase_order(phase: &str) -> u8 {
    match phase {
        "pre_departure" | "preflight" => 0,
        "pushback" => 1,
        "taxi_out" => 2,
        "takeoff" => 3,
        "takeoff_accel" => 4,
        "initial_climb" => 5,
        "climb" | "climbing" => 6,
        "cruise" => 7,
        "descent" => 8,
        "initial_approach" => 9,
        "final_approach" | "approach" => 10,
        "landing" => 11,
        "taxi_in" | "landed_rollout" => 12,
        "arrived" | "parking" | "deboarding" => 13,
        "general" => 14,
        _ => 99,
    }
}

/// (v4.1.0) Index of a rule within `RULES` — to sort the items
/// WITHIN a phase the same way as the checklist flow. None if
/// the rule_id does not exist (rule retired in a later version).
pub fn rule_index(rule_id: &str) -> Option<usize> {
    RULES.iter().position(|r| r.id == rule_id)
}

/// (v4.1.0) Aircraft category — decides which checklist items
/// apply. Detected from the title/type in `scoring::aircraft_category`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    Airliner,
    Turboprop,
    Ga,
}

/// (v4.1.0) Does the rule apply to this aircraft category? If not, the
/// scoring marks it "na" (— not applicable) and does NOT penalize the checklist %.
///
/// Conservative: most rules are data-driven and resolve themselves
/// (an aircraft without spoilers reports spoilers=0 → passes "spoilers not
/// deployed"; without a pushback phase → those rules stay empty → skip).
/// We only exclude for GA (light aircraft) the items that clearly do not
/// apply to it and that WOULD produce an unfair "✗": IFR transponder
/// (it often flies VFR), takeoff flaps (many take off with flaps 0) and the
/// pushback group. Airliner/Turboprop = all apply.
pub fn rule_applies_to(rule_id: &str, cat: Category) -> bool {
    match cat {
        Category::Airliner | Category::Turboprop => true,
        Category::Ga => !matches!(
            rule_id,
            "taxi_out_transponder"
                | "taxi_out_flaps_set"
                | "pushback_nav_light"
                | "pushback_beacon_light"
                | "pushback_doors_closed"
                // (v4.22.0) GA no tiene ground spoilers auto-deploy.
                | "landing_spoilers_deployed"
                // (21/10) Airline criterion (landing flaps ≥ 50 %).
                | "final_approach_stabilized"
        ),
    }
}

pub type Evaluator = fn(&FlightContext, &Rule) -> ScoreItem;

pub struct Rule {
    pub id: &'static str,
    pub label: &'static str,
    pub phase: Phase,
    pub points_max: i64,
    pub evaluator: Evaluator,
}

/// Flat list of all the rules. The order defines the evaluation
/// order and the order in which they are persisted — the UI groups them by
/// `phase` to show the breakdown.
pub static RULES: &[Rule] = &[
    // ============================================================
    // GENERAL (590 pts) — Aircraft state during the WHOLE flight
    // ============================================================
    Rule {
        id: "general_pitch_up_limit",
        label: "Pitch up never more than +20°",
        phase: Phase::General,
        points_max: 70,
        evaluator: eval_pitch_up_limit,
    },
    Rule {
        id: "general_pitch_down_limit",
        label: "Pitch down never less than -20°",
        phase: Phase::General,
        points_max: 70,
        evaluator: eval_pitch_down_limit,
    },
    Rule {
        id: "general_bank_limit",
        label: "Bank angle never more than 30°",
        phase: Phase::General,
        points_max: 100,
        evaluator: eval_bank_limit,
    },
    Rule {
        id: "general_g_force_limit",
        label: "G-Force never more than 2G",
        phase: Phase::General,
        points_max: 100,
        evaluator: eval_g_force_limit,
    },
    Rule {
        id: "general_no_overspeed",
        label: "Overspeed never indicated",
        phase: Phase::General,
        points_max: 50,
        evaluator: eval_no_overspeed,
    },
    Rule {
        id: "general_no_stall",
        label: "Stall never indicated",
        phase: Phase::General,
        points_max: 100,
        evaluator: eval_no_stall,
    },
    Rule {
        id: "general_max_service_ceiling",
        label: "Max service ceiling not exceeded",
        phase: Phase::General,
        points_max: 100,
        evaluator: eval_max_service_ceiling,
    },
    // (21/10) Exceedances recorded by the flight's Tech Log (Fenix/PMDG
    // TechLog or SimFleet's): flap/gear overspeed, hot brakes,
    // tail strike, hard landing…
    Rule {
        id: "general_techlog_exceedances",
        label: "No exceedances recorded by the Tech Log",
        phase: Phase::General,
        points_max: 60,
        evaluator: eval_techlog_exceedances,
    },
    // ============================================================
    // PRE-DEPARTURE (300 pts) — Before pushback
    // ============================================================
    Rule {
        id: "predep_parking_brake",
        label: "Parking brake applied",
        phase: Phase::PreDeparture,
        points_max: 70,
        evaluator: eval_predep_parking_brake,
    },
    // (21/10) Dispatched without open NO-GO items (according to the Tech Log).
    Rule {
        id: "predep_dispatch_ok",
        label: "Dispatched without NO-GO items",
        phase: Phase::PreDeparture,
        points_max: 60,
        evaluator: eval_predep_dispatch_ok,
    },
    Rule {
        id: "predep_engines_off",
        label: "Engines off at start (cold start)",
        phase: Phase::PreDeparture,
        points_max: 100,
        evaluator: eval_predep_engines_off,
    },
    Rule {
        id: "predep_flaps_up",
        label: "Flaps in up position",
        phase: Phase::PreDeparture,
        points_max: 20,
        evaluator: eval_predep_flaps_up,
    },
    Rule {
        id: "predep_spoilers_stowed",
        label: "Spoilers not deployed",
        phase: Phase::PreDeparture,
        points_max: 40,
        evaluator: eval_predep_spoilers_stowed,
    },
    Rule {
        id: "predep_ample_time",
        label: "Ample pre-departure time",
        phase: Phase::PreDeparture,
        points_max: 70,
        evaluator: eval_predep_ample_time,
    },
    // ============================================================
    // PUSHBACK (160 pts) — During pushback
    // ============================================================
    Rule {
        id: "pushback_nav_light",
        label: "Navigation lights used",
        phase: Phase::Pushback,
        points_max: 20,
        evaluator: eval_pushback_nav_light,
    },
    Rule {
        id: "pushback_beacon_light",
        label: "Beacon light used",
        phase: Phase::Pushback,
        points_max: 50,
        evaluator: eval_pushback_beacon_light,
    },
    // (v4.15.0 #3) Rule "Pushback started with engines off" REMOVED:
    // in real aviation the tow begins with the engines off and
    // they are started DURING pushback — it is a normal procedure,
    // not a fault. Penalizing it was wrong.
    Rule {
        id: "pushback_doors_closed",
        label: "Doors closed",
        phase: Phase::Pushback,
        points_max: 10,
        evaluator: eval_pushback_doors_closed,
    },
    // ============================================================
    // TAXI-OUT (80 pts) — Taxi to the runway
    // ============================================================
    Rule {
        id: "taxi_out_speed",
        label: "Taxi speed never more than 30 kt",
        phase: Phase::TaxiOut,
        points_max: 20,
        evaluator: eval_taxi_out_speed,
    },
    Rule {
        id: "taxi_out_flaps_set",
        label: "Flaps set for takeoff",
        phase: Phase::TaxiOut,
        points_max: 20,
        evaluator: eval_taxi_out_flaps_set,
    },
    Rule {
        id: "taxi_out_transponder",
        label: "Transponder set to IFR code",
        phase: Phase::TaxiOut,
        points_max: 20,
        evaluator: eval_taxi_out_transponder,
    },
    Rule {
        id: "taxi_out_taxi_light",
        label: "Taxi light used",
        phase: Phase::TaxiOut,
        points_max: 10,
        evaluator: eval_taxi_out_taxi_light,
    },
    Rule {
        id: "taxi_out_nav_light",
        label: "Navigation lights used",
        phase: Phase::TaxiOut,
        points_max: 10,
        evaluator: eval_taxi_out_nav_light,
    },
    // ============================================================
    // TAKE-OFF (55 pts) — Takeoff roll + rotation
    // ============================================================
    Rule {
        id: "takeoff_landing_light",
        label: "Landing lights used",
        phase: Phase::Takeoff,
        points_max: 10,
        evaluator: eval_takeoff_landing_light,
    },
    Rule {
        id: "takeoff_strobe_light",
        label: "Strobe lights used",
        phase: Phase::Takeoff,
        points_max: 20,
        evaluator: eval_takeoff_strobe_light,
    },
    Rule {
        id: "takeoff_pitch_limit",
        label: "Pitch never more than 15°",
        phase: Phase::Takeoff,
        points_max: 25,
        evaluator: eval_takeoff_pitch_limit,
    },
    // ============================================================
    // TAKE-OFF ACCELERATION (105 pts) — 0..1000 ft AGL
    // ============================================================
    Rule {
        id: "takeoff_accel_gear_up",
        label: "Landing gear retracted",
        phase: Phase::TakeoffAccel,
        points_max: 75,
        evaluator: eval_takeoff_accel_gear_up,
    },
    Rule {
        id: "takeoff_accel_ias_limit",
        label: "Indicated airspeed ≤ 250 kt",
        phase: Phase::TakeoffAccel,
        points_max: 30,
        evaluator: eval_takeoff_accel_ias_limit,
    },
    // ============================================================
    // INITIAL CLIMB (40 pts) — 1000..10000 ft AGL
    // ============================================================
    Rule {
        id: "initial_climb_flaps_retracted",
        label: "Flaps fully retracted",
        phase: Phase::InitialClimb,
        points_max: 30,
        evaluator: eval_initial_climb_flaps_retracted,
    },
    Rule {
        id: "initial_climb_landing_light_off",
        label: "Landing lights off after 10,000 ft",
        phase: Phase::InitialClimb,
        points_max: 10,
        evaluator: eval_initial_climb_landing_light_off,
    },
    // ============================================================
    // CRUISE (120 pts) — Above 10,000 ft
    // ============================================================
    Rule {
        id: "cruise_gear_up",
        label: "Landing gear not deployed",
        phase: Phase::Cruise,
        points_max: 40,
        evaluator: eval_cruise_gear_up,
    },
    Rule {
        id: "cruise_landing_light_off",
        label: "Landing lights not used",
        phase: Phase::Cruise,
        points_max: 20,
        evaluator: eval_cruise_landing_light_off,
    },
    Rule {
        id: "cruise_flaps_up",
        label: "Flaps not deployed",
        phase: Phase::Cruise,
        points_max: 50,
        evaluator: eval_cruise_flaps_up,
    },
    Rule {
        id: "cruise_doors_closed",
        label: "Doors closed",
        phase: Phase::Cruise,
        points_max: 10,
        evaluator: eval_cruise_doors_closed,
    },
    // ============================================================
    // INITIAL APPROACH (85 pts) — 1800..10000 ft, descending
    // ============================================================
    Rule {
        id: "initial_approach_pitch_limit",
        label: "Pitch never less than -15°",
        phase: Phase::InitialApproach,
        points_max: 25,
        evaluator: eval_initial_approach_pitch_limit,
    },
    Rule {
        id: "initial_approach_flaps_deployed",
        label: "Flaps deployed",
        phase: Phase::InitialApproach,
        points_max: 20,
        evaluator: eval_initial_approach_flaps_deployed,
    },
    Rule {
        id: "initial_approach_ias_limit",
        label: "Indicated airspeed ≤ 250 kt (below 10,000 ft)",
        phase: Phase::InitialApproach,
        points_max: 30,
        evaluator: eval_initial_approach_ias_limit,
    },
    Rule {
        id: "initial_approach_landing_light",
        label: "Landing lights used",
        phase: Phase::InitialApproach,
        points_max: 10,
        evaluator: eval_initial_approach_landing_light,
    },
    // ============================================================
    // FINAL APPROACH (260 pts) — Below 1800 ft AGL
    // ============================================================
    Rule {
        id: "final_approach_pitch_limit",
        label: "Pitch never less than -15°",
        phase: Phase::FinalApproach,
        points_max: 25,
        evaluator: eval_final_approach_pitch_limit,
    },
    Rule {
        id: "final_approach_flaps_deployed",
        label: "Flaps deployed",
        phase: Phase::FinalApproach,
        points_max: 20,
        evaluator: eval_final_approach_flaps_deployed,
    },
    Rule {
        id: "final_approach_gear_down",
        label: "Landing gear deployed",
        phase: Phase::FinalApproach,
        points_max: 75,
        evaluator: eval_final_approach_gear_down,
    },
    Rule {
        id: "final_approach_ias_limit",
        label: "Indicated airspeed ≤ 250 kt (below 10,000 ft)",
        phase: Phase::FinalApproach,
        points_max: 100,
        evaluator: eval_final_approach_ias_limit,
    },
    // (21/10) Stabilized approach (airline criterion): from 1,000 ft
    // to the flare, gear down, landing flaps, descent ≤ ~1,000 fpm
    // and wings nearly level.
    Rule {
        id: "final_approach_stabilized",
        label: "Stabilized approach from 1,000 ft",
        phase: Phase::FinalApproach,
        points_max: 60,
        evaluator: eval_final_approach_stabilized,
    },
    Rule {
        id: "final_approach_stable_speed",
        label: "Stable speed below 500 ft",
        phase: Phase::FinalApproach,
        points_max: 40,
        evaluator: eval_final_approach_stable_speed,
    },
    // ============================================================
    // LANDING (90 pts) — Touchdown
    // ============================================================
    Rule {
        id: "landing_smooth",
        label: "Touchdown smooth or firm (≥ -600 fpm)",
        phase: Phase::Landing,
        points_max: 50,
        evaluator: eval_landing_smooth,
    },
    // (v4.22.0) Replaces "final_approach_spoilers_stowed": the airliner
    // SOP is spoilers ARMED on final (the Fenix/A320 reports the
    // armed state as a high spoilers_pct and the old rule punished it — the
    // opposite of real aviation). The right thing to verify: that the
    // ground spoilers DEPLOY at touchdown/rollout.
    Rule {
        id: "landing_spoilers_deployed",
        label: "Ground spoilers deployed on touchdown",
        phase: Phase::Landing,
        points_max: 40,
        evaluator: eval_landing_spoilers_deployed,
    },
    // (21/10) Touchdown quality beyond the fpm.
    Rule {
        id: "landing_no_bounce",
        label: "No bounce on touchdown",
        phase: Phase::Landing,
        points_max: 40,
        evaluator: eval_landing_no_bounce,
    },
    Rule {
        id: "landing_touchdown_g",
        label: "Touchdown under 1.6 G",
        phase: Phase::Landing,
        points_max: 40,
        evaluator: eval_landing_touchdown_g,
    },
    // ============================================================
    // TAXI-IN (80 pts) — Rollout + taxi to the gate
    // ============================================================
    Rule {
        id: "taxi_in_landing_light_off",
        label: "Landing lights turned off",
        phase: Phase::TaxiIn,
        points_max: 20,
        evaluator: eval_taxi_in_landing_light_off,
    },
    Rule {
        id: "taxi_in_speed",
        label: "Ground speed never more than 30 kt",
        phase: Phase::TaxiIn,
        points_max: 30,
        evaluator: eval_taxi_in_speed,
    },
    Rule {
        id: "taxi_in_flaps_retracted",
        label: "Flaps retracted",
        phase: Phase::TaxiIn,
        points_max: 20,
        evaluator: eval_taxi_in_flaps_retracted,
    },
    Rule {
        id: "taxi_in_taxi_light",
        label: "Taxi light used",
        phase: Phase::TaxiIn,
        points_max: 10,
        evaluator: eval_taxi_in_taxi_light,
    },
    // ============================================================
    // ARRIVED (190 pts) — At the gate, engines off
    // ============================================================
    Rule {
        id: "arrived_parking_brake",
        label: "Parking brake applied",
        phase: Phase::Arrived,
        points_max: 100,
        evaluator: eval_arrived_parking_brake,
    },
    Rule {
        id: "arrived_engines_off",
        label: "All engines off",
        phase: Phase::Arrived,
        points_max: 50,
        evaluator: eval_arrived_engines_off,
    },
    Rule {
        id: "arrived_flaps_up",
        label: "Flaps not deployed",
        phase: Phase::Arrived,
        points_max: 20,
        evaluator: eval_arrived_flaps_up,
    },
    Rule {
        id: "arrived_spoilers_stowed",
        label: "Spoilers not deployed",
        phase: Phase::Arrived,
        points_max: 20,
        evaluator: eval_arrived_spoilers_stowed,
    },
];

// =============================================================================
// Helpers — constructores de ScoreItem
// =============================================================================

fn pass(rule: &Rule, evidence: serde_json::Value) -> ScoreItem {
    ScoreItem {
        phase: rule.phase.as_str().to_string(),
        rule_id: rule.id.to_string(),
        label: rule.label.to_string(),
        points_earned: rule.points_max,
        points_max: rule.points_max,
        passed: true,
        severity: "info".to_string(),
        status: "done".to_string(),
        evidence,
    }
}

fn fail(rule: &Rule, severity: &str, earned: i64, evidence: serde_json::Value) -> ScoreItem {
    ScoreItem {
        phase: rule.phase.as_str().to_string(),
        rule_id: rule.id.to_string(),
        label: rule.label.to_string(),
        points_earned: earned.clamp(0, rule.points_max),
        points_max: rule.points_max,
        passed: false,
        severity: severity.to_string(),
        status: "missed".to_string(),
        evidence,
    }
}

fn partial(rule: &Rule, earned: i64, evidence: serde_json::Value) -> ScoreItem {
    let passed = earned == rule.points_max;
    let severity = if passed {
        "info"
    } else if earned >= rule.points_max / 2 {
        "warn"
    } else {
        "fail"
    };
    ScoreItem {
        phase: rule.phase.as_str().to_string(),
        rule_id: rule.id.to_string(),
        label: rule.label.to_string(),
        points_earned: earned.clamp(0, rule.points_max),
        points_max: rule.points_max,
        passed,
        severity: severity.to_string(),
        status: if passed { "done" } else { "missed" }.to_string(),
        evidence,
    }
}

/// (v3.7.0) Marks a rule as "not evaluable" — the required data
/// is not in the track. Typical for VAS imports without lights/pitch.
/// `item.points_max = 0` → it does not inflate the total score's denominator.
fn skip(rule: &Rule, reason: &str) -> ScoreItem {
    ScoreItem {
        phase: rule.phase.as_str().to_string(),
        rule_id: rule.id.to_string(),
        label: rule.label.to_string(),
        points_earned: 0,
        points_max: 0,
        passed: true,
        severity: "skipped".to_string(),
        status: "na".to_string(),
        evidence: json!({ "reason": reason }),
    }
}

// =============================================================================
// Helpers — track slices by derived sub-phase
// =============================================================================

// (v3.21.0) CRITICAL phase FIX: for flights with a canonical per-sample
// `scoring_phase` (all those from the SimConnect watcher + new ACARS)
// we filter DIRECTLY by the rubric's phase name
// (initial_climb / final_approach / pre_departure / arrived / …). Before,
// these helpers queried the OLD badge labels ("climbing" /
// "approach" / "parking") that the watcher NO longer persists → all those
// phases came out as "No data to evaluate". For legacy flights (without a
// per-sample tag) we fall back to the old route (badge + AGL band), preserving the
// scoring of VAS imports.

/// Pre-Departure (before pushback).
fn samples_pre_departure<'a>(ctx: &'a FlightContext) -> Vec<&'a TrackSample> {
    if ctx.has_scoring_phase() {
        return ctx.samples_in_phase("pre_departure");
    }
    ctx.samples_in_phase("preflight")
}

/// Take-Off Acceleration (0..1000 ft AGL).
fn samples_takeoff_accel<'a>(ctx: &'a FlightContext) -> Vec<&'a TrackSample> {
    if ctx.has_scoring_phase() {
        return ctx.samples_in_phase("takeoff_accel");
    }
    ctx.samples_in_phase("takeoff")
        .into_iter()
        .chain(ctx.samples_in_phase("climbing").into_iter())
        .filter(|s| s.alt_ft.map(|a| a < 1000).unwrap_or(false))
        .collect()
}

/// Initial Climb (1000..10000 ft AGL).
fn samples_initial_climb<'a>(ctx: &'a FlightContext) -> Vec<&'a TrackSample> {
    if ctx.has_scoring_phase() {
        return ctx.samples_in_phase("initial_climb");
    }
    ctx.samples_in_phase("climbing")
        .into_iter()
        .filter(|s| s.alt_ft.map(|a| (1000..10000).contains(&a)).unwrap_or(false))
        .collect()
}

/// Initial Approach (1800..10000 ft, descending).
fn samples_initial_approach<'a>(ctx: &'a FlightContext) -> Vec<&'a TrackSample> {
    if ctx.has_scoring_phase() {
        return ctx.samples_in_phase("initial_approach");
    }
    ctx.samples_in_phase("approach")
        .into_iter()
        .chain(ctx.samples_in_phase("descent").into_iter())
        .filter(|s| s.alt_ft.map(|a| a > 1800 && a < 10000).unwrap_or(false))
        .collect()
}

/// Final Approach (below 1800 ft AGL).
fn samples_final_approach<'a>(ctx: &'a FlightContext) -> Vec<&'a TrackSample> {
    if ctx.has_scoring_phase() {
        return ctx.samples_in_phase("final_approach");
    }
    ctx.samples_in_phase("approach")
        .into_iter()
        .filter(|s| s.alt_ft.map(|a| a <= 1800).unwrap_or(false))
        .collect()
}

/// Taxi-In (post-landing).
fn samples_taxi_in<'a>(ctx: &'a FlightContext) -> Vec<&'a TrackSample> {
    if ctx.has_scoring_phase() {
        return ctx.samples_in_phase("taxi_in");
    }
    ctx.samples_in_phase("taxi_in")
        .into_iter()
        .chain(ctx.samples_in_phase("landed_rollout").into_iter())
        .collect()
}

/// (v4.6.2) "Settled" Taxi-In — excludes the rollout's deceleration tail
/// (the monotonic drop in speed on the runway, which the phase detector
/// puts in "taxi_in" because it separates phases by speed, not by
/// runway geometry). Returns the samples FROM when the aircraft stops
/// braking (already maneuvering on a taxiway). That is where it makes sense to measure
/// taxi speed and to require that the landing lights already be
/// off (after-landing flow done).
fn samples_taxi_in_settled<'a>(ctx: &'a FlightContext) -> Vec<&'a TrackSample> {
    let s = samples_taxi_in(ctx);
    if s.len() <= 1 {
        return s;
    }
    let mut start = 0usize;
    while start + 1 < s.len() {
        match (s[start].gs_kt, s[start + 1].gs_kt) {
            (Some(a), Some(b)) if b < a => start += 1,
            _ => break,
        }
    }
    s[start..].to_vec()
}

/// (21/10) Seconds (epoch) of a sample's ISO-8601 `ts`.
fn ts_secs(ts: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(ts).ok().map(|d| d.timestamp())
}

/// (21/10) Longest continuous streak (in seconds) in which `f` was `true`.
fn longest_true_run_secs<F>(samples: &[&TrackSample], f: F) -> i64
where
    F: Fn(&TrackSample) -> Option<bool>,
{
    let mut best = 0;
    let mut start: Option<i64> = None;
    for s in samples {
        if f(s) == Some(true) {
            let t = ts_secs(&s.ts);
            if start.is_none() {
                start = t;
            }
            if let (Some(a), Some(b)) = (start, t) {
                best = best.max(b - a);
            }
        } else {
            start = None;
        }
    }
    best
}

/// (21/10) Elevation (MSL) of the arrival runway: the aircraft's altitude once on
/// the ground after landing. The track stores altitude above sea level; with this,
/// the height above the runway on final approach is estimated.
fn arrival_elevation_ft(ctx: &FlightContext) -> Option<i64> {
    let mut alts: Vec<i64> = ctx
        .track
        .iter()
        .filter(|s| matches!(s.scoring_phase.as_deref(), Some("landing" | "taxi_in" | "arrived")))
        .filter_map(|s| s.alt_ft)
        .collect();
    if alts.is_empty() {
        return None;
    }
    alts.sort_unstable();
    Some(alts[alts.len() / 2])
}

/// (21/10) Samples of the final approach with estimated height above the
/// runway in (lo, hi] ft, with that height.
fn final_approach_between(ctx: &FlightContext, lo: i64, hi: i64) -> Vec<(&TrackSample, i64)> {
    let Some(elev) = arrival_elevation_ft(ctx) else {
        return Vec::new();
    };
    samples_final_approach(ctx)
        .into_iter()
        .filter_map(|s| {
            let agl = s.alt_ft? - elev;
            (agl > lo && agl <= hi).then_some((s, agl))
        })
        .collect()
}

/// (21/10) Initial approach below 10,000 ft ABOVE SEA LEVEL. The
/// 250 kt limit and the lights coming on go by altitude, but the phase
/// is labeled by height above the terrain: near high airports or over
/// mountains it included stretches at 12,000–15,000 ft MSL (and legal 280–300 kt).
fn samples_initial_approach_below_10k<'a>(ctx: &'a FlightContext) -> Vec<&'a TrackSample> {
    samples_initial_approach(ctx)
        .into_iter()
        .filter(|s| s.alt_ft.map(|a| a < 10_000).unwrap_or(false))
        .collect()
}

/// (21/10) Does the aircraft title contain any of these keys?
fn title_has(ctx: &FlightContext, keys: &[&str]) -> bool {
    let t = format!(
        "{} {}",
        ctx.aircraft_title.as_deref().unwrap_or(""),
        ctx.aircraft_atc_type.as_deref().unwrap_or("")
    )
    .to_uppercase();
    keys.iter().any(|k| t.contains(k))
}

/// (21/10) Aircraft whose parking brake does not reach the standard simvar
/// (`BRAKE PARKING POSITION`): FlyByWire and FSLabs use their own variable. If
/// it was never seen set during the whole flight, there is no reliable data → no penalty.
/// (New FBW flights read their variable `A32NX_PARK_BRAKE_LEVER_POS`.)
fn parking_brake_unpublished(ctx: &FlightContext) -> bool {
    title_has(ctx, &["FBW", "A32NX", "A380X", "FSLABS"])
        && !ctx.track.iter().any(|s| s.parking_brake == Some(true))
}

/// (v4.6.2) Cruise core — only samples within 3000 ft of the flight's
/// ceiling. The phase detector also labels LOW level-offs
/// as "cruise" (band 1800..10000 ft level: ATC steps,
/// level segments of the descent), where flaps/gear/lights may legitimately be
/// deployed. To evaluate the cruise configuration (a "clean"
/// aircraft) we only look at the REAL cruise (near the ceiling), avoiding
/// false failures from those low level-offs.
fn samples_cruise_core<'a>(ctx: &'a FlightContext) -> Vec<&'a TrackSample> {
    let cruise = ctx.samples_in_phase("cruise");
    if cruise.is_empty() {
        return cruise;
    }
    let max_alt = cruise.iter().filter_map(|s| s.alt_ft).max().unwrap_or(0);
    if max_alt <= 0 {
        return cruise;
    }
    let floor = max_alt - 3000;
    let core: Vec<&TrackSample> = cruise
        .iter()
        .copied()
        .filter(|s| s.alt_ft.map(|a| a >= floor).unwrap_or(false))
        .collect();
    if core.is_empty() {
        cruise
    } else {
        core
    }
}

/// Arrived (engines off / parking / deboarding).
fn samples_arrived<'a>(ctx: &'a FlightContext) -> Vec<&'a TrackSample> {
    if ctx.has_scoring_phase() {
        return ctx.samples_in_phase("arrived");
    }
    ctx.samples_in_phase("parking")
        .into_iter()
        .chain(ctx.samples_in_phase("deboarding").into_iter())
        .collect()
}

// =============================================================================
// Helpers — aggregations of optional fields
// =============================================================================

/// True if **any** sample of the slice has the extractor Some — used
/// to know whether the rule has data to evaluate or must be skipped.
fn any_present<F, T>(samples: &[&TrackSample], extract: F) -> bool
where
    F: Fn(&TrackSample) -> Option<T>,
{
    samples.iter().any(|s| extract(s).is_some())
}


/// Max of an f64 field (signed).
fn max_f64<F>(samples: &[&TrackSample], extract: F) -> Option<f64>
where
    F: Fn(&TrackSample) -> Option<f64>,
{
    samples
        .iter()
        .filter_map(|s| extract(s))
        .fold(None, |acc, v| Some(acc.map_or(v, |a: f64| a.max(v))))
}

/// Min of an f64 field (signed).
fn min_f64<F>(samples: &[&TrackSample], extract: F) -> Option<f64>
where
    F: Fn(&TrackSample) -> Option<f64>,
{
    samples
        .iter()
        .filter_map(|s| extract(s))
        .fold(None, |acc, v| Some(acc.map_or(v, |a: f64| a.min(v))))
}

/// Max of an i64 field.
fn max_i64<F>(samples: &[&TrackSample], extract: F) -> Option<i64>
where
    F: Fn(&TrackSample) -> Option<i64>,
{
    samples
        .iter()
        .filter_map(|s| extract(s))
        .max()
}

/// % of samples whose bool is Some(true). If none has data, None.
fn pct_bool_true<F>(samples: &[&TrackSample], extract: F) -> Option<f32>
where
    F: Fn(&TrackSample) -> Option<bool>,
{
    let present: Vec<bool> = samples.iter().filter_map(|s| extract(s)).collect();
    if present.is_empty() {
        return None;
    }
    let true_count = present.iter().filter(|v| **v).count();
    Some(true_count as f32 / present.len() as f32)
}

// =============================================================================
// Evaluadores — GENERAL
// =============================================================================

fn eval_pitch_up_limit(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    if !any_present(&ctx.track.iter().collect::<Vec<_>>(), |s| s.pitch_deg) {
        return skip(rule, "no_pitch_data");
    }
    let max_up = max_f64(&ctx.track.iter().collect::<Vec<_>>(), |s| s.pitch_deg).unwrap_or(0.0);
    let evidence = json!({ "max_pitch_up_deg": max_up });
    match max_up {
        v if v <= 20.0 => pass(rule, evidence),
        v if v <= 25.0 => partial(rule, (rule.points_max * 2) / 3, evidence),
        v if v <= 30.0 => partial(rule, rule.points_max / 3, evidence),
        _ => fail(rule, "fail", 0, evidence),
    }
}

fn eval_pitch_down_limit(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    if !any_present(&ctx.track.iter().collect::<Vec<_>>(), |s| s.pitch_deg) {
        return skip(rule, "no_pitch_data");
    }
    let min_down = min_f64(&ctx.track.iter().collect::<Vec<_>>(), |s| s.pitch_deg).unwrap_or(0.0);
    let evidence = json!({ "min_pitch_down_deg": min_down });
    match min_down {
        v if v >= -20.0 => pass(rule, evidence),
        v if v >= -25.0 => partial(rule, (rule.points_max * 2) / 3, evidence),
        v if v >= -30.0 => partial(rule, rule.points_max / 3, evidence),
        _ => fail(rule, "fail", 0, evidence),
    }
}

fn eval_bank_limit(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    let track: Vec<&TrackSample> = ctx.track.iter().collect();
    if !any_present(&track, |s| s.bank_deg) {
        return skip(rule, "no_bank_data");
    }
    // (v3.29.0 #8) Robustness: we measure SUSTAINED bank with the
    // 98th percentile of |bank|, not the absolute maximum. The user reported
    // that the rule was unreliable: a single spurious sample (a simvar
    // glitch or half a second of bank in a normal turn) wiped out
    // the points. The p98 ignores 1-2 isolated peaks and reflects the
    // flight's real bank. We also store the maximum in the evidence so
    // the user sees both numbers.
    let mut banks: Vec<f64> = track
        .iter()
        .filter_map(|s| s.bank_deg.map(f64::abs))
        .collect();
    banks.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let idx = ((banks.len() as f64 * 0.98).ceil() as usize)
        .saturating_sub(1)
        .min(banks.len() - 1);
    let p98 = banks[idx];
    let max_bank = banks.last().copied().unwrap_or(0.0);
    let evidence = json!({ "bank_p98_deg": p98 as i64, "max_bank_deg": max_bank as i64 });
    match p98 {
        v if v <= 30.0 => pass(rule, evidence),
        v if v <= 45.0 => partial(rule, (rule.points_max * 2) / 3, evidence),
        v if v <= 60.0 => partial(rule, rule.points_max / 3, evidence),
        _ => fail(rule, "fail", 0, evidence),
    }
}

fn eval_g_force_limit(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    if !any_present(&ctx.track.iter().collect::<Vec<_>>(), |s| s.g_force) {
        return skip(rule, "no_g_force_data");
    }
    // (21/10) > 4 G = garbage data from the simulator (loads, repositionings):
    // it does not count. An airliner would not survive that load without breaking.
    let max_g = max_f64(&ctx.track.iter().collect::<Vec<_>>(), |s| s.g_force.filter(|g| *g <= 4.0))
        .unwrap_or(1.0);
    let evidence = json!({ "max_g_force": max_g });
    match max_g {
        v if v <= 2.0 => pass(rule, evidence),
        v if v <= 2.5 => partial(rule, (rule.points_max * 2) / 3, evidence),
        v if v <= 3.0 => partial(rule, rule.points_max / 3, evidence),
        _ => fail(rule, "fail", 0, evidence),
    }
}

fn eval_no_overspeed(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    // (v3.7.0) Overspeed proxy: IAS > 350 kt below 10k ft. SimConnect
    // exposes `OVERSPEED INDICATOR` but it requires another simvar; we use
    // IAS+ALT as a stable heuristic. If there is no IAS, skip.
    let track_refs: Vec<&TrackSample> = ctx.track.iter().collect();
    if !any_present(&track_refs, |s| s.ias_kt) {
        return skip(rule, "no_ias_data");
    }
    let over: Vec<(i64, i64)> = track_refs
        .iter()
        .filter_map(|s| match (s.alt_ft, s.ias_kt) {
            (Some(alt), Some(ias)) if alt < 10000 && ias > 350 => Some((alt, ias)),
            _ => None,
        })
        .collect();
    let evidence = json!({ "overspeed_samples": over.len(), "examples": over.iter().take(3).collect::<Vec<_>>() });
    match over.len() {
        0 => pass(rule, evidence),
        1..=3 => partial(rule, rule.points_max / 2, evidence),
        _ => fail(rule, "fail", 0, evidence),
    }
}

fn eval_no_stall(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    // (v3.21.0) STALL WARNING is now captured per sample. If no
    // sample has it (old flight / VAS import), an honest skip.
    let track: Vec<&TrackSample> = ctx.track.iter().collect();
    if !any_present(&track, |s| s.stall_warning) {
        return skip(rule, "stall_indicator_not_captured");
    }
    let stalls = track
        .iter()
        .filter(|s| s.stall_warning == Some(true))
        .count();
    let evidence = json!({ "stall_warning_samples": stalls });
    match stalls {
        0 => pass(rule, evidence),
        1..=2 => partial(rule, rule.points_max / 2, evidence),
        _ => fail(rule, "fail", 0, evidence),
    }
}

fn eval_max_service_ceiling(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    // Without the aircraft's design max alt, we cannot compare. Heuristic:
    // if max_altitude_ft > 50,000 ft it is probably outside the specs
    // of a typical commercial aircraft. Acceptable as a broad guard.
    let Some(max_alt) = ctx.max_altitude_ft else {
        return skip(rule, "no_max_alt_data");
    };
    let evidence = json!({ "max_altitude_ft": max_alt });
    match max_alt {
        a if a <= 45000 => pass(rule, evidence),
        a if a <= 51000 => partial(rule, rule.points_max / 2, evidence),
        _ => fail(rule, "fail", 0, evidence),
    }
}

// =============================================================================
// Evaluadores — PRE-DEPARTURE
// =============================================================================

fn eval_predep_parking_brake(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    let all = samples_pre_departure(ctx);
    if all.is_empty() {
        return skip(rule, "no_pre_departure_phase");
    }
    if parking_brake_unpublished(ctx) {
        return skip(rule, "aircraft_parking_brake_not_published");
    }
    // (v4.6.2) Only the STATIC period at the gate (gs < 1 kt). Releasing the
    // brake for pushback (already moving) is normal and must not
    // penalize. Before, we measured over the WHOLE pre_departure phase — which
    // includes pushback with the brake released — and the % dropped → unfair ✗.
    let static_samples: Vec<&TrackSample> = all
        .iter()
        .copied()
        .filter(|s| s.gs_kt.map(|g| g < 1).unwrap_or(true))
        .collect();
    let samples = if static_samples.is_empty() {
        all
    } else {
        static_samples
    };
    if !any_present(&samples, |s| s.parking_brake) {
        return skip(rule, "no_parking_brake_data");
    }
    let pct = pct_bool_true(&samples, |s| s.parking_brake).unwrap_or(0.0);
    // (21/10) Longest continuous streak with the brake set. Releasing it
    // at the gate for pushback (GSX asks for it before the tug arrives)
    // is correct: it is enough that it was set for a while in a row.
    let run_s = longest_true_run_secs(&samples, |s| s.parking_brake);
    let evidence = json!({
        "parking_brake_set_pct_static": (pct * 100.0) as i32,
        "longest_set_s": run_s,
    });
    // (v4.15.0 #3) Thresholds tolerant of INTERMITTENT reading of the simvar
    // BRAKE PARKING POSITION on complex aircraft (PMDG/iFly), which causes
    // false negatives: over the static period at the gate, it is enough for the
    // brake to have been set most of the time for ✓.
    if pct >= 0.5 || run_s >= 60 {
        pass(rule, evidence)
    } else if pct >= 0.25 || run_s > 0 {
        partial(rule, (rule.points_max * 2) / 3, evidence)
    } else {
        fail(rule, "fail", 0, evidence)
    }
}

fn eval_predep_engines_off(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    // (v4.6.1 FIX) The pre_departure phase INCLUDES the engine start at
    // the gate (which is normal: cold & dark → start → pushback). Before,
    // we took the phase's MAXIMUM N1, which was always high (engines already
    // started) → the rule ALWAYS marked ✗ even if the user started
    // properly cold. The real intent of this rule is to reward the COLD
    // start: that the engines were off AT THE START. That is why
    // we use the phase's MINIMUM N1: if at some point they were
    // off (<5%), the user started cold & dark → ✓. Only if they were NEVER
    // off ("ready-to-fly" spawn with engines running)
    // does the grade drop. (The APU does NOT count: eng_n1 reads TURB ENG N1 of
    // engines 1-4, not the APU.)
    let samples = samples_pre_departure(ctx);
    if samples.is_empty() {
        return skip(rule, "no_pre_departure_phase");
    }
    if !any_present(&samples, |s| s.eng_n1_max) {
        return skip(rule, "no_engine_data");
    }
    let min_n1 = samples
        .iter()
        .filter_map(|s| s.eng_n1_max)
        .fold(f64::INFINITY, f64::min);
    // (v4.22.0) Denormal clamp: the sim reports N1 as 2.2e-208 with
    // engines off — that unreadable number showed up in the evidence.
    let min_n1 = if min_n1 < 0.01 { 0.0 } else { min_n1 };
    let evidence = json!({ "min_n1_pct_pre_departure": min_n1 });
    if min_n1 < 5.0 {
        pass(rule, evidence)
    } else if min_n1 < 20.0 {
        partial(rule, rule.points_max / 2, evidence)
    } else {
        fail(rule, "fail", 0, evidence)
    }
}

fn eval_predep_flaps_up(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    let samples = samples_pre_departure(ctx);
    if !any_present(&samples, |s| s.flaps_pct) {
        return skip(rule, "no_flaps_data");
    }
    let max_flaps = max_i64(&samples, |s| s.flaps_pct).unwrap_or(0);
    let evidence = json!({ "max_flaps_pct_during_predep": max_flaps });
    if max_flaps <= 5 {
        pass(rule, evidence)
    } else {
        fail(rule, "fail", 0, evidence)
    }
}

fn eval_predep_spoilers_stowed(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    let samples = samples_pre_departure(ctx);
    if !any_present(&samples, |s| s.spoilers_pct) {
        return skip(rule, "no_spoilers_data");
    }
    let max_sp = max_i64(&samples, |s| s.spoilers_pct).unwrap_or(0);
    let evidence = json!({ "max_spoilers_pct_during_predep": max_sp });
    if max_sp <= 5 {
        pass(rule, evidence)
    } else {
        fail(rule, "fail", 0, evidence)
    }
}

fn eval_predep_ample_time(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    // Duration of the preflight phase (entered_at..exited_at). If it lasts
    // ≥ 5 min, pass. Less, partial; nothing, skip.
    let Some(range) = ctx
        .phases
        .iter()
        .find(|p| p.phase == "pre_departure" || p.phase == "preflight")
    else {
        return skip(rule, "no_preflight_phase");
    };
    let entered = chrono::DateTime::parse_from_rfc3339(&range.entered_at).ok();
    let exited = range
        .exited_at
        .as_deref()
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok());
    let (Some(a), Some(b)) = (entered, exited) else {
        return skip(rule, "preflight_phase_unclosed");
    };
    let secs = (b - a).num_seconds();
    let evidence = json!({ "preflight_seconds": secs });
    match secs {
        s if s >= 300 => pass(rule, evidence),
        s if s >= 120 => partial(rule, (rule.points_max * 2) / 3, evidence),
        s if s >= 60 => partial(rule, rule.points_max / 3, evidence),
        _ => fail(rule, "fail", 0, evidence),
    }
}

// =============================================================================
// Evaluadores — PUSHBACK
// =============================================================================

fn eval_pushback_nav_light(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    let samples = ctx.samples_in_phase("pushback");
    if samples.is_empty() {
        return skip(rule, "no_pushback_phase");
    }
    if !any_present(&samples, |s| s.light_nav) {
        return skip(rule, "no_light_nav_data");
    }
    let pct = pct_bool_true(&samples, |s| s.light_nav).unwrap_or(0.0);
    let evidence = json!({ "nav_light_on_pct": (pct * 100.0) as i32 });
    if pct >= 0.9 {
        pass(rule, evidence)
    } else if pct >= 0.5 {
        partial(rule, rule.points_max / 2, evidence)
    } else {
        fail(rule, "fail", 0, evidence)
    }
}

fn eval_pushback_beacon_light(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    let samples = ctx.samples_in_phase("pushback");
    if samples.is_empty() {
        return skip(rule, "no_pushback_phase");
    }
    if !any_present(&samples, |s| s.light_beacon) {
        return skip(rule, "no_light_beacon_data");
    }
    let pct = pct_bool_true(&samples, |s| s.light_beacon).unwrap_or(0.0);
    let evidence = json!({ "beacon_light_on_pct": (pct * 100.0) as i32 });
    if pct >= 0.9 {
        pass(rule, evidence)
    } else if pct >= 0.5 {
        partial(rule, rule.points_max / 2, evidence)
    } else {
        fail(rule, "fail", 0, evidence)
    }
}

fn eval_pushback_doors_closed(_ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    skip(rule, "doors_open_simvar_not_captured")
}

// =============================================================================
// Evaluadores — TAXI-OUT
// =============================================================================

fn eval_taxi_out_speed(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    let samples = ctx.samples_in_phase("taxi_out");
    if samples.is_empty() {
        return skip(rule, "no_taxi_out_phase");
    }
    // (v4.22.0) The phase does not change to "takeoff" until ~60-75 kt, so the
    // START of the takeoff roll fell inside taxi_out and the
    // rule failed falsely (57 kt in the CTV210 log, which was already the
    // takeoff roll). We trim the FINAL streak of monotonic acceleration
    // (the runway entry + roll); the rest of the taxi is evaluated normally.
    let gss: Vec<i64> = samples.iter().filter_map(|s| s.gs_kt).collect();
    if gss.is_empty() {
        return skip(rule, "no_gs_data");
    }
    let mut end = gss.len();
    while end >= 2 && gss[end - 1] > gss[end - 2] {
        end -= 1;
    }
    let slice = if end >= 1 { &gss[..end] } else { &gss[..] };
    let max_gs = slice.iter().copied().max().unwrap_or(0);
    let evidence = json!({
        "max_gs_kt": max_gs,
        "takeoff_roll_samples_skipped": gss.len() - slice.len(),
    });
    // (21/10) 30 kt + 2 margin for sampling (it failed at 31–32 kt).
    match max_gs {
        n if n <= 32 => pass(rule, evidence),
        n if n <= 40 => partial(rule, (rule.points_max * 2) / 3, evidence),
        n if n <= 50 => partial(rule, rule.points_max / 3, evidence),
        _ => fail(rule, "fail", 0, evidence),
    }
}

fn eval_taxi_out_flaps_set(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    let samples = ctx.samples_in_phase("taxi_out");
    if samples.is_empty() {
        return skip(rule, "no_taxi_out_phase");
    }
    if !any_present(&samples, |s| s.flaps_pct) {
        return skip(rule, "no_flaps_data");
    }
    let max_flaps = max_i64(&samples, |s| s.flaps_pct).unwrap_or(0);
    let evidence = json!({ "max_flaps_pct_taxi_out": max_flaps });
    if max_flaps >= 5 {
        pass(rule, evidence)
    } else {
        fail(rule, "fail", 0, evidence)
    }
}

fn eval_taxi_out_transponder(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    let samples = ctx.samples_in_phase("taxi_out");
    if samples.is_empty() {
        return skip(rule, "no_taxi_out_phase");
    }
    // (21/10) The iFly 737 does not publish its transponder code in the standard
    // simvar (it stays at 7000 the whole flight even if the pilot sets it).
    if title_has(ctx, &["IFLY"]) {
        return skip(rule, "aircraft_transponder_not_published");
    }
    if !any_present(&samples, |s| s.transponder_code) {
        return skip(rule, "no_transponder_data");
    }
    let max_code = max_i64(&samples, |s| s.transponder_code).unwrap_or(0);
    let evidence = json!({ "max_transponder_code": max_code });
    // 1200 (VFR) or 7000 are non-IFR codes — ATC assigns IFR > 0 and
    // different from 1200/7000. We accept any code > 0 that is NOT
    // 1200/7000 as "IFR set".
    if max_code > 0 && max_code != 1200 && max_code != 7000 {
        pass(rule, evidence)
    } else {
        fail(rule, "fail", rule.points_max / 2, evidence)
    }
}

fn eval_taxi_out_taxi_light(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    let all = ctx.samples_in_phase("taxi_out");
    if all.is_empty() {
        return skip(rule, "no_taxi_out_phase");
    }
    if !any_present(&all, |s| s.light_taxi) {
        return skip(rule, "no_light_taxi_data");
    }
    // (v4.15.0 #3) Tolerance margin: the taxi light only applies when
    // the aircraft is MOVING (gs ≥ 5 kt) — stopped at a hold-short with the light
    // off is not a fault. We also give a cushion of ~30-45s of continuous
    // taxiing before penalizing: if the aircraft taxied for a short time (few
    // samples in motion), it gets the benefit of the doubt.
    let moving: Vec<&TrackSample> = all
        .iter()
        .copied()
        .filter(|s| s.gs_kt.map(|g| g >= 5).unwrap_or(false))
        .collect();
    if moving.is_empty() {
        // It never really taxied (gate/pushback) → we do not penalize.
        return skip(rule, "no_taxi_movement");
    }
    // Approximation of the time cushion: with ~3-5s sampling, ~10 samples
    // in motion ≈ 30-50s. Below that, taxiing is too brief
    // to require the light → ✓.
    if moving.len() <= 10 {
        let evidence = json!({ "moving_samples": moving.len(), "grace": true });
        return pass(rule, evidence);
    }
    let pct = pct_bool_true(&moving, |s| s.light_taxi).unwrap_or(0.0);
    let evidence = json!({ "taxi_light_on_pct_moving": (pct * 100.0) as i32 });
    if pct >= 0.7 {
        pass(rule, evidence)
    } else if pct >= 0.35 {
        partial(rule, rule.points_max / 2, evidence)
    } else {
        fail(rule, "fail", 0, evidence)
    }
}

fn eval_taxi_out_nav_light(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    let samples = ctx.samples_in_phase("taxi_out");
    if samples.is_empty() {
        return skip(rule, "no_taxi_out_phase");
    }
    if !any_present(&samples, |s| s.light_nav) {
        return skip(rule, "no_light_nav_data");
    }
    let pct = pct_bool_true(&samples, |s| s.light_nav).unwrap_or(0.0);
    let evidence = json!({ "nav_light_on_pct": (pct * 100.0) as i32 });
    if pct >= 0.9 {
        pass(rule, evidence)
    } else if pct >= 0.5 {
        partial(rule, rule.points_max / 2, evidence)
    } else {
        fail(rule, "fail", 0, evidence)
    }
}

// =============================================================================
// Evaluadores — TAKE-OFF
// =============================================================================

fn eval_takeoff_landing_light(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    let samples = ctx.samples_in_phase("takeoff");
    if samples.is_empty() {
        return skip(rule, "no_takeoff_phase");
    }
    if !any_present(&samples, |s| s.light_landing) {
        return skip(rule, "no_light_landing_data");
    }
    let pct = pct_bool_true(&samples, |s| s.light_landing).unwrap_or(0.0);
    let evidence = json!({ "landing_light_on_pct": (pct * 100.0) as i32 });
    if pct >= 0.8 {
        pass(rule, evidence)
    } else {
        fail(rule, "fail", 0, evidence)
    }
}

fn eval_takeoff_strobe_light(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    let samples = ctx.samples_in_phase("takeoff");
    if samples.is_empty() {
        return skip(rule, "no_takeoff_phase");
    }
    if !any_present(&samples, |s| s.light_strobe) {
        return skip(rule, "no_light_strobe_data");
    }
    let pct = pct_bool_true(&samples, |s| s.light_strobe).unwrap_or(0.0);
    let evidence = json!({ "strobe_light_on_pct": (pct * 100.0) as i32 });
    if pct >= 0.8 {
        pass(rule, evidence)
    } else {
        fail(rule, "fail", 0, evidence)
    }
}

fn eval_takeoff_pitch_limit(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    let samples = ctx.samples_in_phase("takeoff");
    if samples.is_empty() {
        return skip(rule, "no_takeoff_phase");
    }
    if !any_present(&samples, |s| s.pitch_deg) {
        return skip(rule, "no_pitch_data");
    }
    let max_pitch = max_f64(&samples, |s| s.pitch_deg).unwrap_or(0.0);
    let evidence = json!({ "max_pitch_deg_during_takeoff": max_pitch });
    if max_pitch <= 15.0 {
        pass(rule, evidence)
    } else if max_pitch <= 20.0 {
        partial(rule, (rule.points_max * 2) / 3, evidence)
    } else {
        fail(rule, "fail", 0, evidence)
    }
}

// =============================================================================
// Evaluadores — TAKE-OFF ACCELERATION (0..1000 ft AGL)
// =============================================================================

fn eval_takeoff_accel_gear_up(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    let to = samples_takeoff_accel(ctx);
    if to.is_empty() {
        return skip(rule, "no_takeoff_accel_data");
    }
    if !any_present(&to, |s| s.gear_down) {
        return skip(rule, "no_gear_data");
    }
    // (v4.6.2) The gear is DOWN in the roll and the liftoff (correct) and
    // retracts right after. Before we looked ONLY at the last sample of the
    // acceleration, which with sparse sampling could fall on the liftoff (gear
    // down) → unfair ✗, "obviously I raise the gear on takeoff". Now
    // we accept if the gear retracted at ANY point of the low climb, or
    // if it is already up when the initial climb starts (~1000 ft).
    let retracted_in_to = to.iter().any(|s| s.gear_down == Some(false));
    let ic = samples_initial_climb(ctx);
    let retracted_by_climb = ic.iter().take(3).any(|s| s.gear_down == Some(false));
    let last_gear_up = to.last().and_then(|s| s.gear_down) == Some(false);
    let retracted = retracted_in_to || retracted_by_climb || last_gear_up;
    let evidence = json!({
        "retracted_in_takeoff_accel": retracted_in_to,
        "retracted_by_initial_climb": retracted_by_climb,
    });
    if retracted {
        pass(rule, evidence)
    } else {
        fail(rule, "fail", 0, evidence)
    }
}

fn eval_takeoff_accel_ias_limit(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    let samples = samples_takeoff_accel(ctx);
    if samples.is_empty() {
        return skip(rule, "no_takeoff_accel_data");
    }
    if !any_present(&samples, |s| s.ias_kt) {
        return skip(rule, "no_ias_data");
    }
    let max_ias = max_i64(&samples, |s| s.ias_kt).unwrap_or(0);
    let evidence = json!({ "max_ias_kt_below_1000ft": max_ias });
    match max_ias {
        n if n <= 250 => pass(rule, evidence),
        n if n <= 280 => partial(rule, rule.points_max / 2, evidence),
        _ => fail(rule, "fail", 0, evidence),
    }
}

// =============================================================================
// Evaluadores — INITIAL CLIMB (1000..10000 ft)
// =============================================================================

fn eval_initial_climb_flaps_retracted(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    let samples = samples_initial_climb(ctx);
    if samples.is_empty() {
        return skip(rule, "no_initial_climb_data");
    }
    if !any_present(&samples, |s| s.flaps_pct) {
        return skip(rule, "no_flaps_data");
    }
    // (v4.15.0 #3) "Flaps fully clean before 10,000 ft": it is enough
    // that at SOME point of the initial climb the flaps reached a
    // clean configuration (min flaps ≤ 2%). Before we looked only at the
    // LAST sample, which could be noisy and give false negatives if the
    // retraction ended right at the edge of 10k.
    let min_flaps = samples
        .iter()
        .filter_map(|s| s.flaps_pct)
        .min()
        .unwrap_or(0);
    let evidence = json!({ "min_flaps_pct_initial_climb": min_flaps });
    if min_flaps <= 2 {
        pass(rule, evidence)
    } else if min_flaps <= 15 {
        partial(rule, rule.points_max / 2, evidence)
    } else {
        fail(rule, "fail", 0, evidence)
    }
}

fn eval_initial_climb_landing_light_off(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    // (v4.17.0) Evaluation by INDICATED ALTITUDE (alt_ft from the track, what
    // the altimeter shows), not by phase band. Real procedure: the
    // lights go off ON CROSSING 10,000 ft — that is, right AFTER passing
    // 10k. The previous evaluator looked at the last sample of the initial climb
    // (~9.9k), where keeping the light on IS correct → unfair ✗
    // (reported bug). Now: we look for the first ASCENDING crossing of
    // 11,000 ft indicated (10k + regulatory margin) and require the light
    // off there. If it goes off within the next ~3 samples
    // (slightly late turn-off) → partial.
    let mut crossing_idx: Option<usize> = None;
    let mut prev_alt: Option<i64> = None;
    for (i, s) in ctx.track.iter().enumerate() {
        if let Some(a) = s.alt_ft {
            if a >= 11_000 && prev_alt.map(|p| p < 11_000).unwrap_or(false) {
                crossing_idx = Some(i);
                break;
            }
            prev_alt = Some(a);
        }
    }
    let Some(idx) = crossing_idx else {
        // The flight never exceeded 11,000 ft — the lights may legitimately be on
        // the whole flight. Not applicable.
        return skip(rule, "never_above_11000ft");
    };
    let window: Vec<&TrackSample> = ctx.track[idx..].iter().take(4).collect();
    if !any_present(&window, |s| s.light_landing) {
        return skip(rule, "no_light_landing_data");
    }
    let at_crossing = window
        .first()
        .and_then(|s| s.light_landing)
        .unwrap_or(false);
    let off_soon = window.iter().skip(1).any(|s| s.light_landing == Some(false));
    let alt_at = window.first().and_then(|s| s.alt_ft).unwrap_or(11_000);
    let evidence = json!({
        "indicated_alt_ft_at_check": alt_at,
        "landing_light_on_above_11000ft": at_crossing,
    });
    if !at_crossing {
        pass(rule, evidence)
    } else if off_soon {
        partial(rule, rule.points_max / 2, evidence)
    } else {
        fail(rule, "fail", 0, evidence)
    }
}

// =============================================================================
// Evaluadores — CRUISE (above 10k ft)
// =============================================================================

fn eval_cruise_gear_up(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    let samples = samples_cruise_core(ctx);
    if samples.is_empty() {
        return skip(rule, "no_cruise_phase");
    }
    if !any_present(&samples, |s| s.gear_down) {
        return skip(rule, "no_gear_data");
    }
    let any_down = samples.iter().any(|s| s.gear_down == Some(true));
    let evidence = json!({ "gear_down_during_cruise": any_down });
    if !any_down {
        pass(rule, evidence)
    } else {
        fail(rule, "fail", 0, evidence)
    }
}

fn eval_cruise_landing_light_off(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    let core = samples_cruise_core(ctx);
    if core.is_empty() {
        return skip(rule, "no_cruise_phase");
    }
    if !any_present(&core, |s| s.light_landing) {
        return skip(rule, "no_light_landing_data");
    }
    // (v4.15.0 #3) Regulatory margin up to 11,000 ft: the landing light
    // is only considered "late" (a fault) if it stays on ABOVE
    // 11,000 ft. Between 10k and 11k is a grace zone (normal late turn-off).
    let samples: Vec<&TrackSample> = core
        .iter()
        .copied()
        .filter(|s| s.alt_ft.map(|a| a > 11000).unwrap_or(false))
        .collect();
    if samples.is_empty() {
        // There was no cruise above 11k → nothing to penalize here.
        return pass(rule, json!({ "no_samples_above_11000ft": true }));
    }
    let pct_on = pct_bool_true(&samples, |s| s.light_landing).unwrap_or(0.0);
    let evidence = json!({ "landing_light_on_pct_above_11000ft": (pct_on * 100.0) as i32 });
    if pct_on <= 0.05 {
        pass(rule, evidence)
    } else if pct_on <= 0.3 {
        partial(rule, rule.points_max / 2, evidence)
    } else {
        fail(rule, "fail", 0, evidence)
    }
}

fn eval_cruise_flaps_up(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    let samples = samples_cruise_core(ctx);
    if samples.is_empty() {
        return skip(rule, "no_cruise_phase");
    }
    if !any_present(&samples, |s| s.flaps_pct) {
        return skip(rule, "no_flaps_data");
    }
    let max_flaps = max_i64(&samples, |s| s.flaps_pct).unwrap_or(0);
    let evidence = json!({ "max_flaps_pct_cruise": max_flaps });
    if max_flaps <= 2 {
        pass(rule, evidence)
    } else {
        fail(rule, "fail", 0, evidence)
    }
}

fn eval_cruise_doors_closed(_ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    skip(rule, "doors_open_simvar_not_captured")
}

// =============================================================================
// Evaluadores — INITIAL APPROACH (1800..10000 ft)
// =============================================================================

fn eval_initial_approach_pitch_limit(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    let samples = samples_initial_approach(ctx);
    if samples.is_empty() {
        return skip(rule, "no_initial_approach_data");
    }
    if !any_present(&samples, |s| s.pitch_deg) {
        return skip(rule, "no_pitch_data");
    }
    let min_pitch = min_f64(&samples, |s| s.pitch_deg).unwrap_or(0.0);
    let evidence = json!({ "min_pitch_deg_initial_approach": min_pitch });
    if min_pitch >= -15.0 {
        pass(rule, evidence)
    } else if min_pitch >= -20.0 {
        partial(rule, rule.points_max / 2, evidence)
    } else {
        fail(rule, "fail", 0, evidence)
    }
}

fn eval_initial_approach_flaps_deployed(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    let samples = samples_initial_approach(ctx);
    if samples.is_empty() {
        return skip(rule, "no_initial_approach_data");
    }
    if !any_present(&samples, |s| s.flaps_pct) {
        return skip(rule, "no_flaps_data");
    }
    // On the last sample (near 1800 ft) flaps should be >0.
    let last_flaps = samples.last().and_then(|s| s.flaps_pct).unwrap_or(0);
    let evidence = json!({ "flaps_pct_at_1800ft": last_flaps });
    if last_flaps >= 5 {
        pass(rule, evidence)
    } else {
        fail(rule, "fail", 0, evidence)
    }
}

fn eval_initial_approach_ias_limit(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    let samples = samples_initial_approach_below_10k(ctx);
    if samples.is_empty() {
        return skip(rule, "no_initial_approach_below_10000ft");
    }
    if !any_present(&samples, |s| s.ias_kt) {
        return skip(rule, "no_ias_data");
    }
    let max_ias = max_i64(&samples, |s| s.ias_kt).unwrap_or(0);
    let evidence = json!({ "max_ias_kt_initial_approach": max_ias, "limit_kt": 261 });
    // (v4.15.0 #3) Sub-10,000 ft limit = 250 kt (FAR 91.117) + a technical
    // tolerance margin of +11 kt (261) to absorb gusts/turbulence
    // on the descent without penalizing unfairly.
    match max_ias {
        n if n <= 261 => pass(rule, evidence),
        n if n <= 280 => partial(rule, (rule.points_max * 2) / 3, evidence),
        n if n <= 300 => partial(rule, rule.points_max / 3, evidence),
        _ => fail(rule, "fail", 0, evidence),
    }
}

fn eval_initial_approach_landing_light(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    // (21/10) Below 10,000 ft MSL, which is where they come on. At high
    // airports (Bogotá, Lhasa…) the whole approach is above that:
    // there the last 5,000 ft above the runway are looked at.
    let mut samples = samples_initial_approach_below_10k(ctx);
    if samples.is_empty() {
        if let Some(elev) = arrival_elevation_ft(ctx) {
            samples = samples_initial_approach(ctx)
                .into_iter()
                .filter(|s| s.alt_ft.map(|a| a - elev < 5_000).unwrap_or(false))
                .collect();
        }
    }
    if samples.is_empty() {
        return skip(rule, "no_initial_approach_below_10000ft");
    }
    if !any_present(&samples, |s| s.light_landing) {
        return skip(rule, "no_light_landing_data");
    }
    let pct = pct_bool_true(&samples, |s| s.light_landing).unwrap_or(0.0);
    let evidence = json!({ "landing_light_on_pct_initial_approach": (pct * 100.0) as i32 });
    if pct >= 0.7 {
        pass(rule, evidence)
    } else {
        fail(rule, "fail", 0, evidence)
    }
}

// =============================================================================
// Evaluadores — FINAL APPROACH (below 1800 ft AGL)
// =============================================================================

fn eval_final_approach_pitch_limit(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    let samples = samples_final_approach(ctx);
    if samples.is_empty() {
        return skip(rule, "no_final_approach_data");
    }
    if !any_present(&samples, |s| s.pitch_deg) {
        return skip(rule, "no_pitch_data");
    }
    let min_pitch = min_f64(&samples, |s| s.pitch_deg).unwrap_or(0.0);
    let evidence = json!({ "min_pitch_deg_final_approach": min_pitch });
    if min_pitch >= -15.0 {
        pass(rule, evidence)
    } else if min_pitch >= -20.0 {
        partial(rule, rule.points_max / 2, evidence)
    } else {
        fail(rule, "fail", 0, evidence)
    }
}

fn eval_final_approach_flaps_deployed(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    let samples = samples_final_approach(ctx);
    if samples.is_empty() {
        return skip(rule, "no_final_approach_data");
    }
    if !any_present(&samples, |s| s.flaps_pct) {
        return skip(rule, "no_flaps_data");
    }
    let min_flaps = samples.iter().filter_map(|s| s.flaps_pct).min().unwrap_or(0);
    let evidence = json!({ "min_flaps_pct_final_approach": min_flaps });
    if min_flaps >= 20 {
        pass(rule, evidence)
    } else if min_flaps >= 5 {
        partial(rule, rule.points_max / 2, evidence)
    } else {
        fail(rule, "fail", 0, evidence)
    }
}

fn eval_final_approach_gear_down(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    // (21/10) The final phase starts at 1,800 ft above terrain and the gear is
    // normally lowered around 1,500–2,000 ft: measuring the whole phase gave ✗ because of
    // the earlier stretch. What can be required is gear down from 1,000 ft above the runway.
    let low = final_approach_between(ctx, -100, 1000);
    if low.iter().any(|(s, _)| s.gear_down.is_some()) {
        let samples: Vec<&TrackSample> = low.iter().map(|(s, _)| *s).collect();
        let pct_down = pct_bool_true(&samples, |s| s.gear_down).unwrap_or(0.0);
        let evidence = json!({
            "gear_down_pct_below_1000ft": (pct_down * 100.0) as i32,
            "samples": samples.len(),
        });
        return if pct_down >= 0.95 {
            pass(rule, evidence)
        } else if pct_down >= 0.5 {
            partial(rule, rule.points_max / 2, evidence)
        } else {
            fail(rule, "fail", 0, evidence)
        };
    }
    let samples = samples_final_approach(ctx);
    if samples.is_empty() {
        return skip(rule, "no_final_approach_data");
    }
    if !any_present(&samples, |s| s.gear_down) {
        return skip(rule, "no_gear_data");
    }
    let pct_down = pct_bool_true(&samples, |s| s.gear_down).unwrap_or(0.0);
    let evidence = json!({ "gear_down_pct_final_approach": (pct_down * 100.0) as i32 });
    if pct_down >= 0.95 {
        pass(rule, evidence)
    } else if pct_down >= 0.5 {
        partial(rule, rule.points_max / 2, evidence)
    } else {
        fail(rule, "fail", 0, evidence)
    }
}

/// (v4.22.0) Ground spoilers deployed at touchdown/rollout — the
/// correct verification per SOP (the old rule punished ARMING on
/// final, which is precisely what is mandatory).
fn eval_landing_spoilers_deployed(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    let samples = ctx.samples_in_phase("landing");
    if samples.is_empty() {
        return skip(rule, "no_landing_phase_data");
    }
    if !any_present(&samples, |s| s.spoilers_pct) {
        return skip(rule, "no_spoilers_data");
    }
    let max_sp = max_i64(&samples, |s| s.spoilers_pct).unwrap_or(0);
    let evidence = json!({ "max_spoilers_pct_landing": max_sp });
    if max_sp >= 50 {
        pass(rule, evidence)
    } else if max_sp >= 20 {
        partial(rule, rule.points_max / 2, evidence)
    } else {
        fail(rule, "fail", 0, evidence)
    }
}

fn eval_final_approach_ias_limit(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    let samples = samples_final_approach(ctx);
    if samples.is_empty() {
        return skip(rule, "no_final_approach_data");
    }
    if !any_present(&samples, |s| s.ias_kt) {
        return skip(rule, "no_ias_data");
    }
    let max_ias = max_i64(&samples, |s| s.ias_kt).unwrap_or(0);
    let evidence = json!({ "max_ias_kt_final_approach": max_ias, "limit_kt": 261 });
    // (v4.15.0 #3) Same as initial approach: 250 kt below 10k + a technical
    // margin up to 261 kt so as not to penalize for gusts/turbulence.
    match max_ias {
        n if n <= 261 => pass(rule, evidence),
        n if n <= 280 => partial(rule, (rule.points_max * 2) / 3, evidence),
        n if n <= 300 => partial(rule, rule.points_max / 3, evidence),
        _ => fail(rule, "fail", 0, evidence),
    }
}

// =============================================================================
// Evaluadores — LANDING (touchdown)
// =============================================================================

fn eval_landing_smooth(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    let Some(fpm) = ctx.landing_fpm else {
        return skip(rule, "no_landing_fpm");
    };
    // (v4.22.0) Bands recalibrated to real aviation: the hard landing
    // inspection threshold on Airbus is ~-600 fpm / 2.6G. A
    // touchdown of -517 fpm is FIRM (correct technique on short runways
    // like WAPP), not a failure — the CTV210 log marked it as an unfair ✗.
    //   soft    > -300 fpm      → ✓
    //   firm    -300..-600      → ✓ (positive touch, within limits)
    //   hard    -600..-1000     → ✗ partial (inspection threshold)
    //   worse than -1000        → ✗ (probable structural damage)
    let category = match fpm {
        f if f > -300 => "smooth",
        f if f > -600 => "firm",
        f if f > -1000 => "hard",
        _ => "structural_damage",
    };
    let evidence = json!({ "landing_fpm": fpm, "category": category });
    match fpm {
        f if f > -600 => pass(rule, evidence), // smooth or firm → ✓
        f if f > -1000 => partial(rule, rule.points_max / 2, evidence), // hard
        _ => fail(rule, "fail", 0, evidence), // structural damage
    }
}

// =============================================================================
// (21/10) New rules: stabilized approach, touchdown quality and Tech Log
// =============================================================================

/// Stabilized approach from 1,000 ft to the flare (50 ft): configured
/// (gear down and landing flaps, ≥ 50 % of the lever) below
/// 900 ft, with no descent of more than ~1,100 fpm and no bank of more than 15° held
/// SUSTAINED (two or more samples: an isolated spike does not destabilize).
fn eval_final_approach_stabilized(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    let win = final_approach_between(ctx, 50, 1000);
    if win.len() < 2 {
        return skip(rule, "no_final_approach_below_1000ft");
    }
    let (mut gear_up, mut flaps_low, mut sink, mut bank) = (0, 0, 0, 0);
    for (s, agl) in &win {
        if *agl <= 900 {
            gear_up += i32::from(s.gear_down == Some(false));
            flaps_low += i32::from(s.flaps_pct.map(|p| p < 50).unwrap_or(false));
        }
        sink += i32::from(s.vs_fpm.map(|v| v < -1100).unwrap_or(false));
        bank += i32::from(s.bank_deg.map(|b| b.abs() > 15.0).unwrap_or(false));
    }
    let config_bad = gear_up > 0 || flaps_low > 0;
    let path_bad = [sink >= 2, bank >= 2].iter().filter(|b| **b).count();
    let evidence = json!({
        "samples": win.len(),
        "gear_up": gear_up,
        "flaps_not_landing": flaps_low,
        "sink_over_1100_fpm": sink,
        "bank_over_15": bank,
    });
    match (config_bad, path_bad) {
        (false, 0) => pass(rule, evidence),
        (false, 1) => partial(rule, rule.points_max / 2, evidence),
        _ => fail(rule, "fail", 0, evidence),
    }
}

/// Stable speed below 500 ft: IAS variation (max − min) between
/// 500 and 50 ft above the runway.
fn eval_final_approach_stable_speed(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    let ias: Vec<i64> = final_approach_between(ctx, 50, 500)
        .iter()
        .filter_map(|(s, _)| s.ias_kt)
        .collect();
    if ias.len() < 2 {
        return skip(rule, "no_final_approach_below_500ft");
    }
    let (lo, hi) = (*ias.iter().min().unwrap_or(&0), *ias.iter().max().unwrap_or(&0));
    let spread = hi - lo;
    let evidence = json!({ "ias_min_kt": lo, "ias_max_kt": hi, "spread_kt": spread });
    match spread {
        n if n <= 15 => pass(rule, evidence),
        n if n <= 25 => partial(rule, rule.points_max / 2, evidence),
        _ => fail(rule, "fail", 0, evidence),
    }
}

fn eval_landing_no_bounce(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    match ctx.bounced {
        None => skip(rule, "no_bounce_data"),
        Some(false) => pass(rule, json!({ "bounced": false })),
        Some(true) => fail(rule, "fail", 0, json!({ "bounced": true })),
    }
}

/// G at touchdown: G peak of the landing samples and of the last
/// 50 ft. Normal ≤ 1.6 G; up to 2.0 G is a hard touchdown.
fn eval_landing_touchdown_g(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    let mut samples = ctx.samples_in_phase("landing");
    samples.extend(final_approach_between(ctx, -100, 50).into_iter().map(|(s, _)| s));
    // More than 4 G is garbage data from the simulator (9 G spikes when loading
    // or repositioning), not a real touchdown: it is discarded.
    let peak = samples
        .iter()
        .filter_map(|s| s.g_force)
        .filter(|g| g.is_finite() && *g > 0.0 && *g <= 4.0)
        .fold(None, |acc: Option<f64>, g| Some(acc.map_or(g, |a| a.max(g))));
    let Some(peak) = peak else {
        return skip(rule, "no_g_force_data");
    };
    let evidence = json!({ "peak_g": (peak * 100.0).round() / 100.0 });
    if peak <= 1.6 {
        pass(rule, evidence)
    } else if peak <= 2.0 {
        partial(rule, rule.points_max / 2, evidence)
    } else {
        fail(rule, "fail", 0, evidence)
    }
}

/// Exceedances recorded by the flight's Tech Log. Warning → ✗, Caution → partial.
fn eval_techlog_exceedances(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    let Some(tl) = &ctx.techlog else {
        return skip(rule, "no_techlog_record");
    };
    let is = |e: &crate::techlog::TlFlightEvent, sev: &str| e.severity.eq_ignore_ascii_case(sev);
    let warnings: Vec<&str> = tl.events.iter().filter(|e| is(e, "warning")).map(|e| e.text.as_str()).collect();
    let cautions: Vec<&str> = tl.events.iter().filter(|e| is(e, "caution")).map(|e| e.text.as_str()).collect();
    let evidence = json!({
        "app": tl.app_name,
        "warnings": warnings.len(),
        "cautions": cautions.len(),
        "first": warnings.first().or(cautions.first()),
    });
    if !warnings.is_empty() {
        fail(rule, "fail", 0, evidence)
    } else if !cautions.is_empty() {
        partial(rule, rule.points_max / 2, evidence)
    } else {
        pass(rule, evidence)
    }
}

/// Dispatched without open NO-GO items (Tech Log dispatch violation).
fn eval_predep_dispatch_ok(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    let Some(tl) = &ctx.techlog else {
        return skip(rule, "no_techlog_record");
    };
    let evidence = json!({ "app": tl.app_name, "dispatch_violation": tl.dispatch_violation });
    if tl.dispatch_violation {
        fail(rule, "fail", 0, evidence)
    } else {
        pass(rule, evidence)
    }
}

// =============================================================================
// Evaluadores — TAXI-IN
// =============================================================================

fn eval_taxi_in_landing_light_off(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    // (v4.6.2) We use the SETTLED taxi-in: the after-landing flow (turning off
    // landing lights) happens while you are still braking on the runway, and that
    // stretch falls into "taxi_in". Excluding it, we measure the lights already
    // maneuvering on a taxiway, where they must be off.
    let settled = samples_taxi_in_settled(ctx);
    if settled.is_empty() {
        return skip(rule, "no_taxi_in_data");
    }
    // (21/10) First minute of grace: the after-landing flow (turning off lights)
    // is done when leaving the runway, which still falls at the start of the taxi-in.
    let t0 = settled.first().and_then(|s| ts_secs(&s.ts));
    let after_grace: Vec<&TrackSample> = match t0 {
        Some(t0) => settled
            .iter()
            .copied()
            .filter(|s| ts_secs(&s.ts).map(|t| t - t0 >= 60).unwrap_or(true))
            .collect(),
        None => settled.clone(),
    };
    let samples = if after_grace.is_empty() { settled } else { after_grace };
    if !any_present(&samples, |s| s.light_landing) {
        return skip(rule, "no_light_landing_data");
    }
    let pct_on = pct_bool_true(&samples, |s| s.light_landing).unwrap_or(0.0);
    let evidence = json!({ "landing_light_on_pct_taxi_in": (pct_on * 100.0) as i32 });
    if pct_on <= 0.1 {
        pass(rule, evidence)
    } else if pct_on <= 0.4 {
        partial(rule, rule.points_max / 2, evidence)
    } else {
        fail(rule, "fail", 0, evidence)
    }
}

fn eval_taxi_in_speed(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    let samples = samples_taxi_in(ctx);
    if samples.is_empty() {
        return skip(rule, "no_taxi_in_data");
    }
    // (v4.6.0 → v4.22.0) The rollout tail + the RAPID EXIT from the runway
    // fall inside "taxi_in". Rapid-exit taxiways are designed
    // to be left at ≤ 50 kt — that is NOT "fast taxiing" (the CTV210
    // log failed with 38 kt leaving by the high-speed). We skip
    // all the initial samples until the speed drops below 30 kt
    // (rollout + exit); from there the taxi limit applies normally. If
    // it never drops below 30 (wild taxi all the way to the gate), everything is evaluated.
    let gss: Vec<i64> = samples.iter().filter_map(|s| s.gs_kt).collect();
    if gss.is_empty() {
        return skip(rule, "no_gs_data");
    }
    let mut start = 0usize;
    while start < gss.len() && gss[start] > 30 {
        start += 1;
    }
    let (slice, skipped) = if start >= gss.len() {
        (&gss[..], 0usize)
    } else {
        (&gss[start..], start)
    };
    let max_gs = slice.iter().copied().max().unwrap_or(0);
    let evidence = json!({
        "max_gs_kt_taxi_in": max_gs,
        "rollout_exit_samples_skipped": skipped,
    });
    // (21/10) 30 kt + 2 margin for sampling.
    match max_gs {
        n if n <= 32 => pass(rule, evidence),
        n if n <= 40 => partial(rule, (rule.points_max * 2) / 3, evidence),
        n if n <= 50 => partial(rule, rule.points_max / 3, evidence),
        _ => fail(rule, "fail", 0, evidence),
    }
}

fn eval_taxi_in_flaps_retracted(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    let samples = samples_taxi_in(ctx);
    if samples.is_empty() {
        return skip(rule, "no_taxi_in_data");
    }
    if !any_present(&samples, |s| s.flaps_pct) {
        return skip(rule, "no_flaps_data");
    }
    // On the LAST sample of the taxi-in the flaps should already be
    // retracted. If they never retract, fail.
    let last_flaps = samples.last().and_then(|s| s.flaps_pct).unwrap_or(0);
    let evidence = json!({ "flaps_pct_end_taxi_in": last_flaps });
    if last_flaps <= 2 {
        pass(rule, evidence)
    } else if last_flaps <= 15 {
        partial(rule, rule.points_max / 2, evidence)
    } else {
        fail(rule, "fail", 0, evidence)
    }
}

fn eval_taxi_in_taxi_light(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    let samples = samples_taxi_in(ctx);
    if samples.is_empty() {
        return skip(rule, "no_taxi_in_data");
    }
    if !any_present(&samples, |s| s.light_taxi) {
        return skip(rule, "no_light_taxi_data");
    }
    // (v4.22.0) We exclude the FINAL STRETCH arriving at the gate (~last 60 s,
    // 30 samples at 2 s): turning the taxi light off entering the apron
    // so as not to dazzle the ground crew is GOOD practice, not a
    // fault (the CTV210 log marked ✗ at 71% because of that stretch). It is only
    // trimmed if the taxi is long enough for a useful signal to remain.
    let n = samples.len();
    let cutoff = if n > 45 { n - 30 } else { n };
    let kept = &samples[..cutoff];
    let pct = pct_bool_true(kept, |s| s.light_taxi).unwrap_or(0.0);
    let evidence = json!({
        "taxi_light_on_pct_taxi_in": (pct * 100.0) as i32,
        "gate_approach_samples_excluded": n - cutoff,
    });
    if pct >= 0.75 {
        pass(rule, evidence)
    } else if pct >= 0.4 {
        partial(rule, rule.points_max / 2, evidence)
    } else {
        fail(rule, "fail", 0, evidence)
    }
}

// =============================================================================
// Evaluators — ARRIVED (at the gate, engines off)
// =============================================================================

fn eval_arrived_parking_brake(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    // (v4.32.0) The requirement is "parking brake applied when parking".
    // The pilot sets it when the aircraft is STOPPED at the gate, which
    // may be AFTER the last sample marked phase 'arrived' (the phase
    // machine oscillates if it repositions). That is why we evaluate the
    // FINAL WINDOW of the flight with gs ≈ 0 (aircraft parked), not only the
    // 'arrived' phase. It joins the 'arrived' samples with the stopped tail.
    if parking_brake_unpublished(ctx) {
        return skip(rule, "aircraft_parking_brake_not_published");
    }
    let mut samples: Vec<&TrackSample> = samples_arrived(ctx);
    // Stopped tail: last samples of the track with gs < 3 kt.
    for s in ctx.track.iter().rev() {
        let gs = s.gs_kt.unwrap_or(99);
        if gs < 3 {
            if !samples.iter().any(|x| std::ptr::eq(*x, s)) {
                samples.push(s);
            }
        } else {
            break; // as soon as we find movement, we stop
        }
    }
    if samples.is_empty() {
        if ctx.track.is_empty() {
            return skip(rule, "no_arrived_data");
        }
        let last = ctx.track.last().unwrap();
        if let Some(b) = last.parking_brake {
            let evidence = json!({ "parking_brake_at_end": b });
            return if b { pass(rule, evidence) } else { fail(rule, "fail", 0, evidence) };
        }
        return skip(rule, "no_parking_brake_data");
    }
    if !any_present(&samples, |s| s.parking_brake) {
        return skip(rule, "no_parking_brake_data");
    }
    // (v3.29.0 #8) It is enough that the brake was set at
    // ANY moment of the parking — after placing chocks,
    // releasing it is legitimate.
    let any_set = samples.iter().any(|s| s.parking_brake == Some(true));
    let pct = pct_bool_true(&samples, |s| s.parking_brake).unwrap_or(0.0);
    let evidence = json!({
        "parking_brake_applied_at_arrival": any_set,
        "parking_brake_set_pct": (pct * 100.0) as i32,
        "samples_considered": samples.len()
    });
    if any_set {
        pass(rule, evidence)
    } else {
        fail(rule, "fail", 0, evidence)
    }
}

fn eval_arrived_engines_off(_ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    // The flight closing in flight_log fires on engines_off,
    // so if we reach "arrived" the engines were implicitly
    // shut down. Pass (1/1) — the strongest proof is that the row exists.
    pass(rule, json!({ "reason": "flight_finished_implies_engines_off" }))
}

fn eval_arrived_flaps_up(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    let samples = samples_arrived(ctx);
    if samples.is_empty() {
        if let Some(last) = ctx.track.last() {
            if let Some(f) = last.flaps_pct {
                let evidence = json!({ "flaps_pct_at_end": f });
                return if f <= 5 { pass(rule, evidence) } else { fail(rule, "fail", 0, evidence) };
            }
        }
        return skip(rule, "no_flaps_data");
    }
    if !any_present(&samples, |s| s.flaps_pct) {
        return skip(rule, "no_flaps_data");
    }
    let last_flaps = samples.last().and_then(|s| s.flaps_pct).unwrap_or(0);
    let evidence = json!({ "flaps_pct_at_arrived": last_flaps });
    if last_flaps <= 5 {
        pass(rule, evidence)
    } else {
        fail(rule, "fail", 0, evidence)
    }
}

fn eval_arrived_spoilers_stowed(ctx: &FlightContext, rule: &Rule) -> ScoreItem {
    let samples = samples_arrived(ctx);
    if samples.is_empty() {
        if let Some(last) = ctx.track.last() {
            if let Some(s) = last.spoilers_pct {
                let evidence = json!({ "spoilers_pct_at_end": s });
                return if s <= 5 { pass(rule, evidence) } else { fail(rule, "fail", 0, evidence) };
            }
        }
        return skip(rule, "no_spoilers_data");
    }
    if !any_present(&samples, |s| s.spoilers_pct) {
        return skip(rule, "no_spoilers_data");
    }
    let last_sp = samples.last().and_then(|s| s.spoilers_pct).unwrap_or(0);
    let evidence = json!({ "spoilers_pct_at_arrived": last_sp });
    if last_sp <= 5 {
        pass(rule, evidence)
    } else {
        fail(rule, "fail", 0, evidence)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scoring::FlightContext;

    fn ctx(title: &str, track: Vec<TrackSample>) -> FlightContext {
        FlightContext {
            flight_id: 1,
            started_at: "2026-10-21T10:00:00Z".into(),
            ended_at: None,
            origin_icao: None,
            origin_lat: 0.0,
            origin_lon: 0.0,
            destination_icao: None,
            destination_lat: None,
            destination_lon: None,
            distance_nm: None,
            flight_time_s: None,
            max_altitude_ft: None,
            landing_fpm: None,
            max_ground_speed_kt: None,
            max_true_airspeed_kt: None,
            flight_number: None,
            callsign: None,
            airline_icao: None,
            status: "finished".into(),
            arrival_gate: None,
            aircraft_title: Some(title.into()),
            aircraft_atc_type: None,
            aircraft_registration: None,
            bounced: None,
            techlog: None,
            track,
            phases: Vec::new(),
        }
    }

    /// Sample `i` (10 s between samples) in a phase.
    fn s(i: i64, phase: &str) -> TrackSample {
        let t = chrono::DateTime::parse_from_rfc3339("2026-10-21T10:00:00Z").unwrap()
            + chrono::Duration::seconds(i * 10);
        TrackSample {
            ts: t.to_rfc3339(),
            scoring_phase: Some(phase.into()),
            gs_kt: Some(0),
            ..Default::default()
        }
    }

    fn rule(id: &str) -> &'static Rule {
        RULES.iter().find(|r| r.id == id).unwrap()
    }

    fn eval(id: &str, c: &FlightContext) -> ScoreItem {
        let r = rule(id);
        (r.evaluator)(c, r)
    }

    #[test]
    fn ias_limit_only_counts_below_10000_ft_msl() {
        let mut t = Vec::new();
        // 12,000 ft MSL at 290 kt (legal: above 10,000) and 8,000 ft at 240 kt.
        for i in 0..5 {
            t.push(TrackSample { alt_ft: Some(12_000), ias_kt: Some(290), ..s(i, "initial_approach") });
        }
        for i in 5..10 {
            t.push(TrackSample { alt_ft: Some(8_000), ias_kt: Some(240), ..s(i, "initial_approach") });
        }
        let item = eval("initial_approach_ias_limit", &ctx("Fenix A320", t));
        assert_eq!(item.status, "done", "{:?}", item.evidence);
    }

    #[test]
    fn gear_down_is_checked_from_1000_ft_above_the_runway() {
        let mut t = Vec::new();
        // Runway at 1,000 ft MSL. Gear up at 1,800 ft AGL, down from 1,200.
        t.push(TrackSample { alt_ft: Some(2_800), gear_down: Some(false), ..s(0, "final_approach") });
        t.push(TrackSample { alt_ft: Some(2_500), gear_down: Some(false), ..s(1, "final_approach") });
        for (i, a) in [2_200, 1_900, 1_500, 1_200].into_iter().enumerate() {
            t.push(TrackSample { alt_ft: Some(a), gear_down: Some(true), ..s(2 + i as i64, "final_approach") });
        }
        for i in 6..10 {
            t.push(TrackSample { alt_ft: Some(1_000), ..s(i, "landing") });
        }
        let item = eval("final_approach_gear_down", &ctx("Fenix A320", t));
        assert_eq!(item.status, "done", "{:?}", item.evidence);
    }

    #[test]
    fn parking_brake_released_for_the_pushback_still_counts() {
        // Set for 90 s straight, then released for 5 min while waiting for the pushback.
        let mut t: Vec<TrackSample> = (0..10)
            .map(|i| TrackSample { parking_brake: Some(true), ..s(i, "pre_departure") })
            .collect();
        t.extend((10..40).map(|i| TrackSample { parking_brake: Some(false), ..s(i, "pre_departure") }));
        let item = eval("predep_parking_brake", &ctx("iFly 737-MAX8", t));
        assert_eq!(item.status, "done", "{:?}", item.evidence);
    }

    #[test]
    fn fbw_parking_brake_without_data_is_not_penalised() {
        let t: Vec<TrackSample> = (0..10)
            .map(|i| TrackSample { parking_brake: Some(false), ..s(i, "pre_departure") })
            .collect();
        let item = eval("predep_parking_brake", &ctx("Airbus A320 Neo (FBW)", t.clone()));
        assert_eq!(item.status, "na");
        // On another aircraft, never setting it IS a ✗.
        let item = eval("predep_parking_brake", &ctx("PMDG 737-800", t));
        assert_eq!(item.status, "missed");
    }

    #[test]
    fn ifly_transponder_is_skipped() {
        let t: Vec<TrackSample> = (0..5)
            .map(|i| TrackSample { transponder_code: Some(7000), ..s(i, "taxi_out") })
            .collect();
        assert_eq!(eval("taxi_out_transponder", &ctx("iFly 737-MAX8", t.clone())).status, "na");
        assert_eq!(eval("taxi_out_transponder", &ctx("PMDG 737-800", t)).status, "missed");
    }

    #[test]
    fn unstable_approach_fails_and_stable_one_passes() {
        let mk = |vs: i64| {
            let mut t = Vec::new();
            for (i, a) in [1_900, 1_700, 1_500, 1_300, 1_100].into_iter().enumerate() {
                t.push(TrackSample {
                    alt_ft: Some(a),
                    gear_down: Some(true),
                    flaps_pct: Some(100),
                    vs_fpm: Some(vs),
                    bank_deg: Some(2.0),
                    ias_kt: Some(140),
                    ..s(i as i64, "final_approach")
                });
            }
            for i in 5..9 {
                t.push(TrackSample { alt_ft: Some(1_000), ..s(i, "landing") });
            }
            ctx("Fenix A320", t)
        };
        assert_eq!(eval("final_approach_stabilized", &mk(-750)).status, "done");
        assert_eq!(eval("final_approach_stabilized", &mk(-1_600)).status, "missed");
        assert_eq!(eval("final_approach_stable_speed", &mk(-750)).status, "done");
    }

    #[test]
    fn techlog_rules_use_the_flight_record() {
        let mut c = ctx("Fenix A320", Vec::new());
        assert_eq!(eval("general_techlog_exceedances", &c).status, "na");
        c.techlog = Some(crate::techlog::TechLogFlight {
            source: crate::techlog::TlSource::Fenix,
            app_name: "Fenix TechLog".into(),
            flight_id: 7,
            status: "closed".into(),
            score: Some(82.0),
            score_notes: Vec::new(),
            summary: None,
            events: vec![crate::techlog::TlFlightEvent {
                phase: None,
                kind: "FLAPS_OVERSPEED".into(),
                severity: "Warning".into(),
                text: "Flaps overspeed".into(),
            }],
            wear: Vec::new(),
            dispatch_violation: true,
        });
        assert_eq!(eval("general_techlog_exceedances", &c).status, "missed");
        assert_eq!(eval("predep_dispatch_ok", &c).status, "missed");
    }
}

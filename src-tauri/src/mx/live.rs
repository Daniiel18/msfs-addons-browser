//! (16/11) In-flight failures.
//!
//! While a flight is open, every few seconds what the flight carries is applied to the
//! parts (`store::live_evaluate`): a part that reaches 0 %
//! fails at that moment, one at 3 % or less fails at its stress moment, and
//! abuses wear life immediately. What fails is saved right away with its
//! defect and `failures` puts it on the aircraft. Degraded parts with an
//! intermittent failure (`pulseSec`) drop out for a while at their stress moment and come back.
//!
//! `WRITE` orders this with the flight close, which also writes the parts.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use sqlx::SqlitePool;
use tauri::{AppHandle, Emitter};

use super::{failures, recorder, store};

/// One parts write at a time: the in-flight evaluation or the close.
pub(crate) static WRITE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// An intermittent failure in progress.
#[derive(Debug, Clone)]
struct Pulse {
    reg: String,
    key: String,
    pos: String,
    failure_id: String,
    until: Instant,
}

static PULSES: Mutex<Vec<Pulse>> = Mutex::new(Vec::new());

/// Intermittent failures in progress of `reg`: (failure ID, part, position).
pub fn pulses(reg: &str) -> Vec<(String, String, String)> {
    let now = Instant::now();
    PULSES
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter(|p| p.reg == reg && p.until > now)
        .map(|p| (p.failure_id.clone(), p.key.clone(), p.pos.clone()))
        .collect()
}

fn start_pulse(reg: String, key: String, pos: String, failure_id: String, secs: f64) {
    let mut g = PULSES.lock().unwrap_or_else(|e| e.into_inner());
    g.retain(|p| !(p.reg == reg && p.failure_id == failure_id));
    g.push(Pulse { reg, key, pos, failure_id, until: Instant::now() + Duration::from_secs_f64(secs.max(1.0)) });
}

/// Removes those that have already ended. `true` if it removed any.
fn expire() -> bool {
    let now = Instant::now();
    let mut g = PULSES.lock().unwrap_or_else(|e| e.into_inner());
    let before = g.len();
    g.retain(|p| p.until > now);
    g.len() != before
}

/// With no changes in the flight, it is re-evaluated after this time.
const IDLE_EVERY: Duration = Duration::from_secs(20);

pub fn spawn(app: AppHandle, pool: SqlitePool) {
    tauri::async_runtime::spawn(async move {
        // (flight, stress moments, effects, landings) of the last evaluation.
        let mut last: Option<((i64, usize, usize, usize), Instant)> = None;
        loop {
            tokio::time::sleep(Duration::from_secs(2)).await;
            if expire() {
                failures::changed();
            }
            let Some(peek) = recorder::live_snapshot() else {
                last = None;
                continue;
            };
            let shape = (peek.flight_id, peek.stress.len(), peek.effects.len(), peek.landings.len());
            let fresh = last.as_ref().is_some_and(|(s, at)| *s == shape && at.elapsed() < IDLE_EVERY);
            if fresh {
                continue;
            }
            let _guard = WRITE.lock().await;
            // Under the lock: the flight may have closed in the meantime.
            let Some(rec) = recorder::live_snapshot().filter(|r| r.flight_id == peek.flight_id) else { continue };
            last = Some(((rec.flight_id, rec.stress.len(), rec.effects.len(), rec.landings.len()), Instant::now()));
            match store::live_evaluate(&pool, &rec).await {
                Ok(o) => {
                    let changed = !o.changes.is_empty() || !o.pulses.is_empty();
                    recorder::note_live(rec.flight_id, o.stress_seen, o.changes, o.events);
                    for (reg, key, pos, id, secs) in o.pulses {
                        tracing::info!(target: "mx", "{reg}: {key} {pos} drops out for {secs:.0} s ({id})");
                        start_pulse(reg, key, pos, id, secs);
                    }
                    if changed {
                        let _ = app.emit("mx://changed", rec.flight_id);
                        failures::changed();
                    }
                }
                Err(e) => tracing::warn!(target: "mx", "in-flight evaluation of flight {}: {e:#}", rec.flight_id),
            }
        }
    });
}

#[cfg(test)]
pub(crate) fn add_pulse(reg: &str, key: &str, pos: &str, failure_id: &str, secs: f64) {
    start_pulse(reg.into(), key.into(), pos.into(), failure_id.into(), secs);
}

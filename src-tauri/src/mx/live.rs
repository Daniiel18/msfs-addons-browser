//! (16/11) Fallos en vuelo.
//!
//! Mientras hay un vuelo abierto, cada pocos segundos se aplica a las piezas
//! lo que lleva el vuelo (`store::live_evaluate`): una pieza que llega al 0 %
//! falla en ese momento, una al 3 % o menos falla en su momento de estrés, y
//! los abusos gastan vida en el acto. Lo que falla se guarda ya con su
//! defecto y `failures` lo pone en el avión. Las degradadas con fallo
//! intermitente (`pulseSec`) se caen un rato en su momento de estrés y vuelven.
//!
//! `WRITE` ordena esto con el cierre del vuelo, que también escribe las piezas.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use sqlx::SqlitePool;
use tauri::{AppHandle, Emitter};

use super::{failures, recorder, store};

/// Una escritura de piezas a la vez: la evaluación en vuelo o el cierre.
pub(crate) static WRITE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Un fallo intermitente en curso.
#[derive(Debug, Clone)]
struct Pulse {
    reg: String,
    key: String,
    pos: String,
    failure_id: String,
    until: Instant,
}

static PULSES: Mutex<Vec<Pulse>> = Mutex::new(Vec::new());

/// Fallos intermitentes en curso de `reg`: (ID del fallo, pieza, posición).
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

/// Quita los que ya terminaron. `true` si quitó alguno.
fn expire() -> bool {
    let now = Instant::now();
    let mut g = PULSES.lock().unwrap_or_else(|e| e.into_inner());
    let before = g.len();
    g.retain(|p| p.until > now);
    g.len() != before
}

/// Sin cambios en el vuelo, se vuelve a evaluar al cabo de este tiempo.
const IDLE_EVERY: Duration = Duration::from_secs(20);

pub fn spawn(app: AppHandle, pool: SqlitePool) {
    tauri::async_runtime::spawn(async move {
        // (vuelo, momentos de estrés, efectos, aterrizajes) de la última evaluación.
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
            // Bajo el candado: el vuelo pudo cerrarse mientras tanto.
            let Some(rec) = recorder::live_snapshot().filter(|r| r.flight_id == peek.flight_id) else { continue };
            last = Some(((rec.flight_id, rec.stress.len(), rec.effects.len(), rec.landings.len()), Instant::now()));
            match store::live_evaluate(&pool, &rec).await {
                Ok(o) => {
                    let changed = !o.changes.is_empty() || !o.pulses.is_empty();
                    recorder::note_live(rec.flight_id, o.stress_seen, o.changes, o.events);
                    for (reg, key, pos, id, secs) in o.pulses {
                        tracing::info!(target: "mx", "{reg}: {key} {pos} se cae {secs:.0} s ({id})");
                        start_pulse(reg, key, pos, id, secs);
                    }
                    if changed {
                        let _ = app.emit("mx://changed", rec.flight_id);
                        failures::changed();
                    }
                }
                Err(e) => tracing::warn!(target: "mx", "evaluación en vuelo del vuelo {}: {e:#}", rec.flight_id),
            }
        }
    });
}

#[cfg(test)]
pub(crate) fn add_pulse(reg: &str, key: &str, pos: &str, failure_id: &str, secs: f64) {
    start_pulse(reg.into(), key.into(), pos.into(), failure_id.into(), secs);
}

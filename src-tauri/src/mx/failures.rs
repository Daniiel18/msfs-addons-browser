//! (14/11) Fallos en el avión desde el Tech Log propio de SimFleet.
//!
//! Sin TechLog instalado, el Tech Log de SimFleet deja de ser «solo registro»
//! para el Fenix A320: cada pieza fallada o degradada pone su fallo en el
//! avión, y repararla lo quita.
//!
//!   · Qué toca tener activo: `wanted` — pieza `Failed` → su `failure` del
//!     catálogo; `Degraded` → sus `degraded`. Un defecto diferido sigue
//!     puesto: diferir es volar con el equipo inoperativo.
//!   · Qué puso SimFleet: `mx_applied_failure`. Sólo eso se quita; un fallo
//!     que el piloto active a mano en el avión no se toca.
//!   · Cómo se pone: `Transport`. El Fenix, por la pasarela local de su EFB
//!     (`localhost:8083`), la misma que usa su página de fallos.
//!
//! Con TechLog instalado o abierto manda TechLog: aquí no se escribe nada.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use chrono::Utc;
use serde::Serialize;
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};
use tauri::{AppHandle, Emitter};

use super::catalog::{catalog, detect_profile, Family};
use crate::airline_economy::normalize_reg;
use crate::techlog::TlSource;

/// Avión del simulador en el que SimFleet sabe poner fallos.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Target {
    Fenix,
    /// PMDG 737-600/700/800/900.
    Pmdg737,
    /// PMDG 777-200ER/LR/F/300ER.
    Pmdg777,
}

impl Target {
    const ALL: [Target; 3] = [Target::Fenix, Target::Pmdg737, Target::Pmdg777];

    pub fn id(self) -> &'static str {
        match self {
            Target::Fenix => "fenix",
            Target::Pmdg737 => "pmdg737",
            Target::Pmdg777 => "pmdg777",
        }
    }
    /// Por el título del avión cargado ("FenixA320 CFM SL", "Fenix A321 - …",
    /// "PMDG 737-800 …"). El 737 base de PMDG no lleva su nombre ("737-800
    /// PAX SSW HD"): vale cualquier 737 NG que no sea el MAX de iFly, y si no
    /// es un PMDG su CDU no contesta y no se hace nada. Igual con el 777, que
    /// en MSFS sólo hace PMDG ("777F", "PMDG 777-300ER …").
    pub fn of_title(title: &str) -> Option<Target> {
        let t = title.to_lowercase();
        let p = detect_profile(&[Some(title)]);
        match p.family {
            Family::A320 if t.contains("fenix") => Some(Target::Fenix),
            Family::B737 if p.variant != "737-8" && !t.contains("ifly") => Some(Target::Pmdg737),
            Family::B777 => Some(Target::Pmdg777),
            _ => None,
        }
    }
    fn family(self) -> Family {
        match self {
            Target::Fenix => Family::A320,
            Target::Pmdg737 => Family::B737,
            Target::Pmdg777 => Family::B777,
        }
    }
    fn techlog(self) -> TlSource {
        match self {
            Target::Fenix => TlSource::Fenix,
            Target::Pmdg737 | Target::Pmdg777 => TlSource::Pmdg,
        }
    }
}

/// Un fallo que el Tech Log pide tener activo en el avión.
#[derive(Debug, Clone, PartialEq)]
pub struct Want {
    pub failure_id: String,
    pub key: String,
    pub pos: String,
    /// "Failed" | "Degraded"
    pub level: String,
}

/// Fallos que piden las piezas falladas o degradadas de `reg`. Vacío si el
/// avión no está en el Tech Log o no es de la familia de `target`.
pub async fn wanted(pool: &SqlitePool, reg: &str, target: Target) -> Result<Vec<Want>> {
    let family: Option<String> = sqlx::query_scalar("SELECT family FROM mx_airframe WHERE registration = ?1")
        .bind(reg)
        .fetch_optional(pool)
        .await?;
    if family.as_deref().map(Family::parse) != Some(target.family()) {
        return Ok(Vec::new());
    }
    let cat = catalog(target.family());
    let rows = sqlx::query(
        "SELECT key, position, status FROM mx_component
         WHERE registration = ?1 AND status IN ('Failed', 'Degraded') ORDER BY status DESC, id",
    )
    .bind(reg)
    .fetch_all(pool)
    .await?;
    let mut out: Vec<Want> = Vec::new();
    for r in rows {
        let key: String = r.try_get("key").unwrap_or_default();
        let pos: String = r.try_get("position").unwrap_or_default();
        let level: String = r.try_get("status").unwrap_or_default();
        let Some(def) = cat.component(&key) else { continue };
        let ids = if level == "Failed" {
            def.failure_id(&pos).into_iter().collect()
        } else {
            def.degraded_ids(&pos)
        };
        for failure_id in ids {
            if breaks_our_cdu(target, &failure_id) {
                continue;
            }
            // Las falladas van primero: si dos piezas piden el mismo fallo, gana la fallada.
            if !out.iter().any(|w| w.failure_id == failure_id) {
                out.push(Want { failure_id, key: key.clone(), pos: pos.clone(), level: level.clone() });
            }
        }
    }
    // (16/11) Degradadas que se han caído un rato en su momento de estrés.
    for (failure_id, key, pos) in super::live::pulses(reg) {
        if !breaks_our_cdu(target, &failure_id) && !out.iter().any(|w| w.failure_id == failure_id) {
            out.push(Want { failure_id, key, pos, level: "Pulse".into() });
        }
    }
    Ok(out)
}

/// A PMDG failure that would blank the CDU SimFleet drives (the right one, on
/// both the 737 and the 777): SimFleet could no longer read or clear anything,
/// so the part stays failed in the Tech Log only.
fn breaks_our_cdu(target: Target, failure_id: &str) -> bool {
    let item = pmdg_title(failure_id).to_uppercase();
    let cdu_r = item.contains("CDU R") || item.contains("CDU RIGHT") || item.contains("RIGHT CDU");
    match target {
        Target::Fenix => false,
        // On the 737NG the right CDU is fed by AC transfer bus 2.
        Target::Pmdg737 => cdu_r || item.contains("AC XFR BUS 2"),
        Target::Pmdg777 => cdu_r,
    }
}

/// The aircraft's entry for `id`. PMDG pages cut long names to the line width,
/// so a PMDG id also matches the same group with a cut name; the shorter name
/// must be long enough to have been cut (avoids "GEN 1" matching "GEN 10").
fn find_actual<'a>(actual: &'a HashMap<String, Actual>, id: &str) -> Option<&'a Actual> {
    const CUT: usize = 20;
    actual.get(id).or_else(|| {
        let (group, item) = id.split_once('|')?;
        actual.values().find(|a| {
            a.id.split_once('|').is_some_and(|(g, i)| {
                g == group && i.len().min(item.len()) >= CUT && (item.starts_with(i) || i.starts_with(item))
            })
        })
    })
}

/// Un fallo del avión, tal como lo da el propio avión.
#[derive(Debug, Clone, PartialEq)]
pub struct Actual {
    pub id: String,
    pub title: String,
    pub failed: bool,
}

/// Cómo se leen y se ponen los fallos en un avión.
#[async_trait]
pub trait Transport: Send + Sync {
    /// Fallos del avión. El Fenix los da todos con su estado; el PMDG, sólo
    /// los activos (`lists_all` falso).
    async fn list(&self) -> Result<Vec<Actual>>;
    fn lists_all(&self) -> bool {
        true
    }
    /// ¿Leer el avión no le cuesta nada al piloto? El PMDG se lee pulsando
    /// teclas en una CDU: sólo se toca cuando hay algo que cambiar.
    fn reads_freely(&self) -> bool {
        true
    }
    /// Pone o quita el fallo. Devuelve cómo quedó, o `None` si el avión no lo tiene.
    async fn set(&self, failure: &Actual, failed: bool) -> Result<Option<bool>>;
}

/// Pasarela local del Fenix (la de su EFB): `GET /failures/manual` da todos
/// sus fallos y `POST /failures/saveManual` guarda uno.
pub struct FenixGateway {
    base: String,
    http: reqwest::Client,
    /// Arming conditions the pilot set on the EFB, from the last list. They are
    /// sent back on every write so SimFleet never erases them.
    conditions: Mutex<HashMap<String, Value>>,
}

impl FenixGateway {
    pub fn new() -> Self {
        Self::at(&crate::test_env::fenix_gateway().unwrap_or_else(|| "http://localhost:8083/fenix".into()))
    }

    fn at(base: &str) -> Self {
        Self {
            base: base.trim_end_matches('/').to_string(),
            http: reqwest::Client::builder()
                .connect_timeout(Duration::from_millis(1500))
                .timeout(Duration::from_secs(6))
                .no_proxy()
                .build()
                .unwrap_or_default(),
            conditions: Mutex::new(HashMap::new()),
        }
    }
}

/// Non-empty `failureCondition` of each failure in the EFB list.
fn fenix_conditions(v: &Value) -> HashMap<String, Value> {
    let list = |v: &Value, k: &str| v.get(k).and_then(Value::as_array).cloned().unwrap_or_default();
    let mut out = HashMap::new();
    for ata in list(v, "atas") {
        for group in list(&ata, "groups") {
            for f in list(&group, "failures") {
                if let (Some(id), Some(c)) = (f.get("id").and_then(Value::as_str), f.get("failureCondition")) {
                    if !c.is_null() {
                        out.insert(id.to_string(), c.clone());
                    }
                }
            }
        }
    }
    out
}

/// Body of `saveManual`, keeping the pilot's arming condition (null when none).
fn fenix_body(failure: &Actual, condition: Option<&Value>, failed: bool) -> Value {
    json!({ "id": failure.id, "title": failure.title, "failureCondition": condition.cloned().unwrap_or(Value::Null), "failed": failed })
}

fn parse_fenix_list(v: &Value) -> Vec<Actual> {
    let list = |v: &Value, k: &str| v.get(k).and_then(Value::as_array).cloned().unwrap_or_default();
    let mut out = Vec::new();
    for ata in list(v, "atas") {
        for group in list(&ata, "groups") {
            for f in list(&group, "failures") {
                let Some(id) = f.get("id").and_then(Value::as_str) else { continue };
                out.push(Actual {
                    id: id.to_string(),
                    title: f.get("title").and_then(Value::as_str).unwrap_or(id).to_string(),
                    failed: f.get("failed").and_then(Value::as_bool).unwrap_or(false),
                });
            }
        }
    }
    out
}

#[async_trait]
impl Transport for FenixGateway {
    async fn list(&self) -> Result<Vec<Actual>> {
        let v: Value = self
            .http
            .get(format!("{}/failures/manual", self.base))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        let list = parse_fenix_list(&v);
        if list.is_empty() {
            return Err(anyhow!("el Fenix no devolvió su lista de fallos"));
        }
        *self.conditions.lock().unwrap_or_else(|e| e.into_inner()) = fenix_conditions(&v);
        Ok(list)
    }

    async fn set(&self, failure: &Actual, failed: bool) -> Result<Option<bool>> {
        // The failure goes on or off now; an arming condition the pilot set stays.
        let condition = self.conditions.lock().unwrap_or_else(|e| e.into_inner()).get(&failure.id).cloned();
        let body = fenix_body(failure, condition.as_ref(), failed);
        let v: Value = self
            .http
            .post(format!("{}/failures/saveManual", self.base))
            .json(&body)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        v.get("failed")
            .and_then(Value::as_bool)
            .map(Some)
            .ok_or_else(|| anyhow!("el Fenix no confirmó el fallo {}", failure.id))
    }
}

/// PMDG 737: sus fallos se ponen pulsando teclas en una CDU (`pmdg`), la del
/// copiloto para no ocupar la del piloto. Sin energía en esa CDU, se espera.
#[cfg(target_os = "windows")]
pub struct PmdgCdu {
    model: crate::pmdg_cdu::Model,
    cdu: u8,
}

#[cfg(target_os = "windows")]
impl PmdgCdu {
    pub fn b737() -> Self {
        Self { model: crate::pmdg_cdu::Model::Ng3, cdu: 1 }
    }

    /// La CDU derecha del 777 (tiene tres: izquierda 0, derecha 1, central 2).
    pub fn b777() -> Self {
        Self { model: crate::pmdg_cdu::Model::B777, cdu: 1 }
    }

    async fn with_cdu<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut dyn super::pmdg::CduPort) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let (model, cdu) = (self.model, self.cdu);
        tokio::task::spawn_blocking(move || {
            let mut port = crate::pmdg_cdu::Cdu::open(model, cdu)?;
            work(&mut port)
        })
        .await?
    }
}

/// Nombre de un fallo de PMDG sin su grupo ("PNEUMATIC|PACK R" → "PACK R").
fn pmdg_title(id: &str) -> String {
    id.split_once('|').map_or(id, |(_, item)| item).to_string()
}

#[cfg(target_os = "windows")]
#[async_trait]
impl Transport for PmdgCdu {
    async fn list(&self) -> Result<Vec<Actual>> {
        let ids = self.with_cdu(|port| super::pmdg::active(port)).await?;
        Ok(ids.into_iter().map(|id| Actual { title: pmdg_title(&id), id, failed: true }).collect())
    }
    fn lists_all(&self) -> bool {
        false
    }
    fn reads_freely(&self) -> bool {
        false
    }
    async fn set(&self, failure: &Actual, failed: bool) -> Result<Option<bool>> {
        let id = failure.id.clone();
        self.with_cdu(move |port| super::pmdg::set(port, &id, failed)).await
    }
}

/// Ledger levels for failures SimFleet did NOT set itself: already on in the
/// aircraft when SimFleet wanted them (the pilot's), or not in the aircraft at
/// all. They keep the ledger "settled", so the aircraft is not polled for them
/// again, and SimFleet never clears them.
const PILOT: &str = "Pilot";
const UNSUPPORTED: &str = "Unsupported";
/// A failure SimFleet is putting in the aircraft, recorded BEFORE the write:
/// if the aircraft takes it but the confirmation is lost (timeout, a screen
/// read too early), it is still SimFleet's on the next pass, never the pilot's.
const PENDING: &str = "Pending";

/// Un fallo que SimFleet tiene puesto en el avión.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Applied {
    pub failure_id: String,
    pub registration: String,
    pub component_key: String,
    pub position: String,
    pub level: String,
    pub title: Option<String>,
}

impl Applied {
    /// SimFleet put this failure in the aircraft (so it may take it out).
    fn owned(&self) -> bool {
        self.level != PILOT && self.level != UNSUPPORTED
    }
}

async fn record(pool: &SqlitePool, target: Target, reg: &str, w: &Want, level: &str, title: Option<&str>) -> Result<()> {
    sqlx::query(
        "INSERT INTO mx_applied_failure (target, failure_id, registration, component_key, position, level, title, applied_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8)
         ON CONFLICT(target, failure_id) DO UPDATE SET registration = excluded.registration,
           component_key = excluded.component_key, position = excluded.position,
           level = excluded.level, title = excluded.title",
    )
    .bind(target.id())
    .bind(&w.failure_id)
    .bind(reg)
    .bind(&w.key)
    .bind(&w.pos)
    .bind(level)
    .bind(title)
    .bind(Utc::now().to_rfc3339())
    .execute(pool)
    .await?;
    Ok(())
}

async fn forget(pool: &SqlitePool, target: Target, failure_id: Option<&str>) -> Result<()> {
    sqlx::query("DELETE FROM mx_applied_failure WHERE target = ?1 AND (?2 IS NULL OR failure_id = ?2)")
        .bind(target.id())
        .bind(failure_id)
        .execute(pool)
        .await?;
    Ok(())
}

async fn ledger(pool: &SqlitePool, target: Target) -> Result<Vec<Applied>> {
    let rows = sqlx::query(
        "SELECT failure_id, registration, component_key, position, level, title
         FROM mx_applied_failure WHERE target = ?1 ORDER BY applied_at, failure_id",
    )
    .bind(target.id())
    .fetch_all(pool)
    .await?;
    Ok(rows
        .iter()
        .map(|r| Applied {
            failure_id: r.try_get("failure_id").unwrap_or_default(),
            registration: r.try_get("registration").unwrap_or_default(),
            component_key: r.try_get("component_key").unwrap_or_default(),
            position: r.try_get("position").unwrap_or_default(),
            level: r.try_get("level").unwrap_or_default(),
            title: r.try_get("title").ok().flatten(),
        })
        .collect())
}

/// Lo que cambió una pasada en el avión.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Outcome {
    /// Títulos de los fallos puestos.
    pub set: Vec<String>,
    /// Títulos de los fallos quitados.
    pub cleared: Vec<String>,
    /// Fallos del catálogo que este avión no tiene.
    pub unknown: Vec<String>,
}

/// Deja en el avión los fallos que pide el Tech Log de `reg`: quita los que
/// puso SimFleet y ya no tocan (pieza reparada, otro avión, función apagada)
/// y pone los que faltan. Con `on` en falso sólo quita. Sin `verify`, un
/// avión que cuesta leer no se toca si lo puesto ya es lo pedido.
pub async fn reconcile(pool: &SqlitePool, t: &dyn Transport, target: Target, reg: &str, on: bool, verify: bool) -> Result<Outcome> {
    let wants = if on && !reg.is_empty() { wanted(pool, reg, target).await? } else { Vec::new() };
    let applied = ledger(pool, target).await?;
    let mut out = Outcome::default();
    // Avión sano y nada puesto: ni se le pregunta.
    if wants.is_empty() && applied.is_empty() {
        return Ok(out);
    }
    // Nothing wanted and nothing of SimFleet's own left in the aircraft: the
    // pilot's and unsupported entries are just forgotten, without asking it.
    if wants.is_empty() && !applied.iter().any(Applied::owned) {
        forget(pool, target, None).await?;
        return Ok(out);
    }
    // Settled: every wanted failure has a confirmed row for this airframe and
    // nothing else is recorded. A pending write is never settled.
    let settled = applied.len() == wants.len()
        && wants
            .iter()
            .all(|w| applied.iter().any(|a| a.failure_id == w.failure_id && a.registration == reg && a.level != PENDING));
    if settled && !verify && !t.reads_freely() {
        return Ok(out);
    }
    let actual: HashMap<String, Actual> = t.list().await?.into_iter().map(|a| (a.id.clone(), a)).collect();
    let want_ids: HashSet<&str> = wants.iter().map(|w| w.failure_id.as_str()).collect();

    for e in &applied {
        if want_ids.contains(e.failure_id.as_str()) {
            continue;
        }
        // Only what SimFleet set is taken out; the pilot's failures stay.
        if e.owned() {
            if let Some(a) = find_actual(&actual, &e.failure_id).filter(|a| a.failed) {
                // Cleared under the id SimFleet set: a PMDG list may show the name cut.
                let ours = Actual { id: e.failure_id.clone(), ..a.clone() };
                match t.set(&ours, false).await? {
                    Some(false) => out.cleared.push(a.title.clone()),
                    Some(true) => return Err(anyhow!("el avión no quitó el fallo {}", e.failure_id)),
                    // The row stays, so the next pass tries again.
                    None => return Err(anyhow!("el avión no encontró el fallo {} para quitarlo", e.failure_id)),
                }
            }
        }
        forget(pool, target, Some(&e.failure_id)).await?;
    }

    for w in &wants {
        let mine = applied.iter().find(|e| e.failure_id == w.failure_id);
        let owned = mine.is_some_and(Applied::owned);
        // Reported once; later passes stay quiet about it.
        let known_missing = mine.is_some_and(|e| e.level == UNSUPPORTED);
        let a = match find_actual(&actual, &w.failure_id) {
            Some(a) => a.clone(),
            None if t.lists_all() => {
                // A row of SimFleet's own stays as it is: one list without the id
                // must not turn its failure into someone else's.
                if !owned {
                    if !known_missing {
                        out.unknown.push(w.failure_id.clone());
                    }
                    record(pool, target, reg, w, UNSUPPORTED, None).await?;
                }
                continue;
            }
            // Known missing on a PMDG: tried again only when the aircraft is checked on load.
            None if known_missing && !verify => continue,
            // El avión sólo lista los activos: éste no lo está.
            None => Actual { id: w.failure_id.clone(), title: pmdg_title(&w.failure_id), failed: false },
        };
        if a.failed {
            // Already on: SimFleet's if it put (or was putting) it there,
            // otherwise the pilot's (recorded, never cleared).
            let level = if owned { w.level.as_str() } else { PILOT };
            record(pool, target, reg, w, level, Some(&a.title)).await?;
            continue;
        }
        record(pool, target, reg, w, PENDING, Some(&a.title)).await?;
        match t.set(&a, true).await? {
            Some(true) => {
                out.set.push(a.title.clone());
                record(pool, target, reg, w, &w.level, Some(&a.title)).await?;
            }
            // The row stays pending (SimFleet's), so the next pass checks again.
            Some(false) => return Err(anyhow!("el avión no aceptó el fallo {}", a.id)),
            None => match mine.filter(|e| e.owned() && e.level != PENDING) {
                // The aircraft lacks it, but SimFleet had it confirmed: never given up.
                Some(before) => record(pool, target, reg, w, &before.level, Some(&a.title)).await?,
                None => {
                    if !known_missing {
                        out.unknown.push(w.failure_id.clone());
                    }
                    record(pool, target, reg, w, UNSUPPORTED, None).await?;
                }
            },
        }
    }
    Ok(out)
}

/// Fallos que SimFleet tiene puestos por cada pieza de `reg`: (clave,
/// posición) → nombres del fallo en el avión.
pub async fn applied_by_part(pool: &SqlitePool, reg: &str) -> HashMap<(String, String), String> {
    let rows = sqlx::query(
        "SELECT component_key, position, title, failure_id FROM mx_applied_failure
         WHERE registration = ?1 AND level NOT IN ('Pilot', 'Unsupported') ORDER BY applied_at, failure_id",
    )
    .bind(reg)
    .fetch_all(pool)
    .await
    .unwrap_or_default();
    let mut out: HashMap<(String, String), String> = HashMap::new();
    for r in rows {
        let key: String = r.try_get("component_key").unwrap_or_default();
        let pos: String = r.try_get("position").unwrap_or_default();
        let id: String = r.try_get("failure_id").unwrap_or_default();
        let title: String = r.try_get::<Option<String>, _>("title").ok().flatten().unwrap_or(id);
        out.entry((key, pos)).and_modify(|t| *t = format!("{t} · {title}")).or_insert(title);
    }
    out
}

// ---------------------------------------------------------------------------
// Ajuste y quién manda
// ---------------------------------------------------------------------------

const SETTING: &str = "mx_failures";

/// Encendido salvo que el usuario lo apague.
pub async fn enabled(pool: &SqlitePool) -> bool {
    sqlx::query_scalar::<_, String>("SELECT value FROM settings WHERE key = ?1")
        .bind(SETTING)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten()
        .is_none_or(|v| v != "0")
}

pub async fn set_enabled(pool: &SqlitePool, on: bool) -> Result<()> {
    sqlx::query("INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value")
        .bind(SETTING)
        .bind(if on { "1" } else { "0" })
        .execute(pool)
        .await?;
    changed();
    Ok(())
}

/// ¿Hay un TechLog abierto en este PC? Por nombre de proceso, sin tocar su puerto.
fn techlog_open() -> bool {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};
    let mut sys = System::new();
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::new());
    sys.processes().values().any(|p| {
        let name = p.name().to_string_lossy().to_lowercase();
        matches!(name.trim_end_matches(".exe"), "techlog" | "techlogengine" | "pmdgtechlog")
    })
}

/// TechLog instalado para ese avión, o abierto: manda él.
async fn techlog_rules(target: Target) -> bool {
    if crate::techlog::install_dir(target.techlog()).is_some() {
        return true;
    }
    tokio::task::spawn_blocking(techlog_open).await.unwrap_or(false)
}

// ---------------------------------------------------------------------------
// Avión cargado y pasada periódica
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct Loaded {
    title: String,
    /// Normalizada; vacía si el avión no trae matrícula.
    reg: String,
    seen: Instant,
}

static LOADED: Mutex<Option<Loaded>> = Mutex::new(None);
static DIRTY: AtomicBool = AtomicBool::new(false);
/// Estado de la última pasada, para la interfaz.
static STATE: Mutex<&'static str> = Mutex::new("idle");
/// Por qué no se llegó al avión en la última pasada.
static LAST_ERROR: Mutex<Option<String>> = Mutex::new(None);
/// Ya se pidió en esta sesión aceptar la EULA de PMDG.
static EULA_ASKED: AtomicBool = AtomicBool::new(false);

/// Sin noticias del avión en este tiempo, ya no está cargado.
const LOADED_TTL: Duration = Duration::from_secs(20);
/// Repaso aunque nada haya cambiado (el piloto pudo quitar un fallo en el EFB).
const RECHECK: Duration = Duration::from_secs(30);
const RETRY: Duration = Duration::from_secs(15);

/// El watcher ve el avión cargado (cada segundo).
pub fn aircraft_seen(title: Option<&str>, registration: Option<&str>) {
    let Some(title) = title.map(str::trim).filter(|t| !t.is_empty()) else { return };
    let reg = registration.map(normalize_reg).unwrap_or_default();
    let mut g = LOADED.lock().unwrap_or_else(|e| e.into_inner());
    match g.as_mut() {
        Some(l) if l.title == title && l.reg == reg => l.seen = Instant::now(),
        _ => *g = Some(Loaded { title: title.to_string(), reg, seen: Instant::now() }),
    }
}

/// El watcher perdió el simulador.
pub fn disconnected() {
    *LOADED.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// Algo cambió en el Tech Log (vuelo cerrado, reparación, ajuste).
pub fn changed() {
    DIRTY.store(true, Ordering::Relaxed);
}

/// Avión compatible cargado: (destino, matrícula, título).
fn loaded_target() -> Option<(Target, String, String)> {
    let g = LOADED.lock().unwrap_or_else(|e| e.into_inner());
    let l = g.as_ref().filter(|l| l.seen.elapsed() < LOADED_TTL)?;
    Some((Target::of_title(&l.title)?, l.reg.clone(), l.title.clone()))
}

fn set_state(s: &'static str) {
    *STATE.lock().unwrap_or_else(|e| e.into_inner()) = s;
}

fn titles(list: &[String]) -> String {
    let more = if list.len() > 3 { format!(" +{}", list.len() - 3) } else { String::new() };
    format!("{}{more}", list.iter().take(3).cloned().collect::<Vec<_>>().join(", "))
}

fn report(app: &AppHandle, reg: &str, o: &Outcome) {
    for id in &o.unknown {
        tracing::warn!(target: "mx", "{reg}: este avión no tiene el fallo {id} del catálogo");
    }
    if o.set.is_empty() && o.cleared.is_empty() {
        return;
    }
    tracing::info!(target: "mx", "{reg}: fallos en el avión — puestos [{}], quitados [{}]", o.set.join(", "), o.cleared.join(", "));
    let _ = app.emit("mx://changed", 0);
    if !o.set.is_empty() {
        crate::desktop_notice::show(
            app,
            crate::tr!("mx.failures.set", n = o.set.len()),
            Some(titles(&o.set)),
            Some("info".into()),
            false,
        );
    }
    if !o.cleared.is_empty() {
        crate::desktop_notice::show(
            app,
            crate::tr!("mx.failures.cleared", n = o.cleared.len()),
            Some(titles(&o.cleared)),
            Some("success".into()),
            false,
        );
    }
}

/// Transporte del avión cargado. The test environment works on its own test
/// database, so it reaches a real aircraft only when asked to
/// (`SIMFLEET_FAILURES_REAL`); a fake Fenix gateway is always fine.
fn transport(target: Target) -> Option<Box<dyn Transport>> {
    let real = !crate::test_env::is_active() || crate::test_env::failures_real();
    match target {
        Target::Fenix if real || crate::test_env::fenix_gateway().is_some() => Some(Box::new(FenixGateway::new())),
        #[cfg(target_os = "windows")]
        Target::Pmdg737 if real => Some(Box::new(PmdgCdu::b737())),
        #[cfg(target_os = "windows")]
        Target::Pmdg777 if real => Some(Box::new(PmdgCdu::b777())),
        _ => None,
    }
}

/// Activa la pantalla de la CDU del copiloto en las opciones de los PMDG
/// (con el simulador cerrado, EULA aceptada, función encendida y sin TechLog).
async fn prepare_pmdg_options(app: &AppHandle, pool: &SqlitePool) {
    if crate::techlog::install_dir(TlSource::Pmdg).is_some()
        || !enabled(pool).await
        || super::pmdg_setup::eula_accepted_at(pool).await.is_none()
    {
        return;
    }
    let changed = tokio::task::spawn_blocking(|| super::pmdg_setup::ensure_all(1)).await.unwrap_or_default();
    if !changed.is_empty() {
        crate::desktop_notice::show(
            app,
            crate::tr!("mx.pmdg.optionsTitle"),
            Some(crate::tr!("mx.pmdg.optionsBody", n = changed.len())),
            Some("success".into()),
            false,
        );
    }
}

/// Mientras haya un avión compatible cargado, mantiene sus fallos al día.
pub fn spawn(app: AppHandle, pool: SqlitePool) {
    tauri::async_runtime::spawn(async move {
        let mut done: Option<(String, Instant)> = None;
        // Avión cuyo estado real ya se comprobó desde que se cargó.
        let mut verified: Option<String> = None;
        let mut not_before = Instant::now();
        let mut options_checked: Option<Instant> = None;
        loop {
            tokio::time::sleep(Duration::from_secs(3)).await;
            if let Some((title, reg)) = crate::test_env::fake_aircraft() {
                aircraft_seen(Some(&title), Some(&reg));
            }
            let Some((target, reg, title)) = loaded_target() else {
                done = None;
                verified = None;
                set_state("idle");
                // Sin avión cargado (y con el simulador cerrado): activar la CDU
                // en las opciones de los PMDG, como mucho una vez por minuto.
                if options_checked.is_none_or(|at| at.elapsed() >= Duration::from_secs(60)) {
                    options_checked = Some(Instant::now());
                    prepare_pmdg_options(&app, &pool).await;
                }
                continue;
            };
            let key = format!("{}|{reg}", target.id());
            let due = DIRTY.load(Ordering::Relaxed)
                || done.as_ref().is_none_or(|(k, at)| *k != key || at.elapsed() >= RECHECK);
            if !due || Instant::now() < not_before {
                continue;
            }
            // In the test environment there may be no transport (see `transport`);
            // the airframe is still reclassified and the PMDG EULA still asked.
            let aircraft = transport(target);
            if techlog_rules(target).await {
                // TechLog takes over. SimFleet first takes out what it left in the
                // aircraft, so nothing stays on without an owner; while TechLog is
                // running both would drive the same CDU, so that waits until it closes.
                let left = ledger(&pool, target).await.is_ok_and(|l| l.iter().any(Applied::owned));
                if let Some(aircraft) = aircraft.as_ref().filter(|_| left) {
                    if !tokio::task::spawn_blocking(techlog_open).await.unwrap_or(true) {
                        if let Err(e) = reconcile(&pool, aircraft.as_ref(), target, &reg, false, true)
                            .await
                            .map(|o| report(&app, &reg, &o))
                        {
                            tracing::debug!(target: "mx", "{reg}: SimFleet's failures not cleared before TechLog yet: {e:#}");
                            not_before = Instant::now() + RETRY;
                            set_state("techlog");
                            continue;
                        }
                    }
                }
                DIRTY.store(false, Ordering::Relaxed);
                done = Some((key, Instant::now()));
                set_state("techlog");
                continue;
            }
            // Dado de alta como genérico sin saber qué avión era: ahora se sabe.
            match super::store::adopt_family(&pool, &reg, &title).await {
                Ok(true) => {
                    let _ = app.emit("mx://changed", 0);
                }
                Ok(false) => {}
                Err(e) => tracing::warn!(target: "mx", "{reg}: no pude reclasificarlo: {e:#}"),
            }
            let on = enabled(&pool).await;
            // PMDG: sin aceptar su EULA no se usa su SDK (ni para leer la CDU).
            if target != Target::Fenix && super::pmdg_setup::eula_accepted_at(&pool).await.is_none() {
                DIRTY.store(false, Ordering::Relaxed);
                done = Some((key, Instant::now()));
                set_state("eula");
                let pending = on && !wanted(&pool, &reg, target).await.unwrap_or_default().is_empty();
                if pending && !EULA_ASKED.swap(true, Ordering::Relaxed) {
                    let _ = app.emit("mx://pmdg-eula", ());
                    crate::desktop_notice::show(
                        &app,
                        crate::tr!("mx.pmdg.eulaTitle"),
                        Some(crate::tr!("mx.pmdg.eulaBody")),
                        Some("info".into()),
                        false,
                    );
                }
                continue;
            }
            let Some(aircraft) = aircraft else {
                DIRTY.store(false, Ordering::Relaxed);
                done = Some((key, Instant::now()));
                set_state("idle");
                continue;
            };
            DIRTY.store(false, Ordering::Relaxed);
            let verify = verified.as_deref() != Some(key.as_str());
            match reconcile(&pool, aircraft.as_ref(), target, &reg, on, verify).await {
                Ok(o) => {
                    done = Some((key.clone(), Instant::now()));
                    verified = Some(key);
                    set_state(if on { "active" } else { "off" });
                    *LAST_ERROR.lock().unwrap_or_else(|e| e.into_inner()) = None;
                    report(&app, &reg, &o);
                }
                Err(e) => {
                    // Lo normal: el avión aún está cargando, o su CDU no tiene energía.
                    tracing::debug!(target: "mx", "{reg}: fallos en el avión sin aplicar todavía: {e:#}");
                    DIRTY.store(true, Ordering::Relaxed);
                    not_before = Instant::now() + RETRY;
                    set_state("unreachable");
                    *LAST_ERROR.lock().unwrap_or_else(|e| e.into_inner()) = Some(format!("{e:#}"));
                }
            }
        }
    });
}

/// Estado para la interfaz.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FailuresStatus {
    pub enabled: bool,
    /// "idle" (sin avión compatible) | "techlog" (manda TechLog) | "active" |
    /// "off" | "unreachable" (el avión no responde aún).
    pub state: String,
    /// Matrícula del avión compatible cargado.
    pub registration: Option<String>,
    pub applied: Vec<Applied>,
    /// Con "unreachable": por qué (p. ej. «la CDU no tiene energía»).
    pub detail: Option<String>,
    /// Cuándo se aceptó la EULA de PMDG (sin ella no se tocan los PMDG).
    pub pmdg_eula: Option<String>,
}

pub async fn status(pool: &SqlitePool) -> FailuresStatus {
    let state = *STATE.lock().unwrap_or_else(|e| e.into_inner());
    let mut applied = Vec::new();
    for target in Target::ALL {
        applied.extend(ledger(pool, target).await.unwrap_or_default().into_iter().filter(Applied::owned));
    }
    FailuresStatus {
        enabled: enabled(pool).await,
        state: state.to_string(),
        registration: loaded_target().map(|(_, reg, _)| reg).filter(|r| !r.is_empty()),
        applied,
        detail: (state == "unreachable").then(|| LAST_ERROR.lock().unwrap_or_else(|e| e.into_inner()).clone()).flatten(),
        pmdg_eula: super::pmdg_setup::eula_accepted_at(pool).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Avión de mentira: recuerda qué fallos tiene y qué le mandaron.
    #[derive(Default)]
    struct FakeAircraft {
        failed: Mutex<HashMap<String, bool>>,
        calls: Mutex<Vec<(String, bool)>>,
        /// The next write reaches the aircraft but its answer is lost.
        lose_answer: AtomicBool,
    }

    impl FakeAircraft {
        fn with(ids: &[&str]) -> Self {
            let f = Self::default();
            for id in ids {
                f.failed.lock().unwrap().insert(id.to_string(), false);
            }
            f
        }
        fn fail(&self, id: &str) {
            self.failed.lock().unwrap().insert(id.to_string(), true);
        }
        fn active(&self) -> Vec<String> {
            let mut v: Vec<String> = self.failed.lock().unwrap().iter().filter(|(_, on)| **on).map(|(id, _)| id.clone()).collect();
            v.sort();
            v
        }
        fn calls(&self) -> Vec<(String, bool)> {
            std::mem::take(&mut *self.calls.lock().unwrap())
        }
    }

    #[async_trait]
    impl Transport for FakeAircraft {
        async fn list(&self) -> Result<Vec<Actual>> {
            Ok(self
                .failed
                .lock()
                .unwrap()
                .iter()
                .map(|(id, on)| Actual { id: id.clone(), title: format!("Title of {id}"), failed: *on })
                .collect())
        }
        async fn set(&self, failure: &Actual, failed: bool) -> Result<Option<bool>> {
            self.failed.lock().unwrap().insert(failure.id.clone(), failed);
            self.calls.lock().unwrap().push((failure.id.clone(), failed));
            if self.lose_answer.swap(false, Ordering::Relaxed) {
                return Err(anyhow!("timeout"));
            }
            Ok(Some(failed))
        }
    }

    /// A PMDG-like aircraft whose FAILED ITEMS page cuts long names (22
    /// characters), while the PROGRAMMED lists find items only by full name.
    #[derive(Default)]
    struct CutNames {
        on: Mutex<HashMap<String, bool>>,
        calls: Mutex<Vec<(String, bool)>>,
    }

    fn cut(id: &str) -> String {
        let (group, item) = id.split_once('|').unwrap();
        format!("{group}|{}", item.chars().take(22).collect::<String>())
    }

    #[async_trait]
    impl Transport for CutNames {
        async fn list(&self) -> Result<Vec<Actual>> {
            Ok(self
                .on
                .lock()
                .unwrap()
                .iter()
                .filter(|(_, on)| **on)
                .map(|(id, _)| Actual { id: cut(id), title: pmdg_title(&cut(id)), failed: true })
                .collect())
        }
        fn lists_all(&self) -> bool {
            false
        }
        fn reads_freely(&self) -> bool {
            false
        }
        async fn set(&self, failure: &Actual, failed: bool) -> Result<Option<bool>> {
            self.calls.lock().unwrap().push((failure.id.clone(), failed));
            let mut on = self.on.lock().unwrap();
            match on.get_mut(&failure.id) {
                Some(v) => {
                    *v = failed;
                    Ok(Some(failed))
                }
                None => Ok(None),
            }
        }
    }

    async fn db() -> SqlitePool {
        let pool = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        for sql in [include_str!("../../migrations/065_mx_techlog.sql"), include_str!("../../migrations/089_mx_applied_failure.sql")] {
            for stmt in sql.split(';') {
                if stmt.lines().any(|l| !l.trim().is_empty() && !l.trim_start().starts_with("--")) {
                    sqlx::query(stmt).execute(&pool).await.unwrap();
                }
            }
        }
        sqlx::query("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)").execute(&pool).await.unwrap();
        pool
    }

    async fn airframe(pool: &SqlitePool, reg: &str, family: &str) {
        sqlx::query("INSERT INTO mx_airframe (registration, family, variant, engine, created_at) VALUES (?1, ?2, 'A320', 'CFM', '2026-11-14T00:00:00Z')")
            .bind(reg)
            .bind(family)
            .execute(pool)
            .await
            .unwrap();
    }

    async fn part(pool: &SqlitePool, reg: &str, key: &str, pos: &str, status: &str) {
        sqlx::query(
            "INSERT INTO mx_component (registration, key, position, installed_at, life, status) VALUES (?1, ?2, ?3, '2026-11-14T00:00:00Z', 1000, ?4)
             ON CONFLICT(registration, key, position) DO UPDATE SET status = excluded.status",
        )
        .bind(reg)
        .bind(key)
        .bind(pos)
        .bind(status)
        .execute(pool)
        .await
        .unwrap();
    }

    /// El fallo y los degradados que el catálogo da a una pieza del A320.
    fn ids(key: &str, pos: &str) -> (String, Vec<String>) {
        let def = catalog(Family::A320).component(key).unwrap_or_else(|| panic!("pieza {key}"));
        (def.failure_id(pos).unwrap_or_else(|| panic!("{key} sin fallo")), def.degraded_ids(pos))
    }

    #[test]
    fn aircraft_are_recognised_by_their_title() {
        for t in ["FenixA321 CFM SL TC", "Fenix A320 - Air France 'Modern' F-GKXZ (2025)", "FenixA319 IAE SL SD", "Fenix A319 CFM Delta N320NB"] {
            assert_eq!(Target::of_title(t), Some(Target::Fenix), "{t}");
        }
        // El 737 base de PMDG no dice «PMDG» en su título.
        for t in ["PMDG 737-800 Transavia (PH-HXB)", "737-800 PAX SSW HD", "PMDG 737-900ER DAL (N827DN - C.E.Woolman)", "Boeing 737-8Q8(WL)", "Boeing 737-78J(WL)"] {
            assert_eq!(Target::of_title(t), Some(Target::Pmdg737), "{t}");
        }
        for t in ["PMDG 777F DHL UK G-DHLV", "777F", "PMDG 777-300ER Air Canada", "PMDG 777-200ER Air France (F-GSPL) CO"] {
            assert_eq!(Target::of_title(t), Some(Target::Pmdg777), "{t}");
        }
        for t in [
            "Flybywire A320NX China Eastern Airlines B-327Y",
            "iFly 737-MAX8 Arajet HI1027 (166Seats)",
            "Cessna 172 Skyhawk",
        ] {
            assert_eq!(Target::of_title(t), None, "{t}");
        }
    }

    /// El PMDG por su CDU (de mentira, con las páginas del avión real).
    struct FakePmdg(Mutex<crate::mx::pmdg::tests::FakeCdu>);

    impl FakePmdg {
        fn keys(&self) -> Vec<String> {
            std::mem::take(&mut self.0.lock().unwrap().keys)
        }
        fn active(&self) -> Vec<String> {
            let mut v = self.0.lock().unwrap().active.clone();
            v.sort();
            v
        }
    }

    #[async_trait]
    impl Transport for FakePmdg {
        async fn list(&self) -> Result<Vec<Actual>> {
            let mut cdu = self.0.lock().unwrap();
            let ids = crate::mx::pmdg::active(&mut *cdu)?;
            Ok(ids.into_iter().map(|id| Actual { title: pmdg_title(&id), id, failed: true }).collect())
        }
        fn lists_all(&self) -> bool {
            false
        }
        fn reads_freely(&self) -> bool {
            false
        }
        async fn set(&self, failure: &Actual, failed: bool) -> Result<Option<bool>> {
            let mut cdu = self.0.lock().unwrap();
            crate::mx::pmdg::set(&mut *cdu, &failure.id, failed)
        }
    }

    #[tokio::test]
    async fn the_pmdg_gets_its_failures_through_the_cdu_and_is_only_touched_when_needed() {
        let pool = db().await;
        let plane = FakePmdg(Mutex::new(crate::mx::pmdg::tests::FakeCdu::new()));
        // Uno puesto a mano por el piloto.
        plane.0.lock().unwrap().active.push("MISCELLANEOUS|TCAS FAIL".into());
        airframe(&pool, "N737", "b737").await;
        let bleed = catalog(Family::B737).component("PACK_REG").unwrap().failure_id("1").unwrap();
        assert_eq!(bleed, "PNEUMATIC|ENG1 BLEED OVER TEMP");

        // Avión sano: ni se abre la CDU.
        reconcile(&pool, &plane, Target::Pmdg737, "N737", true, true).await.unwrap();
        assert!(plane.keys().is_empty());

        part(&pool, "N737", "PACK_REG", "1", "Failed").await;
        let o = reconcile(&pool, &plane, Target::Pmdg737, "N737", true, false).await.unwrap();
        assert_eq!(o.set, vec!["ENG1 BLEED OVER TEMP".to_string()]);
        assert_eq!(plane.active(), vec!["MISCELLANEOUS|TCAS FAIL".to_string(), bleed.clone()]);
        assert!(plane.keys().contains(&"EXEC".to_string()));

        // Ya puesto: los repasos no tocan la CDU…
        let o = reconcile(&pool, &plane, Target::Pmdg737, "N737", true, false).await.unwrap();
        assert_eq!(o, Outcome::default());
        assert!(plane.keys().is_empty(), "no se toca la CDU si no hay nada que cambiar");
        // …salvo la comprobación al cargar el avión, que lee y no cambia nada.
        reconcile(&pool, &plane, Target::Pmdg737, "N737", true, true).await.unwrap();
        let keys = plane.keys();
        assert!(!keys.is_empty() && !keys.contains(&"EXEC".to_string()), "{keys:?}");

        // Reparada: se quita; el del piloto sigue.
        part(&pool, "N737", "PACK_REG", "1", "Ok").await;
        let o = reconcile(&pool, &plane, Target::Pmdg737, "N737", true, false).await.unwrap();
        assert_eq!(o.cleared, vec!["ENG1 BLEED OVER TEMP".to_string()]);
        assert_eq!(plane.active(), vec!["MISCELLANEOUS|TCAS FAIL".to_string()]);
        assert!(ledger(&pool, Target::Pmdg737).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_pmdg_failure_the_aircraft_lacks_is_reported_once_and_not_retried() {
        let pool = db().await;
        let plane = FakePmdg(Mutex::new(crate::mx::pmdg::tests::FakeCdu::new()));
        airframe(&pool, "N737", "b737").await;
        // A part whose group this fake CDU does not have.
        let groups: Vec<String> = plane.0.lock().unwrap().groups.keys().cloned().collect();
        let (key, pos, id) = catalog(Family::B737)
            .components
            .iter()
            .find_map(|c| {
                let pos = c.positions_or_single()[0].clone();
                let id = c.failure_id(&pos)?;
                (!groups.iter().any(|g| id.starts_with(&format!("{g}|")))).then(|| (c.key.clone(), pos, id))
            })
            .unwrap();
        part(&pool, "N737", &key, &pos, "Failed").await;
        let o = reconcile(&pool, &plane, Target::Pmdg737, "N737", true, true).await.unwrap();
        assert_eq!(o.unknown, vec![id]);
        assert!(o.set.is_empty() && plane.active().is_empty());
        // Recorded as unsupported: not shown as set, and the CDU is not driven again.
        let l = ledger(&pool, Target::Pmdg737).await.unwrap();
        assert_eq!((l.len(), l[0].level.as_str(), l[0].owned()), (1, UNSUPPORTED, false));
        assert!(applied_by_part(&pool, "N737").await.is_empty());
        plane.keys();
        let o = reconcile(&pool, &plane, Target::Pmdg737, "N737", true, false).await.unwrap();
        assert_eq!(o, Outcome::default());
        assert!(plane.keys().is_empty(), "an unsupported failure is not retried every pass");
        // Repaired: forgotten without touching the CDU.
        part(&pool, "N737", &key, &pos, "Ok").await;
        reconcile(&pool, &plane, Target::Pmdg737, "N737", true, false).await.unwrap();
        assert!(ledger(&pool, Target::Pmdg737).await.unwrap().is_empty());
        assert!(plane.keys().is_empty());
    }

    #[test]
    fn the_fenix_list_is_read_as_it_comes() {
        let v = json!({"atas": [
            {"id": 21, "title": "Air Conditioning", "groups": [
                {"groupName": "Lavatory/Galley Ventilation", "failures": [
                    {"id": "F_PNEUMATIC_LAV_GAL_FAN", "title": "Lavatory/Galley fan", "failureCondition": null, "failed": false}]},
                {"groupName": "CPC", "failures": [
                    {"id": "F_PNEUMATIC_CPC_1", "title": "CPC 1", "failureCondition": {"ias": 250}, "failed": true}]}]}]});
        assert_eq!(
            parse_fenix_list(&v),
            vec![
                Actual { id: "F_PNEUMATIC_LAV_GAL_FAN".into(), title: "Lavatory/Galley fan".into(), failed: false },
                Actual { id: "F_PNEUMATIC_CPC_1".into(), title: "CPC 1".into(), failed: true },
            ]
        );
        assert!(parse_fenix_list(&json!({"error": "starting"})).is_empty());
    }

    /// Las piezas del A320 que más se usan en estas pruebas tienen su fallo.
    #[test]
    fn the_a320_catalogue_names_its_failures() {
        let cat = catalog(Family::A320);
        let with_failure = cat.components.iter().filter(|c| c.failure.is_some() || c.failure_by_pos.is_some()).count();
        assert!(with_failure > 120, "{with_failure} piezas con fallo");
        let (pack1, _) = ids("PACK_REG", "1");
        assert_eq!(pack1, "F_PNEUMATIC_PACK_1_REG_FAULT");
        assert!(cat.components.iter().any(|c| c.degraded.as_ref().is_some_and(|d| !d.is_empty())));
    }

    #[tokio::test]
    async fn failed_and_degraded_parts_ask_for_their_failures() {
        let pool = db().await;
        airframe(&pool, "ECTST", "a320").await;
        part(&pool, "ECTST", "PACK_REG", "1", "Failed").await;
        part(&pool, "ECTST", "PACK_REG", "2", "Ok").await;
        let degraded = catalog(Family::A320).components.iter().find(|c| c.degraded.as_ref().is_some_and(|d| !d.is_empty())).unwrap();
        let dpos = degraded.positions_or_single()[0].clone();
        part(&pool, "ECTST", &degraded.key, &dpos, "Degraded").await;
        // Una pieza de cabina sin fallo en el avión no pide nada.
        part(&pool, "ECTST", "COFFEE_MAKER", "", "Failed").await;

        let w = wanted(&pool, "ECTST", Target::Fenix).await.unwrap();
        let mut expected = vec![ids("PACK_REG", "1").0];
        expected.extend(degraded.degraded_ids(&dpos));
        assert_eq!(w.iter().map(|x| x.failure_id.clone()).collect::<Vec<_>>(), expected);
        assert_eq!(w[0].level, "Failed");
        assert_eq!(w[1].level, "Degraded");

        // Otra familia (un 737 con la misma matrícula en el Tech Log) no pide fallos del Fenix.
        airframe(&pool, "N737", "b737").await;
        part(&pool, "N737", "PACK_REG", "1", "Failed").await;
        assert!(wanted(&pool, "N737", Target::Fenix).await.unwrap().is_empty());
        assert!(wanted(&pool, "NOEXISTE", Target::Fenix).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn the_aircraft_follows_the_tech_log_and_manual_failures_are_left_alone() {
        let pool = db().await;
        let (pack1, _) = ids("PACK_REG", "1");
        let (pack2, _) = ids("PACK_REG", "2");
        let plane = FakeAircraft::with(&[&pack1, &pack2, "F_MANUAL"]);
        plane.fail("F_MANUAL"); // lo puso el piloto en el EFB
        airframe(&pool, "ECTST", "a320").await;
        part(&pool, "ECTST", "PACK_REG", "1", "Failed").await;

        // Al cargar el avión: se pone el fallo de la pieza rota.
        let o = reconcile(&pool, &plane, Target::Fenix, "ECTST", true, true).await.unwrap();
        assert_eq!(o.set, vec![format!("Title of {pack1}")]);
        assert!(o.cleared.is_empty());
        assert_eq!(plane.active(), vec!["F_MANUAL".to_string(), pack1.clone()]);
        assert_eq!(plane.calls(), vec![(pack1.clone(), true)]);
        assert_eq!(applied_by_part(&pool, "ECTST").await.get(&("PACK_REG".into(), "1".into())), Some(&format!("Title of {pack1}")));

        // Segunda pasada sin cambios: no se manda nada.
        let o = reconcile(&pool, &plane, Target::Fenix, "ECTST", true, true).await.unwrap();
        assert_eq!(o, Outcome::default());
        assert!(plane.calls().is_empty());

        // El piloto lo quita en el EFB con la pieza aún rota: vuelve a ponerse.
        plane.failed.lock().unwrap().insert(pack1.clone(), false);
        let o = reconcile(&pool, &plane, Target::Fenix, "ECTST", true, true).await.unwrap();
        assert_eq!(o.set.len(), 1);

        // Reparada: se quita del avión; el fallo manual sigue.
        part(&pool, "ECTST", "PACK_REG", "1", "Ok").await;
        let o = reconcile(&pool, &plane, Target::Fenix, "ECTST", true, true).await.unwrap();
        assert_eq!(o.cleared, vec![format!("Title of {pack1}")]);
        assert_eq!(plane.active(), vec!["F_MANUAL".to_string()]);
        assert!(applied_by_part(&pool, "ECTST").await.is_empty());
    }

    #[tokio::test]
    async fn another_airframe_or_switching_it_off_clears_what_simfleet_set() {
        let pool = db().await;
        let (pack1, _) = ids("PACK_REG", "1");
        let (pack2, _) = ids("PACK_REG", "2");
        let plane = FakeAircraft::with(&[&pack1, &pack2]);
        airframe(&pool, "AAA", "a320").await;
        airframe(&pool, "BBB", "a320").await;
        part(&pool, "AAA", "PACK_REG", "1", "Failed").await;
        part(&pool, "BBB", "PACK_REG", "2", "Failed").await;

        reconcile(&pool, &plane, Target::Fenix, "AAA", true, true).await.unwrap();
        assert_eq!(plane.active(), vec![pack1.clone()]);

        // Se carga el otro avión: fuera lo de AAA, dentro lo de BBB.
        let o = reconcile(&pool, &plane, Target::Fenix, "BBB", true, true).await.unwrap();
        assert_eq!((o.set.len(), o.cleared.len()), (1, 1));
        assert_eq!(plane.active(), vec![pack2.clone()]);

        // Un Fenix sin matrícula o sin Tech Log no hereda fallos de otro.
        reconcile(&pool, &plane, Target::Fenix, "", true, true).await.unwrap();
        assert!(plane.active().is_empty());

        // Apagar la función quita lo puesto.
        reconcile(&pool, &plane, Target::Fenix, "BBB", true, true).await.unwrap();
        assert_eq!(plane.active(), vec![pack2.clone()]);
        let o = reconcile(&pool, &plane, Target::Fenix, "BBB", false, true).await.unwrap();
        assert_eq!(o.cleared.len(), 1);
        assert!(plane.active().is_empty());
        assert!(ledger(&pool, Target::Fenix).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_failure_the_pilot_set_is_left_on_and_an_unknown_one_is_reported_once() {
        let pool = db().await;
        let (pack1, _) = ids("PACK_REG", "1");
        let pack2 = ids("PACK_REG", "2").0;
        // This Fenix does not know the PACK 2 failure; the pilot already failed PACK 1.
        let plane = FakeAircraft::with(&[&pack1]);
        plane.fail(&pack1);
        airframe(&pool, "ECTST", "a320").await;
        part(&pool, "ECTST", "PACK_REG", "1", "Failed").await;
        part(&pool, "ECTST", "PACK_REG", "2", "Failed").await;

        let o = reconcile(&pool, &plane, Target::Fenix, "ECTST", true, true).await.unwrap();
        assert!(o.set.is_empty() && plane.calls().is_empty(), "already on");
        assert_eq!(o.unknown, vec![pack2.clone()]);
        let levels: HashMap<String, String> =
            ledger(&pool, Target::Fenix).await.unwrap().into_iter().map(|a| (a.failure_id, a.level)).collect();
        assert_eq!(levels.get(&pack1).map(String::as_str), Some(PILOT));
        assert_eq!(levels.get(&pack2).map(String::as_str), Some(UNSUPPORTED));
        // Later passes do not report the unknown one again.
        let o = reconcile(&pool, &plane, Target::Fenix, "ECTST", true, false).await.unwrap();
        assert!(o.unknown.is_empty());

        // Repaired in SimFleet: the pilot's failure stays on.
        part(&pool, "ECTST", "PACK_REG", "1", "Ok").await;
        part(&pool, "ECTST", "PACK_REG", "2", "Ok").await;
        reconcile(&pool, &plane, Target::Fenix, "ECTST", true, true).await.unwrap();
        assert_eq!(plane.active(), vec![pack1.clone()]);
        assert!(plane.calls().is_empty());
        assert!(ledger(&pool, Target::Fenix).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_pilot_failure_cleared_by_the_pilot_becomes_simfleets() {
        let pool = db().await;
        let (pack1, _) = ids("PACK_REG", "1");
        let plane = FakeAircraft::with(&[&pack1]);
        plane.fail(&pack1);
        airframe(&pool, "ECTST", "a320").await;
        part(&pool, "ECTST", "PACK_REG", "1", "Failed").await;
        reconcile(&pool, &plane, Target::Fenix, "ECTST", true, true).await.unwrap();
        // The pilot clears it while the part is still failed: SimFleet puts it back as its own...
        plane.failed.lock().unwrap().insert(pack1.clone(), false);
        reconcile(&pool, &plane, Target::Fenix, "ECTST", true, false).await.unwrap();
        assert_eq!(plane.calls(), vec![(pack1.clone(), true)]);
        assert!(ledger(&pool, Target::Fenix).await.unwrap()[0].owned());
        // ...and takes it out on repair.
        part(&pool, "ECTST", "PACK_REG", "1", "Ok").await;
        reconcile(&pool, &plane, Target::Fenix, "ECTST", true, false).await.unwrap();
        assert!(plane.active().is_empty());
    }

    #[tokio::test]
    async fn a_cut_pmdg_name_is_cleared_under_the_id_simfleet_set() {
        let pool = db().await;
        let long = "PNEUMATIC|ENG1 BLEED AIR OVER TEMPERATURE".to_string();
        let plane = CutNames::default();
        plane.on.lock().unwrap().insert(long.clone(), true);
        let w = Want { failure_id: long.clone(), key: "BLEED".into(), pos: "1".into(), level: "Failed".into() };
        record(&pool, Target::Pmdg737, "N737", &w, "Failed", Some("ENG1 BLEED")).await.unwrap();
        // Nothing wanted any more (repaired): cleared with the full id, and only then forgotten.
        let o = reconcile(&pool, &plane, Target::Pmdg737, "N737", true, true).await.unwrap();
        assert_eq!(o.cleared.len(), 1);
        assert_eq!(plane.calls.lock().unwrap().clone(), vec![(long.clone(), false)]);
        assert_eq!(plane.on.lock().unwrap().get(&long), Some(&false));
        assert!(ledger(&pool, Target::Pmdg737).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_failure_the_aircraft_took_without_answering_stays_simfleets() {
        let pool = db().await;
        let (pack1, _) = ids("PACK_REG", "1");
        let plane = FakeAircraft::with(&[&pack1]);
        airframe(&pool, "ECTST", "a320").await;
        part(&pool, "ECTST", "PACK_REG", "1", "Failed").await;
        plane.lose_answer.store(true, Ordering::Relaxed);
        assert!(reconcile(&pool, &plane, Target::Fenix, "ECTST", true, true).await.is_err());
        assert_eq!(plane.active(), vec![pack1.clone()], "the aircraft took it");
        // Next pass: it is on, and it is SimFleet's (not the pilot's).
        reconcile(&pool, &plane, Target::Fenix, "ECTST", true, false).await.unwrap();
        let l = ledger(&pool, Target::Fenix).await.unwrap();
        assert_eq!((l.len(), l[0].level.as_str()), (1, "Failed"));
        // So it goes away on repair.
        part(&pool, "ECTST", "PACK_REG", "1", "Ok").await;
        reconcile(&pool, &plane, Target::Fenix, "ECTST", true, false).await.unwrap();
        assert!(plane.active().is_empty());
    }

    #[tokio::test]
    async fn a_list_missing_simfleets_failure_once_does_not_give_it_away() {
        let pool = db().await;
        let (pack1, _) = ids("PACK_REG", "1");
        let plane = FakeAircraft::with(&[&pack1]);
        airframe(&pool, "ECTST", "a320").await;
        part(&pool, "ECTST", "PACK_REG", "1", "Failed").await;
        reconcile(&pool, &plane, Target::Fenix, "ECTST", true, true).await.unwrap();
        // One list without it: nothing reported, the row stays SimFleet's.
        let saved = plane.failed.lock().unwrap().remove(&pack1).unwrap();
        let o = reconcile(&pool, &plane, Target::Fenix, "ECTST", true, false).await.unwrap();
        assert!(o.unknown.is_empty());
        assert_eq!(ledger(&pool, Target::Fenix).await.unwrap()[0].level, "Failed");
        // Back in the list: still SimFleet's, cleared on repair.
        plane.failed.lock().unwrap().insert(pack1.clone(), saved);
        part(&pool, "ECTST", "PACK_REG", "1", "Ok").await;
        reconcile(&pool, &plane, Target::Fenix, "ECTST", true, false).await.unwrap();
        assert!(plane.active().is_empty());
    }

    #[tokio::test]
    async fn an_unsupported_pmdg_failure_is_not_retried_while_others_change() {
        let pool = db().await;
        let plane = FakePmdg(Mutex::new(crate::mx::pmdg::tests::FakeCdu::new()));
        airframe(&pool, "N737", "b737").await;
        let groups: Vec<String> = plane.0.lock().unwrap().groups.keys().cloned().collect();
        let (key, pos, _) = catalog(Family::B737)
            .components
            .iter()
            .find_map(|c| {
                let pos = c.positions_or_single()[0].clone();
                let id = c.failure_id(&pos)?;
                (!groups.iter().any(|g| id.starts_with(&format!("{g}|")))).then(|| (c.key.clone(), pos, id))
            })
            .unwrap();
        part(&pool, "N737", &key, &pos, "Failed").await;
        reconcile(&pool, &plane, Target::Pmdg737, "N737", true, true).await.unwrap();
        plane.keys();
        // Another part fails: one read of the list and one walk for the new
        // failure; the unsupported one is not searched again.
        part(&pool, "N737", "PACK_REG", "1", "Failed").await;
        let o = reconcile(&pool, &plane, Target::Pmdg737, "N737", true, false).await.unwrap();
        assert_eq!(o.set.len(), 1);
        let menus = plane.keys().iter().filter(|k| *k == "MENU").count();
        assert_eq!(menus, 2, "list + the new failure only");
    }

    #[tokio::test]
    async fn the_cdu_simfleet_drives_is_never_failed() {
        let pool = db().await;
        airframe(&pool, "N737", "b737").await;
        part(&pool, "N737", "MCDU", "R", "Failed").await;
        part(&pool, "N737", "MCDU", "L", "Failed").await;
        let w: Vec<String> = wanted(&pool, "N737", Target::Pmdg737).await.unwrap().into_iter().map(|w| w.failure_id).collect();
        assert_eq!(w, vec!["NAVIGATION|CDU L FAIL".to_string()]);
        assert!(breaks_our_cdu(Target::Pmdg777, "FMS/NAV/ADIRU|CDU R FAIL"));
        assert!(!breaks_our_cdu(Target::Pmdg777, "FMS/NAV/ADIRU|CDU C FAIL"));
        assert!(!breaks_our_cdu(Target::Fenix, "CDU R"));
        // On the 737 the right CDU is fed by AC transfer bus 2.
        assert!(breaks_our_cdu(Target::Pmdg737, "ELECTRICAL|AC XFR BUS 2 FAIL"));
        assert!(!breaks_our_cdu(Target::Pmdg737, "ELECTRICAL|AC XFR BUS 1 FAIL"));
    }

    #[test]
    fn cut_pmdg_names_still_match_but_short_ones_must_be_exact() {
        let mut actual = HashMap::new();
        for id in ["PNEUMATIC|ENG1 BLEED AIR OVER TEMPERA", "ELECTRICAL|GEN 1"] {
            actual.insert(id.to_string(), Actual { id: id.into(), title: pmdg_title(id), failed: true });
        }
        assert!(find_actual(&actual, "PNEUMATIC|ENG1 BLEED AIR OVER TEMPERATURE").is_some());
        assert!(find_actual(&actual, "ELECTRICAL|GEN 1").is_some());
        assert!(find_actual(&actual, "ELECTRICAL|GEN 10").is_none());
        assert!(find_actual(&actual, "HYDRAULICS|ENG1 BLEED AIR OVER TEMPERATURE").is_none());
    }

    #[test]
    fn the_pilots_arming_condition_is_kept_on_every_write() {
        let v = json!({ "atas": [{ "groups": [{ "failures": [
            { "id": "A", "title": "Armed", "failed": false, "failureCondition": { "type": "altitude", "value": 10000 } },
            { "id": "B", "title": "Plain", "failed": false, "failureCondition": null }
        ] }] }] });
        let c = fenix_conditions(&v);
        assert_eq!(c.len(), 1);
        let a = Actual { id: "A".into(), title: "Armed".into(), failed: false };
        let body = fenix_body(&a, c.get("A"), true);
        assert_eq!((body["failureCondition"]["value"].as_i64(), body["failed"].as_bool()), (Some(10000), Some(true)));
        let b = Actual { id: "B".into(), title: "Plain".into(), failed: false };
        assert!(fenix_body(&b, c.get("B"), true)["failureCondition"].is_null());
    }

    /// Pasarela del Fenix de mentira: mismas rutas y mismo JSON que la real.
    /// Devuelve su URL base; `seen` guarda cada petición ("POST /ruta cuerpo").
    async fn fake_fenix(failed: std::sync::Arc<Mutex<HashMap<String, bool>>>, seen: std::sync::Arc<Mutex<Vec<String>>>) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let (failed, seen) = (failed.clone(), seen.clone());
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 4096];
                    let (head, body) = loop {
                        let n = sock.read(&mut chunk).await.unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        buf.extend_from_slice(&chunk[..n]);
                        let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") else { continue };
                        let head = String::from_utf8_lossy(&buf[..end]).to_string();
                        let len = head
                            .lines()
                            .find_map(|l| l.to_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0)))
                            .unwrap_or(0);
                        if buf.len() >= end + 4 + len {
                            break (head, String::from_utf8_lossy(&buf[end + 4..end + 4 + len]).to_string());
                        }
                    };
                    let line = head.lines().next().unwrap_or_default().to_string();
                    let route = line.rsplit_once(' ').map(|(r, _)| r.to_string()).unwrap_or_default();
                    seen.lock().unwrap().push(format!("{route} {body}").trim().to_string());
                    let answer = match route.as_str() {
                        "GET /fenix/failures/manual" => {
                            let list: Vec<Value> = failed
                                .lock()
                                .unwrap()
                                .iter()
                                .map(|(id, on)| json!({"id": id, "title": format!("Title of {id}"), "failureCondition": null, "failed": on}))
                                .collect();
                            json!({"atas": [{"id": 21, "title": "Air Conditioning", "shortTitle": "Air", "groups": [{"groupName": "Packs", "failures": list}]}]})
                        }
                        "POST /fenix/failures/saveManual" => {
                            let v: Value = serde_json::from_str(&body).unwrap();
                            let on = v["failed"].as_bool().unwrap();
                            failed.lock().unwrap().insert(v["id"].as_str().unwrap().to_string(), on);
                            v
                        }
                        _ => json!({"error": "not found"}),
                    }
                    .to_string();
                    let reply = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                        answer.len()
                    );
                    let _ = sock.write_all(reply.as_bytes()).await;
                });
            }
        });
        format!("http://{addr}/fenix")
    }

    /// De punta a punta por HTTP, con las rutas y el JSON del Fenix real.
    #[tokio::test]
    async fn the_fenix_gateway_is_driven_as_its_own_efb_does() {
        let pool = db().await;
        let (pack1, _) = ids("PACK_REG", "1");
        let failed = std::sync::Arc::new(Mutex::new(HashMap::from([(pack1.clone(), false), ("F_MANUAL".to_string(), true)])));
        let seen = std::sync::Arc::new(Mutex::new(Vec::new()));
        let fenix = FenixGateway::at(&fake_fenix(failed.clone(), seen.clone()).await);
        airframe(&pool, "ECTST", "a320").await;

        // Avión sano y nada puesto: ni una petición.
        reconcile(&pool, &fenix, Target::Fenix, "ECTST", true, true).await.unwrap();
        assert!(seen.lock().unwrap().is_empty());

        part(&pool, "ECTST", "PACK_REG", "1", "Failed").await;
        let o = reconcile(&pool, &fenix, Target::Fenix, "ECTST", true, true).await.unwrap();
        assert_eq!(o.set, vec![format!("Title of {pack1}")]);
        assert!(failed.lock().unwrap()[&pack1]);
        let calls = std::mem::take(&mut *seen.lock().unwrap());
        assert_eq!(calls.len(), 2, "{calls:?}");
        assert_eq!(calls[0], "GET /fenix/failures/manual");
        let (route, body) = calls[1].split_once(" {").map(|(r, b)| (r, format!("{{{b}"))).unwrap();
        assert_eq!(route, "POST /fenix/failures/saveManual");
        assert_eq!(
            serde_json::from_str::<Value>(&body).unwrap(),
            json!({"id": pack1, "title": format!("Title of {pack1}"), "failureCondition": null, "failed": true})
        );

        part(&pool, "ECTST", "PACK_REG", "1", "Ok").await;
        let o = reconcile(&pool, &fenix, Target::Fenix, "ECTST", true, true).await.unwrap();
        assert_eq!(o.cleared.len(), 1);
        assert!(!failed.lock().unwrap()[&pack1]);
        assert!(failed.lock().unwrap()["F_MANUAL"], "el fallo manual no se toca");

        // Pasarela caída (avión cargando): error, y nada se da por puesto.
        part(&pool, "ECTST", "PACK_REG", "1", "Failed").await;
        let down = FenixGateway::at("http://127.0.0.1:9/fenix");
        assert!(reconcile(&pool, &down, Target::Fenix, "ECTST", true, true).await.is_err());
        assert!(ledger(&pool, Target::Fenix).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn the_switch_is_on_until_the_user_turns_it_off() {
        let pool = db().await;
        assert!(enabled(&pool).await);
        set_enabled(&pool, false).await.unwrap();
        assert!(!enabled(&pool).await);
        set_enabled(&pool, true).await.unwrap();
        assert!(enabled(&pool).await);
    }
}

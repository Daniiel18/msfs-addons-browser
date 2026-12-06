//! Real flight log — persistence and domain layer.
//!
//! The watcher (`simconnect_watcher.rs`) calls `start_flight` on
//! detecting takeoff and `finish_flight` on detecting landing.
//! This layer abstracts the SQL and the nearest-airport lookup so
//! the watcher can concentrate on the state machine.
//!
//! The origin/destination pair is filled in by **proximity** against the
//! `airports` table (simple haversine, 3 nm window). If the point
//! is outside OurAirports (private heliports, disabled
//! runways), we store only lat/lon — the ICAO stays NULL.

use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;

/// Complete record as it lives in `flight_log`. `ended_at`
/// `None` indicates a flight in progress (or interrupted if the app closed
/// before a landing arrived).
#[derive(Debug, Clone, Default, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct FlightLogEntry {
    pub id: i64,
    pub started_at: String,
    pub ended_at: Option<String>,
    pub origin_lat: f64,
    pub origin_lon: f64,
    pub origin_icao: Option<String>,
    pub origin_name: Option<String>,
    pub destination_lat: Option<f64>,
    pub destination_lon: Option<f64>,
    pub destination_icao: Option<String>,
    pub destination_name: Option<String>,
    pub aircraft_title: Option<String>,
    pub aircraft_atc_type: Option<String>,
    /// (v3.5.0) `ATC MODEL` — internal addon reference (e.g.
    /// `TT:ATCCOM.AC_MODEL_A20N.0.text`). Allows grouping flights by
    /// aircraft type even if the livery changes.
    pub aircraft_model: Option<String>,
    /// (v3.5.0) `ATC AIRLINE` — visible airline (configured in the
    /// MSFS Hangar / livery).
    pub aircraft_airline: Option<String>,
    /// (v3.5.0) `ATC ID` — real aircraft registration ("EC-MXY"). In
    /// MSFS 2024 `ATC TAIL NUMBER` is deprecated — this is the
    /// canonical one.
    pub aircraft_registration: Option<String>,
    pub distance_nm: Option<f64>,
    pub flight_time_s: Option<i64>,
    pub max_altitude_ft: Option<i64>,
    /// Vertical speed (FPM) captured at the moment of touchdown.
    /// Negative = descent (the normal case); positive = climb (rare).
    /// A "good landing" is usually between -100 and -500 FPM;
    /// beyond -600 it is already hard, beyond -1000 abusive.
    pub landing_fpm: Option<i64>,
    /// Maximum ground speed during the flight (knots).
    pub max_ground_speed_kt: Option<i64>,
    /// Maximum true airspeed (knots) — useful to tell the aircraft's real
    /// performance apart from what the wind adds/removes.
    pub max_true_airspeed_kt: Option<i64>,
    /// Departure parking spot / gate — format "GATE A12", "RAMP 3"
    /// or `Position: lat,lon` when we don't detect a known parking spot.
    pub departure_gate: Option<String>,
    /// Arrival parking spot / gate.
    pub arrival_gate: Option<String>,
    /// Passengers carried — manual (GSX integration is left
    /// for a future release). Editable via `update_flight_log_entry`.
    pub passengers: Option<i64>,
    /// Payload (kg) — manual, editable.
    pub cargo_kg: Option<i64>,
    /// Fuel consumed (kg) — automatic when SimConnect
    /// is connected: difference between FUEL TOTAL QUANTITY WEIGHT at
    /// OUT (pushback) and at IN (engine shutdown). Manually
    /// editable.
    pub fuel_used_kg: Option<i64>,
    /// Total seconds with the sim paused during the flight. We
    /// use it to subtract from the raw `flight_time_s` and return REAL
    /// block time (not counting pauses).
    pub paused_seconds: i64,
    pub source: String,
    /// (v3.6.0 Phase H) VA-style flight number ("DL115", "IB2741").
    /// Source: VAS-ACARS `data.db` parser (field f10 of FlightInfo),
    /// or SimBrief OFP cross-match when starting a SimConnect flight.
    pub flight_number: Option<String>,
    /// (v3.6.0) ATC callsign ("DAL115"). Complements flight_number —
    /// flight_number uses the IATA code (2 letters), callsign uses ICAO (3 letters).
    pub callsign: Option<String>,
    /// (v3.6.0) Airline ICAO code (3 letters: "DAL", "IBE").
    /// Used to group by airline in the dashboard. More robust
    /// than `aircraft_airline` (free string with variants).
    pub airline_icao: Option<String>,
    /// (v3.6.0) Flight status. `completed` = visible in the UI. `partial`
    /// = imported but OOOI data is missing or a duplicate was discarded;
    /// it is preserved in the DB but the UI hides it by default.
    pub status: String,
    /// (v3.6.0 Epic E) Total score achieved.
    pub score_total: Option<i64>,
    /// (v3.6.0) Maximum possible score (the sum of `points_max` of
    /// all the rules evaluated for this flight).
    pub score_max: Option<i64>,
    /// (v3.6.0) Derived grade — 'A' (95-100%), 'B' (85-95%),
    /// 'C' (70-85%), 'D' (50-70%), 'F' (<50%).
    pub score_grade: Option<String>,
    /// (v4.0.0 P7.6b iter 3) Bounce flag — `true` if the aircraft
    /// bounced on landing (Stream B detected 2+ 0→1 edges of
    /// SIM_ON_GROUND with radio_alt < 50ft). The UI marks it as
    /// "Bouncing Detected" next to the FPM.
    pub bounced: bool,
    /// Highest brake temperature (°C) reached during the flight, read from
    /// the aircraft's L-vars through SimConnect (`sim_lvars`: FlyByWire
    /// A32NX, iFly 737 MAX). `None` for aircraft that do not publish it.
    /// `#[sqlx(default)]` keeps SELECTs without the column working.
    #[sqlx(default)]
    pub max_brake_temp_c: Option<f64>,
    /// Highest tyre wear (%) the add-on itself reports (iniBuilds A350
    /// `INI_TIREx_WEAR`, read through SimConnect by `sim_lvars`). `None` if
    /// the add-on does not publish it. The maintenance panel uses it as the
    /// real tyre wear when present.
    #[sqlx(default)]
    pub max_tire_wear_pct: Option<f64>,
    /// (v4.16.1 #5b) REAL departure/arrival METAR (real life) captured from the
    /// SimBrief OFP when the flight finishes, for historical lookup in the
    /// FlightBook. `#[sqlx(default)]` → SELECTs that don't include the column
    /// still map. `None` for VAS imports and flights without a linked OFP.
    #[sqlx(default)]
    pub metar_origin: Option<String>,
    #[sqlx(default)]
    pub metar_dest: Option<String>,
    /// (#32) Highest simulation rate when the flight was flown with time
    /// acceleration (e.g. 4.0 = 4x); `None` = real time.
    #[sqlx(default)]
    pub max_sim_rate: Option<f64>,
}

/// Result of the nearest-airport lookup. Includes
/// coordinates so `format_gate_fallback` can compute
/// bearing and distance from the airport center.
#[derive(Debug, Clone)]
pub struct NearestAirportFull {
    pub icao: String,
    pub name: String,
    pub latitude: f64,
    pub longitude: f64,
}

const NEAREST_THRESHOLD_NM: f64 = 3.0;

/// Creates a new row with `ended_at = NULL`. Returns the id
/// so the watcher stores it in its state — on landing an
/// UPDATE will be done on that row.
///
/// **v3.0.0** — `departure_gate` stays `NULL` until SimConnect's
/// `RequestFacilityData` returns the real parking name
/// (e.g. "A34", "B12", "Ramp 4"). Before, we saved a
/// fallback `Stand · 341° 855m from LGKO` which the user reported as
/// noisy and confusing. If the API fails, the field stays NULL and the UI
/// simply doesn't show the gate chip.
pub async fn start_flight(
    pool: &SqlitePool,
    lat: f64,
    lon: f64,
    aircraft_title: Option<&str>,
    aircraft_atc: Option<&str>,
) -> anyhow::Result<i64> {
    let nearest = nearest_airport_with_coords(pool, lat, lon).await?;
    // (v1.1.1) Defense against "ghost flights" when MSFS reports a
    // loading position during the splash/menu before the scenery
    // loads. If there is also no nearby airport (at those ocean points there is
    // none), we reject the creation.
    // The watcher's state machine ALREADY filters this upstream, but
    // this guard covers any path that reaches here (e.g. the
    // debug_seed_flight_log command or manual calls).
    if nearest.is_none() && is_limbo(lat, lon) {
        anyhow::bail!(
            "load position ({lat:.4}, {lon:.4}) with no nearby airport — MSFS probably still loading the scenery, flight not created"
        );
    }
    let started_at = chrono::Utc::now()
        .format("%Y-%m-%dT%H:%M:%SZ")
        .to_string();

    // (v4.0.0 — P7.5b) start_flight NO longer cross-matches with SimBrief.
    //
    // Motivation: on a shared SimBrief account ("they fly together"), the
    // matching requires `aircraft_reg` and `fuel_loaded_lb` to discriminate
    // — data that isn't there yet at OUT (the meta dispatch may not
    // have arrived, and `FUEL TOTAL QUANTITY WEIGHT` is captured at
    // OUT but the watcher doesn't go through start_flight directly).
    //
    // The definitive matching is done by `populate_simbrief_async` 2s after
    // the OUT with the complete info (aircraft_atc + aircraft_reg +
    // fuel_loaded). That allows real multi-factor scoring.
    //
    // start_flight creates the row with VA meta NULL — the UI shows "—" in
    // flight_number for ~2s until the populate runs. Acceptable
    // trade-off against incorrect matching.
    let result = sqlx::query(
        r#"
        INSERT INTO flight_log (
            started_at, origin_lat, origin_lon, origin_icao, origin_name,
            aircraft_title, aircraft_atc_type, departure_gate, source
        )
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, 'simconnect')
        "#,
    )
    .bind(&started_at)
    .bind(lat)
    .bind(lon)
    .bind(nearest.as_ref().map(|n| n.icao.as_str()))
    .bind(nearest.as_ref().map(|n| n.name.as_str()))
    .bind(aircraft_title)
    .bind(aircraft_atc)
    .execute(pool)
    .await?;

    Ok(result.last_insert_rowid())
}

/// (v3.6.0 Phase H) Derives the airline ICAO code (3 letters)
/// from the callsign. Conventions we recognize:
///
/// · `"DAL115"` → `"DAL"` — standard format (3 letters + number).
/// · `"DLH4U"` → `"DLH"` — alphanumeric number doesn't break the match.
/// · `"N123AB"` → `None` — personal registration, not an airline
///   callsign (doesn't start with 3 consecutive alphabet letters followed by a
///   digit or letter that is NOT the initial letter of a registration).
///
/// Heuristic: the first 3 chars must be letters A-Z, the 4th must
/// exist and be a digit OR letter (some codes have suffixes). If
/// the callsign starts with a digit or has < 4 chars, we return
/// None — it doesn't look like a commercial callsign.
pub fn derive_airline_icao(callsign: Option<&str>) -> Option<String> {
    let cs = callsign?.trim();
    if cs.len() < 4 {
        return None;
    }
    let bytes = cs.as_bytes();
    let first3_letters = bytes
        .iter()
        .take(3)
        .all(|c| c.is_ascii_alphabetic());
    let fourth_is_alnum = bytes
        .get(3)
        .is_some_and(|c| c.is_ascii_alphanumeric());
    if !first3_letters || !fourth_is_alnum {
        return None;
    }
    // Registrations like N123AB / D-ABCD also start with letters
    // but usually have a hyphen or few chars; `find_recent_for_origin`
    // comes from SimBrief and the filename `callsign` is always an airline's,
    // so we accept.
    Some(cs[..3].to_ascii_uppercase())
}

/// (v3.0.0 — deprecated) Formatting of the fallback gate in the style
/// `Stand · 320° 280m from EBBR`. It is no longer used because the user
/// reported the string as confusing; now we leave gates NULL until
/// we have the real name from the SimConnect Facility Data API. The
/// function is kept for compat with legacy code but no active call site
/// invokes it.
#[allow(dead_code)]
fn format_gate_fallback(lat: f64, lon: f64, nearest: Option<&NearestAirportFull>) -> String {
    match nearest {
        Some(n) => {
            let dist_nm = haversine_nm(n.latitude, n.longitude, lat, lon);
            let bearing = bearing_deg(n.latitude, n.longitude, lat, lon);
            let dist_m = (dist_nm * 1852.0).round() as i64;
            format!(
                "Stand · {:03.0}° {}m de {}",
                bearing, dist_m, n.icao
            )
        }
        None => format!("Position: {:.4}, {:.4}", lat, lon),
    }
}

/// Extra metrics captured when closing the flight. We pass them in a
/// struct to avoid argument explosion in the signature.
#[derive(Debug, Clone, Default)]
pub struct FlightFinishMetrics {
    pub max_altitude_ft: Option<i64>,
    /// FPM at touchdown — negative = descent (the normal case).
    pub landing_fpm: Option<i64>,
    /// Maximum ground speed during the flight.
    pub max_ground_speed_kt: Option<i64>,
    /// Maximum true airspeed during the flight.
    pub max_true_airspeed_kt: Option<i64>,
    /// Fuel consumed (kg) — difference between initial fuel
    /// (captured at OUT) and final fuel (at IN). If SimConnect wasn't
    /// connected at OUT, it stays `None`.
    pub fuel_used_kg: Option<i64>,
    /// Total seconds with the sim paused during the flight.
    /// `finish_flight` subtracts this from the raw duration → real block time.
    pub paused_seconds: i64,
    /// (v3.1.0) Arrival_gate fallback — used if SimConnect
    /// Facility Data didn't return a real gate during the taxi-in.
    /// Typically the SharedState's `current_gate` at the moment of
    /// IN (which comes from the last "preflight"/"arrival" request or was
    /// resolved by proximity). If the watcher's query already had
    /// something in the column, COALESCE keeps it.
    pub fallback_arrival_gate: Option<String>,
}

/// (#32) Notes the time acceleration of flight `id`: keeps the highest
/// rate seen. Written as it happens, so a flight resumed after a restart
/// keeps the mark.
pub async fn note_sim_rate(pool: &SqlitePool, id: i64, rate: f64) -> anyhow::Result<()> {
    sqlx::query(
        "UPDATE flight_log SET max_sim_rate = MAX(COALESCE(max_sim_rate, 0), ?1) WHERE id = ?2",
    )
    .bind(rate)
    .bind(id)
    .execute(pool)
    .await?;
    Ok(())
}

/// Closes an open flight: fills in destination, distance, duration,
/// max altitude and the new metrics (landing FPM + max speeds).
pub async fn finish_flight(
    pool: &SqlitePool,
    id: i64,
    lat: f64,
    lon: f64,
    metrics: FlightFinishMetrics,
) -> anyhow::Result<()> {
    let nearest = nearest_airport_with_coords(pool, lat, lon).await?;

    // We load the origin to compute distance and duration.
    let origin: Option<(String, f64, f64)> = sqlx::query_as(
        "SELECT started_at, origin_lat, origin_lon FROM flight_log WHERE id = ?1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await?;

    let Some((started_at, origin_lat, origin_lon)) = origin else {
        anyhow::bail!("flight_log id={} no existe", id);
    };

    let distance_nm = haversine_nm(origin_lat, origin_lon, lat, lon);
    let now = chrono::Utc::now();
    let ended_at = now.format("%Y-%m-%dT%H:%M:%SZ").to_string();

    // Duration = now - started_at MINUS the paused time. That
    // reflects REAL block-time (without the pauses the user took
    // to prepare charts, eat, etc). If the parse fails, NULL.
    let raw_seconds = chrono::DateTime::parse_from_rfc3339(&started_at)
        .ok()
        .map(|dt| now.signed_duration_since(dt.with_timezone(&chrono::Utc)).num_seconds());
    let flight_time_s = raw_seconds.map(|s| (s - metrics.paused_seconds).max(0));

    // (v3.1.0) destination_icao: if `nearest` failed (no airport within 3 nm)
    // but we had a SimBrief OFP matching the origin, we try
    // to use its destinationIcao as a fallback. Better a destination "from the plan"
    // than a noisy NULL destination in the UI.
    let dest_icao_resolved: Option<String> = match nearest.as_ref() {
        Some(n) => Some(n.icao.clone()),
        None => {
            // Look up the OFP by the flight's origin_icao for the fallback.
            let origin_icao_opt: Option<String> = sqlx::query_scalar(
                "SELECT origin_icao FROM flight_log WHERE id = ?1"
            )
            .bind(id)
            .fetch_optional(pool)
            .await
            .ok()
            .flatten();
            if let Some(orig) = origin_icao_opt {
                // (19/10) First the OFP LINKED to this flight; if there is none,
                // the most recent with the same origin (as before).
                sqlx::query_scalar::<_, String>(
                    r#"
                    SELECT destination_icao FROM simbrief_flights
                    WHERE ofp_id = (SELECT simbrief_ofp_id FROM flight_log WHERE id = ?2)
                       OR origin_icao = ?1
                    ORDER BY (ofp_id = (SELECT simbrief_ofp_id FROM flight_log WHERE id = ?2)) DESC,
                             CAST(generated_at AS INTEGER) DESC
                    LIMIT 1
                    "#
                )
                .bind(&orig)
                .bind(id)
                .fetch_optional(pool)
                .await
                .ok()
                .flatten()
            } else {
                None
            }
        }
    };
    let dest_name_resolved: Option<String> = nearest.as_ref().map(|n| n.name.clone());

    // (v3.1.0) arrival_gate: COALESCE with the `fallback_arrival_gate`
    // passed by the watcher (typically current_gate of the SharedState
    // at the moment of IN). This covers the case where SimConnect
    // Facility Data fails at the destination airport (custom scenery
    // without TAXI_PARKING defined).
    // (v2.2.0) fuel_used_kg: PRIORITIZE the existing value (from
    // SimBrief via pre-populate at OUT). Only use the SimConnect
    // calculation if the row has no fuel yet.
    sqlx::query(
        r#"
        UPDATE flight_log
        SET ended_at             = ?1,
            destination_lat      = ?2,
            destination_lon      = ?3,
            destination_icao     = COALESCE(destination_icao, ?4),
            destination_name     = COALESCE(destination_name, ?5),
            distance_nm          = ?6,
            flight_time_s        = ?7,
            max_altitude_ft      = COALESCE(?8, max_altitude_ft),
            landing_fpm          = COALESCE(?9, landing_fpm),
            max_ground_speed_kt  = ?10,
            max_true_airspeed_kt = ?11,
            arrival_gate         = COALESCE(arrival_gate, ?12),
            fuel_used_kg         = COALESCE(fuel_used_kg, ?13),
            paused_seconds       = ?14
        WHERE id = ?15
        "#,
    )
    .bind(&ended_at)
    .bind(lat)
    .bind(lon)
    .bind(dest_icao_resolved.as_deref())
    .bind(dest_name_resolved.as_deref())
    .bind(distance_nm)
    .bind(flight_time_s)
    .bind(metrics.max_altitude_ft)
    .bind(metrics.landing_fpm)
    .bind(metrics.max_ground_speed_kt)
    .bind(metrics.max_true_airspeed_kt)
    .bind(metrics.fallback_arrival_gate.as_deref())
    .bind(metrics.fuel_used_kg)
    .bind(metrics.paused_seconds)
    .bind(id)
    .execute(pool)
    .await?;

    Ok(())
}

/// Persists the `fuel_initial_kg` just captured at OUT (transition
/// OnGround → BlockOut). The watcher remembers this value in its local
/// state; we also persist it to the DB in a virtual column via
/// the `fuel_used_kg` field with a TEMPORARY negative sign — no, better
/// we use a struct in the watcher's memory only so as not to pollute
/// the schema. This function stays as a helper for the future if
/// we want to persist the initial separately from the used.
///
/// For now the watcher does the delta in memory and on closing the
/// flight passes `fuel_used_kg` already computed inside
/// `FlightFinishMetrics`.

/// Updates editable fields of an already closed flight — used by
/// the "Edit" button of the detail panel. All the arguments are
/// `Option<>`: `None` means "don't touch this field". Lets the
/// user correct what the watcher detected wrongly (gates, passengers,
/// cargo, block time if the sim didn't detect a pause correctly).
#[derive(Debug, Clone, Default)]
pub struct UpdateEntryInput {
    pub flight_time_s: Option<i64>,
    pub passengers: Option<i64>,
    pub cargo_kg: Option<i64>,
    pub fuel_used_kg: Option<i64>,
    pub departure_gate: Option<String>,
    pub arrival_gate: Option<String>,
    /// Aircraft registration (e.g. "N404DX", "D-AIZA"). The user
    /// edits it when the watcher didn't capture it (flights imported from
    /// VAS-ACARS where the livery didn't contain a real tail, or old
    /// pre-v3.5.0 flights without SimConnect capture of `ATC ID`).
    pub aircraft_registration: Option<String>,
    /// (v4.0.0 — P6.2) Editable origin and destination. Useful when the
    /// watcher detected a wrong ICAO (spawn at an airport near
    /// the real one, imported VAS flights with badly parsed ICAOs, etc.).
    /// The frontend sends 3-4 letter strings; the backend does NOT validate
    /// against the airports table — we trust the user, an interactive
    /// validation with suggestions would be a future effort
    /// (autocomplete). They are uppercased before persisting.
    pub origin_icao: Option<String>,
    pub destination_icao: Option<String>,
    /// (19/10) Flight no. / callsign corrected by hand ("" = clear). On
    /// changing the callsign the airline (`airline_icao`) is re-derived, which
    /// is what groups the FlightBook's airline chips.
    pub flight_number: Option<String>,
    pub callsign: Option<String>,
}

pub async fn update_entry(
    pool: &SqlitePool,
    id: i64,
    input: &UpdateEntryInput,
) -> anyhow::Result<()> {
    // We build the UPDATE dynamically so as not to overwrite with
    // NULL the fields the caller doesn't want to touch. SQLite has no
    // concise "DEFAULT existing_value" syntax for all
    // fields, so we assemble the SET by hand.
    let mut sets: Vec<&str> = Vec::new();
    if input.flight_time_s.is_some() {
        sets.push("flight_time_s = ?");
    }
    if input.passengers.is_some() {
        sets.push("passengers = ?");
    }
    if input.cargo_kg.is_some() {
        sets.push("cargo_kg = ?");
    }
    if input.fuel_used_kg.is_some() {
        sets.push("fuel_used_kg = ?");
    }
    if input.departure_gate.is_some() {
        sets.push("departure_gate = ?");
    }
    if input.arrival_gate.is_some() {
        sets.push("arrival_gate = ?");
    }
    if input.aircraft_registration.is_some() {
        sets.push("aircraft_registration = ?");
    }
    if input.origin_icao.is_some() {
        sets.push("origin_icao = ?");
    }
    if input.destination_icao.is_some() {
        sets.push("destination_icao = ?");
    }
    // (19/10) Empty string → NULL; otherwise, trimmed and uppercased.
    let clean = |v: &String| -> Option<String> {
        let t = v.trim().to_uppercase();
        if t.is_empty() {
            None
        } else {
            Some(t)
        }
    };
    let flight_number = input.flight_number.as_ref().map(clean);
    let callsign = input.callsign.as_ref().map(clean);
    let airline_from_callsign: Option<String> = callsign
        .as_ref()
        .and_then(|c| derive_airline_icao(c.as_deref()));
    if flight_number.is_some() {
        sets.push("flight_number = ?");
    }
    if callsign.is_some() {
        sets.push("callsign = ?");
    }
    if callsign.is_some() {
        sets.push("airline_icao = ?");
    }
    if sets.is_empty() {
        return Ok(());
    }
    let sql = format!(
        "UPDATE flight_log SET {} WHERE id = ?",
        sets.join(", ")
    );
    let mut q = sqlx::query(&sql);
    if let Some(v) = input.flight_time_s {
        q = q.bind(v);
    }
    if let Some(v) = input.passengers {
        q = q.bind(v);
    }
    if let Some(v) = input.cargo_kg {
        q = q.bind(v);
    }
    if let Some(v) = input.fuel_used_kg {
        q = q.bind(v);
    }
    if let Some(v) = input.departure_gate.as_ref() {
        q = q.bind(v);
    }
    if let Some(v) = input.arrival_gate.as_ref() {
        q = q.bind(v);
    }
    if let Some(v) = input.aircraft_registration.as_ref() {
        q = q.bind(v);
    }
    if let Some(v) = input.origin_icao.as_ref() {
        // Uppercase for consistency with the schema's convention
        // (ICAOs are always uppercase in civil aviation).
        q = q.bind(v.to_uppercase());
    }
    if let Some(v) = input.destination_icao.as_ref() {
        q = q.bind(v.to_uppercase());
    }
    if let Some(v) = flight_number {
        q = q.bind(v);
    }
    let update_airline = callsign.is_some();
    if let Some(v) = callsign {
        q = q.bind(v);
    }
    if update_airline {
        q = q.bind(airline_from_callsign);
    }
    q = q.bind(id);
    q.execute(pool).await?;
    Ok(())
}

/// Deletes all flights of a specific source (e.g. `"vas-acars"`,
/// `"msfs-logbook"`). Used by the UI's "Delete all" button after
/// erroneous imports during trial and error. It does NOT touch SimConnect
/// captures (source='simconnect') unless explicitly passed.
///
/// Returns `(deleted_flights, deleted_tracks)` — the tracks are
/// deleted by CASCADE in migration 015 (FK with ON DELETE CASCADE),
/// but we count before the DELETE for user feedback.
pub async fn delete_by_source(
    pool: &SqlitePool,
    source: &str,
) -> anyhow::Result<(u64, u64)> {
    let track_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM flight_log_track
         WHERE flight_id IN (SELECT id FROM flight_log WHERE source = ?1)",
    )
    .bind(source)
    .fetch_one(pool)
    .await
    .unwrap_or(0);

    let ids: Vec<i64> = sqlx::query_scalar("SELECT id FROM flight_log WHERE source = ?1")
        .bind(source)
        .fetch_all(pool)
        .await?;
    note_deleted(pool, &ids).await;
    let result = sqlx::query("DELETE FROM flight_log WHERE source = ?1")
        .bind(source)
        .execute(pool)
        .await?;
    // (v6.2.18 · 24/10) Everything of those flights also goes (Finances and
    // Tech Log).
    cascade_after_delete(pool).await;
    Ok((result.rows_affected(), track_count as u64))
}

/// Persists landing_fpm at the exact moment of touchdown
/// (v0.1.22). Before, the FPM was only saved at `finish_flight()`
/// (i.e. when closing the row); now the close can be delayed
/// several minutes waiting for the OOOI engine shutdown, and we don't want to
/// lose the value if the app crashes during the taxi-in.
///
/// Called ONCE per flight, on the Airborne→Landed transition.
/// Calling it multiple times (touch-and-go) would overwrite with the most recent
/// FPM — the watcher avoids that case by keeping only
/// the first FPM in memory.
pub async fn touch_landing(
    pool: &SqlitePool,
    id: i64,
    landing_fpm: i64,
) -> anyhow::Result<()> {
    sqlx::query("UPDATE flight_log SET landing_fpm = ?1 WHERE id = ?2")
        .bind(landing_fpm)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

/// (v3.5.0) Persists the SimConnect STRING256 simvars as soon as
/// the first response to `DEFINE_ID_AIRCRAFT_META` arrives. Called
/// ONCE per flight, on receiving the first
/// `RECV_ID_SIMOBJECT_DATA` of the meta request. We use COALESCE so as
/// not to overwrite values that were already manually edited by the
/// user via `update_entry`.
///
/// Empty fields (`""`) are mapped to NULL so the UI shows "—"
/// instead of a visible empty string. Some addons (Aerosoft CRJ,
/// Asobo defaults) leave `ATC ID` empty if the user didn't set a
/// registration — we prefer NULL to an empty string.
pub async fn update_aircraft_meta(
    pool: &SqlitePool,
    id: i64,
    title: Option<&str>,
    atc_type: Option<&str>,
    model: Option<&str>,
    airline: Option<&str>,
    registration: Option<&str>,
) -> anyhow::Result<()> {
    fn nz(s: Option<&str>) -> Option<&str> {
        s.filter(|v| !v.trim().is_empty())
    }
    sqlx::query(
        r#"
        UPDATE flight_log
        SET aircraft_title         = COALESCE(aircraft_title, ?1),
            aircraft_atc_type      = COALESCE(aircraft_atc_type, ?2),
            aircraft_model         = COALESCE(aircraft_model, ?3),
            aircraft_airline       = COALESCE(aircraft_airline, ?4),
            aircraft_registration  = COALESCE(aircraft_registration, ?5)
        WHERE id = ?6
        "#,
    )
    .bind(nz(title))
    .bind(nz(atc_type))
    .bind(nz(model))
    .bind(nz(airline))
    .bind(nz(registration))
    .bind(id)
    .execute(pool)
    .await?;
    Ok(())
}

/// Updates max_altitude_ft without touching the rest of the flight. The
/// watcher calls it on every tick while the aircraft is in
/// flight, to have a reasonable value even if the app closes before
/// landing.
pub async fn touch_max_altitude(
    pool: &SqlitePool,
    id: i64,
    altitude_ft: i64,
) -> anyhow::Result<()> {
    sqlx::query(
        r#"
        UPDATE flight_log
        SET max_altitude_ft = MAX(COALESCE(max_altitude_ft, 0), ?1)
        WHERE id = ?2
        "#,
    )
    .bind(altitude_ft)
    .bind(id)
    .execute(pool)
    .await?;
    Ok(())
}

/// Raises `max_brake_temp_c` to a new maximum without touching the rest of
/// the flight. Called by the watcher whenever the L-var reading
/// (`sim_lvars`) reports a higher valid brake temperature for the open flight.
pub async fn touch_max_brake_temp(
    pool: &SqlitePool,
    id: i64,
    brake_temp_c: f64,
) -> anyhow::Result<()> {
    sqlx::query(
        r#"
        UPDATE flight_log
        SET max_brake_temp_c = MAX(COALESCE(max_brake_temp_c, 0), ?1)
        WHERE id = ?2
        "#,
    )
    .bind(brake_temp_c)
    .bind(id)
    .execute(pool)
    .await?;
    Ok(())
}

/// Raises `max_tire_wear_pct` to a new maximum for the flight. Called by the
/// watcher when the L-var reading (`sim_lvars`) reports a higher real tyre wear
/// (iniBuilds A350). Mirror of `touch_max_brake_temp`.
pub async fn touch_max_tire_wear(
    pool: &SqlitePool,
    id: i64,
    tire_wear_pct: f64,
) -> anyhow::Result<()> {
    sqlx::query(
        r#"
        UPDATE flight_log
        SET max_tire_wear_pct = MAX(COALESCE(max_tire_wear_pct, 0), ?1)
        WHERE id = ?2
        "#,
    )
    .bind(tire_wear_pct)
    .bind(id)
    .execute(pool)
    .await?;
    Ok(())
}

/// **ACARS-like persistent tracking**: every tick the watcher writes
/// the current position + altitude + groundspeed in the open
/// flight's row. It serves two purposes:
///
///   1. If the app closes mid-flight and reopens, we can
///      restore the watcher's state without having lost anything.
///   2. If the aircraft crashes / the sim crashes, the last point
///      is saved and the UI shows "interrupted at lat,lon".
///
/// It is very cheap: one UPDATE by id, executed at most once per
/// second (the SimConnect poll frequency).
pub async fn touch_live_position(
    pool: &SqlitePool,
    id: i64,
    lat: f64,
    lon: f64,
    alt_ft: i64,
    gs_kt: i64,
) -> anyhow::Result<()> {
    let now = chrono::Utc::now()
        .format("%Y-%m-%dT%H:%M:%SZ")
        .to_string();
    sqlx::query(
        r#"
        UPDATE flight_log
        SET last_position_lat    = ?1,
            last_position_lon    = ?2,
            last_position_alt_ft = ?3,
            last_position_gs_kt  = ?4,
            last_position_at     = ?5
        WHERE id = ?6
        "#,
    )
    .bind(lat)
    .bind(lon)
    .bind(alt_ft)
    .bind(gs_kt)
    .bind(&now)
    .bind(id)
    .execute(pool)
    .await?;
    Ok(())
}

/// Open flight (without `ended_at`) — used to restore the watcher's
/// state on reopening the app after a forced/intentional close.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct OpenFlight {
    pub id: i64,
    pub started_at: String,
    pub origin_lat: f64,
    pub origin_lon: f64,
    pub origin_icao: Option<String>,
    pub max_altitude_ft: Option<i64>,
    /// (v2.0.3) Last known position — used by the watcher to
    /// decide whether to "continue" the flight (same place, same session) or
    /// "abandon" (player very far = new session).
    pub last_position_lat: Option<f64>,
    pub last_position_lon: Option<f64>,
    /// ISO timestamp of the last position. If > 24h it is considered a
    /// ghost; `close_stale_open_flights` will close it at the
    /// next startup.
    pub last_position_at: Option<String>,
}

/// Returns the most recent open flight, if one exists. The watcher
/// invokes it at startup — if there is one with `last_position_at` < 1h,
/// it assumes the user is still flying and restores the state.
pub async fn latest_open_flight(pool: &SqlitePool) -> anyhow::Result<Option<OpenFlight>> {
    let row = sqlx::query_as::<_, OpenFlight>(
        r#"
        SELECT id, started_at, origin_lat, origin_lon, origin_icao,
               max_altitude_ft, last_position_lat, last_position_lon,
               last_position_at
        FROM flight_log
        WHERE ended_at IS NULL
        ORDER BY started_at DESC
        LIMIT 1
        "#,
    )
    .fetch_optional(pool)
    .await?;
    Ok(row)
}


/// Closes all the open flights that have gone more than N seconds
/// without an update of `last_position_at`. That avoids accumulating "ghost
/// flights" when the app crashed / the sim crashed / the user
/// forgot to close the flight plan. We mark them with `ended_at =
/// last_position_at` and the landing data stays empty to
/// indicate it was an artificial close.
pub async fn close_stale_open_flights(
    pool: &SqlitePool,
    max_idle_seconds: i64,
) -> anyhow::Result<u64> {
    // (v4.23.0) Abandoned flights are closed as 'partial' (NOT
    // 'completed') with partial_ack=0 — on opening the app, the incomplete
    // flights modal asks whether to keep or delete.
    let r = sqlx::query(
        r#"
        UPDATE flight_log
        SET ended_at = COALESCE(last_position_at, started_at),
            status = 'partial',
            partial_ack = 0
        WHERE ended_at IS NULL
          AND (
            last_position_at IS NULL
            OR (strftime('%s', 'now') - strftime('%s', last_position_at)) > ?1
          )
        "#,
    )
    .bind(max_idle_seconds)
    .execute(pool)
    .await?;
    Ok(r.rows_affected())
}

/// (v6.2.1) Closes as **completed** the flights that were left OPEN but
/// ALREADY LANDED (have `landing_fpm`). The normal close fires on SHUTTING DOWN
/// ENGINES; if the pilot leaves the flight after touching down without shutting down engines at
/// the gate, the flight stayed open and INVISIBLE in the FlightBook (even though the FPM
/// was captured). Here we finalize it with the last position as destination, so
/// it appears with its landing. Runs when the watcher starts, BEFORE
/// restoring the state (so a flight that actually already ended isn't "resumed").
/// It only touches flights with `landing_fpm` — a flight truly in the air (without
/// touchdown) is not closed here.
pub async fn finalize_landed_open_flights(pool: &SqlitePool) -> anyhow::Result<u64> {
    let r = sqlx::query(
        r#"
        UPDATE flight_log
        SET ended_at = COALESCE(last_position_at, datetime('now')),
            status = 'completed',
            destination_lat = COALESCE(destination_lat, last_position_lat),
            destination_lon = COALESCE(destination_lon, last_position_lon),
            flight_time_s = COALESCE(
                flight_time_s,
                MAX(0, CAST(
                    strftime('%s', COALESCE(last_position_at, datetime('now')))
                    - strftime('%s', started_at)
                    - COALESCE(paused_seconds, 0) AS INTEGER
                ))
            )
        WHERE ended_at IS NULL
          AND landing_fpm IS NOT NULL
        "#,
    )
    .execute(pool)
    .await?;
    Ok(r.rows_affected())
}

/// (v4.23.0) Closes a restored flight that turned out to be an ORPHAN (the PC
/// turned off / the sim died mid-flight and on reconnecting the aircraft
/// appeared far from the last point). It is marked 'partial' + partial_ack=0
/// so the incomplete flights modal asks keep/delete.
/// It does NOT touch finish_flight or the FPM capture — it is an artificial close.
pub async fn close_flight_as_partial(pool: &SqlitePool, id: i64) -> anyhow::Result<()> {
    sqlx::query(
        r#"
        UPDATE flight_log
        SET ended_at        = COALESCE(last_position_at, datetime('now')),
            status          = 'partial',
            partial_ack     = 0,
            destination_lat = COALESCE(destination_lat, last_position_lat),
            destination_lon = COALESCE(destination_lon, last_position_lon),
            flight_time_s   = COALESCE(flight_time_s,
                MAX(0, CAST(
                    strftime('%s', COALESCE(last_position_at, datetime('now')))
                    - strftime('%s', started_at)
                    - COALESCE(paused_seconds, 0) AS INTEGER
                ))
            )
        WHERE id = ?1
          AND ended_at IS NULL
        "#,
    )
    .bind(id)
    .execute(pool)
    .await?;
    Ok(())
}

/// (v4.23.0) 'partial' flights not yet reviewed by the user — the
/// frontend shows the "incomplete flight" modal for each one.
/// Sim flights only (partials from VAS imports don't apply).
pub async fn list_unacked_partial(pool: &SqlitePool) -> anyhow::Result<Vec<FlightLogEntry>> {
    let rows = sqlx::query_as::<_, FlightLogEntry>(
        r#"
        SELECT id, started_at, ended_at,
               origin_lat, origin_lon, origin_icao, origin_name,
               destination_lat, destination_lon, destination_icao, destination_name,
               aircraft_title, aircraft_atc_type,
               aircraft_model, aircraft_airline, aircraft_registration,
               distance_nm, flight_time_s,
               max_altitude_ft,
               landing_fpm, max_ground_speed_kt, max_true_airspeed_kt,
               departure_gate, arrival_gate,
               passengers, cargo_kg, fuel_used_kg, paused_seconds,
               source,
               flight_number, callsign, airline_icao, status,
               score_total, score_max, score_grade,
               COALESCE(bounced, 0) AS bounced,
               max_brake_temp_c, max_tire_wear_pct,
               metar_origin, metar_dest, max_sim_rate
        FROM flight_log
        WHERE (status = 'partial'
               AND partial_ack = 0
               AND source = 'simconnect')
           OR (ended_at IS NULL
               AND id = (SELECT CAST(value AS INTEGER) FROM settings
                         WHERE key = ?1 AND value <> ''))
        ORDER BY started_at DESC
        "#,
    )
    .bind(INTERRUPTED_KEY)
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

/// Settings key holding the id of the open flight whose simulator process
/// ended mid-flight (#11). Empty when there is none.
const INTERRUPTED_KEY: &str = "flight_interrupted_id";

/// The sim process ended while flight `id` was open. The flight stays open
/// (reopening the sim at the same place resumes it), but it is listed with
/// the incomplete flights right away so the pilot can keep or delete it.
pub async fn mark_interrupted(pool: &SqlitePool, id: i64) -> anyhow::Result<()> {
    crate::settings_kv::set(pool, INTERRUPTED_KEY, &id.to_string()).await
}

/// The flight marked by [`mark_interrupted`], if any.
pub async fn interrupted_flight(pool: &SqlitePool) -> Option<i64> {
    crate::settings_kv::get(pool, INTERRUPTED_KEY)
        .await
        .and_then(|v| v.trim().parse().ok())
}

/// Forgets the interrupted flight (resumed, kept, deleted or closed).
pub async fn clear_interrupted(pool: &SqlitePool) -> anyhow::Result<()> {
    crate::settings_kv::set(pool, INTERRUPTED_KEY, "").await
}

/// (v4.23.0) "Keep" an incomplete flight: it becomes 'completed' (appears
/// in the FlightBook with its partial track) and is marked as reviewed.
pub async fn keep_partial_flight(pool: &SqlitePool, id: i64) -> anyhow::Result<()> {
    sqlx::query(
        "UPDATE flight_log SET status = 'completed', partial_ack = 1 WHERE id = ?1",
    )
    .bind(id)
    .execute(pool)
    .await?;
    Ok(())
}

/// Individual point of a flight's polyline (v0.1.23). One row
/// per sampling (~every 10s) in the `flight_log_track` table. The
/// frontend requests them for a specific `flight_id` and paints them as
/// a LineString on the FlightBook map.
#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct FlightTrackPoint {
    pub lat: f64,
    pub lon: f64,
    pub alt_ft: Option<i64>,
    pub gs_kt: Option<i64>,
    pub ts: String,
}

/// (v3.7.0 — Phase O) Extended payload for `insert_track_point_full`.
/// Covers all the VAS-aligned simvars the rubric needs.
///
/// The optional fields are those ACARS doesn't export and therefore
/// stay NULL for VAS imports — the rubric detects the column being all
/// NULL for a phase and returns "skipped" without penalizing.
#[derive(Debug, Clone, Default)]
pub struct TrackPointInsert {
    pub lat: f64,
    pub lon: f64,
    pub alt_ft: Option<i64>,
    pub gs_kt: Option<i64>,
    pub ias_kt: Option<i64>,
    pub vs_fpm: Option<i64>,
    pub pitch_deg: Option<f64>,
    pub bank_deg: Option<f64>,
    pub g_force: Option<f64>,
    pub flaps_pct: Option<i64>,
    pub gear_down: Option<bool>,
    pub spoilers_pct: Option<i64>,
    pub light_nav: Option<bool>,
    pub light_beacon: Option<bool>,
    pub light_taxi: Option<bool>,
    pub light_landing: Option<bool>,
    pub light_strobe: Option<bool>,
    pub parking_brake: Option<bool>,
    pub transponder_code: Option<i64>,
    // (v4.0.0 — P4) Engine metrics per slot 1..4.
    pub eng_n1: [Option<f64>; 4],
    pub eng_n2: [Option<f64>; 4],
    pub eng_egt: [Option<f64>; 4],
    pub eng_ff_pph: [Option<f64>; 4],
    pub eng_oil_temp: [Option<f64>; 4],
    pub eng_oil_press: [Option<f64>; 4],
    /// (v4.0.0 P7.8c) Scoring phase assigned to THIS sample (rubric
    /// names: pre_departure, initial_climb, final_approach, etc.).
    /// The evaluator filters by this column instead of doing a fragile
    /// temporal JOIN against flight_log_phase. None for legacy routes.
    pub scoring_phase: Option<String>,
    /// (v4.0.0 P7.9) AMBIENT weather captured in this sample.
    pub wind_dir_deg: Option<i64>,
    pub wind_speed_kt: Option<i64>,
    pub oat_c: Option<f64>,
    pub baro_hpa: Option<i64>,
    pub visibility_m: Option<i64>,
    pub precip_state: Option<i64>,
    /// (v3.19.0 P7.9c) REAL cloud cover (Open-Meteo) %, 0..100.
    /// Total + low/mid/high layers. None if no data was obtained.
    pub cloud_cover_pct: Option<i64>,
    pub cloud_low_pct: Option<i64>,
    pub cloud_mid_pct: Option<i64>,
    pub cloud_high_pct: Option<i64>,
    /// (v3.21.0) The sim's STALL WARNING (bool) — the "no stall" rule.
    pub stall_warning: Option<bool>,
    /// (v3.26.0 P7.10) Damage/overstress warnings of the aircraft (bool):
    /// overspeed (Vmo/Mmo) and oil pressure out of range.
    pub overspeed_warning: Option<bool>,
    pub oil_press_warning: Option<bool>,
}

/// Insert with ALL the extended fields. Used by the SimConnect
/// watcher (which has all the VAS-aligned simvars) and by
/// future importers that expose more data. It is not idempotent —
/// each sampling is a new row, the PK is AUTOINCREMENT.
pub async fn insert_track_point_full(
    pool: &SqlitePool,
    flight_id: i64,
    pt: TrackPointInsert,
) -> anyhow::Result<()> {
    let now = chrono::Utc::now()
        .format("%Y-%m-%dT%H:%M:%SZ")
        .to_string();
    insert_track_point_full_at(pool, flight_id, &now, pt).await
}

/// (v3.30.0 #2) Same as `insert_track_point_full` but with an explicit
/// `ts`. Used by the watcher's pre-departure buffer flush: the
/// cold-and-dark samples are captured BEFORE the flight's row exists
/// and are flushed when it is created (OUT), keeping their ORIGINAL timestamp
/// — not the flush's — to preserve chronological order and
/// let the "ample pre-departure time" rule measure the real duration.
pub async fn insert_track_point_full_at(
    pool: &SqlitePool,
    flight_id: i64,
    ts: &str,
    pt: TrackPointInsert,
) -> anyhow::Result<()> {
    let b = |o: Option<bool>| o.map(|v| if v { 1_i64 } else { 0_i64 });
    sqlx::query(
        r#"
        INSERT OR IGNORE INTO flight_log_track (
            flight_id, lat, lon, alt_ft, gs_kt, ts,
            ias_kt, vs_fpm, pitch_deg, bank_deg, g_force,
            flaps_pct, gear_down, spoilers_pct,
            light_nav, light_beacon, light_taxi, light_landing, light_strobe,
            parking_brake, transponder_code,
            eng_n1_1, eng_n1_2, eng_n1_3, eng_n1_4,
            eng_n2_1, eng_n2_2, eng_n2_3, eng_n2_4,
            eng_egt_1, eng_egt_2, eng_egt_3, eng_egt_4,
            eng_ff_pph_1, eng_ff_pph_2, eng_ff_pph_3, eng_ff_pph_4,
            eng_oil_temp_1, eng_oil_temp_2, eng_oil_temp_3, eng_oil_temp_4,
            eng_oil_press_1, eng_oil_press_2, eng_oil_press_3, eng_oil_press_4,
            scoring_phase,
            wind_dir_deg, wind_speed_kt, oat_c, baro_hpa, visibility_m, precip_state,
            cloud_cover_pct, cloud_low_pct, cloud_mid_pct, cloud_high_pct,
            stall_warning,
            overspeed_warning, oil_press_warning
        )
        VALUES (
            ?1, ?2, ?3, ?4, ?5, ?6,
            ?7, ?8, ?9, ?10, ?11,
            ?12, ?13, ?14,
            ?15, ?16, ?17, ?18, ?19,
            ?20, ?21,
            ?22, ?23, ?24, ?25,
            ?26, ?27, ?28, ?29,
            ?30, ?31, ?32, ?33,
            ?34, ?35, ?36, ?37,
            ?38, ?39, ?40, ?41,
            ?42, ?43, ?44, ?45,
            ?46,
            ?47, ?48, ?49, ?50, ?51, ?52,
            ?53, ?54, ?55, ?56,
            ?57,
            ?58, ?59
        )
        "#,
    )
    .bind(flight_id)
    .bind(pt.lat)
    .bind(pt.lon)
    .bind(pt.alt_ft)
    .bind(pt.gs_kt)
    .bind(ts)
    .bind(pt.ias_kt)
    .bind(pt.vs_fpm)
    .bind(pt.pitch_deg)
    .bind(pt.bank_deg)
    .bind(pt.g_force)
    .bind(pt.flaps_pct)
    .bind(b(pt.gear_down))
    .bind(pt.spoilers_pct)
    .bind(b(pt.light_nav))
    .bind(b(pt.light_beacon))
    .bind(b(pt.light_taxi))
    .bind(b(pt.light_landing))
    .bind(b(pt.light_strobe))
    .bind(b(pt.parking_brake))
    .bind(pt.transponder_code)
    // (v4.0.0 — P4) Engine metrics — 24 binds.
    .bind(pt.eng_n1[0])
    .bind(pt.eng_n1[1])
    .bind(pt.eng_n1[2])
    .bind(pt.eng_n1[3])
    .bind(pt.eng_n2[0])
    .bind(pt.eng_n2[1])
    .bind(pt.eng_n2[2])
    .bind(pt.eng_n2[3])
    .bind(pt.eng_egt[0])
    .bind(pt.eng_egt[1])
    .bind(pt.eng_egt[2])
    .bind(pt.eng_egt[3])
    .bind(pt.eng_ff_pph[0])
    .bind(pt.eng_ff_pph[1])
    .bind(pt.eng_ff_pph[2])
    .bind(pt.eng_ff_pph[3])
    .bind(pt.eng_oil_temp[0])
    .bind(pt.eng_oil_temp[1])
    .bind(pt.eng_oil_temp[2])
    .bind(pt.eng_oil_temp[3])
    .bind(pt.eng_oil_press[0])
    .bind(pt.eng_oil_press[1])
    .bind(pt.eng_oil_press[2])
    .bind(pt.eng_oil_press[3])
    .bind(pt.scoring_phase.as_deref())
    // (v4.0.0 P7.9) Weather AMBIENT — 6 binds.
    .bind(pt.wind_dir_deg)
    .bind(pt.wind_speed_kt)
    .bind(pt.oat_c)
    .bind(pt.baro_hpa)
    .bind(pt.visibility_m)
    .bind(pt.precip_state)
    // (v3.19.0 P7.9c) Real clouds — 4 binds.
    .bind(pt.cloud_cover_pct)
    .bind(pt.cloud_low_pct)
    .bind(pt.cloud_mid_pct)
    .bind(pt.cloud_high_pct)
    // (v3.21.0) Stall warning.
    .bind(b(pt.stall_warning))
    // (v3.26.0 P7.10) Damage/overstress warnings.
    .bind(b(pt.overspeed_warning))
    .bind(b(pt.oil_press_warning))
    .execute(pool)
    .await?;
    crate::diagnostics::note_track_rows(1);
    Ok(())
}

/// Reads a flight's whole trace, ordered chronologically. The
/// frontend converts it into a GeoJSON LineString to paint.
///
/// (v4.23.0) ORDER BY **ts** (not id): the async flush of the
/// pre-departure buffer runs concurrently with the first realtime insert of the
/// pushback, so the ids can end up interleaved (verified on
/// flight SBBV id=149: a pushback point with a LOWER id than the rest
/// of the gate buffer). Ordering by id, the polyline jumped
/// gate→pushback→gate→pushback = the pushback "double line" the
/// user reported three times. By ts the track is always chronological.
pub async fn list_track_for_flight(
    pool: &SqlitePool,
    flight_id: i64,
) -> anyhow::Result<Vec<FlightTrackPoint>> {
    let rows = sqlx::query_as::<_, FlightTrackPoint>(
        r#"
        SELECT lat, lon, alt_ft, gs_kt, ts
        FROM flight_log_track
        WHERE flight_id = ?1
        ORDER BY ts ASC, id ASC
        "#,
    )
    .bind(flight_id)
    .fetch_all(pool)
    .await?;
    // (05/12) Drop loading/menu positions and menu/reload excursions (e.g. the
    // MSFS 2024 menu airport KBFI mid-flight) that would stretch every map.
    let ll: Vec<(f64, f64)> = rows.iter().map(|p| (p.lat, p.lon)).collect();
    let keep = track_keep_mask(&ll);
    Ok(rows.into_iter().zip(keep).filter(|(_, k)| *k).map(|(p, _)| p).collect())
}

// (v6.2.18) `WeatherSample` + `list_weather_for_flight` REMOVED — only
// used by the Weather modal's get_flight_weather command, removed in v6.2.7.
// The weather data is still captured in flight_log_track (used by
// scoring and the Hangar's peaks); what dies is the read for that modal.

/// (v4.0.0 — P5) Full track sample for the Performance modal.
/// Reads all the fields the modal can chart: position,
/// altitude, speeds, attitude, lights, gear/flaps/spoilers and
/// engines 1..4.
///
/// For VAS-imported flights many fields come NULL — the frontend
/// detects a series without valid data and hides that curve from the chart.
#[derive(Debug, Clone, sqlx::FromRow, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FlightTrackFullPoint {
    pub ts: String,
    pub lat: f64,
    pub lon: f64,
    pub alt_ft: Option<i64>,
    pub gs_kt: Option<i64>,
    pub ias_kt: Option<i64>,
    pub vs_fpm: Option<i64>,
    pub pitch_deg: Option<f64>,
    pub bank_deg: Option<f64>,
    pub g_force: Option<f64>,
    pub flaps_pct: Option<i64>,
    pub gear_down: Option<i64>,
    pub spoilers_pct: Option<i64>,
    // Engine 1..4 (6 metrics each).
    pub eng_n1_1: Option<f64>,
    pub eng_n1_2: Option<f64>,
    pub eng_n1_3: Option<f64>,
    pub eng_n1_4: Option<f64>,
    pub eng_n2_1: Option<f64>,
    pub eng_n2_2: Option<f64>,
    pub eng_n2_3: Option<f64>,
    pub eng_n2_4: Option<f64>,
    pub eng_egt_1: Option<f64>,
    pub eng_egt_2: Option<f64>,
    pub eng_egt_3: Option<f64>,
    pub eng_egt_4: Option<f64>,
    pub eng_ff_pph_1: Option<f64>,
    pub eng_ff_pph_2: Option<f64>,
    pub eng_ff_pph_3: Option<f64>,
    pub eng_ff_pph_4: Option<f64>,
    pub eng_oil_temp_1: Option<f64>,
    pub eng_oil_temp_2: Option<f64>,
    pub eng_oil_temp_3: Option<f64>,
    pub eng_oil_temp_4: Option<f64>,
    pub eng_oil_press_1: Option<f64>,
    pub eng_oil_press_2: Option<f64>,
    pub eng_oil_press_3: Option<f64>,
    pub eng_oil_press_4: Option<f64>,
}

pub async fn list_entries(pool: &SqlitePool) -> anyhow::Result<Vec<FlightLogEntry>> {
    // (v3.6.0 Phase H) We filter `status = 'completed'` by default.
    // `partial` ones are kept in the DB for audit/recompute but
    // don't appear in the FlightBook (user's decision Q1=b).
    let rows = sqlx::query_as::<_, FlightLogEntry>(
        r#"
        SELECT id, started_at, ended_at,
               origin_lat, origin_lon, origin_icao, origin_name,
               destination_lat, destination_lon, destination_icao, destination_name,
               aircraft_title, aircraft_atc_type,
               aircraft_model, aircraft_airline, aircraft_registration,
               distance_nm, flight_time_s,
               max_altitude_ft,
               landing_fpm, max_ground_speed_kt, max_true_airspeed_kt,
               departure_gate, arrival_gate,
               passengers, cargo_kg, fuel_used_kg, paused_seconds,
               source,
               flight_number, callsign, airline_icao, status,
               score_total, score_max, score_grade,
               COALESCE(bounced, 0) AS bounced,
               max_brake_temp_c, max_tire_wear_pct,
               metar_origin, metar_dest, max_sim_rate
        FROM flight_log
        WHERE status = 'completed'
        ORDER BY started_at DESC
        "#,
    )
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

pub async fn delete_entry(pool: &SqlitePool, id: i64) -> anyhow::Result<()> {
    // (v6.2.18) Deleting a flight ALSO deletes its Finances charges
    // (flight_pnl has no FK, unlike track/phase/score which go
    // by CASCADE). Without this the P&L stayed orphaned until the next
    // recompute and the user saw charges of deleted flights.
    note_deleted(pool, &[id]).await;
    let mut tx = pool.begin().await?;
    sqlx::query("DELETE FROM flight_pnl WHERE flight_id = ?1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM flight_log WHERE id = ?1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    cascade_after_delete(pool).await;
    Ok(())
}

/// (24/10) Notes in the cloud that these flights were deleted on purpose (they
/// don't come back down and are deleted on the other PCs). Call BEFORE deleting them.
async fn note_deleted(pool: &SqlitePool, ids: &[i64]) {
    if let Err(e) = crate::ledger_sync::record_flights_deleted(pool, ids).await {
        tracing::warn!(target: "cloud", "noting deleted flights: {e:#}");
    }
}

/// (24/10) Solid accounting: after deleting flights (one or many), nothing of theirs
/// remains — their record in SimFleet's Tech Log is reverted (wear,
/// open defects), their Finances charges are purged and the economy is
/// recalculated without them (P&L, GSX lines, automatic ferries).
pub async fn cascade_after_delete(pool: &SqlitePool) {
    if let Err(e) = crate::mx::store::revert_orphans(pool).await {
        tracing::warn!(target: "mx", "reverting Tech Log of deleted flights: {e:#}");
    }
    let _ = purge_orphan_pnl(pool).await;
    if let Err(e) = crate::airline_economy::recompute(pool).await {
        tracing::warn!(target: "economy", "recalculating after deleting flights: {e:#}");
    }
}

/// (v6.2.18) Sweep of orphaned P&L — charges of flights that no longer exist
/// (deleted by other means: by source, by aircraft, imports…). Call after
/// any bulk deletion of flight_log.
pub async fn purge_orphan_pnl(pool: &SqlitePool) -> anyhow::Result<u64> {
    let res = sqlx::query(
        "DELETE FROM flight_pnl WHERE flight_id NOT IN (SELECT id FROM flight_log)",
    )
    .execute(pool)
    .await?;
    let n = res.rows_affected();
    if n > 0 {
        tracing::info!(target: "economy", "orphaned P&L purge: {n} charges of deleted flights");
    }
    Ok(n)
}

// ─────────────────────────────────────────────────────────────────────────
// (v6 #2a) Hangar & Analytics — telemetry aggregated per aircraft/registration.
//
// We aggregate in Rust over the `completed` flights (same criterion as the
// FlightBook). "Wear/maintenance" is derived from the touchdown FPM:
// a smooth landing is around -100..-300; below -600 is hard; below -1000 abusive.
// ─────────────────────────────────────────────────────────────────────────

/// Classifies a landing by its touchdown FPM (negative = descent).
/// (v6.2.9) Thresholds ALIGNED with the FlightBook's colors (touchdown):
///   · butter:     fpm > -300       (green: float / optimal)
///   · acceptable: -400 < fpm ≤ -300 (amber: firm / at the limit)
///   · hard:       fpm ≤ -400       (red: dangerous)
/// Before, "hard" cut at < -300, so -386 came out red/hard in the OSD
/// while the FlightBook showed it amber. Now they match.
pub fn landing_grade(fpm: i64) -> &'static str {
    if fpm > -300 {
        "butter"
    } else if fpm > -400 {
        "acceptable"
    } else {
        "hard"
    }
}

/// An individual landing — feeds the FPM trend chart and the
/// "Best Landings" strip.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HangarLanding {
    pub fpm: i64,
    /// ICAO of the landing airport (destination).
    pub icao: Option<String>,
    pub airport_name: Option<String>,
    /// `started_at` of the flight (ISO-8601).
    pub date: String,
    pub model: Option<String>,
    pub registration: Option<String>,
    pub flight_time_s: Option<i64>,
    /// "butter" | "acceptable" | "hard".
    pub grade: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HangarAircraft {
    /// Grouping key (registration if it exists, otherwise the model).
    pub key: String,
    pub registration: Option<String>,
    pub model: Option<String>,
    pub airline_icao: Option<String>,
    pub airline_name: Option<String>,
    pub flights: i64,
    pub total_nm: f64,
    pub total_time_s: i64,
    /// Average touchdown FPM (negative = descent).
    pub avg_landing_fpm: Option<f64>,
    /// Worst (most negative) touchdown FPM recorded.
    pub worst_landing_fpm: Option<i64>,
    /// Number of hard landings (grade == "hard").
    pub hard_landings: i64,
    /// Gear health 0..100 derived from landing wear.
    pub health_pct: i64,
    /// Derived status: "good" | "watch" | "alert".
    pub health: String,
    pub last_flight_at: Option<String>,
    /// Airport of the most recent flight (for the aircraft's "location").
    /// (v8.3) If there was a ferry afterwards, the ferry's destination.
    pub last_icao: Option<String>,
    pub last_airport_name: Option<String>,
    /// Last ≤10 landings (oldest→most recent order) for the FPM chart.
    pub recent_landings: Vec<HangarLanding>,
    /// (v8.3) Ferry in progress: destination and arrival time.
    pub ferry_to_icao: Option<String>,
    pub ferry_arrives_at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HangarAirport {
    pub icao: String,
    pub name: Option<String>,
    /// Times visited (as origin or destination).
    pub visits: i64,
}

/// (v6.1 #29) Generic label→number of flights count (airlines, types…).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HangarCount {
    /// Main label to show (airline name, clean model…).
    pub label: String,
    /// Auxiliary code for logo/icon (airline ICAO), optional.
    pub code: Option<String>,
    pub count: i64,
    /// (26/10) Grouping key (canonical airline, uppercase model)
    /// to request its card with `hangar_insight`.
    pub key: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HangarAnalytics {
    pub total_flights: i64,
    pub total_nm: f64,
    pub total_time_s: i64,
    /// Number of recorded landings (flights with landing_fpm).
    pub total_landings: i64,
    /// Overall average landing FPM.
    pub global_avg_fpm: Option<f64>,
    /// (v6.1 #33) COMPLETE fleet sorted by number of flights. The frontend
    /// shows the top 10 by default and allows searching the rest.
    pub aircraft: Vec<HangarAircraft>,
    /// Most frequented airports (origin + destination).
    pub airports: Vec<HangarAirport>,
    /// (v6.1 #29) Most visited destinations (destination only).
    pub top_destinations: Vec<HangarAirport>,
    /// (v6.1 #29) Most flown airlines.
    pub top_airlines: Vec<HangarCount>,
    /// (v6.1 #29) Most flown aircraft types.
    pub top_aircraft_types: Vec<HangarCount>,
    /// Best landings of the fleet (smoothest FPM first).
    pub best_landings: Vec<HangarLanding>,
}

/// Gear health 0..100 from the landing counts per grade.
fn gear_health_pct(butter: i64, acceptable: i64, hard: i64) -> i64 {
    let total = butter + acceptable + hard;
    if total == 0 {
        return 100; // no landings recorded → we assume it's new
    }
    // Each acceptable subtracts 3, each hard subtracts 12 (clamped to 0..100).
    (100 - acceptable * 3 - hard * 12).clamp(0, 100)
}

/// (v6.1) Normalizes the aircraft model to a CANONICAL name so the same
/// type —written in a thousand ways by each addon— counts as one:
///   "PMDG 737", "Boeing 737-800", "B738"  → "Boeing 737-800"
///   "iniBuilds A350", "Airbus A350-900"   → "Airbus A350-900"
///   "Fenix A320", "Airbus A320"           → "Airbus A320"
/// Strips the developer prefix and canonicalizes by tokens.
pub fn normalize_model(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    // 1. Strip developer prefixes (case-insensitive, at the start).
    const DEVS: &[&str] = &[
        "PMDG", "FENIX", "INIBUILDS", "INIBUILD", "FLYBYWIRE", "FLY BY WIRE", "FBW",
        "AEROSOFT", "CAPTAIN SIM", "CAPTAINSIM", "LEONARDO", "A2A", "MILVIZ",
        "JUST FLIGHT", "JUSTFLIGHT", "QUALITYWINGS", "QUALITY WINGS", "MADDOG",
        "ROTATE", "TFDI", "BREDOK3D", "BREDOK", "ASOBO", "MICROSOFT", "CARENADO",
        "BLACKBOX", "IFLY", "FLIGHT FACTOR", "FLIGHTFACTOR", "TOLISS", "HEADWIND",
    ];
    loop {
        let up = s.trim().to_uppercase();
        let mut stripped = false;
        for d in DEVS {
            if up.starts_with(d) {
                s = s.trim()[d.len()..].trim_start_matches(['-', ':', ' ']).to_string();
                stripped = true;
                break;
            }
        }
        if !stripped {
            break;
        }
    }
    let u = s.to_uppercase();
    let has = |k: &str| u.contains(k);

    // 2. Canonicalization by tokens (the most specific first).
    // Boeing
    if has("747") {
        return "Boeing 747-400".into();
    }
    if has("737") || has("73M") || (has("MAX") && has("73")) {
        if has("MAX 8") || has("7M8") || has("738M") || (has("MAX") && has("8")) {
            return "Boeing 737 MAX 8".into();
        }
        if has("MAX 9") || has("7M9") || (has("MAX") && has("9")) {
            return "Boeing 737 MAX 9".into();
        }
        if has("900") || has("73W") {
            return "Boeing 737-900".into();
        }
        if has("700") || has("73G") {
            return "Boeing 737-700".into();
        }
        if has("600") {
            return "Boeing 737-600".into();
        }
        return "Boeing 737-800".into();
    }
    if has("777") {
        if has("200") {
            return "Boeing 777-200".into();
        }
        return "Boeing 777-300ER".into();
    }
    if has("787") {
        if has("10") {
            return "Boeing 787-10".into();
        }
        if has("8") {
            return "Boeing 787-8".into();
        }
        return "Boeing 787-9".into();
    }
    if has("767") {
        return "Boeing 767-300".into();
    }
    if has("757") {
        return "Boeing 757-200".into();
    }
    // Airbus
    if has("A380") || has("A388") {
        return "Airbus A380".into();
    }
    if has("A350") || has("A359") || has("A35K") {
        if has("1000") || has("35K") {
            return "Airbus A350-1000".into();
        }
        return "Airbus A350-900".into();
    }
    if has("A330") {
        if has("900") || has("NEO") || has("A339") {
            return "Airbus A330-900neo".into();
        }
        if has("200") {
            return "Airbus A330-200".into();
        }
        return "Airbus A330-300".into();
    }
    if has("A340") {
        return "Airbus A340".into();
    }
    if has("A321") || has("A21") {
        return if has("NEO") || has("NX") || has("A21N") {
            "Airbus A321neo".into()
        } else {
            "Airbus A321".into()
        };
    }
    if has("A319") || has("A19") {
        return "Airbus A319".into();
    }
    if has("A318") {
        return "Airbus A318".into();
    }
    if has("A320") || has("A20") || has("A32N") {
        return if has("NEO") || has("NX") || has("A20N") {
            "Airbus A320neo".into()
        } else {
            "Airbus A320".into()
        };
    }
    // Embraer / regional
    if has("E195") || has("E190") || has("E170") || has("E175") || has("EMB") || has("ERJ") {
        return "Embraer E-Jet".into();
    }
    if has("CRJ") {
        return "Bombardier CRJ".into();
    }
    if has("DH8") || has("DHC8") || has("Q400") || has("DASH 8") {
        return "Dash 8 Q400".into();
    }
    if has("ATR") || has("AT7") || has("AT4") {
        return "ATR 72".into();
    }

    // 3. No match: we return the name already without the dev prefix (clean).
    if s.trim().is_empty() {
        raw.trim().to_string()
    } else {
        s.trim().to_string()
    }
}

/// (v8.3) The Hangar location respects ferries: if the aircraft's last
/// event is a ferry, it is at its destination (or going there).
async fn apply_ferry_locations(pool: &SqlitePool, aircraft: &mut [HangarAircraft]) {
    let locs = match crate::ferry::locations(pool).await {
        Ok(l) => l,
        Err(e) => {
            tracing::warn!(target: "ferry", "Hangar locations: {e:#}");
            return;
        }
    };
    let mut renamed: Vec<String> = Vec::new();
    for a in aircraft.iter_mut() {
        let Some(loc) = a
            .registration
            .as_deref()
            .map(crate::airline_economy::normalize_reg)
            .and_then(|r| locs.get(&r))
        else {
            continue;
        };
        if let Some(f) = &loc.ferry {
            a.ferry_to_icao = Some(f.to_icao.clone());
            a.ferry_arrives_at = Some(f.arrives_at.clone());
        } else if loc.icao.is_some() && loc.icao != a.last_icao {
            a.last_icao = loc.icao.clone();
            a.last_airport_name = None;
            renamed.extend(loc.icao.clone());
        }
    }
    if renamed.is_empty() {
        return;
    }
    let names: std::collections::HashMap<String, String> = crate::airports::lookup_airports(pool, &renamed)
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|b| (b.icao, b.name))
        .collect();
    for a in aircraft.iter_mut().filter(|a| a.last_airport_name.is_none()) {
        if let Some(icao) = &a.last_icao {
            a.last_airport_name = names.get(icao).cloned();
        }
    }
}

pub async fn hangar_analytics(pool: &SqlitePool) -> anyhow::Result<HangarAnalytics> {
    use std::collections::HashMap;

    // The entries come sorted DESC by started_at → the 1st seen for each
    // aircraft is its most recent flight.
    let entries = list_entries(pool).await?;
    let total_flights = entries.len() as i64;
    // (v6.1) ICAOs learned from the flights themselves to group airlines
    // without duplicating (same criterion as Finances).
    let learned_airlines = crate::airline_economy::learn_airline_icaos(&entries);

    struct Acc {
        registration: Option<String>,
        model: Option<String>,
        airline_icao: Option<String>,
        airline_name: Option<String>,
        flights: i64,
        total_nm: f64,
        total_time_s: i64,
        fpm_sum: i64,
        fpm_count: i64,
        worst_fpm: Option<i64>,
        butter: i64,
        acceptable: i64,
        hard: i64,
        last_flight_at: Option<String>,
        last_icao: Option<String>,
        last_airport_name: Option<String>,
        recent: Vec<HangarLanding>, // newest-first, capped at 10
    }

    let mut by_ac: HashMap<String, Acc> = HashMap::new();
    // icao -> (name, visits)
    let mut airports: HashMap<String, (Option<String>, i64)> = HashMap::new();
    // (v6.1 #29) Aggregates for the "no selection" view.
    // destination icao -> (name, visits)
    let mut destinations: HashMap<String, (Option<String>, i64)> = HashMap::new();
    // airline key -> (label, icao, flights)
    let mut airlines: HashMap<String, (String, Option<String>, i64)> = HashMap::new();
    // model (uppercase) -> (label, flights)
    let mut types: HashMap<String, (String, i64)> = HashMap::new();
    let mut best_landings: Vec<HangarLanding> = Vec::new();
    let mut total_nm = 0.0;
    let mut total_time_s = 0i64;
    let mut global_fpm_sum = 0i64;
    let mut global_fpm_count = 0i64;

    let norm = |s: &Option<String>| -> Option<String> {
        s.as_deref()
            .map(str::trim)
            .filter(|x| !x.is_empty())
            .map(|x| x.to_string())
    };

    for e in &entries {
        let reg = norm(&e.aircraft_registration);
        let model = norm(&e.aircraft_model)
            .or_else(|| norm(&e.aircraft_atc_type))
            .or_else(|| norm(&e.aircraft_title))
            .map(|m| normalize_model(&m));
        let key = match (&reg, &model) {
            (Some(r), _) => format!("reg:{}", r.to_uppercase()),
            (None, Some(m)) => format!("mdl:{}", m.to_uppercase()),
            _ => "unknown".to_string(),
        };
        let dest_icao = norm(&e.destination_icao);
        let dest_name = norm(&e.destination_name);

        let acc = by_ac.entry(key.clone()).or_insert_with(|| Acc {
            registration: reg.clone(),
            model: model.clone(),
            airline_icao: norm(&e.airline_icao),
            airline_name: norm(&e.aircraft_airline),
            flights: 0,
            total_nm: 0.0,
            total_time_s: 0,
            fpm_sum: 0,
            fpm_count: 0,
            worst_fpm: None,
            butter: 0,
            acceptable: 0,
            hard: 0,
            last_flight_at: None,
            last_icao: None,
            last_airport_name: None,
            recent: Vec::new(),
        });

        acc.flights += 1;
        if let Some(d) = e.distance_nm {
            acc.total_nm += d;
            total_nm += d;
        }
        if let Some(ts) = e.flight_time_s {
            acc.total_time_s += ts;
            total_time_s += ts;
        }
        if acc.airline_icao.is_none() {
            acc.airline_icao = norm(&e.airline_icao);
        }
        if acc.airline_name.is_none() {
            acc.airline_name = norm(&e.aircraft_airline);
        }
        if acc.registration.is_none() {
            acc.registration = reg.clone();
        }
        if acc.model.is_none() {
            acc.model = model.clone();
        }
        // The 1st flight seen (most recent) sets the aircraft's "location".
        if acc.last_flight_at.is_none() {
            acc.last_flight_at = Some(e.started_at.clone());
            acc.last_icao = dest_icao.clone();
            acc.last_airport_name = dest_name.clone();
        }

        if let Some(fpm) = e.landing_fpm {
            acc.fpm_sum += fpm;
            acc.fpm_count += 1;
            acc.worst_fpm = Some(acc.worst_fpm.map_or(fpm, |w| w.min(fpm)));
            global_fpm_sum += fpm;
            global_fpm_count += 1;
            let grade = landing_grade(fpm);
            match grade {
                "butter" => acc.butter += 1,
                "acceptable" => acc.acceptable += 1,
                _ => acc.hard += 1,
            }
            let landing = HangarLanding {
                fpm,
                icao: dest_icao.clone(),
                airport_name: dest_name.clone(),
                date: e.started_at.clone(),
                model: model.clone(),
                registration: reg.clone(),
                flight_time_s: e.flight_time_s,
                grade: grade.to_string(),
            };
            if acc.recent.len() < 10 {
                acc.recent.push(landing.clone());
            }
            best_landings.push(landing);
        }

        for (icao, name) in [
            (norm(&e.origin_icao), norm(&e.origin_name)),
            (dest_icao.clone(), dest_name.clone()),
        ] {
            if let Some(ic) = icao {
                let ent = airports.entry(ic.to_uppercase()).or_insert((name.clone(), 0));
                ent.1 += 1;
                if ent.0.is_none() {
                    ent.0 = name;
                }
            }
        }

        // (v6.1 #29) Most visited destinations (destination ONLY).
        if let Some(ic) = &dest_icao {
            let ent = destinations
                .entry(ic.to_uppercase())
                .or_insert((dest_name.clone(), 0));
            ent.1 += 1;
            if ent.0.is_none() {
                ent.0 = dest_name.clone();
            }
        }
        // (v6.1) Most flown airlines — CANONICAL grouping shared with
        // Finances: collapses ICAO/callsign/livery-with-similar-name into a
        // single airline (just like the FlightBook tags), without duplicating.
        if let Some(canon) = crate::airline_economy::canonical_airline(
            e.airline_icao.as_deref(),
            e.callsign.as_deref(),
            e.aircraft_airline.as_deref(),
            e.aircraft_title.as_deref(),
            &learned_airlines,
        ) {
            let ent = airlines
                .entry(canon.key)
                .or_insert((canon.name.clone(), canon.icao.clone(), 0));
            ent.2 += 1;
            if ent.1.is_none() {
                ent.1 = canon.icao.clone();
            }
        }
        // (v6.1 #29) Most flown aircraft types.
        if let Some(m) = &model {
            let ent = types.entry(m.to_uppercase()).or_insert((m.clone(), 0));
            ent.1 += 1;
        }
    }

    let mut aircraft: Vec<HangarAircraft> = by_ac
        .into_iter()
        .map(|(key, mut a)| {
            let avg = if a.fpm_count > 0 {
                Some(a.fpm_sum as f64 / a.fpm_count as f64)
            } else {
                None
            };
            let health_pct = gear_health_pct(a.butter, a.acceptable, a.hard);
            let health = if health_pct >= 80 {
                "good"
            } else if health_pct >= 50 {
                "watch"
            } else {
                "alert"
            }
            .to_string();
            // recent came newest-first → we reverse to oldest→most recent.
            a.recent.reverse();
            HangarAircraft {
                key,
                registration: a.registration,
                model: a.model,
                airline_icao: a.airline_icao,
                airline_name: a.airline_name,
                flights: a.flights,
                total_nm: a.total_nm,
                total_time_s: a.total_time_s,
                avg_landing_fpm: avg,
                worst_landing_fpm: a.worst_fpm,
                hard_landings: a.hard,
                health_pct,
                health,
                last_flight_at: a.last_flight_at,
                last_icao: a.last_icao,
                last_airport_name: a.last_airport_name,
                recent_landings: a.recent,
                ferry_to_icao: None,
                ferry_arrives_at: None,
            }
        })
        .collect();
    apply_ferry_locations(pool, &mut aircraft).await;
    aircraft.sort_by(|a, b| {
        b.flights.cmp(&a.flights).then(
            b.total_nm
                .partial_cmp(&a.total_nm)
                .unwrap_or(std::cmp::Ordering::Equal),
        )
    });
    // (v6.1 #33) We do NOT truncate: we return the complete sorted fleet. The
    // frontend paints the top 10 by default and the search filters the rest.

    // (21/10) Aircraft that only exist in Fenix/PMDG TechLog (no flights
    // in SimFleet yet): at the end of the fleet, so their
    // maintenance can be seen and done. TechLog alerts open them here.
    let mut known: std::collections::HashSet<String> = aircraft
        .iter()
        .filter_map(|a| a.registration.as_deref())
        .map(crate::techlog::airframe_reg)
        .collect();
    for tl in crate::techlog::airframe_list().await {
        let reg = crate::techlog::display_reg(&tl.registration);
        let norm = crate::techlog::airframe_reg(&reg);
        if norm.is_empty() || !known.insert(norm) {
            continue;
        }
        let v = tl.variant.trim().to_uppercase();
        let maker = if v.starts_with('A') { "Airbus " } else if v.starts_with('7') { "Boeing " } else { "" };
        aircraft.push(HangarAircraft {
            key: format!("reg:{reg}"),
            registration: Some(reg),
            model: Some(format!("{maker}{v} {}", tl.engine.trim()).trim().to_string()),
            airline_icao: None,
            airline_name: None,
            flights: 0,
            total_nm: 0.0,
            total_time_s: 0,
            avg_landing_fpm: None,
            worst_landing_fpm: None,
            hard_landings: 0,
            health_pct: 100,
            health: "good".into(),
            last_flight_at: tl.last_seen_utc,
            last_icao: None,
            last_airport_name: None,
            recent_landings: Vec::new(),
            ferry_to_icao: None,
            ferry_arrives_at: None,
        });
    }

    let mut airports: Vec<HangarAirport> = airports
        .into_iter()
        .map(|(icao, (name, visits))| HangarAirport { icao, name, visits })
        .collect();
    airports.sort_by(|a, b| b.visits.cmp(&a.visits));
    airports.truncate(12);

    // (v6.1 #29) Top destinations / airlines / types.
    let mut top_destinations: Vec<HangarAirport> = destinations
        .into_iter()
        .map(|(icao, (name, visits))| HangarAirport { icao, name, visits })
        .collect();
    top_destinations.sort_by(|a, b| b.visits.cmp(&a.visits));
    top_destinations.truncate(8);

    let mut top_airlines: Vec<HangarCount> = airlines
        .into_iter()
        .map(|(key, (label, code, count))| HangarCount { label, code, count, key: Some(key) })
        .collect();
    top_airlines.sort_by(|a, b| b.count.cmp(&a.count));
    top_airlines.truncate(8);

    let mut top_aircraft_types: Vec<HangarCount> = types
        .into_iter()
        .map(|(key, (label, count))| HangarCount {
            label,
            code: None,
            count,
            key: Some(key),
        })
        .collect();
    top_aircraft_types.sort_by(|a, b| b.count.cmp(&a.count));
    top_aircraft_types.truncate(8);

    // Best landings: FPM closest to 0 (smoothest) first.
    best_landings.sort_by(|a, b| b.fpm.cmp(&a.fpm));
    best_landings.truncate(8);

    let global_avg_fpm = if global_fpm_count > 0 {
        Some(global_fpm_sum as f64 / global_fpm_count as f64)
    } else {
        None
    };

    Ok(HangarAnalytics {
        total_flights,
        total_nm,
        total_time_s,
        total_landings: global_fpm_count,
        global_avg_fpm,
        aircraft,
        airports,
        top_destinations,
        top_airlines,
        top_aircraft_types,
        best_landings,
    })
}

// ─────────────────────────────────────────────────────────────────────────
// (26/10) Stage 8 — Card of an element of the Hangar panels (an aircraft
// type, an airline, a destination or a country): its figures, the breakdown and
// its latest flights, with the SAME grouping as `hangar_analytics`.
// ─────────────────────────────────────────────────────────────────────────

/// Which flights go into the card.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InsightFilter {
    /// "type" | "airline" | "airports"
    pub kind: String,
    /// `HangarCount.key` key (type or airline).
    #[serde(default)]
    pub key: Option<String>,
    /// Destinations (one airport, or those of a country).
    #[serde(default)]
    pub icaos: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InsightAircraft {
    /// The same key as `HangarAircraft.key` (to open its card).
    pub key: String,
    pub registration: Option<String>,
    pub model: Option<String>,
    pub flights: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InsightFlight {
    pub id: i64,
    pub started_at: String,
    pub origin: Option<String>,
    pub destination: Option<String>,
    pub label: Option<String>,
    pub registration: Option<String>,
    pub model: Option<String>,
    pub fpm: Option<i64>,
    pub distance_nm: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct HangarInsight {
    pub flights: i64,
    pub total_nm: f64,
    pub total_time_s: i64,
    pub passengers: i64,
    pub avg_fpm: Option<f64>,
    pub best_fpm: Option<i64>,
    pub best_flight_id: Option<i64>,
    pub first_at: Option<String>,
    pub last_at: Option<String>,
    pub airlines: Vec<HangarCount>,
    pub types: Vec<HangarCount>,
    pub destinations: Vec<HangarCount>,
    pub origins: Vec<HangarCount>,
    pub aircraft: Vec<InsightAircraft>,
    pub recent: Vec<InsightFlight>,
}

pub async fn hangar_insight(pool: &SqlitePool, filter: &InsightFilter) -> anyhow::Result<HangarInsight> {
    use std::collections::HashMap;
    let entries = list_entries(pool).await?;
    let learned_airlines = crate::airline_economy::learn_airline_icaos(&entries);
    let norm = |s: &Option<String>| -> Option<String> {
        s.as_deref().map(str::trim).filter(|x| !x.is_empty()).map(|x| x.to_string())
    };
    let icaos: std::collections::HashSet<String> = filter.icaos.iter().map(|i| i.trim().to_uppercase()).collect();
    let want = filter.key.as_deref().map(|k| k.trim().to_uppercase());

    let mut out = HangarInsight::default();
    let (mut fpm_sum, mut fpm_n) = (0i64, 0i64);
    // key -> (label, code, flights)
    let mut airlines: HashMap<String, (String, Option<String>, i64)> = HashMap::new();
    let mut types: HashMap<String, (String, i64)> = HashMap::new();
    let mut dests: HashMap<String, (String, i64)> = HashMap::new();
    let mut origins: HashMap<String, (String, i64)> = HashMap::new();
    let mut aircraft: HashMap<String, InsightAircraft> = HashMap::new();
    let bump = |m: &mut HashMap<String, (String, i64)>, k: &str, label: String| {
        m.entry(k.to_uppercase()).or_insert((label, 0)).1 += 1;
    };

    // The entries come from the most recent to the oldest.
    for e in &entries {
        let reg = norm(&e.aircraft_registration);
        let model = norm(&e.aircraft_model)
            .or_else(|| norm(&e.aircraft_atc_type))
            .or_else(|| norm(&e.aircraft_title))
            .map(|m| normalize_model(&m));
        let dest = norm(&e.destination_icao).map(|d| d.to_uppercase());
        let canon = crate::airline_economy::canonical_airline(
            e.airline_icao.as_deref(),
            e.callsign.as_deref(),
            e.aircraft_airline.as_deref(),
            e.aircraft_title.as_deref(),
            &learned_airlines,
        );
        let hit = match filter.kind.as_str() {
            "type" => model.as_deref().map(str::to_uppercase) == want,
            "airline" => canon.as_ref().map(|c| c.key.to_uppercase()) == want,
            "airports" => dest.as_ref().is_some_and(|d| icaos.contains(d)),
            _ => false,
        };
        if !hit {
            continue;
        }
        out.flights += 1;
        out.total_nm += e.distance_nm.unwrap_or(0.0);
        out.total_time_s += e.flight_time_s.unwrap_or(0);
        out.passengers += e.passengers.unwrap_or(0);
        if out.last_at.is_none() {
            out.last_at = Some(e.started_at.clone());
        }
        out.first_at = Some(e.started_at.clone());
        // 0 = unmeasured (imported flights); old versions saved it as
        // positive (like the airport card: always −|fpm|).
        let fpm = e.landing_fpm.filter(|f| *f != 0).map(|f| -f.abs());
        if let Some(f) = fpm {
            fpm_sum += f;
            fpm_n += 1;
            if out.best_fpm.map_or(true, |b| f > b) {
                out.best_fpm = Some(f);
                out.best_flight_id = Some(e.id);
            }
        }
        if let Some(c) = &canon {
            let ent = airlines.entry(c.key.clone()).or_insert((c.name.clone(), c.icao.clone(), 0));
            ent.2 += 1;
        }
        if let Some(m) = &model {
            bump(&mut types, m, m.clone());
        }
        if let Some(d) = &dest {
            bump(&mut dests, d, norm(&e.destination_name).unwrap_or_else(|| d.clone()));
        }
        if let Some(o) = norm(&e.origin_icao) {
            bump(&mut origins, &o, norm(&e.origin_name).unwrap_or_else(|| o.clone()));
        }
        let key = match (&reg, &model) {
            (Some(r), _) => format!("reg:{}", r.to_uppercase()),
            (None, Some(m)) => format!("mdl:{}", m.to_uppercase()),
            _ => "unknown".to_string(),
        };
        aircraft
            .entry(key.clone())
            .or_insert(InsightAircraft { key, registration: reg.clone(), model: model.clone(), flights: 0 })
            .flights += 1;
        if out.recent.len() < 10 {
            out.recent.push(InsightFlight {
                id: e.id,
                started_at: e.started_at.clone(),
                origin: norm(&e.origin_icao),
                destination: dest.clone(),
                label: norm(&e.callsign).or_else(|| norm(&e.flight_number)),
                registration: reg.clone(),
                model: model.clone(),
                fpm,
                distance_nm: e.distance_nm,
            });
        }
    }
    out.total_nm = out.total_nm.round();
    out.avg_fpm = (fpm_n > 0).then(|| (fpm_sum as f64 / fpm_n as f64).round());
    let top = |m: HashMap<String, (String, i64)>, with_code: bool| -> Vec<HangarCount> {
        let mut v: Vec<HangarCount> = m
            .into_iter()
            .map(|(k, (label, count))| HangarCount {
                code: with_code.then(|| k.clone()),
                label,
                count,
                key: Some(k),
            })
            .collect();
        v.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.label.cmp(&b.label)));
        v.truncate(6);
        v
    };
    let mut al: Vec<HangarCount> = airlines
        .into_iter()
        .map(|(k, (label, code, count))| HangarCount { label, code, count, key: Some(k) })
        .collect();
    al.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.label.cmp(&b.label)));
    al.truncate(6);
    out.airlines = al;
    out.types = top(types, false);
    out.destinations = top(dests, true);
    out.origins = top(origins, true);
    let mut ac: Vec<InsightAircraft> = aircraft.into_values().collect();
    ac.sort_by_key(|a| std::cmp::Reverse(a.flights));
    ac.truncate(6);
    out.aircraft = ac;
    Ok(out)
}

// ─────────────────────────────────────────────────────────────────────────
// (v6 #2a) Pilot profile + level system.
//
// IDENTITY is derived from the connected Drive's email (`google_user_email`):
//   · email hash ∈ owner_ids → Capitán Daniel (the owner)
//   · anyone else / no email → Capitán Héctor
//
// The LEVEL is based on the scoring points accumulated per flight. So that
// leveling up isn't so hard, each point is worth `XP_PER_POINT` of experience and the
// curve per level is smooth (`xp_to_advance`). Both are tunable.
// ─────────────────────────────────────────────────────────────────────────

/// XP granted by each scoring point. Raising it = easier levels.
const XP_PER_POINT: f64 = 3.0;

/// XP needed to go from `level` to the next. Grows smoothly.
fn xp_to_advance(level: i64) -> i64 {
    200 + (level - 1) * 60
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PilotProfile {
    /// Crew identity: "daniel" | "hector" (the original two), the account id
    /// of any other pilot, or "guest" before the licence server answered.
    pub identity: String,
    /// Visible name ("Capitán <pilot name>").
    pub name: String,
    /// (04/12) The pilot's own name, without the rank (None: not chosen yet).
    pub pilot_name: Option<String>,
    pub email: Option<String>,
    pub total_xp: i64,
    pub level: i64,
    /// XP accumulated within the current level.
    pub xp_in_level: i64,
    /// XP needed to complete the current level.
    pub xp_for_next: i64,
    pub flights_scored: i64,
    pub total_points: i64,
}

/// (05/12) The signed-in account's crew identity, asked to the licence
/// server once per run (None: signed out or offline).
async fn server_identity() -> Option<String> {
    static CACHE: tokio::sync::OnceCell<Option<String>> = tokio::sync::OnceCell::const_new();
    CACHE
        .get_or_init(|| async {
            let root = crate::profiles::root()?;
            crate::licensing::stored_account()?;
            let call = crate::pilot_name::rpc(root, "crew_get", serde_json::json!({}));
            match tokio::time::timeout(std::time::Duration::from_secs(8), call).await {
                Ok(Ok(v)) => v.get("identity").and_then(|i| i.as_str()).filter(|s| !s.is_empty()).map(str::to_string),
                _ => None,
            }
        })
        .await
        .clone()
}

pub async fn pilot_profile(pool: &SqlitePool) -> anyhow::Result<PilotProfile> {
    // (05/12) The crew identity comes from the licence server only (it tells
    // every account apart; the original two keep "daniel" / "hector"
    // there). It used to be guessed from the e-mail, and both of the owner's
    // e-mails mapped to "daniel": a second account on the same PC showed his
    // photo and joined his live channel. Read once per run; the stored copy
    // is only for offline starts.
    let mut email: Option<String> = None;
    for key in ["license_email", "google_user_email"] {
        email = crate::settings_kv::get(pool, key).await.filter(|s| !s.trim().is_empty());
        if email.is_some() {
            break;
        }
    }
    let email = email.as_deref();
    let remembered: Option<String> = crate::settings_kv::get(pool, "crew_identity")
        .await
        .filter(|s| !s.trim().is_empty());
    let identity = match server_identity().await {
        Some(id) => {
            if remembered.as_deref() != Some(id.as_str()) {
                let _ = crate::settings_kv::set(pool, "crew_identity", &id).await;
            }
            id
        }
        None => remembered.unwrap_or_else(|| "guest".to_string()),
    };
    // (04/12) Every pilot is called by the name he chose; before choosing
    // one, plainly "Pilot".
    let pilot_name = crate::pilot_name::local_for_account(pool).await;
    let name = match &pilot_name {
        Some(n) => crate::tr!("pilot.captain", name = n),
        None => crate::tr!("pilot.guest"),
    };

    // Accumulated points from completed flights with a score.
    let (total_points, flights_scored): (i64, i64) = sqlx::query_as(
        "SELECT CAST(COALESCE(SUM(score_total), 0) AS INTEGER), COUNT(score_total) \
         FROM flight_log WHERE status = 'completed' AND score_total IS NOT NULL",
    )
    .fetch_one(pool)
    .await?;

    let total_xp = ((total_points as f64) * XP_PER_POINT).round() as i64;

    // Level + progress by walking the curve.
    let mut level = 1i64;
    let mut remaining = total_xp;
    loop {
        let need = xp_to_advance(level);
        if remaining < need || level > 9999 {
            return Ok(PilotProfile {
                identity: identity.clone(),
                name: name.clone(),
                pilot_name: pilot_name.clone(),
                email: email.map(str::to_string),
                total_xp,
                level,
                xp_in_level: remaining.max(0),
                xp_for_next: need,
                flights_scored,
                total_points,
            });
        }
        remaining -= need;
        level += 1;
    }
}

/// (05/11) Is it a fake position? While loading, MSFS leaves the aircraft at
/// (0, 0) and MSFS 2024 also at (0, 90), there at 101,932 ft and 533 kt. At those
/// ocean points there is no airport. No data isn't valid either.
pub fn is_limbo(lat: f64, lon: f64) -> bool {
    !lat.is_finite()
        || !lon.is_finite()
        || (lat.abs() < 0.01 && (lon.abs() < 0.01 || (lon - 90.0).abs() < 0.01))
}

/// (05/12) nm beyond which two consecutive track samples can only be a
/// teleport: MSFS left the aircraft at its menu airport (KBFI in 2024),
/// reloaded the flight somewhere else, or sat at a loading position. Real
/// samples are seconds apart (< ~2 nm even at jet speed), so a step this large
/// never happens within one flight.
const TRACK_TELEPORT_NM: f64 = 200.0;

/// Which points of an ordered flight track belong to the real flown path.
///
/// Drops loading/menu positions (`is_limbo`) and menu/reload excursions: a run
/// that teleports far from the path and comes back (e.g. the aircraft parked at
/// the MSFS 2024 menu airport KBFI mid-flight) would otherwise draw a line
/// across the globe. A point is kept when it is within `TRACK_TELEPORT_NM` of
/// the last kept point, or when the path never returns near that anchor (a
/// genuine onward move, not an excursion).
pub fn track_keep_mask(pts: &[(f64, f64)]) -> Vec<bool> {
    let mut keep = vec![false; pts.len()];
    let near = |a: usize, lat: f64, lon: f64| haversine_nm(pts[a].0, pts[a].1, lat, lon) <= TRACK_TELEPORT_NM;
    let mut anchor: Option<usize> = None;
    let mut i = 0;
    while i < pts.len() {
        let (lat, lon) = pts[i];
        if is_limbo(lat, lon) {
            i += 1;
            continue;
        }
        match anchor {
            None => {
                keep[i] = true;
                anchor = Some(i);
                i += 1;
            }
            Some(a) if near(a, lat, lon) => {
                keep[i] = true;
                anchor = Some(i);
                i += 1;
            }
            Some(a) => {
                // Teleport away from the path. If it returns near the anchor
                // later, everything in between is a menu/reload excursion —
                // skip it. If it never returns, treat this as a real move.
                let mut j = i + 1;
                let mut returns = false;
                while j < pts.len() {
                    let (la, lo) = pts[j];
                    if !is_limbo(la, lo) && near(a, la, lo) {
                        returns = true;
                        break;
                    }
                    j += 1;
                }
                if returns {
                    i = j;
                } else {
                    keep[i] = true;
                    anchor = Some(i);
                    i += 1;
                }
            }
        }
    }
    keep
}

#[cfg(test)]
mod track_mask_tests {
    use super::track_keep_mask;

    fn kept(pts: &[(f64, f64)]) -> Vec<(f64, f64)> {
        let m = track_keep_mask(pts);
        pts.iter().zip(m).filter(|(_, k)| *k).map(|(p, _)| *p).collect()
    }

    #[test]
    fn drops_limbo_and_menu_excursions_but_keeps_the_path() {
        // A Dublin-area flight that teleports to (0,90) loading and to KBFI
        // (Seattle) mid-flight and comes back each time.
        let pts = [
            (53.43, -6.23),       // gate
            (0.0, 90.0),          // MSFS 2024 loading position
            (53.44, -6.25),       // back on the path
            (47.52, -122.29),     // KBFI menu airport (teleport)
            (47.52, -122.29),     // still parked at the menu
            (53.46, -6.60),       // back on the path
            (0.0, 0.0),           // world origin
            (52.41, -6.50),       // onward (63 nm, a real step)
        ];
        assert_eq!(
            kept(&pts),
            vec![(53.43, -6.23), (53.44, -6.25), (53.46, -6.60), (52.41, -6.50)],
        );
    }

    #[test]
    fn a_clean_flight_is_untouched() {
        let pts = [(51.1, -114.0), (51.5, -114.2), (52.0, -114.1)];
        assert_eq!(kept(&pts), pts.to_vec());
    }
}

/// (v1.1.1) Deletes "ghost flights" created by bugs of earlier
/// versions when MSFS reported the aircraft at a loading position
/// during the splash. It only deletes rows with a clearly
/// impossible origin — it doesn't touch real histories.
///
/// Criteria (OR):
///   1. `|origin_lat| < 0.01 && |origin_lon| < 0.01` — world origin,
///      there are no airports there (Gulf of Guinea ocean). MSFS logbook
///      imports are spared: they carry (0, 0) as filler.
///   2. (05/11) Origin at (0, 90), MSFS 2024's loading position, finished
///      and under 15 min. The aircraft "landed" on appearing in its place and
///      the flight was left open: if it was later flown for real, it is kept.
///   3. `origin_icao IS NULL AND distance_nm < 2 AND flight_time_s < 60` —
///      a microscopic "flight" without an airport that we detect as junk.
///
/// Returns how many rows were deleted. The cascade also removes
/// the associated `flight_log_track` (ON DELETE CASCADE in
/// migration 015).
pub async fn delete_junk_flights(pool: &SqlitePool) -> anyhow::Result<u64> {
    let ids: Vec<i64> = sqlx::query_scalar(&format!("SELECT id FROM flight_log {JUNK_WHERE}"))
        .fetch_all(pool)
        .await?;
    if ids.is_empty() {
        return Ok(0);
    }
    // (24/10) They don't come back from the cloud either.
    note_deleted(pool, &ids).await;
    let r = sqlx::query(&format!("DELETE FROM flight_log {JUNK_WHERE}"))
        .execute(pool)
        .await?;
    cascade_after_delete(pool).await;
    Ok(r.rows_affected())
}

const JUNK_WHERE: &str = r#"
        WHERE (
                source IS NOT 'msfs-logbook'
                AND ABS(origin_lat) < 0.01 AND ABS(origin_lon) < 0.01
              )
           OR (
                source IS NOT 'msfs-logbook'
                AND ABS(origin_lat) < 0.01 AND ABS(origin_lon - 90) < 0.01
                AND ended_at IS NOT NULL
                AND COALESCE(flight_time_s, 0) < 900
              )
           OR (
                origin_icao IS NULL
                AND COALESCE(distance_nm, 0) < 2
                AND COALESCE(flight_time_s, 0) < 60
                AND ended_at IS NOT NULL
              )
        "#;

/// Looks up the airport in `airports` whose haversine distance to the
/// point is minimal and < `NEAREST_THRESHOLD_NM`. SQLite has no native
/// trig; we pre-filter with a rectangular bounding box and
/// then haversine in Rust. Returns coordinates so the caller
/// can compute bearing/offset if needed.
pub async fn nearest_airport_with_coords(
    pool: &SqlitePool,
    lat: f64,
    lon: f64,
) -> anyhow::Result<Option<NearestAirportFull>> {
    let lat_margin = 10.0 / 60.0;
    let lon_margin = (10.0 / 60.0) / lat.to_radians().cos().abs().max(0.01);
    let rows: Vec<(String, String, f64, f64)> = sqlx::query_as(
        r#"
        SELECT icao, name, latitude, longitude
        FROM airports
        WHERE latitude  BETWEEN ?1 AND ?2
          AND longitude BETWEEN ?3 AND ?4
        "#,
    )
    .bind(lat - lat_margin)
    .bind(lat + lat_margin)
    .bind(lon - lon_margin)
    .bind(lon + lon_margin)
    .fetch_all(pool)
    .await?;
    let best = rows
        .into_iter()
        .map(|(icao, name, alat, alon)| {
            let d = haversine_nm(lat, lon, alat, alon);
            (icao, name, alat, alon, d)
        })
        .filter(|(_, _, _, _, d)| *d < NEAREST_THRESHOLD_NM)
        .min_by(|a, b| a.4.partial_cmp(&b.4).unwrap_or(std::cmp::Ordering::Equal));
    Ok(best.map(|(icao, name, latitude, longitude, _)| NearestAirportFull {
        icao,
        name,
        latitude,
        longitude,
    }))
}

/// Initial bearing (great circle) in degrees [0, 360) from
/// (lat1,lon1) toward (lat2,lon2). 0° = north, 90° = east, etc.
fn bearing_deg(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> f64 {
    let phi1 = lat1.to_radians();
    let phi2 = lat2.to_radians();
    let dlmd = (lon2 - lon1).to_radians();
    let y = dlmd.sin() * phi2.cos();
    let x = phi1.cos() * phi2.sin() - phi1.sin() * phi2.cos() * dlmd.cos();
    let theta = y.atan2(x).to_degrees();
    (theta + 360.0) % 360.0
}

/// Haversine in nautical miles — Earth radius 3440.065 nm.
pub fn haversine_nm(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> f64 {
    let r = 3440.065_f64;
    let phi1 = lat1.to_radians();
    let phi2 = lat2.to_radians();
    let dphi = (lat2 - lat1).to_radians();
    let dlmd = (lon2 - lon1).to_radians();
    let a = (dphi / 2.0).sin().powi(2)
        + phi1.cos() * phi2.cos() * (dlmd / 2.0).sin().powi(2);
    let c = 2.0 * a.sqrt().atan2((1.0 - a).sqrt());
    r * c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn haversine_known_distance() {
        // EBBR (50.901, 4.484) → LEMD (40.471, -3.564) ~ 720 nm
        let d = haversine_nm(50.901, 4.484, 40.471, -3.564);
        assert!(
            (d - 720.0).abs() < 25.0,
            "haversine EBBR-LEMD = {d} nm (esperado ~720)"
        );
    }

    #[test]
    fn haversine_zero_for_same_point() {
        let d = haversine_nm(40.0, -73.0, 40.0, -73.0);
        assert!(d < 0.0001);
    }
}

#[cfg(test)]
mod limbo_tests {
    use super::*;

    #[test]
    fn the_loading_positions_are_not_real() {
        assert!(is_limbo(0.0, 0.0));
        assert!(is_limbo(-2.1556896488427017e-7, 90.00032277330374), "the MSFS 2024 one");
        assert!(is_limbo(f64::NAN, 10.0));
        assert!(is_limbo(10.0, f64::INFINITY));
    }

    #[test]
    fn real_positions_are_kept() {
        assert!(!is_limbo(51.1283, -114.0094), "CYYC");
        assert!(!is_limbo(0.0, 89.9), "near the point but not on it");
        assert!(!is_limbo(0.02, 90.0));
        assert!(!is_limbo(0.0, -90.0));
        assert!(!is_limbo(0.04, 32.44), "Entebbe, casi en el ecuador");
    }

    async fn flight(pool: &SqlitePool, lat: f64, lon: f64, icao: Option<&str>, source: &str, secs: i64) -> i64 {
        sqlx::query(
            "INSERT INTO flight_log (started_at, ended_at, origin_lat, origin_lon, origin_icao, flight_time_s, source)
             VALUES ('2026-11-05T04:37:04Z', '2026-11-05T04:42:20Z', ?1, ?2, ?3, ?4, ?5)",
        )
        .bind(lat)
        .bind(lon)
        .bind(icao)
        .bind(secs)
        .bind(source)
        .execute(pool)
        .await
        .unwrap()
        .last_insert_rowid()
    }

    /// Flight 290 of the real test: origin at the loading position, with no
    /// airports and with 316 s, so the other criterion didn't catch it. A
    /// long one from there is a real flight that started with the glitch: it stays.
    #[tokio::test]
    async fn the_startup_cleanup_removes_only_the_loading_ghost() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();

        let ghost = flight(&pool, -2.1556896488427017e-7, 90.00032277330374, None, "simconnect", 316).await;
        let normal = flight(&pool, 45.3225, -75.6692, Some("CYOW"), "simconnect", 316).await;
        let imported = flight(&pool, 0.0, 90.0, Some("KJFK"), "msfs-logbook", 316).await;
        let equator = flight(&pool, 0.04, 32.44, Some("HUEN"), "simconnect", 316).await;
        let flown = flight(&pool, -2.1556896488427017e-7, 90.00032277330374, None, "simconnect", 14_100).await;

        assert_eq!(delete_junk_flights(&pool).await.unwrap(), 1);

        let left: Vec<i64> = sqlx::query_scalar("SELECT id FROM flight_log ORDER BY id")
            .fetch_all(&pool)
            .await
            .unwrap();
        assert!(!left.contains(&ghost));
        assert_eq!(left, vec![normal, imported, equator, flown]);
    }
}

#[cfg(test)]
mod insight_tests {
    use super::*;

    /// (26/10) The card of a destination: only its flights; an fpm of 0 (unmeasured)
    /// doesn't count and one saved as positive is read as negative.
    #[tokio::test]
    async fn a_destination_insight_counts_only_its_flights() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();
        for (at, dest, fpm, reg) in [
            ("2026-10-10T10:00:00Z", "KJFK", 0, "N1"),
            ("2026-10-11T10:00:00Z", "KJFK", 150, "N1"),
            ("2026-10-12T10:00:00Z", "KBOS", -90, "N2"),
        ] {
            sqlx::query(
                "INSERT INTO flight_log (started_at, ended_at, origin_lat, origin_lon, origin_icao, destination_icao,
                    aircraft_registration, aircraft_model, airline_icao, landing_fpm, distance_nm)
                 VALUES (?1, ?1, 0, 0, 'KATL', ?2, ?3, 'A320', 'DAL', ?4, 600)",
            )
            .bind(at)
            .bind(dest)
            .bind(reg)
            .bind(fpm)
            .execute(&pool)
            .await
            .unwrap();
        }
        let filter = InsightFilter { kind: "airports".into(), key: None, icaos: vec!["kjfk".into()] };
        let i = hangar_insight(&pool, &filter).await.unwrap();
        assert_eq!(i.flights, 2);
        assert_eq!((i.best_fpm, i.avg_fpm), (Some(-150), Some(-150.0)));
        assert_eq!(i.total_nm, 1200.0);
        assert_eq!(i.aircraft.len(), 1, "only N1 flew to KJFK");
        assert_eq!(i.origins[0].code.as_deref(), Some("KATL"));
        assert_eq!(i.recent[0].started_at, "2026-10-11T10:00:00Z", "most recent first");
    }
}

#[cfg(test)]
mod interrupted_tests {
    use super::*;

    /// (#11) The sim ended mid-flight: the open flight is offered with the
    /// incomplete ones right away, and no longer once it is forgotten.
    #[tokio::test]
    async fn an_interrupted_open_flight_is_listed_until_cleared() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();
        let open = sqlx::query(
            "INSERT INTO flight_log (started_at, origin_lat, origin_lon, origin_icao, source)
             VALUES ('2026-12-02T21:58:00Z', 51.13, -114.01, 'CYYC', 'simconnect')",
        )
        .execute(&pool)
        .await
        .unwrap()
        .last_insert_rowid();
        let ids = |rows: Vec<FlightLogEntry>| rows.into_iter().map(|r| r.id).collect::<Vec<_>>();

        assert!(list_unacked_partial(&pool).await.unwrap().is_empty(), "open flights are not incomplete");
        mark_interrupted(&pool, open).await.unwrap();
        assert_eq!(interrupted_flight(&pool).await, Some(open));
        assert_eq!(ids(list_unacked_partial(&pool).await.unwrap()), vec![open]);

        clear_interrupted(&pool).await.unwrap();
        assert_eq!(interrupted_flight(&pool).await, None);
        assert!(list_unacked_partial(&pool).await.unwrap().is_empty(), "resumed: gone from the notice");

        // Kept: closed as partial, then completed; never listed twice.
        mark_interrupted(&pool, open).await.unwrap();
        close_flight_as_partial(&pool, open).await.unwrap();
        assert_eq!(ids(list_unacked_partial(&pool).await.unwrap()), vec![open]);
        keep_partial_flight(&pool, open).await.unwrap();
        assert!(list_unacked_partial(&pool).await.unwrap().is_empty());
    }
}

#[cfg(test)]
mod sim_rate_tests {
    use super::*;

    /// (#32) The flight keeps the highest time acceleration it was flown at.
    #[tokio::test]
    async fn the_highest_sim_rate_is_kept() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO flight_log (started_at, origin_lat, origin_lon) VALUES ('2026-12-05T10:00:00Z', 0, 0) RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        let rate = |pool: SqlitePool| async move {
            sqlx::query_scalar::<_, Option<f64>>("SELECT max_sim_rate FROM flight_log").fetch_one(&pool).await.unwrap()
        };
        assert_eq!(rate(pool.clone()).await, None, "real time by default");
        note_sim_rate(&pool, id, 4.0).await.unwrap();
        note_sim_rate(&pool, id, 2.0).await.unwrap();
        assert_eq!(rate(pool.clone()).await, Some(4.0));
    }
}

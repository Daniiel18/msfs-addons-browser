import { motion } from "framer-motion";
import { Plane, Radio } from "lucide-react";
import { useFlightLogStore } from "../stores/useFlightLogStore";
import { useSimBriefStore } from "../stores/useSimBriefStore";
import { useUnits } from "../lib/units";
import type { FlightStatus, SimBriefFlight } from "../lib/types";

/**
 * "Flying now" badge — visible in the header when MSFS
 * is running. Three levels of information depending on what
 * we have available:
 *
 *   1. **SimConnect active** (best case): `Radio` icon + granular
 *      status ("Cruise", "Taxi out", "Deboarding"…). In flight it
 *      shows: ORIG → DEST · 234nm · ETA 12:34 · FL340 · 456kt.
 *      On the ground it shows: ORIG → DEST · Gate A34 · phase label.
 *   2. **MSFS process + OFP**: `Plane` icon + the plan's ICAOs.
 *   3. **Process only**: "MSFS · no recent OFP".
 *
 * (v3.0.0) Refactor: shows ETA + FL + GS + remaining NM when
 * the SimBrief OFP matches the flight in progress. The distance
 * and ETA are computed client-side from the current position to the OFP's
 * destinationLat/Lon.
 */
export function FlyingNowBadge() {
  const status = useFlightLogStore((s) => s.status);
  const flights = useSimBriefStore((s) => s.flights);
  // (v3.28.0 P7.11) Reactive units. Hook BEFORE any return.
  const u = useUnits();

  // (v3.4.13) Reinforced guard: besides simRunning, we require
  // that the watcher has already resolved the aircraft's real position
  // (currentAirportIcao). Before, the badge rendered while
  // MSFS was in the main menu → senseless tooltip and label.
  if (!status || !status.simRunning) return null;
  const live = status.simconnectConnected;
  if (live && !status.currentAirportIcao && !status.originIcao) {
    return null;
  }
  const { matchedOfp, effectiveOrigin, effectiveDestination } = effectiveRoute(
    status,
    flights,
  );
  const hasFullPlan = !!effectiveOrigin && !!effectiveDestination;
  const hasFlight = hasFullPlan;
  const phase = phaseDisplay(status.phaseLabel);

  // Remaining NM from the current position to the OFP's destination.
  const nmRemaining = (() => {
    if (!live) return null;
    if (status.currentLat == null || status.currentLon == null) return null;
    if (!matchedOfp) return null;
    return haversineNm(
      status.currentLat,
      status.currentLon,
      matchedOfp.destinationLat,
      matchedOfp.destinationLon,
    );
  })();

  // ETA to the destination in HH:MM format (LOCAL time of the user's PC).
  // Uses current GS and remaining NM. If gs < 30kt or we are on the ground,
  // it shows no ETA. Change v3.5.0 — before it was UTC with a "Z" suffix.
  const etaLocal = (() => {
    if (nmRemaining == null) return null;
    if (status.currentGroundSpeedKt == null) return null;
    if (status.currentGroundSpeedKt < 30) return null;
    const hours = nmRemaining / status.currentGroundSpeedKt;
    const arrivalMs = Date.now() + hours * 3_600_000;
    const date = new Date(arrivalMs);
    const hh = date.getHours().toString().padStart(2, "0");
    const mm = date.getMinutes().toString().padStart(2, "0");
    return `${hh}:${mm}`;
  })();

  // FL (flight level): altitude in hundreds of feet, rounded.
  // Only applies > FL100; below that we show raw altitude.
  const flText = (() => {
    if (status.currentAltFt == null) return null;
    if (status.currentAltFt >= 10_000) {
      const fl = Math.round(status.currentAltFt / 100);
      return `FL${fl.toString().padStart(3, "0")}`;
    }
    // (v3.28.0 P7.11) Below FL100 we show raw altitude in the chosen
    // unit (ft or m). FL is universal (hundreds of feet) and doesn't change.
    return `${Math.round(u.conv.altitude(status.currentAltFt)).toLocaleString("en-US")}${u.unit.altitude}`;
  })();

  const gsFmt =
    status.currentGroundSpeedKt != null && status.currentGroundSpeedKt > 0
      ? `${Math.round(u.conv.speed(status.currentGroundSpeedKt))}${u.unit.speed}`
      : null;

  const onGround = !!status.onGround;
  const showGate = onGround && status.currentGate;

  // (v3.4.13) More informative tooltip + uses effective* instead of
  // the raw fields.
  const tooltip = live
    ? `SimConnect · ${phase.long}${
        effectiveOrigin && effectiveDestination
          ? ` · ${effectiveOrigin} → ${effectiveDestination}`
          : effectiveOrigin
            ? ` · AT ${effectiveOrigin}`
            : ""
      }${flText ? ` · ${flText}` : ""}${
        gsFmt ? ` · ${gsFmt}` : ""
      }${onGround ? " · on ground" : " · airborne"}`
    : hasFullPlan
      ? `MSFS detected (process) · SimBrief: ${effectiveOrigin} → ${effectiveDestination}`
      : effectiveOrigin
        ? `MSFS detected · AT ${effectiveOrigin}`
        : "MSFS detected but no recent OFP and SimConnect is not connected";

  return (
    <motion.div
      initial={{ opacity: 0, scale: 0.95 }}
      animate={{ opacity: 1, scale: 1 }}
      transition={{ duration: 0.2 }}
      className={`inline-flex items-center gap-2 rounded-lg border px-3 py-1.5 text-xs font-medium ${phase.toneClass}`}
      title={tooltip}
    >
      <motion.span
        animate={{ opacity: [0.4, 1, 0.4] }}
        transition={{ duration: 1.6, repeat: Infinity }}
        className={`inline-block h-1.5 w-1.5 rounded-full ${phase.dotClass}`}
      />
      {live ? (
        <Radio className="h-3.5 w-3.5" />
      ) : (
        <Plane className="h-3.5 w-3.5" />
      )}
      {/* (v3.4.13) We show effective ones: origin whenever it exists,
          destination if the OFP matches OR the watcher knows it. */}
      {effectiveOrigin && effectiveDestination ? (
        <span className="font-mono">
          {effectiveOrigin}
          <span className={`mx-1.5 ${phase.arrowClass}`}>→</span>
          {effectiveDestination}
        </span>
      ) : effectiveOrigin ? (
        <span className="font-mono">AT {effectiveOrigin}</span>
      ) : (
        <span>{live ? phase.short : "MSFS · no OFP"}</span>
      )}

      {/* On the ground: gate + phase label. */}
      {live && hasFlight && showGate && (
        <span className={`font-mono text-[10px] ${phase.subClass}`}>
          · {status.currentGate}
        </span>
      )}
      {live && hasFlight && phase.short && (
        <span className={`text-[10px] uppercase tracking-wide ${phase.subClass}`}>
          · {phase.short}
        </span>
      )}

      {/* In flight: remaining NM + ETA. */}
      {live && nmRemaining != null && !onGround && (
        <span className={`font-mono text-[10px] ${phase.subClass}`}>
          · {Math.round(u.conv.distance(nmRemaining))}{u.unit.distance}
        </span>
      )}
      {live && etaLocal && !onGround && (
        <span className={`font-mono text-[10px] ${phase.subClass}`}>
          · ETA {etaLocal}
        </span>
      )}

      {/* Always (live): FL + GS. */}
      {live && flText && (
        <span className={`font-mono text-[10px] ${phase.subClass}`}>
          · {flText}
        </span>
      )}
      {live && gsFmt && (
        <span className={`font-mono text-[10px] ${phase.subClass}`}>
          · {gsFmt}
        </span>
      )}

      {/* Without SimConnect: total distance of the plan. */}
      {!live && status.distanceNm != null && hasFlight && (
        <span className="text-[10px] text-emerald-300/70">
          · {Math.round(u.conv.distance(status.distanceNm))}{u.unit.distance}
        </span>
      )}
    </motion.div>
  );
}

/** Great-circle distance in nautical miles. */
function haversineNm(
  lat1: number,
  lon1: number,
  lat2: number,
  lon2: number,
): number {
  const R = 3440.065; // Earth radius in NM
  const toRad = (d: number) => (d * Math.PI) / 180;
  const dLat = toRad(lat2 - lat1);
  const dLon = toRad(lon2 - lon1);
  const a =
    Math.sin(dLat / 2) ** 2 +
    Math.cos(toRad(lat1)) * Math.cos(toRad(lat2)) * Math.sin(dLon / 2) ** 2;
  return 2 * R * Math.asin(Math.sqrt(a));
}

/**
 * Effective route of the flight in progress. (Redesign F2) Extracted from the badge
 * so the "Current flight" card on Home shows the same.
 *
 * (v3.4.13) SimBrief OFP match — we accept a match against the watcher's
 * `originIcao` (post-OUT) or `currentAirportIcao` (preflight). This makes
 * the destination appear even before firing the OUT.
 *   · origin — priority: status.originIcao (watcher detected OUT)
 *     > currentAirportIcao (aircraft spawned, still no OUT).
 *   · destination — priority: status.destinationIcao (rare in preflight)
 *     > matchedOfp.destinationIcao (the most common). If there is no OFP that
 *     matches and the aircraft isn't in flight, the destination stays null and
 *     we show only "AT KATL".
 */
export function effectiveRoute(
  status: FlightStatus,
  flights: SimBriefFlight[],
): {
  matchedOfp: SimBriefFlight | null;
  effectiveOrigin: string | null;
  effectiveDestination: string | null;
} {
  const matchedOfp = (() => {
    if (!flights.length) return null;
    const sorted = [...flights].sort((a, b) => {
      const aTs = a.generatedAt ? parseInt(a.generatedAt, 10) : 0;
      const bTs = b.generatedAt ? parseInt(b.generatedAt, 10) : 0;
      return bTs - aTs;
    });
    const watcherOrigin = status.originIcao || status.currentAirportIcao;
    if (!watcherOrigin) return null;
    return sorted.find((f) => f.originIcao === watcherOrigin) ?? null;
  })();
  const effectiveOrigin =
    status.originIcao ?? status.currentAirportIcao ?? null;
  const effectiveDestination =
    status.destinationIcao ?? matchedOfp?.destinationIcao ?? null;
  return { matchedOfp, effectiveOrigin, effectiveDestination };
}

/**
 * Translates the backend's `phaseLabel` to a friendly display + a color
 * palette suited to each phase. By default (no phase or
 * process-only fallback) it uses the original green palette.
 */
export function phaseDisplay(phase: string | null): {
  short: string;
  long: string;
  toneClass: string;
  dotClass: string;
  arrowClass: string;
  subClass: string;
} {
  // Palettes: sky (on the ground, preparing) / emerald (actively flying) /
  // amber (taxi, transitions) / slate (preflight/deboarding).
  const palettes = {
    slate: {
      toneClass: "border-slate-600/60 bg-slate-700/30 text-slate-200",
      dotClass: "bg-slate-300",
      arrowClass: "text-slate-400",
      subClass: "text-slate-400",
    },
    sky: {
      toneClass: "border-sky-400/60 bg-sky-500/15 text-sky-100",
      dotClass: "bg-sky-300",
      arrowClass: "text-sky-400",
      subClass: "text-sky-300/80",
    },
    amber: {
      toneClass: "border-amber-400/60 bg-amber-500/15 text-amber-100",
      dotClass: "bg-amber-300",
      arrowClass: "text-amber-400",
      subClass: "text-amber-300/80",
    },
    emerald: {
      toneClass: "border-emerald-400/60 bg-emerald-500/15 text-emerald-100",
      dotClass: "bg-emerald-300",
      arrowClass: "text-emerald-400",
      subClass: "text-emerald-300/80",
    },
  };

  // (v2.2.0) Labels in ENGLISH — explicit user request "All
  // absolutely all labels must be in English".
  switch (phase) {
    case "preflight":
      return { short: "Pre-flight", long: "Pre-flight (cold and dark)", ...palettes.slate };
    case "engine_running":
      return { short: "Engines on", long: "Engines running at gate", ...palettes.sky };
    case "pushback":
      return { short: "Pushback", long: "Pushback in progress", ...palettes.amber };
    case "taxi_out":
      return { short: "Taxi out", long: "Taxi to runway", ...palettes.amber };
    case "takeoff":
      return { short: "Takeoff", long: "Takeoff roll", ...palettes.emerald };
    case "climbing":
      return { short: "Climbing", long: "Climbing", ...palettes.emerald };
    case "cruise":
      return { short: "Cruise", long: "Cruise", ...palettes.emerald };
    case "descent":
      return { short: "Descent", long: "Descending", ...palettes.emerald };
    case "approach":
      return { short: "Approach", long: "Final approach", ...palettes.emerald };
    case "landed_rollout":
      return { short: "Landing", long: "Landing roll-out", ...palettes.amber };
    case "taxi_in":
      return { short: "Taxi in", long: "Taxi to gate", ...palettes.amber };
    case "parking":
      return { short: "At gate", long: "At gate", ...palettes.sky };
    case "deboarding":
      return { short: "Deboarding", long: "Deboarding (engines off)", ...palettes.sky };
    default:
      return { short: "Flying", long: "Flight active", ...palettes.emerald };
  }
}

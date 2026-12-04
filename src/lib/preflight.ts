import { sceneriesFor, type NeedRow } from "./dispatch";
import { gsxStatusFor } from "./gsxStatus";
import { airacAddonList, airacCycleLabel, airacStaleAddons } from "../stores/useAiracUpdateStore";
import type {
  GsxLocalProfile,
  AiracUpdateInfo,
  AircraftLocation,
  AvailableUpdate,
  CommunityPackage,
  FerryQuote,
  FlightStatus,
  GsxProfileUpdate,
  SimBriefFlight,
} from "./types";

/**
 * (v6.2.26 / R3) Pure logic of the "Ready to fly?" pre-flight check.
 *
 * It cross-checks the next flight (latest SimBrief OFP, or the sim's live
 * origin/destination) with what the user has installed and up to date:
 *   · departure/arrival scenery installed, enabled and with no pending update
 *   · current AIRAC
 *   · MSFS open
 *
 * It returns a list of typed checks; the component resolves i18n and
 * the actions (enable package, search scenery, update AIRAC…).
 * Keeping this separate from the render makes it testable and avoids duplicating
 * the ICAO↔package heuristic.
 */

export type CheckStatus = "ok" | "warn" | "info";

/** Action suggested by a check with a problem. The modal runs it. */
export type PreflightAction =
  | { kind: "search"; icao: string }
  // (03/11) Stage 8: search flightsim.to for the missing livery.
  | { kind: "livery-search"; registration: string }
  | { kind: "enable"; folderName: string }
  | { kind: "gsx"; icao: string }
  | { kind: "gsx-update"; icao: string; link: string }
  | { kind: "airac" }
  | { kind: "hangar"; registration: string; sub?: "status" | "cockpit" | "cabin" | "flights" }
  // (v8.3 · Stage 6.1) Transfer of the aircraft to the plan's origin.
  | { kind: "ferry"; registration: string; toIcao: string; model: string | null; cost: string; duration: string }
  | { kind: "ferry-cancel"; id: number; toIcao: string }
  // (6.2d) Reserve the real aircraft flying now / cancel the reservation.
  | { kind: "reserve"; registration: string }
  | { kind: "reserve-cancel"; id: number };

export interface PreflightCheck {
  id: string;
  status: CheckStatus;
  titleKey: string;
  titleArgs?: Record<string, string>;
  detailKey?: string;
  detailArgs?: Record<string, string>;
  action?: PreflightAction;
  /** i18n label of the action button, if there is an action. */
  actionKey?: string;
  /** ICAO the "use default scenery" bypass applies to (only in
   *  missing/disabled/update scenery checks). When present, the
   *  modal offers a check to skip this item. */
  bypassIcao?: string;
  /** (24/10) Time (ISO) of a countdown after the title (transfer in progress). */
  countdownTo?: string;
}

export interface PreflightRoute {
  originIcao: string;
  originName: string | null;
  destinationIcao: string;
  destinationName: string | null;
  aircraftIcao: string | null;
  /** true if the route comes from the SimBrief OFP; false if from the live sim. */
  fromPlan: boolean;
}

export interface PreflightInput {
  /** Most recent SimBrief OFP (or null). */
  plan: SimBriefFlight | null;
  /** Live state of the sim/watcher (or null). */
  status: FlightStatus | null;
  packages: CommunityPackage[];
  airac: AiracUpdateInfo | null;
  updates: AvailableUpdate[];
  /** ICAOs with an installed GSX profile. If empty, it is assumed that the
   *  user does not use GSX and the GSX checks are SKIPPED. */
  gsxInstalledIcaos?: Set<string>;
  /** (v6.2.44) Installed GSX profiles WITH an update available (upper
   *  ICAO → info with the profile link on flightsim.to). */
  gsxUpdates?: Map<string, GsxProfileUpdate>;
  /** ICAOs marked as "I'll use the default scenery": their scenery checks
   *  are considered resolved (bypass). */
  bypass?: Set<string>;
  /** (19/10) Dispatch of the plan's aircraft (TechLog or SimFleet's Tech Log). */
  maintenance?: PreflightMaintenance | null;
  /** (v8.3) Where the plan's aircraft is and how much it would cost to move it. */
  fleet?: PreflightFleet | null;
  /** (03/11) The livery with the OFP's registration. */
  livery?: NeedRow | null;
  /** (05/11) Airports with more than one scenery turned on. */
  duplicates?: Map<string, CommunityPackage[]>;
  /** (05/11) Airports that the simulator itself brings detailed. */
  simAirports?: Set<string>;
  /** (05/11) GSX profiles on disk. */
  gsxProfiles?: GsxLocalProfile[];
}

export interface PreflightFleet {
  registration: string;
  model: string | null;
  location: AircraftLocation;
  /** Transfer from where it is to `origin` (null if not needed or it
   *  could not be computed). */
  quote: FerryQuote | null;
  origin: string | null;
}

/** "1 h 05 min" / "45 min". */
export function fmtFerryDuration(minutes: number): string {
  const m = Math.max(0, Math.round(minutes));
  const h = Math.floor(m / 60);
  const rest = m % 60;
  return h > 0 ? `${h} h ${String(rest).padStart(2, "0")} min` : `${rest} min`;
}

/** "$13,120" (USD with no decimals, like Finances). */
export function fmtFerryCost(usd: number): string {
  return new Intl.NumberFormat("en-US", {
    style: "currency",
    currency: "USD",
    maximumFractionDigits: 0,
  }).format(usd);
}

/** "23 oct, 14:30" (short date + local time). */
function fmtDayClock(iso: string): string {
  const d = new Date(iso);
  return isNaN(d.getTime())
    ? ""
    : d.toLocaleString([], { day: "2-digit", month: "short", hour: "2-digit", minute: "2-digit" });
}

export interface PreflightMaintenance {
  registration: string;
  appName: string;
  /** "GO" | "GO_MEL" | "NO_GO" */
  status: string;
  reasons: string[];
  /** (01/11) Stage 5a: seats and blocked seats ("12C"…). */
  seats?: { total: number; blocked: string[] } | null;
}

/** (v6.2.37 B3) Is `iso` from the flight's "day"? Robust against time
 *  zones / midnight: accepts if it is the SAME local day OR falls within
 *  the last 12 h (and no more than 6 h in the future). An OFP from days ago
 *  is out; one from "today" generated just before/after midnight
 *  is not lost to the TZ. */
function isRecentPlan(iso: string | null | undefined): boolean {
  if (!iso) return false;
  const t = Date.parse(iso);
  if (!Number.isFinite(t)) return false;
  const d = new Date(t);
  const now = new Date();
  const sameLocalDay =
    d.getFullYear() === now.getFullYear() &&
    d.getMonth() === now.getMonth() &&
    d.getDate() === now.getDate();
  if (sameLocalDay) return true;
  const deltaMs = now.getTime() - t;
  return deltaMs >= -6 * 3600_000 && deltaMs < 12 * 3600_000;
}

/** OFP of the most recent DAY (by generation/fetch). The pre-flight only
 *  considers the day's plan, not one from days ago. `null` if there is none. */
export function pickTodayPlan(flights: SimBriefFlight[]): SimBriefFlight | null {
  const today = flights.filter(
    (f) => isRecentPlan(f.generatedAt) || isRecentPlan(f.fetchedAt),
  );
  if (today.length === 0) return null;
  return [...today].sort((a, b) =>
    (b.generatedAt ?? b.fetchedAt ?? "").localeCompare(
      a.generatedAt ?? a.fetchedAt ?? "",
    ),
  )[0];
}

/** (04/12) What Launch does on its own before opening the sim (#24). */
export interface LaunchPrep {
  /** The aircraft is elsewhere: order its transfer to the origin. */
  ferry?: { registration: string; toIcao: string; model: string | null; cost: string; duration: string };
  /** A real aircraft whose real flights could move it: reserve it. */
  reserve?: string;
}

export interface PreflightResult {
  route: PreflightRoute | null;
  checks: PreflightCheck[];
  launchPrep: LaunchPrep;
  /** Number of checks in "warn" state (actionable). */
  issues: number;
  /** true if there is no warn at all: all ready. */
  ready: boolean;
}

function pickRoute(
  plan: SimBriefFlight | null,
  status: FlightStatus | null,
): PreflightRoute | null {
  if (plan) {
    return {
      originIcao: plan.originIcao,
      originName: plan.originName,
      destinationIcao: plan.destinationIcao,
      destinationName: plan.destinationName,
      aircraftIcao: plan.aircraftIcao,
      fromPlan: true,
    };
  }
  if (status?.originIcao && status?.destinationIcao) {
    return {
      originIcao: status.originIcao,
      originName: status.originName,
      destinationIcao: status.destinationIcao,
      destinationName: status.destinationName,
      aircraftIcao: status.aircraftIcao,
      fromPlan: false,
    };
  }
  return null;
}

export function computePreflight(input: PreflightInput): PreflightResult {
  const { plan, status, packages, airac, updates } = input;
  const bypass = input.bypass ?? new Set<string>();
  const gsxIcaos = input.gsxInstalledIcaos ?? new Set<string>();
  const gsxEnabled = gsxIcaos.size > 0;
  const gsxUpdatesMap =
    input.gsxUpdates ?? new Map<string, GsxProfileUpdate>();
  const checks: PreflightCheck[] = [];
  const launchPrep: LaunchPrep = {};
  const route = pickRoute(plan, status);

  // 1. Flight plan.
  if (route) {
    checks.push({
      id: "plan",
      status: "ok",
      titleKey: "preflight.check.plan_ok",
      titleArgs: { orig: route.originIcao, dest: route.destinationIcao },
    });
  } else {
    checks.push({
      id: "plan",
      status: "info",
      titleKey: "preflight.check.plan_none",
      detailKey: "preflight.check.plan_none_hint",
    });
  }

  // 1b. (19/10) Aircraft maintenance: with NO-GO it is not dispatched.
  const mx = input.maintenance;
  if (mx) {
    const detailArgs = { reason: mx.reasons[0] ?? "", app: mx.appName };
    if (mx.status === "NO_GO") {
      checks.push({
        id: "mx",
        status: "warn",
        titleKey: "preflight.check.mx_nogo",
        titleArgs: { reg: mx.registration, n: String(mx.reasons.length) },
        detailKey: "preflight.check.mx_detail",
        detailArgs,
        action: { kind: "hangar", registration: mx.registration },
        actionKey: "preflight.action.hangar",
      });
    } else if (mx.status === "GO_MEL") {
      checks.push({
        id: "mx",
        status: "info",
        titleKey: "preflight.check.mx_mel",
        titleArgs: { reg: mx.registration },
        detailKey: "preflight.check.mx_detail",
        detailArgs,
      });
    } else {
      checks.push({
        id: "mx",
        status: "ok",
        titleKey: "preflight.check.mx_go",
        titleArgs: { reg: mx.registration },
      });
    }
  }

  // 1b'. (01/11) Stage 5a: blocked seats against the OFP's passengers
  // (user's decision: warn if the OFP carries more than the free ones).
  const seats = mx?.seats;
  if (mx && seats && seats.total > 0 && seats.blocked.length > 0) {
    const free = Math.max(0, seats.total - seats.blocked.length);
    const pax = plan?.paxCount ?? null;
    const over = pax != null && pax > free;
    checks.push({
      id: "seats",
      status: over ? "warn" : "ok",
      titleKey: over ? "preflight.check.seats_over" : "preflight.check.seats_ok",
      titleArgs: { n: String(seats.blocked.length), pax: String(pax ?? 0), free: String(free) },
      detailKey: "preflight.check.seats_detail",
      detailArgs: { seats: seats.blocked.slice(0, 8).join(", "), app: mx.appName, total: String(seats.total) },
      ...(over
        ? { action: { kind: "hangar" as const, registration: mx.registration, sub: "cabin" as const }, actionKey: "preflight.action.cabin" }
        : {}),
    });
  }

  // 1c. (v8.3) Aircraft location: if it is at an airport other than the origin,
  // the transfer is offered (if you fly anyway, it is charged when the flight closes).
  const fl = input.fleet;
  if (fl && route && !fl.location.inFlight) {
    const orig = route.originIcao.toUpperCase();
    const loc = fl.location;
    const reg = fl.registration;
    const ferry =
      loc.ferry && Date.parse(loc.ferry.arrivesAt) > Date.now() ? loc.ferry : null;
    const res = loc.reservation;
    // (6.2d) The real aircraft is flying now: it cannot be transferred; it gets reserved.
    const airborne = !!loc.live?.airborne && !(res && res.landedIcao);
    // (04/12) Launch reserves only what real flights could move, and once.
    if (!res && (airborne || !!loc.icao24)) launchPrep.reserve = reg;
    if (airborne && !res) {
      checks.push({
        id: "ferry",
        status: "warn",
        titleKey: "preflight.check.ferry_airborne",
        titleArgs: { reg, cs: loc.live?.callsign ?? "?" },
        detailKey: "preflight.check.ferry_airborne_detail",
        action: { kind: "reserve", registration: reg },
        actionKey: "preflight.action.reserve",
      });
    } else if (res && res.airborne && !res.landedIcao) {
      checks.push({
        id: "ferry",
        status: "info",
        titleKey: "preflight.check.reserved_airborne",
        titleArgs: { reg },
        detailKey: "preflight.check.reserved_detail",
        detailArgs: { until: fmtDayClock(res.expiresAt) },
        action: { kind: "reserve-cancel", id: res.id },
        actionKey: "preflight.action.reserve_cancel",
      });
    } else if (ferry) {
      const toOrigin = ferry.toIcao === orig;
      checks.push({
        id: "ferry",
        status: toOrigin ? "info" : "warn",
        titleKey: toOrigin
          ? "preflight.check.ferry_enroute"
          : "preflight.check.ferry_enroute_other",
        titleArgs: { reg, to: ferry.toIcao, orig },
        countdownTo: ferry.arrivesAt,
        detailKey: "preflight.check.ferry_enroute_detail",
        detailArgs: { cost: fmtFerryCost(ferry.costTotal) },
        action: { kind: "ferry-cancel", id: ferry.id, toIcao: ferry.toIcao },
        actionKey: "preflight.action.ferry_cancel",
      });
    } else if (loc.icao === orig) {
      checks.push({
        id: "ferry",
        status: "ok",
        titleKey: "preflight.check.ferry_here",
        titleArgs: { reg, icao: orig },
      });
    } else if (loc.icao) {
      const q = fl.origin === orig ? fl.quote : null;
      checks.push({
        id: "ferry",
        status: "warn",
        // (6.2d) If a real flight moved it, this is stated.
        titleKey: loc.real ? "preflight.check.ferry_needed_real" : "preflight.check.ferry_needed",
        titleArgs: { reg, at: loc.icao, orig },
        detailKey: q ? "preflight.check.ferry_needed_detail" : "preflight.check.ferry_no_quote",
        detailArgs: q
          ? { duration: fmtFerryDuration(q.arriveMinutes ?? q.blockMinutes), cost: fmtFerryCost(q.costTotal) }
          : undefined,
        action: q
          ? {
              kind: "ferry",
              registration: reg,
              toIcao: orig,
              model: fl.model,
              cost: fmtFerryCost(q.costTotal),
              duration: fmtFerryDuration(q.arriveMinutes ?? q.blockMinutes),
            }
          : undefined,
        actionKey: q ? "preflight.action.ferry" : undefined,
      });
      if (q) {
        launchPrep.ferry = {
          registration: reg,
          toIcao: orig,
          model: fl.model,
          cost: fmtFerryCost(q.costTotal),
          duration: fmtFerryDuration(q.arriveMinutes ?? q.blockMinutes),
        };
      }
    }
    // (6.2d) Active reservation (already on the ground): the aircraft will not move with real flights.
    if (res && !(res.airborne && !res.landedIcao)) {
      checks.push({
        id: "reservation",
        status: "info",
        titleKey: "preflight.check.reserved",
        titleArgs: { reg },
        detailKey: "preflight.check.reserved_detail",
        detailArgs: { until: fmtDayClock(res.expiresAt) },
        action: { kind: "reserve-cancel", id: res.id },
        actionKey: "preflight.action.reserve_cancel",
      });
    }
  }

  const findScenery = (icao: string): CommunityPackage | undefined => {
    const matches = sceneriesFor(icao, packages);
    // We prefer an active one; if all are disabled, we return the
    // first so we can offer "enable".
    return matches.find((p) => p.enabled !== false) ?? matches[0];
  };
  const findUpdate = (icao: string): AvailableUpdate | undefined =>
    updates.find((u) => u.icao.toUpperCase() === icao.toUpperCase());

  // 2 & 3. Departure and arrival scenery.
  const legs: Array<["dep" | "arr", string]> = route
    ? [
        ["dep", route.originIcao],
        ["arr", route.destinationIcao],
      ]
    : [];
  for (const [leg, icao] of legs) {
    const pkg = findScenery(icao);
    const upd = findUpdate(icao);
    // (v6.2.34) Bypass: the user marked "I'll use the default
    // scenery" for this ICAO → we consider the item resolved.
    if (bypass.has(icao.toUpperCase())) {
      checks.push({
        id: `${leg}_scn`,
        status: "ok",
        titleKey: `preflight.check.${leg}_bypass`,
        titleArgs: { icao },
        bypassIcao: icao.toUpperCase(),
      });
    } else if (!pkg && input.simAirports?.has(icao.toUpperCase())) {
      checks.push({
        id: `${leg}_scn`,
        status: "info",
        titleKey: `preflight.check.${leg}_sim`,
        titleArgs: { icao },
        action: { kind: "search", icao },
        actionKey: "preflight.action.download",
      });
    } else if (!pkg) {
      checks.push({
        id: `${leg}_scn`,
        status: "warn",
        titleKey: `preflight.check.${leg}_default`,
        titleArgs: { icao },
        detailKey: "preflight.check.default_hint",
        action: { kind: "search", icao },
        actionKey: "preflight.action.download",
        bypassIcao: icao.toUpperCase(),
      });
    } else if (pkg.enabled === false) {
      checks.push({
        id: `${leg}_scn`,
        status: "warn",
        titleKey: `preflight.check.${leg}_disabled`,
        titleArgs: { icao },
        action: { kind: "enable", folderName: pkg.folderName },
        actionKey: "preflight.action.enable",
        bypassIcao: icao.toUpperCase(),
      });
    } else if (upd) {
      checks.push({
        id: `${leg}_scn`,
        status: "warn",
        titleKey: `preflight.check.${leg}_update`,
        titleArgs: {
          icao,
          from: upd.installedVersion,
          to: upd.latestVersion,
        },
        action: { kind: "search", icao },
        actionKey: "preflight.action.update",
      });
    } else {
      checks.push({
        id: `${leg}_scn`,
        status: "ok",
        titleKey: `preflight.check.${leg}_ok`,
        titleArgs: { icao },
      });
    }

    const duplicate = bypass.has(icao.toUpperCase()) ? undefined : input.duplicates?.get(icao.toUpperCase());
    if (duplicate) {
      checks.push({
        id: `${leg}_dup`,
        status: "warn",
        titleKey: "preflight.check.duplicate",
        titleArgs: { icao, names: duplicate.map((p) => p.title).join(" · ") },
        detailKey: "preflight.check.duplicate_hint",
      });
    }

    // (v6.2.34) GSX: if you use GSX and have the scenery installed but there is NO
    // GSX profile for this airport, we offer to search/download it.
    // It is informative (does not block "ready"), and does not apply if you go default.
    if (
      gsxEnabled &&
      pkg &&
      pkg.enabled !== false &&
      !bypass.has(icao.toUpperCase()) &&
      !gsxIcaos.has(icao.toUpperCase())
    ) {
      checks.push({
        id: `${leg}_gsx`,
        status: "info",
        titleKey: `preflight.check.${leg}_gsx`,
        titleArgs: { icao },
        action: { kind: "gsx", icao },
        actionKey: "preflight.action.gsx",
      });
    }

    // (05/11) Duplicate profile, or one that refers to another scenery.
    if (gsxEnabled && !bypass.has(icao.toUpperCase())) {
      const gsx = gsxStatusFor(icao, sceneriesFor(icao, packages), input.gsxProfiles ?? []);
      if (gsx.status === "duplicate") {
        checks.push({
          id: `${leg}_gsx_dup`,
          status: "info",
          titleKey: "preflight.check.gsx_duplicate",
          titleArgs: { icao, n: String(gsx.profiles.length) },
        });
      } else if (gsx.status === "other_scenery") {
        checks.push({
          id: `${leg}_gsx_other`,
          status: "info",
          titleKey: "preflight.check.gsx_other",
          titleArgs: { icao, dev: gsx.otherDev ?? "" },
        });
      }
    }

    // (v6.2.44) GSX: profile installed BUT with an update available on
    // flightsim.to → info with a link to re-download the new version.
    const gsxUpd = gsxUpdatesMap.get(icao.toUpperCase());
    if (
      gsxEnabled &&
      pkg &&
      pkg.enabled !== false &&
      !bypass.has(icao.toUpperCase()) &&
      gsxIcaos.has(icao.toUpperCase()) &&
      gsxUpd
    ) {
      checks.push({
        id: `${leg}_gsx_upd`,
        status: "info",
        titleKey: `preflight.check.${leg}_gsx_update`,
        titleArgs: { icao, version: gsxUpd.latestVersion ?? "?" },
        action: { kind: "gsx-update", icao, link: gsxUpd.link },
        actionKey: "preflight.action.gsx_update",
      });
    }
  }

  // (03/11) Stage 8: the alternate is informative. Not having its scenery does not
  // count as an item to review; having it turned off offers to enable it.
  if (route?.fromPlan) {
    for (const icao of plan?.alternateIcaos ?? []) {
      const pkg = findScenery(icao);
      checks.push(
        !pkg
          ? { id: `alt_${icao}`, status: "info", titleKey: "preflight.check.alt_default", titleArgs: { icao } }
          : pkg.enabled === false
            ? {
                id: `alt_${icao}`,
                status: "info",
                titleKey: "preflight.check.alt_disabled",
                titleArgs: { icao },
                action: { kind: "enable", folderName: pkg.folderName },
                actionKey: "preflight.action.enable",
              }
            : { id: `alt_${icao}`, status: "ok", titleKey: "preflight.check.alt_ok", titleArgs: { icao } },
      );
    }
  }

  // (03/11) Stage 8: the OFP's livery. It never prevents flying.
  const livery = route?.fromPlan ? input.livery : null;
  if (livery?.code) {
    const reg = livery.code;
    const titleArgs = { reg };
    if (livery.status === "on") {
      checks.push({ id: "livery", status: "ok", titleKey: "preflight.check.livery_ok", titleArgs });
    } else if (livery.status === "turns_on" && livery.pkg) {
      checks.push({
        id: "livery",
        status: "info",
        titleKey: "preflight.check.livery_disabled",
        titleArgs,
        action: { kind: "enable", folderName: livery.pkg.folderName },
        actionKey: "preflight.action.enable",
      });
    } else if (livery.status === "other") {
      checks.push({ id: "livery", status: "info", titleKey: "preflight.check.livery_other", titleArgs });
    } else {
      checks.push({
        id: "livery",
        status: "info",
        titleKey: "preflight.check.livery_missing",
        titleArgs,
        action: { kind: "livery-search", registration: reg },
        actionKey: "preflight.action.search_flightsim",
      });
    }
  }

  // 4. AIRAC.
  if (airac?.hasUpdate) {
    checks.push({
      id: "airac",
      status: "warn",
      titleKey: "preflight.check.airac_stale",
      titleArgs: { cycle: airac.latestCycle ?? "" },
      action: { kind: "airac" },
      actionKey: "preflight.action.airac",
    });
  } else if (airac) {
    checks.push({
      id: "airac",
      status: "ok",
      titleKey: "preflight.check.airac_ok",
      titleArgs: { cycle: airacCycleLabel(airac) },
    });
  }
  // (28/11) An add-on still on an older cycle (PMDG, Fenix, Active Sky…).
  const staleAddons = airacStaleAddons(airac);
  if (staleAddons.length > 0) {
    checks.push({
      id: "airac_addons",
      status: "warn",
      titleKey: "preflight.check.airac_addons_stale",
      titleArgs: { list: airacAddonList(staleAddons) },
      action: { kind: "airac" },
      actionKey: "preflight.action.airac",
    });
  }

  // 5. MSFS open (informational).
  if (status?.simRunning) {
    checks.push({
      id: "sim",
      status: "ok",
      titleKey: "preflight.check.sim_running",
    });
  }

  const issues = checks.filter((c) => c.status === "warn").length;
  return { route, checks, launchPrep, issues, ready: issues === 0 };
}

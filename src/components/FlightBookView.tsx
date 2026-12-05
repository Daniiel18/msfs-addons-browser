import { useEffect, useMemo, useState } from "react";
import { InterruptedFlightBar } from "./FlightSaves";
import { AnimatePresence, motion } from "framer-motion";
import { t, intlLocale } from "../lib/i18n";
import { countryName } from "../lib/countryName";
import {
  AlertCircle,
  ArrowLeft,
  ClipboardCheck,
  Clock,
  Droplet,
  Globe,
  MapPin,
  Package,
  Plane,
  PlaneLanding,
  Ruler,
  Search,
  Share2,
  Swords,
  Trash2,
  Users,
} from "lucide-react";
import { useFlightLogStore } from "../stores/useFlightLogStore";
import { isFinishedFlight } from "../lib/finishedFlight";
import { useAppStore } from "../stores/useAppStore";
import { findVsSnapshot } from "../stores/useLiveVsStore";
import { useUnits } from "../lib/units";
import type { AirportBrief, AirlineTag, FlightLogEntry, GsxHold } from "../lib/types";
import { api } from "../lib/tauri";
import { RoutesMapView } from "./RoutesMapView";
import { ShareCardModal } from "./ShareCardModal";
import { buildFlightCardSvg } from "../lib/shareCards";
import { buildFlightBookHtml, saveFlightBookHtml } from "../lib/flightbookExport";
import { useToastStore } from "../stores/useToastStore";
import { EditFlightModal } from "./EditFlightModal";
import { VsCombatModal } from "./VsCombatModal";
import { DamageBadge } from "./DamageBadge";
import { TechLogFlightCard } from "./TechLogPanel";
import { useTechLogStore } from "../stores/useTechLogStore";
import { AirlineLogo } from "./AirlineLogo";
import { icaoToName, canonicalAirlineKey } from "../lib/airlineCodes";
import { Pencil, Minimize2, Maximize2, PlayCircle } from "lucide-react";
import { ClipPlayerModal } from "./ClipPlayerModal";
import { DetailModal } from "./DetailModal";
import { clipForFlight, useLandingClipsStore } from "../stores/useLandingClipsStore";
import { cn } from "../lib/cn";
import { useEscapeLayer } from "../lib/escapeLayers";

// (v4.24.2) Persisting the flight sidebar's collapsed state. The
// FlightBook is UNMOUNTED when switching tabs (App.tsx renders it
// conditionally), so a plain useState went back to the default and the
// user lost the state they had chosen. We mirror it to localStorage
// (synchronous read, same pattern as i18n/units) so it stays exactly
// as they left it until they change it themselves.
// (v4.27.0) Same idea for the selected flight: when coming back from
// another tab, the flight's panel and track must stay visible
// until the user explicitly deselects it.
const SELECTED_FLIGHT_KEY = "simfleet.fb.selectedFlightId";

/** (v6.2.35) Cleans up the aircraft name for display: some liveries
 * sneak " AIRLINE (REGISTRATION)" into the title ("PMDG 737-800 DAL
 * (N374DA)"). We strip that suffix so only the aircraft remains. It
 * leaves clean names alone ("Airbus", "Boeing 737-800"). */
export function cleanAircraftLabel(s: string | null | undefined): string {
  if (!s) return "";
  return s
    .replace(/\s+[A-Z0-9]{2,4}\s*\([A-Za-z0-9-]{2,10}\)\s*$/, "")
    .replace(/\s*\([A-Za-z0-9-]{2,10}\)\s*$/, "")
    .trim();
}

function readSelectedFlightId(): number | null {
  try {
    const raw = localStorage.getItem(SELECTED_FLIGHT_KEY);
    if (!raw) return null;
    const n = Number(raw);
    return Number.isFinite(n) ? n : null;
  } catch {
    return null;
  }
}

/**
 * Full FlightBook view: logbook of real flights
 * captured via SimConnect.
 *
 * Three levels:
 *   1. **Summary** at the top: totals and aggregates.
 *   2. **Active flight** (if any) highlighted with a green badge.
 *   3. **History table**: one row per flight with all the
 *      fields: ICAOs, gates, FPM, max speed, distance, duration.
 *
 * The watcher (`simconnect_watcher`) inserts a row when it detects
 * takeoff and updates it when it detects landing (with all the
 * metrics computed in `handle_aircraft_data`).
 */
export function FlightBookView() {
  const entries = useFlightLogStore((s) => s.entries);
  const lastError = useFlightLogStore((s) => s.lastError);
  const reload = useFlightLogStore((s) => s.reload);
  const remove = useFlightLogStore((s) => s.remove);
  // (v3.4.10) Watcher status, used to show PreflightCard when
  // SimConnect is connected but there is no open flight in the DB yet
  // (cold & dark spawn at gate).
  const status = useFlightLogStore((s) => s.status);

  // Flight selection, to show its real track on the map.
  // null/undefined = globe mode (all flights at once).
  // (v4.27.0) Initialized from localStorage and mirrored on every
  // change: it survives remounts (tab switches) and app restarts,
  // same pattern as the sidebar collapse.
  const [selectedFlightId, setSelectedFlightIdState] = useState<number | null>(
    readSelectedFlightId,
  );
  const setSelectedFlightId: typeof setSelectedFlightIdState = (value) => {
    setSelectedFlightIdState(value);
    try {
      const next = typeof value === "function" ? value(selectedFlightId) : value;
      if (next == null) localStorage.removeItem(SELECTED_FLIGHT_KEY);
      else localStorage.setItem(SELECTED_FLIGHT_KEY, String(next));
    } catch {
      // localStorage not available — the in-memory state is still fine.
    }
  };
  // (v3.2.0) Delete confirmation modal: replaces window.confirm
  // with a nicer UI. `null` = hidden. We keep the whole entry to
  // show context (orig→dest + date) and the id to call
  // remove() on confirm.
  const [confirmDeleteId, setConfirmDeleteId] = useState<number | null>(null);
  // (v3.5.0) Sidebar search filter: matches origin ICAO,
  // destination, airline, registration, ATC type. Empty = all.
  const [sidebarQuery, setSidebarQuery] = useState("");
  // (Settings 19/10) The flight list can no longer be hidden (the
  // "Hide flight list" button was removed at the user's request).
  // (v3.6.0 Phase H — Epic E) Visibility state of the ChecklistWidget.
  const [checklistOpen, setChecklistOpen] = useState(false);
  // (v6 #3) State of the Live VS duel modal.
  const [vsOpen, setVsOpen] = useState(false);
  // (v3.6.1 fix I6) Collapse of the SelectedFlightPanel. When true,
  // only the header with the route and the grade is shown: the rest of
  // the map stays visible so the user can see the selected
  // flight's trajectory.
  const [panelCollapsed, setPanelCollapsed] = useState(false);
  // (Redesign F4) Quick filter by year over the list (null = all).
  const [yearFilter, setYearFilter] = useState<number | null>(null);
  const [showShare, setShowShare] = useState(false);
  const [exportingWeb, setExportingWeb] = useState(false);
  const pushExportToast = useToastStore((s) => s.push);

  // (v6.2.31 / R8) Exports the FlightBook to a self-contained,
  // read-only HTML file for sharing.
  const exportWeb = async () => {
    if (exportingWeb) return;
    setExportingWeb(true);
    try {
      const { api } = await import("../lib/tauri");
      const pilot = await api.pilotProfile().catch(() => null);
      const locale = intlLocale();
      const html = buildFlightBookHtml(
        entries,
        pilot?.name ?? "",
        {
          title: t("fbexport.title"),
          subtitle: t("fbexport.subtitle"),
          flights: t("wrapped.flights"),
          hours: t("wrapped.hours"),
          distance: t("wrapped.distance"),
          airports: t("wrapped.airports"),
          colDate: t("fbexport.col_date"),
          colRoute: t("fbexport.col_route"),
          colAircraft: t("fbexport.col_aircraft"),
          colDistance: t("fbexport.col_distance"),
          colDuration: t("fbexport.col_duration"),
          colLanding: t("fbexport.col_landing"),
          footer: t("fbexport.footer"),
          routeMap: t("fbexport.route_map"),
        },
        locale,
      );
      const path = await saveFlightBookHtml(html, "simfleet-flightbook.html");
      if (path) {
        pushExportToast({
          kind: "success",
          title: t("fbexport.saved"),
          message: path,
          ttlMs: 3000,
        });
      }
    } catch (e) {
      pushExportToast({ kind: "error", title: t("fbexport.error"), message: String(e) });
    } finally {
      setExportingWeb(false);
    }
  };

  const selectedFlight = useMemo(
    () =>
      selectedFlightId != null
        ? entries.find((e) => e.id === selectedFlightId) ?? null
        : null,
    [entries, selectedFlightId],
  );

  // (v6.2.13) Does the selected flight have a saved Crew VS? The button is
  // enabled if there is ANY duel data (yours or the rival's); it no longer
  // requires Héctor to have been connected. The snapshot is looked up
  // tolerant to the date (day ±1) because the live channel and the history
  // can differ by one day.
  const vsSnapshotExists = useMemo(() => {
    const f = selectedFlight;
    if (!f?.originIcao || !f?.destinationIcao || !f?.startedAt) return false;
    const snap = findVsSnapshot(
      f.startedAt.slice(0, 10),
      f.originIcao,
      f.destinationIcao,
    );
    return snap != null && (snap.self != null || snap.rival != null);
  }, [selectedFlight]);

  // Refresh on mount: the watcher emits events that update things
  // automatically, but the first mount needs a pull.
  useEffect(() => {
    void reload();
  }, [reload]);

  // (v6.2.35) The bell can ask to open a flight's Crew VS DIRECTLY
  // (notice "Crew VS ready"). We look for the flight matching the
  // origin/destination with the date closest to the duel, select it and
  // open the duel modal. We wait until the flights are loaded
  // before consuming (and clearing) the request.
  const crewVsRequest = useAppStore((s) => s.crewVsRequest);
  const clearCrewVsRequest = useAppStore((s) => s.clearCrewVsRequest);
  useEffect(() => {
    if (!crewVsRequest || entries.length === 0) return;
    const { origin, dest, at } = crewVsRequest;
    const matches = entries.filter(
      (e) =>
        (e.originIcao ?? "").toUpperCase() === origin.toUpperCase() &&
        (e.destinationIcao ?? "").toUpperCase() === dest.toUpperCase(),
    );
    if (matches.length > 0) {
      const best = matches.reduce((a, b) =>
        Math.abs(new Date(a.startedAt).getTime() - at) <=
        Math.abs(new Date(b.startedAt).getTime() - at)
          ? a
          : b,
      );
      setSelectedFlightId(best.id);
      setVsOpen(true);
    }
    clearCrewVsRequest();
  }, [crewVsRequest, entries, clearCrewVsRequest]);

  // (19/10) Home asks to focus a specific flight (recent flights /
  // "last flight" card). We wait until the flights are loaded,
  // remove whatever would hide it in the list (year, airline, search),
  // select it and bring it into view.
  const flightFocusRequest = useAppStore((s) => s.flightFocusRequest);
  const clearFlightFocusRequest = useAppStore((s) => s.clearFlightFocusRequest);
  useEffect(() => {
    if (flightFocusRequest == null || entries.length === 0) return;
    const target = entries.find((e) => e.id === flightFocusRequest);
    clearFlightFocusRequest();
    if (!target) return;
    const y = new Date(target.startedAt).getFullYear();
    if (yearFilter != null && yearFilter !== y) setYearFilter(null);
    const airline = useFlightLogStore.getState().selectedAirline;
    if (
      airline &&
      canonicalAirlineKey(airline.icao, airline.name) !==
        canonicalAirlineKey(target.airlineIcao, target.aircraftAirline)
    ) {
      useFlightLogStore.getState().setSelectedAirline(null);
    }
    setSidebarQuery("");
    setSelectedFlightId(target.id);
    // Two frames: first the list is re-rendered without filters.
    requestAnimationFrame(() =>
      requestAnimationFrame(() =>
        document
          .querySelector(`[data-flight-id="${target.id}"]`)
          ?.scrollIntoView({ block: "center", behavior: "smooth" }),
      ),
    );
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [flightFocusRequest, entries, clearFlightFocusRequest]);

  // If the selected flight disappears (it was deleted, reload failed),
  // we go back to globe mode instead of being left with a broken id.
  useEffect(() => {
    if (selectedFlightId != null && !entries.find((e) => e.id === selectedFlightId)) {
      setSelectedFlightId(null);
    }
  }, [entries, selectedFlightId]);

  // (v3.6.0 Phase H) Closes the ChecklistWidget when returning to the globe.
  // (v4.0.0 — P3.2) Also when switching to a VAS import flight: the
  // Checklist button is hidden for imports, so the widget must
  // not stay open from the previous simconnect flight.
  useEffect(() => {
    if (!checklistOpen) return;
    const isSimflown = selectedFlight?.source === "simconnect";
    if (selectedFlightId == null || !isSimflown) {
      setChecklistOpen(false);
    }
  }, [selectedFlightId, selectedFlight?.source, checklistOpen]);

  // (v3.6.0 Phase H — Epic D) Active airline tag (from the store).
  // We declare it UP HERE (before the useEffects that consume it)
  // to avoid TDZ errors.
  const selectedAirline = useFlightLogStore((s) => s.selectedAirline);
  // (19/10) Registrations with TechLog (its verdict replaces SimFleet's).
  const techlogManaged = useTechLogStore((s) => s.isManaged);
  useTechLogStore((s) => s.managed);

  // (v3.6.4 fix K2) When the user changes the airline tag,
  // deselect the current flight. The user reported: "focus
  // when I filter by tags doesn't work, it only works if I switch
  // screens". Cause: with a flight selected the
  // RoutesMapView is in detailMode (hides ALL routes and
  // shows only the selected flight's track), so the airline
  // filter had no visual effect. When switching screens, the
  // flight is deselected and the map goes back to overview mode, where
  // the filter does apply. Now we make that transition automatic.
  // eslint-disable-next-line react-hooks/exhaustive-deps
  useEffect(() => {
    if (selectedAirline) {
      setSelectedFlightId(null);
    }
  }, [selectedAirline]);

  // (v3.5.0 F3) `inFlight` only counts when the SimConnect watcher
  // is REALLY connected and reporting position. Without this, a flight
  // downloaded from the cloud with `endedAt = null` (it was in progress on
  // another machine at sync time) made a phantom "FLYING NOW" appear.
  // The backend already closes these phantoms at boot/post-sync, but this
  // guard prevents any transient flash.
  // (v6.2.2) The live ACTIVE flight is the open one (endedAt null) while the
  // watcher is connected and reporting position; it keeps showing as
  // "FLYING NOW" even while taxiing after landing (no regression).
  const liveOpenId =
    status?.simconnectConnected && status.currentLat != null
      ? (entries.find((e) => e.endedAt === null)?.id ?? null)
      : null;
  const inFlight =
    liveOpenId != null ? entries.find((e) => e.id === liveOpenId) : undefined;
  // (v6.2.2) A flight with `landingFpm` has ALREADY landed: it is "completed" even if its
  // `endedAt` is still null. This happens when the pilot leaves without shutting down the engines and the
  // ENGINE SHUTDOWN close is not triggered. The backend finalizes it when the
  // sim session closes, but this guard shows it NOW (without restarting) unless
  // it is precisely the live active flight (post-landing taxi).
  const completed = entries.filter((e) => isFinishedFlight(e) && (e.endedAt !== null || e.id !== liveOpenId));

  // `selectedAirline` already declared above (before the fix K2 useEffect).

  // (v3.6.0 Phase H — Epic D) Flight pool for stats: if there is an active
  // airline we use only those flights; otherwise, all the completed ones.
  // This makes the StatsWidget show KPIs specific to the filter.
  const statsPool = useMemo(() => {
    if (!selectedAirline) return completed;
    const selKey = canonicalAirlineKey(selectedAirline.icao, selectedAirline.name);
    return completed.filter(
      (e) => canonicalAirlineKey(e.airlineIcao, e.aircraftAirline) === selKey,
    );
  }, [completed, selectedAirline]);
  const stats = useMemo(() => {
    if (statsPool.length === 0) {
      return null;
    }
    const totalSec = statsPool.reduce(
      (acc, e) => acc + (e.flightTimeS ?? 0),
      0,
    );
    const totalDistance = statsPool.reduce(
      (acc, e) => acc + (e.distanceNm ?? 0),
      0,
    );
    // (v2.2.0) FPM removed: the capture was not accurate.
    // v1.0.0: totals for the new Passengers / Cargo / Fuel stat-cards.
    // We filter null values before summing: an old flight without these
    // fields does not drag the total to NaN or pollute the "X flights
    // with data" count. If NO flight reports it, we show "—" in the card.
    const passengersValid = statsPool
      .map((e) => e.passengers)
      .filter((v): v is number => v !== null);
    const cargoValid = statsPool
      .map((e) => e.cargoKg)
      .filter((v): v is number => v !== null);
    const fuelValid = statsPool
      .map((e) => e.fuelUsedKg)
      .filter((v): v is number => v !== null);
    const totalPassengers = passengersValid.reduce((a, b) => a + b, 0);
    const totalCargoKg = cargoValid.reduce((a, b) => a + b, 0);
    const totalFuelKg = fuelValid.reduce((a, b) => a + b, 0);

    // (v3.5.0 F2 v4) Avg landing FPM: only among flights that CAPTURED
    // the VS at touchdown (sim-flown + VAS-ACARS). MSFS logbook imports
    // do not carry this data, so they are filtered out naturally by
    // filtering landingFpm !== null. The user asked for it to be shown as
    // an avg in the summary.
    const fpmValid = statsPool
      .map((e) => e.landingFpm)
      .filter((v): v is number => v !== null && v < 0);
    const avgLandingFpm =
      fpmValid.length > 0
        ? Math.round(fpmValid.reduce((a, b) => a + b, 0) / fpmValid.length)
        : null;

    return {
      count: statsPool.length,
      totalSec,
      totalDistance,
      totalPassengers,
      totalCargoKg,
      totalFuelKg,
      passengersFlightCount: passengersValid.length,
      cargoFlightCount: cargoValid.length,
      fuelFlightCount: fuelValid.length,
      avgLandingFpm,
      fpmFlightCount: fpmValid.length,
    };
  }, [statsPool]);

  // (v3.6.0 Phase H — Epic C/D) Sidebar list filtering — match against
  // ICAO orig/dest, airline, registration, aircraft type, **flight_number**,
  // **callsign**, **airline_icao**. Case-insensitive substring.
  // ALSO applies the selected airline filter from the store (chip
  // above the map). If selectedAirline is active, only flights that
  // match the icao or the name fallback get in. `selectedAirline` comes
  // from the declaration above (shared with statsPool).
  // (Redesign F4) Years present in the logbook, from newest to oldest.
  const flightYears = useMemo(() => {
    const ys = new Set<number>();
    for (const e of completed) {
      const y = new Date(e.startedAt).getFullYear();
      if (Number.isFinite(y)) ys.add(y);
    }
    return [...ys].sort((a, b) => b - a);
  }, [completed]);
  useEffect(() => {
    if (yearFilter != null && !flightYears.includes(yearFilter)) setYearFilter(null);
  }, [flightYears, yearFilter]);

  const filteredCompleted = useMemo(() => {
    let arr = completed;
    if (yearFilter != null) {
      arr = arr.filter((e) => new Date(e.startedAt).getFullYear() === yearFilter);
    }
    if (selectedAirline) {
      const selKey = canonicalAirlineKey(selectedAirline.icao, selectedAirline.name);
      arr = arr.filter(
        (e) => canonicalAirlineKey(e.airlineIcao, e.aircraftAirline) === selKey,
      );
    }
    if (!sidebarQuery.trim()) return arr;
    const q = sidebarQuery.trim().toLowerCase();
    return arr.filter((e) => {
      const haystack = [
        e.originIcao,
        e.destinationIcao,
        e.aircraftAtcType,
        e.aircraftAirline,
        e.aircraftRegistration,
        e.aircraftTitle,
        e.flightNumber,
        e.callsign,
        e.airlineIcao,
      ]
        .filter(Boolean)
        .join(" ")
        .toLowerCase();
      return haystack.includes(q);
    });
  }, [completed, sidebarQuery, selectedAirline, yearFilter]);

  // (v3.5.0 → v4.19.0) Centerpiece of the floating overlay. With
  // SimConnect connected (preflight, active flight, arrival) NO
  // status card is shown (user feedback: only the detail of an old
  // flight goes there when clicked; the map's LiveFlightPanel already
  // covers the flight in progress). The stats Overview is kept
  // only when the sim is not connected.
  // (8.4.x) Live data lives in «In flight»: here the summary is always shown.
  const overlayKind: "selected" | "stats" | "none" = selectedFlight
    ? "selected"
    : completed.length > 0
      ? "stats"
      : "none";
  // (8.4.x) Flight in progress → small bar that leads to «In flight».
  const liveNow = !!inFlight || (!!status?.simconnectConnected && status.currentLat != null);
  const liveFrom = status?.originIcao ?? status?.currentAirportIcao ?? inFlight?.originIcao ?? null;
  const liveTo = status?.destinationIcao ?? inFlight?.destinationIcao ?? null;
  const interrupted = liveNow ? undefined : entries.find((e) => e.endedAt === null && e.source === "simconnect");

  return (
    <section className="flex h-full flex-col gap-3 overflow-hidden">
      <header className="flex shrink-0 items-center gap-3">
        <div className="min-w-0 shrink-0">
          <h1 className="flex items-center gap-2 text-xl font-semibold tracking-tight text-sf-text">
            {t("fb.title")}
            {selectedFlight && (
              <span className="ml-1 inline-flex items-center gap-1 rounded-md bg-brand-500/15 px-2 py-0.5 text-xs font-medium text-brand-200 ring-1 ring-brand-500/30">
                <PlaneLanding className="h-3 w-3" />
                {selectedFlight.originIcao ?? "?"} →{" "}
                {selectedFlight.destinationIcao ?? "?"}
              </span>
            )}
          </h1>
          <p className="text-sm text-sf-muted">
            {selectedFlight
              ? t("fb.subtitle.detail")
              : t("fb.subtitle.list")}
          </p>
        </div>
        {/* (v3.32.0) Airline tags INLINE in the header, flex-1:
   they take the gap between the title and the "Back to globe" button and
   EXPAND to the full free width when that button is not there (no
   flight selected). Before, they lived in a separate row that stole
   height → moving the grid (sidebar+map) up removes the screen
   scroll. They hide themselves if there are no airlines. min-w-0 lets
   their own horizontal scroll (#15) work without pushing the button. */}
        <div className="min-w-0 flex-1">
          <AirlineTagFilter />
        </div>
        <div className="flex shrink-0 items-center gap-2">
          {!selectedFlight && entries.length > 0 ? (
            <button
              onClick={() => void exportWeb()}
              disabled={exportingWeb}
              className="inline-flex items-center gap-1 rounded-md border border-sf-border bg-sf-surface px-2.5 py-1.5 text-xs font-medium text-sf-text/90 hover:border-brand-500/40 hover:text-sf-text disabled:opacity-50"
              title={t("fbexport.tooltip")}
            >
              <Share2 className="h-3 w-3" />
              {t("fbexport.button")}
            </button>
          ) : null}
          {selectedFlight ? (
            <button
              onClick={() => setShowShare(true)}
              className="inline-flex items-center gap-1 rounded-md border border-brand-500/40 bg-brand-500/10 px-2.5 py-1.5 text-xs font-medium text-brand-200 hover:border-brand-400 hover:bg-brand-500/20"
              title={t("share.flight.tooltip")}
            >
              <Share2 className="h-3 w-3" />
              {t("share.flight.button")}
            </button>
          ) : null}
          {selectedFlight ? (
            <button
              onClick={() => setSelectedFlightId(null)}
              className="inline-flex items-center gap-1 rounded-md border border-sf-border bg-sf-surface px-2.5 py-1.5 text-xs font-medium text-sf-text/90 hover:border-brand-500/40 hover:text-sf-text"
              title={t("fb.back_to_globe.tooltip")}
            >
              <ArrowLeft className="h-3 w-3" />
              <Globe className="h-3 w-3" />
              {t("fb.back_to_globe")}
            </button>
          ) : null}
        </div>
      </header>

      {/* (8.4.x) Flight in progress: follow it on the «In flight» screen. */}
      {liveNow && (
        <button
          type="button"
          onClick={() => useAppStore.getState().setView("inflight")}
          className="flex shrink-0 items-center gap-3 rounded-xl border border-rose-500/25 bg-rose-500/5 px-4 py-2 text-left transition-colors hover:border-rose-400/50"
        >
          <span className="h-2 w-2 shrink-0 animate-pulse rounded-full bg-rose-400" />
          <span className="text-sm font-semibold text-sf-text">{t("fb.live_bar.title")}</span>
          {(liveFrom || liveTo) && (
            <span className="font-mono text-xs text-sf-muted">
              {liveFrom ?? "····"} → {liveTo ?? "····"}
            </span>
          )}
          <span className="ml-auto text-xs font-medium text-brand-300">{t("fb.live_bar.open")} →</span>
        </button>
      )}

      {/* (#22) An interrupted flight with autosaves: resume it. */}
      {!liveNow && interrupted && (
        <InterruptedFlightBar flightId={interrupted.id} origin={interrupted.originIcao} dest={interrupted.destinationIcao} />
      )}

      {showShare && selectedFlight && (
        <ShareCardModal
          title={t("share.flight.title")}
          card={buildFlightCardSvg(
            selectedFlight,
            {
              brand: "SimFleet",
              distance: t("share.flight.distance"),
              duration: t("share.flight.duration"),
              ceiling: t("share.flight.ceiling"),
              landing: t("share.flight.landing"),
              aircraft: t("share.flight.aircraft"),
              tagline: t("share.flight.tagline"),
            },
            intlLocale(),
          )}
          onClose={() => setShowShare(false)}
        />
      )}

      {lastError && (
        <div className="flex items-start gap-2 rounded-lg border border-rose-500/30 bg-rose-500/10 px-3 py-2 text-xs text-rose-200">
          <AlertCircle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
          <span>{lastError}</span>
        </div>
      )}

      {/* (v3.5.0 — minimalist redesign) **Map as hero + glass overlay**:
   · Compact left sidebar (~300px): dense list with
   filter, click selects a flight.
   · Right panel: the MAP covers the whole surface (no chrome).
   A glass card with backdrop-blur floats over it and shows
   the relevant content (selected flight / active /
   preflight / aggregate stats / nothing).
   Visual pattern à la Flightradar24 / Polarsteps: the map is the
   permanent context, the data are semi-transparent overlays
   that let the geography show through behind. */}
      {/* (Redesign F6) Columns from md (768px): with the minimum window
   (960px) list and map sit side by side; before they stacked and the map
   ended up with no height. */}
      {/* (23/10) List from 300 → 240 px (2-line rows): the map gains width. */}
      <div className="grid min-h-0 flex-1 grid-cols-1 gap-3 md:grid-cols-[240px_minmax(0,1fr)]">
        {/* SIDEBAR: compact flight list with a sticky filter on top. */}
        <aside className="flex min-h-0 flex-col rounded-2xl border border-sf-border bg-sf-surface">
          <div className="sticky top-0 z-10 flex items-center gap-2 rounded-t-2xl border-b border-sf-border bg-sf-surface/80 px-3 py-2 backdrop-blur">
            <Search className="h-3.5 w-3.5 shrink-0 text-sf-muted" />
            <input
              value={sidebarQuery}
              onChange={(e) => setSidebarQuery(e.target.value)}
              placeholder={t("fb.sidebar.filter_placeholder")}
              className="w-full bg-transparent text-xs text-sf-text placeholder:text-sf-muted/70 focus:outline-none"
            />
            <span className="shrink-0 rounded bg-sf-raised px-1.5 py-0.5 text-[10px] tabular-nums text-sf-muted">
              {filteredCompleted.length}
            </span>
          </div>
          {/* (Redesign F4) Year tabs (only if there are flights from 2+ years). */}
          {flightYears.length > 1 && (
            <div className="flex shrink-0 gap-1 overflow-x-auto border-b border-sf-border px-2 py-1.5">
              <YearTab
                active={yearFilter === null}
                onClick={() => setYearFilter(null)}
                label={t("fb.years.all")}
              />
              {flightYears.map((y) => (
                <YearTab
                  key={y}
                  active={yearFilter === y}
                  onClick={() => setYearFilter(y)}
                  label={String(y)}
                />
              ))}
            </div>
          )}
          <div className="min-h-0 flex-1 overflow-y-auto px-2 py-2">
            {completed.length === 0 ? (
              <div className="px-3 py-8 text-center">
                <Plane className="mx-auto mb-2 h-6 w-6 text-sf-muted/70" />
                <p className="text-xs font-medium text-sf-muted">
                  {t("fb.empty.title")}
                </p>
                <p className="mt-1 text-[10px] text-sf-muted">
                  {t("fb.empty.body")}
                </p>
              </div>
            ) : filteredCompleted.length === 0 ? (
              <div className="px-3 py-6 text-center text-[11px] text-sf-muted">
                {t("fb.sidebar.no_matches")}
              </div>
            ) : (
              <ul className="space-y-0.5">
                {filteredCompleted.map((e) => (
                  <CompactFlightRow
                    key={e.id}
                    entry={e}
                    selected={e.id === selectedFlightId}
                    onSelect={() =>
                      setSelectedFlightId((prev) =>
                        prev === e.id ? null : e.id,
                      )
                    }
                    onDelete={() => setConfirmDeleteId(e.id)}
                  />
                ))}
              </ul>
            )}
          </div>
        </aside>

        {/* RIGHT COLUMN: stacks vertically (v3.6.3 reorganization):
   · AirlineTagFilter chips (always, OUTSIDE the map).
   · DetailActionsBar (only when a flight is selected).
   · Map canvas with glass overlays. */}
        <div className="flex min-h-0 flex-col gap-2">
          {/* (v3.26.0 P7.10) Flight damage/stress verdict.
   (19/10) Aircraft with TechLog: the TechLog verdict rules. */}
          {/* (03/11) Verdict and tabs in a single row, above the map. */}
          {selectedFlightId != null && (
            <div className="flex shrink-0 items-start gap-2">
              <div className="min-w-0 flex-1">
                {selectedFlight && techlogManaged(selectedFlight.aircraftRegistration) ? (
                  <TechLogFlightCard flight={selectedFlight} compact />
                ) : selectedFlight ? (
                  // (19/10) Stage 3B: SimFleet's Tech Log; flights from before
                  // the system keep the old verdict.
                  <TechLogFlightCard
                    flight={selectedFlight}
                    own
                    compact
                    fallback={<DamageBadge flightId={selectedFlightId} />}
                  />
                ) : (
                  <DamageBadge flightId={selectedFlightId} />
                )}
              </div>
              {/* (v3.6.3 fix J5) Tabs (Checklist / Weather / NOTAMs) ONLY
   with a selected flight. Before they were always rendered:
   the user couldn't do anything useful with them without an
   active flight. */}
              <DetailActionsBar
                selectedFlightId={selectedFlightId}
                selectedFlightSource={selectedFlight?.source ?? null}
                onToggleChecklist={() => setChecklistOpen((v) => !v)}
                checklistOpen={checklistOpen && selectedFlightId != null}
                onToggleVs={() => setVsOpen((v) => !v)}
                vsOpen={vsOpen && selectedFlightId != null}
                vsHasSnapshot={vsSnapshotExists}
              />
            </div>
          )}
          <div className="relative min-h-0 flex-1 overflow-hidden rounded-2xl border border-sf-border bg-sf-bg/40">
            <div className="absolute inset-0">
              {/* (8.4.x) Without live data: it is on the «In flight» screen. */}
              <RoutesMapView
                height="100%"
                selectedFlightId={selectedFlightId}
                showLive={false}
              />
            </div>

            {/* (v3.6.0 Phase H — Epic E) ChecklistWidget: glass
   overlay with the score breakdown of the selected flight.
   Opened with the Checklist button in DetailActionsBar. */}
            {checklistOpen && selectedFlightId != null && (
              <ChecklistWidget
                flightId={selectedFlightId}
                flight={selectedFlight}
                techlogManaged={!!selectedFlight && techlogManaged(selectedFlight.aircraftRegistration)}
                onClose={() => setChecklistOpen(false)}
              />
            )}


            {/* (v6 #3) Live VS duel modal: Daniel vs
   Héctor comparison (aircraft, airline, registration, photo, live FPM). */}
            {vsOpen && selectedFlightId != null && (
              <VsCombatModal
                entry={selectedFlight}
                onClose={() => setVsOpen(false)}
              />
            )}

            {/* GLASS OVERLAY: detail card floating over the map.
   · "selected": full height + inner scroll (the
   content is long: route + times + load + aircraft).
   · "active" / "preflight" / "stats": intrinsic height
   (no scroll, compact content). Framer `layout`
   animates the size transition when returning to the globe. */}
            <AnimatePresence>
              {overlayKind !== "none" && (
                <motion.div
                  key="overlay"
                  initial={{ opacity: 0 }}
                  animate={{ opacity: 1 }}
                  exit={{ opacity: 0 }}
                  transition={{ duration: 0.18 }}
                  className="pointer-events-none absolute inset-0 p-3 sm:p-4"
                >
                  <motion.div
                    layout
                    transition={{ duration: 0.28, ease: [0.4, 0, 0.2, 1] }}
                    className={`pointer-events-auto w-full ${
                      overlayKind === "stats" ? "max-w-[260px]" : "max-w-[360px]"
                    }`}
                  >
                    <motion.div
                      layout
                      className="overflow-hidden rounded-2xl border border-sf-border/70 bg-sf-bg/85 shadow-2xl ring-1 ring-sf-border/70 backdrop-blur-xl"
                    >
                      <div className="p-3">
                    {overlayKind === "selected" && selectedFlight && (
                      <SelectedFlightPanel
                        entry={selectedFlight}
                        collapsed={panelCollapsed}
                        onToggleCollapse={() => setPanelCollapsed((v) => !v)}
                      />
                    )}
                    {overlayKind === "stats" && stats && (
                      <StatsWidget stats={stats} />
                    )}
                      </div>
                    </motion.div>
                  </motion.div>
                </motion.div>
              )}
            </AnimatePresence>
          </div>
        </div>

      </div>

      {/* (v3.2.0) Delete confirmation modal. Nicer than the
   ugly `window.confirm`. */}
      {confirmDeleteId != null && (() => {
        const target = entries.find((e) => e.id === confirmDeleteId);
        if (!target) {
          // Edge case: the entry disappeared (parallel refresh).
          setConfirmDeleteId(null);
          return null;
        }
        return (
          <DeleteFlightModal
            entry={target}
            onConfirm={() => {
              void remove(target.id);
              setConfirmDeleteId(null);
            }}
            onCancel={() => setConfirmDeleteId(null)}
          />
        );
      })()}
    </section>
  );
}

/** (Redesign F4) Year filter tab of the flight list. */
function YearTab({
  active,
  onClick,
  label,
}: {
  active: boolean;
  onClick: () => void;
  label: string;
}) {
  return (
    <button
      onClick={onClick}
      aria-pressed={active}
      className={`shrink-0 rounded-full px-2.5 py-0.5 text-xs font-medium tabular-nums transition-colors ${
        active ? "bg-brand-500/15 text-brand-200" : "text-sf-muted hover:text-sf-text"
      }`}
    >
      {label}
    </button>
  );
}

/** (v3.2.0) Nice confirmation modal when deleting a flight from the
 * FlightBook. It replaces the native `window.confirm` (OS UI) with
 * an overlay using AnimatePresence + Tailwind, keeping the app's
 * theme. Red (Delete) and neutral (Cancel) buttons. */
function DeleteFlightModal({
  entry,
  onConfirm,
  onCancel,
}: {
  entry: FlightLogEntry;
  onConfirm: () => void;
  onCancel: () => void;
}) {
  useEscapeLayer(() => onCancel());
  const orig = entry.originIcao ?? "?";
  const dest = entry.destinationIcao ?? "?";
  return (
    <div role="dialog" aria-modal="true"
      className="fixed inset-0 z-[60] flex items-center justify-center bg-slate-950/75 backdrop-blur-sm"
      onClick={onCancel}
    >
      <div
        className="w-full max-w-sm rounded-2xl border border-rose-500/30 bg-sf-surface shadow-2xl shadow-rose-500/10"
        onClick={(e) => e.stopPropagation()}
      >
        <header className="flex items-center gap-2 border-b border-sf-border px-5 py-3">
          <div className="flex h-7 w-7 items-center justify-center rounded-full bg-rose-500/15 ring-1 ring-rose-500/30">
            <Trash2 className="h-3.5 w-3.5 text-rose-300" />
          </div>
          <h3 className="text-sm font-semibold text-sf-text">
            {t("fb.delete.title")}
          </h3>
        </header>
        <div className="space-y-3 px-5 py-4">
          <div className="rounded-md border border-sf-border bg-sf-bg/50 px-3 py-2">
            <div className="font-mono text-sm text-sf-text">
              {orig}
              <span className="mx-1.5 text-rose-300">→</span>
              {dest}
            </div>
            <div className="mt-0.5 text-[11px] text-sf-muted">
              {formatDate(entry.startedAt)}
              {entry.aircraftAtcType && ` · ${entry.aircraftAtcType}`}
            </div>
          </div>
          <p className="text-xs text-sf-muted">
            {t("fb.delete.body")}
          </p>
        </div>
        <footer className="flex justify-end gap-2 border-t border-sf-border bg-slate-950/30 px-5 py-3">
          <button
            onClick={onCancel}
            className="rounded-md border border-sf-border px-3 py-1.5 text-xs text-sf-text/90 hover:border-slate-600 hover:text-sf-text"
          >
            {t("common.cancel")}
          </button>
          <button
            onClick={onConfirm}
            className="inline-flex items-center gap-1 rounded-md bg-rose-500/80 px-3 py-1.5 text-xs font-semibold text-rose-50 hover:bg-rose-500"
          >
            <Trash2 className="h-3 w-3" />
            {t("fb.delete.confirm")}
          </button>
        </footer>
      </div>
    </div>
  );
}

/**
 * Detail panel of the selected flight. It replaces the aggregate
 * StatGrid when the user clicks a specific flight: the aggregate
 * stats (totals across all flights) are irrelevant when
 * you are looking at ONE specific flight, so here we put its
 * own metrics: block-to-block duration, distance, max alt,
 * max GS, color-coded landing FPM.
 */
/** (v3.3.0) Detail panel of the selected flight, fully
 * redesigned with organized blocks in a modern "aviation log" style.
 *
 * Structure:
 *   · Sticky header: XL route + airline/aircraft + actions.
 *   · Block 1 — Route: orig, dest, alternate (if any), distance, gates.
 *   · Block 2 — Times: OUT, IN, Block. (OFF/ON still pending capture
 *     in the watcher; we show what we have, honestly.)
 *   · Block 3 — Load (SimBrief): passengers, cargo, fuel.
 *   · Block 4 — Aircraft: type, registration (placeholder),
 *     airline (placeholder).
 *
 * Each block is an independent card with rounded border, subtle
 * shadow and generous padding. AnimatePresence + motion.div for
 * micro-animations when the selected flight changes. */

/** "City, Country" from the AirportBrief (omits whatever is missing). */
function airportSubtitle(a?: AirportBrief): string | null {
  if (!a) return null;
  const parts: string[] = [];
  if (a.municipality) parts.push(a.municipality);
  const country = countryName(a.isoCountry);
  if (country) parts.push(country);
  return parts.length ? parts.join(", ") : null;
}

/** (v4.11.0) ICAO in bold + airport name and "city, country"
 * below. Used in the Origin/Destination rows of the ROUTE block. */
function AirportCell({
  icao,
  airport,
  fallbackName,
}: {
  icao: string;
  airport?: AirportBrief;
  fallbackName?: string | null;
}) {
  const name = airport?.name ?? fallbackName ?? null;
  const sub = airportSubtitle(airport);
  return (
    <span className="flex flex-col items-end text-right">
      <span className="font-mono font-bold text-sf-text">{icao}</span>
      {name && (
        <span className="font-sans text-[11px] font-normal leading-tight text-sf-muted">
          {name}
        </span>
      )}
      {sub && (
        <span className="font-sans text-[10px] font-normal leading-tight text-sf-muted">
          {sub}
        </span>
      )}
    </span>
  );
}

function SelectedFlightPanel({
  entry,
  collapsed,
  onToggleCollapse,
  collapsible = true,
}: {
  entry: FlightLogEntry;
  collapsed: boolean;
  onToggleCollapse: () => void;
  /** (Redesign F4) false in the docked column: it does not collapse there. */
  collapsible?: boolean;
}) {
  const [editing, setEditing] = useState(false);
  const reload = useFlightLogStore((s) => s.reload);
  // (v3.28.0 P7.11) Reactive unit formatters.
  const u = useUnits();
  // (8.4.x) Video of this flight's landing (if it was recorded).
  const startClips = useLandingClipsStore((s) => s.start);
  const clips = useLandingClipsStore((s) => s.clips);
  useEffect(() => startClips(), [startClips]);
  const clip = useMemo(() => clipForFlight(clips, entry), [clips, entry]);
  const [playing, setPlaying] = useState(false);
  // (03/11) The full detail, in a modal.
  const [full, setFull] = useState(false);
  useEffect(() => setFull(false), [entry.id]);

  // (v4.11.0) Resolves origin and destination name/city/country by ICAO.
  const [airports, setAirports] = useState<Record<string, AirportBrief>>({});
  useEffect(() => {
    const icaos = [entry.originIcao, entry.destinationIcao].filter(
      (x): x is string => !!x,
    );
    if (icaos.length === 0) {
      setAirports({});
      return;
    }
    let alive = true;
    import("../lib/tauri")
      .then(({ api }) => api.lookupAirports(icaos))
      .then((rows) => {
        if (!alive) return;
        const map: Record<string, AirportBrief> = {};
        for (const r of rows) map[r.icao] = r;
        setAirports(map);
      })
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, [entry.originIcao, entry.destinationIcao]);

  // (03/11) The essentials over the map. FPM, as in the detail: only live
  // flights, always negative and with the aviation color scale.
  const fpm = entry.source === "simconnect" && entry.landingFpm !== null ? -Math.abs(entry.landingFpm) : null;
  const facts: { label: string; value: string; tone?: string }[] = [
    { label: t("fb.route.distance"), value: u.fmt.distance(entry.distanceNm) },
    { label: t("fb.times.block"), value: entry.flightTimeS !== null ? formatHM(entry.flightTimeS) : "—" },
    {
      label: t("fb.block.touchdown"),
      value: fpm !== null ? u.fmt.vs(fpm) : "—",
      tone:
        fpm === null
          ? undefined
          : fpm > -100
            ? "text-cyan-300"
            : fpm > -300
              ? "text-emerald-300"
              : fpm > -400
                ? "text-amber-300"
                : "text-rose-400",
    },
    {
      label: t("fb.load.passengers"),
      value: entry.passengers != null ? entry.passengers.toLocaleString("en-US") : "—",
    },
    { label: t("fb.short.fuel"), value: u.fmt.weight(entry.fuelUsedKg) },
    { label: t("fb.short.gates"), value: `${gateOnly(entry.departureGate)} → ${gateOnly(entry.arrivalGate)}` },
  ];

  // (v3.3.0) Re-renders with animation when the flight changes.
  return (
    <AnimatePresence mode="wait">
      <motion.div
        key={entry.id}
        initial={{ opacity: 0, y: 8 }}
        animate={{ opacity: 1, y: 0 }}
        exit={{ opacity: 0, y: -8 }}
        transition={{ duration: 0.2 }}
        className="space-y-3"
      >
        {/* HEADER: prominent card with route and airline. */}
        <div className="rounded-xl border border-brand-500/30 bg-gradient-to-br from-brand-500/[0.12] to-brand-500/[0.03] p-3">
          <div className="mb-1.5 flex items-center justify-between gap-2">
            <div className="inline-flex items-center gap-1.5 whitespace-nowrap text-[11px] font-semibold uppercase tracking-wide text-brand-300">
              <PlaneLanding className="h-3 w-3" />
              {t("fb.selected_flight")}
            </div>
            <div className="flex shrink-0 items-center gap-1">
              {/* (v3.6.1 fix I6 → v3.6.4 fix K5) Collapse/expand button
   with clear lucide icons (Maximize2/Minimize2). The
   user reported that the "▴/▾" dot looked confusing. */}
              {collapsible && (
              <button
                onClick={onToggleCollapse}
                title={
                  collapsed
                    ? t("fb.detail.expand")
                    : t("fb.detail.collapse")
                }
                className="inline-flex items-center gap-1 rounded-full border border-brand-500/30 bg-brand-500/10 px-2.5 py-1 text-[11px] font-medium text-brand-200 transition-colors hover:bg-brand-500/20"
              >
                {collapsed ? (
                  <Maximize2 className="h-2.5 w-2.5" />
                ) : (
                  <Minimize2 className="h-2.5 w-2.5" />
                )}
                {collapsed ? t("fb.detail.expand_label") : t("fb.detail.collapse_label")}
              </button>
              )}
              <button
                onClick={() => setEditing(true)}
                title={t("fb.action.edit")}
                className="inline-flex items-center gap-1 rounded-full border border-brand-500/30 bg-brand-500/10 px-2.5 py-1 text-[11px] font-medium text-brand-200 transition-colors hover:bg-brand-500/20"
              >
                <Pencil className="h-2.5 w-2.5" />
                {t("fb.action.edit")}
              </button>
            </div>
          </div>
          {editing && (
            <EditFlightModal
              entry={entry}
              onClose={() => setEditing(false)}
              onSaved={() => {
                setEditing(false);
                void reload();
              }}
            />
          )}

          {/* (v4.8.0) Airline LOGO + NAME: the flight's institutional
   identity, right above the route. Graceful fallback to the
   code if the CDN has no logo. */}
          {(entry.airlineIcao || entry.aircraftAirline) && (
            <div className="mb-1.5 flex items-center gap-2">
              <AirlineLogo
                icao={entry.airlineIcao}
                name={entry.aircraftAirline}
                size={28}
              />
              {entry.aircraftAirline && (
                <span className="text-xs font-semibold uppercase tracking-wide text-brand-200">
                  {entry.aircraftAirline}
                </span>
              )}
            </div>
          )}
          {/* (v3.4.0) ROUTE BIG: text-4xl font-black, mono,
   tracking-tight. It is the most prominent element of the panel,
   the FIRST thing the user sees when opening a flight. */}
          <div className="flex items-baseline gap-3 font-mono">
            <span className="text-3xl font-black tracking-tight text-sf-text">
              {entry.originIcao ?? "?"}
            </span>
            <span className="text-xl text-brand-300">→</span>
            <span className="text-3xl font-black tracking-tight text-sf-text">
              {entry.destinationIcao ?? "?"}
            </span>
          </div>
          {/* AIRCRAFT + REGISTRATION + DATE — medium weight, secondary. */}
          <div className="mt-1.5 flex flex-wrap items-baseline gap-x-3 gap-y-0.5">
            {(entry.aircraftAtcType || entry.aircraftTitle) && (
              <span className="text-sm font-medium text-sf-text">
                {cleanAircraftLabel(entry.aircraftAtcType ?? entry.aircraftTitle)}
              </span>
            )}
            {entry.aircraftRegistration && (
              <button
                type="button"
                onClick={() => useAppStore.getState().requestHangarFocus(entry.aircraftRegistration!)}
                className="font-mono text-xs font-semibold text-brand-300 hover:text-brand-200 hover:underline"
              >
                {entry.aircraftRegistration}
              </button>
            )}
            <span className="text-xs tracking-wide text-sf-muted">
              · {formatDate(entry.startedAt)}
            </span>
          </div>
        </div>

        {/* (03/11) View cleanup: the essentials over the map; the rest
   opens separately and the map stays in view. */}
        {collapsed ? null : (
          <>
            <div className="grid grid-cols-3 gap-1.5">
              {facts.map((f) => (
                <div key={f.label} className="min-w-0 rounded-lg border border-sf-border/70 bg-sf-surface/80 px-2.5 py-1.5">
                  <div className="truncate text-[10px] text-sf-muted">{f.label}</div>
                  <div className={`truncate font-mono text-xs font-semibold ${f.tone ?? "text-sf-text"}`}>{f.value}</div>
                </div>
              ))}
            </div>
            <div className="flex gap-2">
              <button
                type="button"
                onClick={() => setFull(true)}
                className="inline-flex flex-1 items-center justify-center gap-1.5 rounded-lg border border-brand-500/40 bg-brand-500/10 px-3 py-1.5 text-xs font-medium text-brand-200 hover:bg-brand-500/20"
              >
                <Maximize2 className="h-3 w-3" />
                {t("fb.detail.see_all")}
              </button>
              {clip && (
                <button
                  type="button"
                  onClick={() => setPlaying(true)}
                  className="inline-flex items-center gap-1.5 rounded-lg border border-sf-border bg-sf-surface/80 px-3 py-1.5 text-xs font-medium text-sf-text hover:border-brand-500/40"
                >
                  <PlayCircle className="h-3.5 w-3.5" />
                  {t("fb.clip.button")}
                </button>
              )}
            </div>
          </>
        )}
        {playing && clip && (
          <ClipPlayerModal
            clip={clip}
            title={`${entry.originIcao ?? "?"} → ${entry.destinationIcao ?? "?"}`}
            onClose={() => setPlaying(false)}
          />
        )}

        {full && (
          <DetailModal
            title={`${entry.originIcao ?? "?"} → ${entry.destinationIcao ?? "?"}`}
            subtitle={`${cleanAircraftLabel(entry.aircraftAtcType ?? entry.aircraftTitle)} · ${formatDate(entry.startedAt)}`}
            icon={<PlaneLanding className="h-4 w-4" />}
            compact
            onClose={() => setFull(false)}
          >
            <div className="grid items-start gap-3" style={{ gridTemplateColumns: "1fr 280px" }}>
              {/* ── LEFT COLUMN: route + operational data ── */}
              <div className="space-y-3">
                <DetailBlock title={t("fb.block.route")} icon="route">
                  <BlockRow label={t("fb.route.origin")} value={
                    <AirportCell
                      icao={entry.originIcao ?? "?"}
                      airport={entry.originIcao ? airports[entry.originIcao] : undefined}
                      fallbackName={entry.originName}
                    />
                  } />
                  <BlockRow label={t("fb.route.destination")} value={
                    <AirportCell
                      icao={entry.destinationIcao ?? "?"}
                      airport={entry.destinationIcao ? airports[entry.destinationIcao] : undefined}
                      fallbackName={entry.destinationName}
                    />
                  } />
                  <div className="mt-1 flex flex-wrap items-center gap-x-4 gap-y-1 text-[11px]">
                    <span className="text-sf-muted">{t("fb.route.distance")}: <span className="font-mono font-semibold text-sf-text">{u.fmt.distance(entry.distanceNm)}</span></span>
                    <span className="text-sf-muted">{t("fb.route.dep_gate")}: {entry.departureGate ? <span className="font-mono font-semibold text-emerald-100">{shortGate(entry.departureGate)}</span> : <span className="text-sf-muted/40">—</span>}</span>
                    <span className="text-sf-muted">{t("fb.route.arr_gate")}: {entry.arrivalGate ? <span className="font-mono font-semibold text-emerald-100">{shortGate(entry.arrivalGate)}</span> : <span className="text-sf-muted/40">—</span>}</span>
                  </div>
                </DetailBlock>

                <div className="grid grid-cols-2 gap-3">
                  <DetailBlock title={t("fb.block.times")} icon="times">
                    <FlightTimeline
                      outIso={entry.startedAt}
                      inIso={entry.endedAt}
                      outLabel={t("fb.times.out")}
                      inLabel={t("fb.times.in")}
                    />
                    <BlockRow
                      label={t("fb.times.block")}
                      value={
                        <span className="inline-flex items-center gap-1.5">
                          {entry.maxSimRate != null && <AcceleratedBadge rate={entry.maxSimRate} />}
                          <span className="font-mono font-semibold text-sf-text">{entry.flightTimeS !== null ? formatHM(entry.flightTimeS) : "—"}</span>
                        </span>
                      }
                    />
                    <BlockRow
                      label={t("fb.times.paused")}
                      value={entry.pausedSeconds > 0
                        ? <span className="font-mono text-[11px] text-sf-muted">{formatHM(entry.pausedSeconds)}</span>
                        : <span className="text-sf-muted/40">—</span>}
                    />
                  </DetailBlock>

                  <DetailBlock title={t("fb.block.load")} icon="load">
                    <BlockRow label={t("fb.load.passengers")} value={entry.passengers != null ? entry.passengers.toLocaleString("en-US") : "—"} />
                    <BlockRow label={t("fb.load.cargo")} value={u.fmt.weight(entry.cargoKg)} />
                    <GsxBaggageRow flightId={entry.id} />
                    <BlockRow label={t("fb.load.fuel_used")} value={u.fmt.weight(entry.fuelUsedKg)} />
                  </DetailBlock>
                </div>

                {/* Performance metrics: peak, touchdown, brakes */}
                {entry.source !== "simconnect" ? (
                  <div className="flex items-center gap-2 rounded-xl border border-sky-400/20 bg-gradient-to-b from-sky-500/[0.06] to-transparent px-4 py-2.5 text-[11px]">
                    <span className="inline-flex items-center gap-1.5 font-medium text-sky-200">
                      <span className="inline-block h-1.5 w-1.5 rounded-full bg-sky-400" />
                      {t("fb.imported_flight.badge")}
                    </span>
                    <span className="text-sf-muted/70">{t("fb.imported_flight.detail")}</span>
                  </div>
                ) : (
                  <div className="flex flex-wrap items-center gap-2">
                    {(entry.maxAltitudeFt !== null || entry.maxGroundSpeedKt !== null) && (
                      <div className="inline-flex items-center gap-2 rounded-lg border border-white/[0.06] bg-white/[0.03] px-3 py-1.5 text-[11px]">
                        <span className="text-[9px] font-semibold uppercase tracking-[0.12em] text-sf-muted/60">{t("fb.block.peak")}</span>
                        {entry.maxAltitudeFt !== null && (
                          <span className="font-mono text-sf-text"><span className="text-[9px] text-sf-muted/60">ALT </span><span className="font-semibold">{u.fmt.altitude(entry.maxAltitudeFt)}</span></span>
                        )}
                        {entry.maxGroundSpeedKt !== null && (
                          <span className="font-mono text-sf-text"><span className="text-[9px] text-sf-muted/60">GS </span><span className="font-semibold">{u.fmt.speed(entry.maxGroundSpeedKt)}</span></span>
                        )}
                      </div>
                    )}
                    {entry.landingFpm !== null && (() => {
                      const fpm = -Math.abs(entry.landingFpm);
                      const color = fpm > -100 ? "text-cyan-300" : fpm > -300 ? "text-emerald-300" : fpm > -400 ? "text-amber-300" : "text-rose-400 font-semibold";
                      return (
                        <div className="inline-flex items-center gap-2 rounded-lg border border-white/[0.06] bg-white/[0.03] px-3 py-1.5 text-[11px]">
                          <span className="text-[9px] font-semibold uppercase tracking-[0.12em] text-sf-muted/60">{t("fb.block.touchdown")}</span>
                          <span className={`font-mono font-semibold ${color}`}>{u.fmt.vs(fpm)}</span>
                          {entry.bounced && (
                            <span className="rounded border border-amber-400/30 bg-amber-500/10 px-1.5 py-px text-[9px] font-bold uppercase text-amber-300" title={t("fb.block.bounce_tooltip")}>
                              ↑ {t("fb.block.bounce_detected")}
                            </span>
                          )}
                          {clip && (
                            <button type="button" onClick={() => setPlaying(true)} className="ml-1 inline-flex items-center gap-1 rounded-md border border-brand-500/30 bg-brand-500/10 px-2 py-0.5 text-[10px] font-medium text-brand-200 hover:bg-brand-500/20">
                              <PlayCircle className="h-3 w-3" />
                              {t("fb.clip.button")}
                            </button>
                          )}
                        </div>
                      );
                    })()}
                    {entry.maxBrakeTempC != null && entry.maxBrakeTempC > 0 && (() => {
                      const c = entry.maxBrakeTempC;
                      const color = c < 200 ? "text-emerald-300" : c < 350 ? "text-amber-300" : "text-rose-400 font-semibold";
                      return (
                        <div className="inline-flex items-center gap-2 rounded-lg border border-white/[0.06] bg-white/[0.03] px-3 py-1.5 text-[11px]">
                          <span className="text-[9px] font-semibold uppercase tracking-[0.12em] text-sf-muted/60">{t("fb.block.brake_temp")}</span>
                          <span className={`font-mono font-semibold ${color}`}>{u.fmt.temp(c)}</span>
                        </div>
                      );
                    })()}
                  </div>
                )}
              </div>

              {/* ── RIGHT COLUMN: aircraft ── */}
              <DetailBlock title={t("fb.block.aircraft")} icon="aircraft">
                <div className="space-y-3">
                  <AircraftThumb
                    type={entry.aircraftAtcType}
                    title={entry.aircraftTitle}
                    airline={entry.aircraftAirline ?? icaoToName(entry.airlineIcao) ?? entry.airlineIcao}
                    registration={entry.aircraftRegistration}
                  />
                  <div className="space-y-1.5">
                    <BlockRow label={t("fb.aircraft.type")} value={entry.aircraftAtcType ?? "—"} />
                    <BlockRow label={t("fb.aircraft.model")} value={entry.aircraftModel ?? "—"} />
                    <BlockRow label={t("fb.aircraft.airline")} value={entry.aircraftAirline ?? icaoToName(entry.airlineIcao) ?? entry.airlineIcao ?? "—"} />
                    <BlockRow
                      label={t("fb.aircraft.registration")}
                      value={entry.aircraftRegistration ? (
                        <button type="button" onClick={() => useAppStore.getState().requestHangarFocus(entry.aircraftRegistration!)} className="text-brand-300 hover:text-brand-200 hover:underline">
                          {entry.aircraftRegistration}
                        </button>
                      ) : "—"}
                    />
                    <BlockRow label={t("fb.aircraft.title")} value={entry.aircraftTitle ?? "—"} />
                  </div>
                </div>
              </DetailBlock>
            </div>
          </DetailModal>
        )}
      </motion.div>
    </AnimatePresence>
  );
}

/** (v3.3.0) Block card for the flight detail. Rounded
 *  border, subtle shadow, generous padding. Header with icon +
 *  title in uppercase tracking. Children are the rows. */
function DetailBlock({
  title,
  icon,
  children,
}: {
  title: string;
  icon: "route" | "times" | "load" | "aircraft";
  children: React.ReactNode;
}) {
  const Icon = ({}: Record<string, never>) => {
    switch (icon) {
      case "route":
        return <MapPin className="h-3.5 w-3.5 text-sky-300" />;
      case "times":
        return <Clock className="h-3.5 w-3.5 text-emerald-300" />;
      case "load":
        return <Package className="h-3.5 w-3.5 text-violet-300" />;
      case "aircraft":
        return <Plane className="h-3.5 w-3.5 text-amber-300" />;
    }
  };
  return (
    <div className="rounded-2xl border border-white/[0.06] bg-gradient-to-b from-white/[0.04] to-transparent p-4">
      <div className="mb-2.5 inline-flex items-center gap-1.5 text-[10px] font-semibold uppercase tracking-[0.15em] text-sf-muted/70">
        <Icon />
        {title}
      </div>
      <div className="space-y-1.5">{children}</div>
    </div>
  );
}

/** (v3.3.0) Block row: left label in slate-500, right value
 *  in slate-100. Generous vertical padding for readability. */
/** (#10) Baggage GSX loaded for the flight (its handling receipt); nothing
 *  without one. */
function GsxBaggageRow({ flightId }: { flightId: number }) {
  const u = useUnits();
  const [holds, setHolds] = useState<GsxHold[]>([]);
  useEffect(() => {
    let alive = true;
    setHolds([]);
    api
      .flightGsxBaggage(flightId)
      .then((h) => alive && setHolds(h))
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, [flightId]);
  if (holds.length === 0) return null;
  const count = (unit: GsxHold["unit"]) =>
    holds.filter((h) => h.unit === unit).reduce((n, h) => n + h.count, 0);
  const counts = (["bags", "ulds"] as const)
    .map((unit) => ({ unit, n: count(unit) }))
    .filter((c) => c.n > 0)
    .map((c) => t(`fb.load.${c.unit}`, { n: c.n.toLocaleString(intlLocale()) }))
    .join(" + ");
  const weighed = holds.filter((h) => h.weightKg != null);
  const kg = weighed.reduce((n, h) => n + (h.weightKg ?? 0), 0);
  const estimated = holds.some((h) => h.estimated);
  const holdName = (h: string) =>
    h === "front" || h === "rear" ? t(`fb.load.hold.${h}`) : h.charAt(0).toUpperCase() + h.slice(1);
  const detail = holds.map((h) => `${holdName(h.hold)} ${h.count.toLocaleString(intlLocale())}`).join(" · ");
  return (
    <BlockRow
      label={t("fb.load.baggage")}
      value={
        <span title={t("fb.load.baggage_hint")}>
          {counts}
          {weighed.length > 0 && ` · ${estimated ? "≈" : ""}${u.fmt.weight(kg)}`}
          <span className="block text-[10px] text-sf-muted">{detail}</span>
        </span>
      }
    />
  );
}

function BlockRow({
  label,
  value,
}: {
  label: string;
  value: React.ReactNode;
}) {
  const isEmpty = value === "—" || value === null || value === undefined;
  return (
    <div className="flex items-baseline justify-between gap-2 text-[12px]">
      <span className="shrink-0 text-sf-muted">{label}</span>
      <span className="min-w-0 flex-1 border-b border-dotted border-white/[0.06]" />
      <span className={cn("max-w-[60%] text-right", isEmpty ? "text-sf-muted/40" : "text-sf-text")}>
        {value}
      </span>
    </div>
  );
}

/**
 * Format HH:MM in the user's LOCAL timezone from an ISO timestamp.
 * (v3.5.0) — previously rendered UTC with a "Z" suffix; the user
 * preferred seeing block-out/landing times in their wall clock.
 */
function formatTime(iso: string): string {
  try {
    const d = new Date(iso);
    const hh = d.getHours().toString().padStart(2, "0");
    const mm = d.getMinutes().toString().padStart(2, "0");
    return `${hh}:${mm}`;
  } catch {
    return "—";
  }
}

// (v4.18.1) `ActiveFlightCard` ("FLYING NOW") removed: the
// RoutesMapView's LiveFlightPanel shows the active flight in more
// detail; the overlay is left for the selected flight's detail.

// (v3.3.0) `Metric` legacy component removed — DetailBlock +
// BlockRow replace it completely.

// (v4.19.0) `PreflightCard` ("ON GROUND · PRE-FLIGHT") removed:
// user feedback: the map overlay only shows the selected
// flight's detail; the live state is covered by the LiveFlightPanel.

/** (v3.5.0 F4) Compact summary widget: before it took up the whole
 *  map with 7 StatCards in a 2-col grid. Now it is a dense vertical
 *  stack of rows: icon + inline label + value on the right. It takes
 *  ~3× less space.
 *
 *  The average FPM uses **color coding** by landing quality
 *  (aviation convention: green for butter, slate for firm, red for hard):
 *  the same coding as each flight's detail panel, so the user
 *  sees the colored average in the summary without having to open
 *  individual flights.
 */
function StatsWidget({
  stats,
}: {
  stats: {
    count: number;
    totalSec: number;
    totalDistance: number;
    totalPassengers: number;
    totalCargoKg: number;
    totalFuelKg: number;
    passengersFlightCount: number;
    cargoFlightCount: number;
    fuelFlightCount: number;
    avgLandingFpm: number | null;
    fpmFlightCount: number;
  };
}) {
  const u = useUnits();
  const fpmColor =
    stats.avgLandingFpm == null
      ? "text-sf-text"
      : stats.avgLandingFpm > -200
        ? "text-emerald-300"
        : stats.avgLandingFpm > -500
          ? "text-sf-text"
          : "text-rose-300";

  return (
    <div className="space-y-1.5">
      <div className="mb-1 inline-flex items-center gap-1.5 text-[10px] font-semibold uppercase tracking-[0.15em] text-emerald-300">
        <Plane className="h-3 w-3" />
        {t("fb.stats.overview")}
      </div>
      <div className="divide-y divide-sf-border/80 overflow-hidden rounded-lg border border-sf-border bg-sf-surface">
        <CompactRow
          icon={<Plane className="h-3 w-3 text-emerald-300" />}
          label={t("fb.stat.flights")}
          value={stats.count.toString()}
        />
        <CompactRow
          icon={<Clock className="h-3 w-3 text-sky-300" />}
          label={t("fb.stat.total_time")}
          value={formatHM(stats.totalSec)}
        />
        <CompactRow
          icon={<Ruler className="h-3 w-3 text-violet-300" />}
          label={t("fb.stat.distance")}
          value={u.fmt.distance(stats.totalDistance)}
        />
        <CompactRow
          icon={<Users className="h-3 w-3 text-emerald-300" />}
          label={t("fb.stat.passengers")}
          value={
            stats.passengersFlightCount > 0
              ? stats.totalPassengers.toLocaleString("en-US")
              : "—"
          }
        />
        <CompactRow
          icon={<Package className="h-3 w-3 text-violet-300" />}
          label={t("fb.stat.cargo")}
          value={
            stats.cargoFlightCount > 0
              ? `${(stats.totalCargoKg / 1000).toFixed(1)} t`
              : "—"
          }
        />
        <CompactRow
          icon={<Droplet className="h-3 w-3 text-sky-300" />}
          label={t("fb.stat.total_fuel")}
          value={
            stats.fuelFlightCount > 0
              ? `${(stats.totalFuelKg / 1000).toFixed(1)} t`
              : "—"
          }
        />
        <CompactRow
          icon={<Plane className="h-3 w-3 text-amber-300" />}
          label={t("fb.stat.avg_landing_fpm")}
          value={u.fmt.vs(stats.avgLandingFpm)}
          valueClassName={fpmColor}
        />
      </div>
    </div>
  );
}

function CompactRow({
  icon,
  label,
  value,
  valueClassName,
}: {
  icon: React.ReactNode;
  label: string;
  value: string;
  valueClassName?: string;
}) {
  return (
    <div className="flex items-center justify-between px-2.5 py-1.5">
      <div className="flex min-w-0 items-center gap-1.5 text-[10px] uppercase tracking-wide text-sf-muted">
        {icon}
        <span className="truncate">{label}</span>
      </div>
      <span
        className={`shrink-0 font-mono text-xs font-semibold ${
          valueClassName ?? "text-sf-text"
        }`}
      >
        {value}
      </span>
    </div>
  );
}

/** (v3.5.0) Visual timeline between OUT (block-out) and IN (block-in).
 *  Renders a horizontal bar with the times anchored at its
 *  ends: background track + active tracker from the start to
 *  the end (or to "now" if the flight is still open). Style: minimal
 *  + monospaced for the numbers.
 */
function FlightTimeline({
  outIso,
  inIso,
  outLabel,
  inLabel,
}: {
  outIso: string;
  inIso: string | null;
  outLabel: string;
  inLabel: string;
}) {
  const outTime = formatTime(outIso);
  const inTime = inIso ? formatTime(inIso) : "—";
  // Progress is only meaningful when the flight is closed.
  // For open flights we render the tracker at 100% as a visual
  // hint of "in progress", though we could also animate it.
  const closed = inIso !== null;
  return (
    <div className="space-y-2 py-1">
      <div className="relative mx-2 h-1 rounded-full bg-white/[0.06]">
        <div
          className="absolute inset-y-0 left-0 rounded-full bg-gradient-to-r from-emerald-500 to-emerald-400"
          style={{ width: closed ? "100%" : "55%" }}
        />
        <div className="absolute -left-1.5 top-1/2 h-3 w-3 -translate-y-1/2 rounded-full border-2 border-emerald-400 bg-sf-bg shadow-[0_0_6px_rgba(52,211,153,0.3)]" />
        <div
          className={cn(
            "absolute -right-1.5 top-1/2 h-3 w-3 -translate-y-1/2 rounded-full border-2 bg-sf-bg",
            closed ? "border-emerald-400 shadow-[0_0_6px_rgba(52,211,153,0.3)]" : "border-white/20",
          )}
        />
      </div>
      <div className="flex items-baseline justify-between text-[10px] uppercase tracking-wider text-sf-muted/70">
        <div className="flex flex-col items-start">
          <span>{outLabel}</span>
          <span className="font-mono text-sm font-semibold text-sf-text">{outTime}</span>
        </div>
        <div className="flex flex-col items-end">
          <span>{inLabel}</span>
          <span className="font-mono text-sm font-semibold text-sf-text">{inTime}</span>
        </div>
      </div>
    </div>
  );
}

/** (v3.5.0) PERSISTENT cache of planespotters photos indexed by
 *  registration. Two levels:
 *    · Memory (`memCache`): Map for immediate hits without JSON parsing.
 *    · localStorage (`STORAGE_KEY`): persists across sessions so that
 *      when re-entering the FlightBook the photos appear without "loading".
 *  TTL: 30 days: enough to avoid frequent refetches but
 *  allows renewal if the planespotters API changes URLs.
 *  Value `null` = we tried and there was no photo / it failed (no retry
 *  until the entry expires).
 */
const PLANESPOTTERS_STORAGE_KEY = "simfleet:planespotters-cache:v1";
const PLANESPOTTERS_TTL_MS = 30 * 24 * 60 * 60 * 1000; // 30 days

type PlanespottersEntry = { url: string | null; ts: number };

const memCache = new Map<
  string,
  PlanespottersEntry & { inflight?: Promise<string | null> }
>();

/** Reads the whole persisted store when the module loads (only once). */
function loadPersistedCache(): Record<string, PlanespottersEntry> {
  try {
    const raw = localStorage.getItem(PLANESPOTTERS_STORAGE_KEY);
    if (!raw) return {};
    const parsed = JSON.parse(raw) as Record<string, PlanespottersEntry>;
    return parsed && typeof parsed === "object" ? parsed : {};
  } catch {
    return {};
  }
}

/** Saves the whole persisted store (no debounce; the set is small
 *  and writes are infrequent: one per new registration). */
function persistCache(store: Record<string, PlanespottersEntry>): void {
  try {
    localStorage.setItem(PLANESPOTTERS_STORAGE_KEY, JSON.stringify(store));
  } catch {
    // localStorage full or disabled — we ignore it, the mem cache is still fine.
  }
}

// We hydrate the mem cache from localStorage when the module loads.
// This means that when an AircraftThumb component mounts for the
// first time in the session, it already has the previous hits in memory.
(() => {
  const persisted = loadPersistedCache();
  const now = Date.now();
  for (const [reg, entry] of Object.entries(persisted)) {
    if (now - entry.ts < PLANESPOTTERS_TTL_MS) {
      memCache.set(reg, entry);
    }
  }
})();

/** Resolves the thumbnail photo URL from the public
 *  planespotters.net API. Endpoint:
 *    GET https://api.planespotters.net/pub/photos/reg/{reg}
 *  Returns `{ photos: [{ thumbnail_large: { src } }, ...] }`. */
async function fetchPlanespottersPhoto(reg: string): Promise<string | null> {
  const cached = memCache.get(reg);
  if (cached) {
    // If the entry is fresh (within the TTL), use it without refetching.
    if (Date.now() - cached.ts < PLANESPOTTERS_TTL_MS) {
      if (cached.inflight) return cached.inflight;
      return cached.url;
    }
  }
  const inflight = (async () => {
    try {
      // (v6.2.3) Requested from Rust: planespotters now REQUIRES a User-Agent
      // with contact info, which the webview's `fetch()` cannot set (forbidden
      // header), which is why ANY photo stopped showing up. The backend sends the
      // right UA and returns only the URL; the <img> loads it normally.
      const { api } = await import("../lib/tauri");
      return await api.aircraftPhoto(reg);
    } catch {
      return null;
    }
  })();
  memCache.set(reg, { url: null, ts: Date.now(), inflight });
  const url = await inflight;
  const entry: PlanespottersEntry = { url, ts: Date.now() };
  memCache.set(reg, entry);
  // We persist the whole mem cache (without promises); the set is small.
  const toStore: Record<string, PlanespottersEntry> = {};
  for (const [r, e] of memCache.entries()) {
    if (!e.inflight) toStore[r] = { url: e.url, ts: e.ts };
  }
  persistCache(toStore);
  return url;
}

/** React hook that returns the photo URL when the registration
 *  exists and the API responds. If the entry is in the cache (memory or
 *  localStorage), it returns the value immediately with no flicker. */
export function useAircraftPhoto(registration: string | null): string | null {
  const initial = (() => {
    if (!registration) return null;
    const reg = registration.trim().toUpperCase();
    if (!reg || !/^[A-Z0-9-]{3,10}$/.test(reg)) return null;
    const cached = memCache.get(reg);
    if (cached && Date.now() - cached.ts < PLANESPOTTERS_TTL_MS) {
      return cached.url;
    }
    return null;
  })();
  const [url, setUrl] = useState<string | null>(initial);
  useEffect(() => {
    if (!registration) {
      setUrl(null);
      return;
    }
    const reg = registration.trim().toUpperCase();
    if (!reg || !/^[A-Z0-9-]{3,10}$/.test(reg)) {
      setUrl(null);
      return;
    }
    // Cache hit: use the value synchronously to avoid flicker
    // (silhouette → photo). If it is already fresh, no refetch.
    const cached = memCache.get(reg);
    if (cached && !cached.inflight && Date.now() - cached.ts < PLANESPOTTERS_TTL_MS) {
      setUrl(cached.url);
      return;
    }
    let cancelled = false;
    void fetchPlanespottersPhoto(reg).then((u) => {
      if (!cancelled) setUrl(u);
    });
    return () => {
      cancelled = true;
    };
  }, [registration]);
  return url;
}

/** (v3.5.0) Aircraft thumbnail. If the registration has a photo from
 *  planespotters.net, it shows it; otherwise it falls back to an SVG silhouette
 *  derived from the ATC type/title with a deterministic color per airline.
 *  The silhouette → photo transition is instant (no spinner) to
 *  avoid flicker: the silhouette stays as a permanent placeholder
 *  when no photo is available. */
function AircraftThumb({
  type,
  title,
  airline,
  registration,
}: {
  type: string | null;
  title: string | null;
  airline: string | null;
  registration: string | null;
}) {
  const photoUrl = useAircraftPhoto(registration);
  const haystack = `${type ?? ""} ${title ?? ""}`.toLowerCase();
  // The aircraft color derives from the airline for a "livery" feel.
  const liveryColor = colorFromString(airline ?? type ?? "default");
  // Family: we use the most common silhouettes in MSFS.
  let family: "narrow" | "wide" | "regional" | "turboprop" = "narrow";
  if (/(74[478]|777|78[0-9]|a3[345]0|a380|md-?11)/i.test(haystack)) {
    family = "wide";
  } else if (/(crj|atr-?7|erj|e[1-2]9[05]|e1[57][05])/i.test(haystack)) {
    family = "regional";
  } else if (/(atr|dash|q4|tbm|c208|king ?air|kodiak|pc-?12)/i.test(haystack)) {
    family = "turboprop";
  }
  return (
    <div
      className="relative flex aspect-[3/2] w-full items-center justify-center overflow-hidden rounded-xl border border-sf-border bg-gradient-to-br from-slate-900 to-slate-950 ring-1 ring-sf-border"
      title={
        registration && photoUrl
          ? `${registration} · planespotters.net`
          : title ?? type ?? ""
      }
    >
      {photoUrl ? (
        <img
          src={photoUrl}
          alt={`${registration ?? "aircraft"} livery`}
          loading="lazy"
          decoding="async"
          referrerPolicy="no-referrer"
          className="h-full w-full object-cover"
          onError={(ev) => {
            // If the image fails (404 / hot-link), we hide it and the
            // silhouette stays visible underneath.
            (ev.currentTarget as HTMLImageElement).style.display = "none";
          }}
        />
      ) : (
        <AircraftSilhouette family={family} fill={liveryColor} size="large" />
      )}
      {/* Subtle overlay for texture, only when there is NO photo, so as
   not to darken the real photo. */}
      {!photoUrl && (
        <div className="pointer-events-none absolute inset-0 bg-gradient-to-t from-slate-950/60 to-transparent" />
      )}
      {/* Subtle planespotters credit when a real photo is shown. */}
      {photoUrl && (
        <span className="pointer-events-none absolute bottom-1 right-1.5 rounded bg-sf-bg/60 px-1 py-0.5 text-[8px] font-medium uppercase tracking-wider text-sf-text backdrop-blur-sm">
          planespotters.net
        </span>
      )}
      {airline && !photoUrl && (
        <span className="pointer-events-none absolute bottom-2 left-2 right-2 truncate text-center text-[11px] font-semibold uppercase tracking-wider text-white/90">
          {airline}
        </span>
      )}
    </div>
  );
}

/** Minimal SVG silhouette per family. Stroke + fill controlled by
 *  the `fill` prop (color derived from the airline in `AircraftThumb`).
 *  `size` controls the SVG's size inside the container: "large"
 *  for the full-width banner, default for compact uses. */
function AircraftSilhouette({
  family,
  fill,
  size = "small",
}: {
  family: "narrow" | "wide" | "regional" | "turboprop";
  fill: string;
  size?: "small" | "large";
}) {
  const common =
    size === "large"
      ? "h-24 w-24 drop-shadow-lg"
      : "h-12 w-12 drop-shadow";
  if (family === "wide") {
    // Wide-body: thick fuselage + 4 subtle winglets.
    return (
      <svg viewBox="0 0 64 64" className={common} aria-hidden>
        <g fill={fill} stroke={fill} strokeWidth="0.5">
          <path d="M32 6 C36 12 36 24 36 30 L58 38 L58 41 L36 36 L36 50 L42 54 L42 56 L32 53 L22 56 L22 54 L28 50 L28 36 L6 41 L6 38 L28 30 C28 24 28 12 32 6 Z" />
        </g>
      </svg>
    );
  }
  if (family === "regional") {
    // Regional jet: slimmer body, T-tail hinted.
    return (
      <svg viewBox="0 0 64 64" className={common} aria-hidden>
        <g fill={fill} stroke={fill} strokeWidth="0.5">
          <path d="M32 8 C35 14 35 26 35 32 L54 39 L54 41 L35 37 L35 49 L40 53 L40 55 L32 52 L24 55 L24 53 L29 49 L29 37 L10 41 L10 39 L29 32 C29 26 29 14 32 8 Z" />
        </g>
      </svg>
    );
  }
  if (family === "turboprop") {
    // Turboprop: higher wings + propeller nose (circle).
    return (
      <svg viewBox="0 0 64 64" className={common} aria-hidden>
        <g fill={fill} stroke={fill} strokeWidth="0.5">
          <circle cx="32" cy="8" r="2.5" />
          <path d="M32 11 C35 17 35 26 35 32 L52 38 L52 40 L35 36 L35 48 L39 52 L39 54 L32 51 L25 54 L25 52 L29 48 L29 36 L12 40 L12 38 L29 32 C29 26 29 17 32 11 Z" />
        </g>
      </svg>
    );
  }
  // Narrow-body default (737/A320 family).
  return (
    <svg viewBox="0 0 64 64" className={common} aria-hidden>
      <g fill={fill} stroke={fill} strokeWidth="0.5">
        <path d="M32 7 C35 13 35 25 35 31 L56 38 L56 40 L35 36 L35 50 L40 54 L40 56 L32 53 L24 56 L24 54 L29 50 L29 36 L8 40 L8 38 L29 31 C29 25 29 13 32 7 Z" />
      </g>
    </svg>
  );
}

/** Derives a deterministic HSL color from a string (airline
 *  name / type). Same input → same color, so each
 *  airline keeps its livery consistent across flights. */
function colorFromString(s: string): string {
  let hash = 0;
  for (let i = 0; i < s.length; i++) {
    hash = (hash * 31 + s.charCodeAt(i)) & 0xffffffff;
  }
  const hue = Math.abs(hash) % 360;
  return `hsl(${hue} 65% 60%)`;
}

/** (v3.5.0) Disabled tabs that live on top of the detail card.
 *  Sections: Checklist (procedures), Weather (METAR / TAF + Windy),
 *  NOTAMs (SimBrief OFP).
 *  Today they render opaque + cursor not-allowed; each one shows a colored
 *  dot to visually identify the category. When they are
 *  implemented, `disabled` will be removed and the handler hooked up.
 *
 *  (v3.6.0 Phase H — Epic E) **Checklist** IS ALREADY enabled when
 *  a flight is selected. Clicking it opens the ChecklistWidget as a
 *  glass overlay over the map.
 */
function DetailActionsBar({
  selectedFlightId,
  selectedFlightSource,
  onToggleChecklist,
  checklistOpen,
  onToggleVs,
  vsOpen,
  vsHasSnapshot,
}: {
  selectedFlightId: number | null;
  selectedFlightSource: string | null;
  onToggleChecklist: () => void;
  checklistOpen: boolean;
  onToggleVs: () => void;
  vsOpen: boolean;
  vsHasSnapshot: boolean;
}) {
  const checklistDisabled = selectedFlightId == null;
  // (v4.0.0 — P3 + P3.2) Tabs gated by the flight's source:
  //   · **Checklist**: only flights made in SimFleet (`simconnect`).
  //     For VAS imports the rubric depends on simvars that don't exist
  //     in the .bin (lights, pitch, etc.), so the score would be misleading.
  //   · **Weather**: only `simconnect` flights. Imports have no
  //     historical wind/clouds and the free APIs don't allow
  //     historical queries.
  //   · **NOTAMs** stays visible for any selected flight
  //     (the modal works out whether the SimBrief OFP matches).
  const isSimflownFlight = selectedFlightSource === "simconnect";
  const allTabs = [
    {
      key: "checklist" as const,
      icon: <ClipboardCheck className="h-3.5 w-3.5" />,
      label: t("fb.tabs.checklist"),
      dot: "bg-emerald-400",
      enabled: !checklistDisabled,
      onClick: onToggleChecklist,
      active: checklistOpen,
    },
    {
      // (v6.2.11) Crew VS: HISTORICAL per flight. Enabled ONLY if that flight
      // has a saved duel (Héctor flew it too). It shows THAT flight's duel,
      // not the live one.
      key: "vs" as const,
      icon: <Swords className="h-3.5 w-3.5" />,
      label: t("vs.tab"),
      dot: vsHasSnapshot ? "bg-fuchsia-400" : "bg-slate-500",
      enabled: vsHasSnapshot,
      onClick: onToggleVs,
      active: vsOpen,
    },
    // (v4.23.0) NOTAMs tab removed at the user's request ("I'm not
    // interested in this anymore"). NotamsModal deleted along with its i18n keys.
  ];
  const tabs = allTabs.filter((t) => {
    if (t.key === "checklist" && !isSimflownFlight) return false;
    if (t.key === "vs" && !isSimflownFlight) return false;
    return true;
  });
  return (
    <div className="flex shrink-0 gap-1.5">
      {tabs.map((tab) => (
        <button
          key={tab.label}
          disabled={!tab.enabled}
          onClick={tab.onClick}
          title={
            tab.enabled
              ? tab.active
                ? t("fb.checklist.close.tooltip")
                : t("fb.checklist.open.tooltip")
              : tab.key === "vs"
                ? t("vs.waiting")
                : checklistDisabled && tab.key === "checklist"
                  ? t("fb.checklist.disabled.tooltip")
                  : t("fb.tabs.coming_soon", { feature: tab.label })
          }
          className={`relative inline-flex items-center gap-1.5 rounded-lg border py-1.5 pl-2.5 pr-5 text-[11px] font-medium ring-1 transition-all ${
            tab.active
              ? tab.key === "vs"
                ? "border-fuchsia-500/60 bg-fuchsia-500/15 text-fuchsia-100 ring-fuchsia-500/30"
                : "border-brand-500/60 bg-brand-500/15 text-brand-100 ring-brand-500/30"
              : tab.enabled
                ? "border-sf-border/60 bg-sf-surface text-sf-text ring-sf-border/60 hover:border-brand-500/40 hover:bg-sf-raised"
                : "border-sf-border/60 bg-sf-surface text-sf-text/90 opacity-60 ring-sf-border/60 disabled:cursor-not-allowed"
          }`}
        >
          <span
            className={`absolute right-1.5 top-1.5 inline-block h-1.5 w-1.5 rounded-full ${tab.dot}`}
            aria-hidden
          />
          <span className="text-sf-text">{tab.icon}</span>
          <span className="leading-none">{tab.label}</span>
        </button>
      ))}
    </div>
  );
}

/** (v3.5.0) Sidebar row — single-line compact representation of a
 *  flight, designed to fit ~12+ rows in a 300px column.
 *  Layout:
 *    ICAO → ICAO          duration
 *    aircraft · date
 *  Selected state: emerald accent + left-border ribbon.
 *  Hover trash icon on the right.
 */
function CompactFlightRow({
  entry,
  selected,
  onSelect,
  onDelete,
}: {
  entry: FlightLogEntry;
  selected: boolean;
  onSelect: () => void;
  onDelete: () => void;
}) {
  const duration =
    entry.flightTimeS !== null ? formatHM(entry.flightTimeS) : "—";
  const aircraft = cleanAircraftLabel(entry.aircraftAtcType ?? entry.aircraftTitle);
  // (v4.0.0 — P3.3 + P3.4) Imported flight (VAS-ACARS or other): an
  // "Imported" badge is shown and the score grade is **hidden**.
  // The rubric depends on simvars the .bin does not expose (lights,
  // pitch, gear, flaps, etc.), so most rules would come out
  // "skipped" and the resulting grade is misleading. The user decided
  // to leave those flights without a visible score in the sidebar.
  const isImported = entry.source !== "simconnect";
  const showScore = !!entry.scoreGrade && !isImported;
  return (
    <li
      onClick={onSelect}
      data-flight-id={entry.id}
      title={
        selected ? t("fb.action.deselect") : t("fb.card.select_tooltip")
      }
      className={`group relative cursor-pointer overflow-hidden rounded-lg px-2 py-1.5 transition-colors ${
        selected
          ? "bg-brand-500/15 ring-1 ring-brand-500/40"
          : "hover:bg-sf-raised"
      }`}
    >
      {selected && (
        <span className="absolute left-0 top-0 h-full w-0.5 bg-brand-400" />
      )}
      <div className="flex items-center justify-between gap-2 font-mono">
        <span className="flex min-w-0 items-center gap-1.5">
          {/* (v4.8.0) Mini airline logo: quick visual identity
   in the feed. Falls back to a code chip if there is no logo. */}
          <AirlineLogo
            icao={entry.airlineIcao}
            name={entry.aircraftAirline}
            size={16}
          />
          <span
            className={`truncate text-sm font-bold tracking-tight ${
              selected ? "text-sf-text" : "text-sf-text"
            }`}
          >
            <span>{entry.originIcao ?? "?"}</span>
            <span
              className={`mx-1 ${
                selected ? "text-brand-300" : "text-brand-400/70"
              }`}
            >
              →
            </span>
            <span>{entry.destinationIcao ?? "?"}</span>
          </span>
        </span>
        <span className="flex shrink-0 items-center gap-1 font-sans text-[10px] tabular-nums text-sf-muted">
          {entry.maxSimRate != null && <AcceleratedBadge rate={entry.maxSimRate} />}
          {duration}
        </span>
      </div>
      {/* (v3.6.0 Phase H — Epic C → v3.6.1 fix I1) **Callsign** preferred
   over flight_number. The user reported: "DAL1803 / JBU8774 /
   AAL9833" (3-letter ICAO + number) is the format they use to
   identify flights, not the IATA "DL3880". Falls back to
   flight_number if no callsign was captured.
   (23/10) Callsign, aircraft, date and note on ONE line (before they were two):
   the list is narrower and more flights fit. */}
      <div className="mt-0.5 flex items-center justify-between gap-1.5 text-[10px] text-sf-muted">
        <span className="min-w-0 truncate">
          {(entry.callsign || entry.flightNumber) && (
            <>
              <span className="font-mono font-semibold text-sky-300">
                {entry.callsign ?? entry.flightNumber}
              </span>
              <span className="mx-1 text-sf-muted/70">·</span>
            </>
          )}
          {aircraft && <span className="text-sf-muted">{aircraft}</span>}
          {aircraft && <span className="mx-1 text-sf-muted/70">·</span>}
          {formatDate(entry.startedAt)}
        </span>
        <span className="flex shrink-0 items-center gap-1">
          <button
            onClick={(ev) => {
              ev.stopPropagation();
              onDelete();
            }}
            title={t("fb.delete.confirm")}
            className="hidden shrink-0 rounded p-0.5 text-sf-muted/70 transition-colors hover:bg-rose-500/15 hover:text-rose-300 group-hover:block"
          >
            <Trash2 className="h-2.5 w-2.5" />
          </button>
          {isImported ? (
            <span
              title={t("fb.imported_flight.detail")}
              className="shrink-0 rounded bg-sky-500/15 px-1 py-px text-[9px] font-medium uppercase tracking-wide text-sky-300 ring-1 ring-sky-500/30"
            >
              {t("fb.imported_flight.badge")}
            </span>
          ) : showScore ? (
            <span
              title={
                entry.scoreTotal !== null && entry.scoreMax !== null
                  ? `${entry.scoreTotal}/${entry.scoreMax}`
                  : undefined
              }
              className={`shrink-0 rounded px-1 py-px font-mono text-[10px] font-bold ${gradeBadgeClass(
                entry.scoreGrade!,
              )}`}
            >
              {entry.scoreGrade}
            </span>
          ) : null}
        </span>
      </div>
    </li>
  );
}

/** Shortens the fallback gate format. Returns the original string
 *  when it already comes in a short format ("Stand · ...") or when it
 *  matches no known pattern. */
/** Only the gate number: the short card already says «Gates». */
function gateOnly(gate: string | null): string {
  return gate ? shortGate(gate).replace(/^gate\s*/i, "") : "—";
}

function shortGate(gate: string): string {
  // New format: "Stand · 320° 280m de EBBR": already short.
  if (gate.startsWith("Stand")) return gate;
  // Legacy format: "Position: 50.9012, 4.4844"
  const m = gate.match(/^Position:\s*(-?\d+(?:\.\d+)?),\s*(-?\d+(?:\.\d+)?)/);
  if (!m) return gate;
  const lat = Number(m[1]).toFixed(2);
  const lon = Number(m[2]).toFixed(2);
  return `${lat},${lon}`;
}

/** (v3.6.0 Phase H — Epic E) Tailwind class of the grade badge in
 *  the sidebar. Grade A green, B sky, C amber, D orange, F rose. */
function gradeBadgeClass(grade: string): string {
  switch (grade) {
    case "A":
      return "bg-emerald-500/20 text-emerald-200 ring-1 ring-emerald-500/40";
    case "B":
      return "bg-sky-500/20 text-sky-200 ring-1 ring-sky-500/40";
    case "C":
      return "bg-amber-500/20 text-amber-200 ring-1 ring-amber-500/40";
    case "D":
      return "bg-orange-500/20 text-orange-200 ring-1 ring-orange-500/40";
    default:
      return "bg-rose-500/20 text-rose-200 ring-1 ring-rose-500/40";
  }
}

function formatHM(seconds: number): string {
  if (!Number.isFinite(seconds) || seconds <= 0) return "0m";
  const h = Math.floor(seconds / 3600);
  const m = Math.floor((seconds % 3600) / 60);
  if (h === 0) return `${m}m`;
  return `${h}h ${m.toString().padStart(2, "0")}m`;
}

function formatDate(iso: string): string {
  try {
    const d = new Date(iso);
    // (v3.4.0) Locale resolved from the i18n module: it reflects the
    // user's persisted preference (ES/EN). Before, it hardcoded
    // "es-ES" and the month abbreviations came out in Spanish even if the
    // user had the app in EN.
    const intl = intlLocale();
    return d.toLocaleString(intl, {
      day: "2-digit",
      month: "short",
      hour: "2-digit",
      minute: "2-digit",
    });
  } catch {
    return iso.slice(0, 10);
  }
}

/** (v3.6.0 Phase H — Epic D) Horizontal strip of airline chips
 *  floating over the map. Each chip represents an airline with flights
 *  in the history. Click toggle = enables/disables the filter. When
 *  a chip is active, the sidebar + the map + the KPIs are recalculated
 *  for that airline.
 *
 *  Layout: horizontal scrollable row, contained max-width so it doesn't
 *  invade the center of the map. Absolute position with enough
 *  z-index not to interfere with the MapLibre controls.
 */
function AirlineTagFilter() {
  const airlines = useFlightLogStore((s) => s.airlines);
  const selected = useFlightLogStore((s) => s.selectedAirline);
  const setSelected = useFlightLogStore((s) => s.setSelectedAirline);
  // (v3.6.3 fix J4) Auto-hide tags with flight_count = 0 (it can
  // happen if the list gets out of date).
  // (v6.2.36) MERGE of duplicate logos: the backend may emit several
  // tags for the same airline (space/case variants, or
  // icao vs a dirty aircraft_airline such as "DAL (N374DA)"). We collapse them
  // by canonical key, SUMMING flights, and keep the variant with the
  // most flights as the representative (the one with an icao wins ties).
  const visible = useMemo(() => {
    const byKey = new Map<string, AirlineTag>();
    for (const a of airlines) {
      if (a.flightCount <= 0) continue;
      const key = canonicalAirlineKey(a.icao, a.name);
      if (!key) continue;
      const prev = byKey.get(key);
      if (!prev) {
        byKey.set(key, { ...a });
      } else {
        const merged: AirlineTag = {
          // Representative = the one with the most flights; on a tie, the one with an icao.
          icao: prev.icao ?? a.icao,
          name:
            (a.flightCount > prev.flightCount ? a.name : prev.name) ||
            prev.name,
          flightCount: prev.flightCount + a.flightCount,
        };
        // If the new variant has more flights, it inherits its icao/name.
        if (a.flightCount > prev.flightCount) {
          merged.icao = a.icao ?? prev.icao;
          merged.name = a.name;
        }
        byKey.set(key, merged);
      }
    }
    // (v6.2.66) SECOND merge by resolved VISIBLE NAME: collapses variants
    // that the canonical key did not join (e.g. an icao without IATA vs the full
    // name, or "DAL" vs "Delta Air Lines"). We resolve the real name with
    // `icaoToName` so both faces of the same airline land together and
    // their count is summed (end of the duplicate chip).
    const byName = new Map<string, AirlineTag>();
    for (const a of byKey.values()) {
      const display = (icaoToName(a.icao) ?? a.name ?? "")
        .toLowerCase()
        .replace(/[^a-z0-9]/g, "");
      const nkey = display || `#${a.icao ?? a.name}`;
      const prev = byName.get(nkey);
      if (!prev) {
        byName.set(nkey, { ...a });
      } else {
        const takeNew = a.flightCount > prev.flightCount;
        byName.set(nkey, {
          icao: (takeNew ? a.icao : prev.icao) ?? prev.icao ?? a.icao,
          name: (takeNew ? a.name : prev.name) || prev.name || a.name,
          flightCount: prev.flightCount + a.flightCount,
        });
      }
    }
    return [...byName.values()].sort((x, y) => y.flightCount - x.flightCount);
  }, [airlines]);
  if (visible.length === 0) return null;
  return (
    <div
      // (v3.31.0 #15) Usable horizontal scroll: the mouse's VERTICAL
      // wheel is translated into horizontal scrolling (trackpads and
      // touch already swipe sideways with overflow-x-auto). Before there was no
      // way to see the tags that overflowed on the right with a mouse.
      onWheel={(e) => {
        if (e.deltaY !== 0) {
          e.currentTarget.scrollLeft += e.deltaY;
        }
      }}
      style={{ scrollbarWidth: "none" }}
      className="flex w-full items-center gap-2 overflow-x-auto rounded-2xl border border-sf-border/50 bg-slate-950/70 px-2.5 py-2 shadow-lg ring-1 ring-sf-border/50 backdrop-blur-md [scrollbar-width:thin] [mask-image:linear-gradient(to_right,black_calc(100%-40px),transparent)]"
    >
      {/* (v4.21.0) Redesigned chips: each one with its own border + background
   (before plain text), counter in a mini-pill, soft glow on the
   active one and a hover transition: visual harmony as requested. */}
      <button
        onClick={() => setSelected(null)}
        className={`shrink-0 rounded-full border px-3 py-1 text-[11px] font-semibold transition-all duration-150 ${
          selected == null
            ? "border-emerald-400/50 bg-emerald-500/20 text-emerald-100 shadow-[0_0_10px_rgba(52,211,153,0.25)]"
            : "border-sf-border/60 bg-sf-surface text-sf-muted hover:border-slate-500/60 hover:bg-sf-raised hover:text-sf-text"
        }`}
      >
        {t("fb.airline.all")}
      </button>
      <span className="h-4 w-px shrink-0 bg-slate-700/60" />
      {visible.map((a) => {
        const key = a.icao ?? a.name;
        const isActive = selected
          ? a.icao
            ? selected.icao === a.icao
            : selected.icao === null && selected.name === a.name
          : false;
        return (
          <button
            key={key}
            onClick={() =>
              setSelected(
                isActive ? null : { icao: a.icao, name: a.name },
              )
            }
            title={a.name}
            className={`group flex shrink-0 items-center gap-1.5 rounded-full border px-2.5 py-1 text-[11px] font-medium transition-all duration-150 ${
              isActive
                ? "border-brand-500/50 bg-brand-500/15 text-brand-100"
                : "border-sf-border/60 bg-sf-surface text-sf-text/90 hover:border-slate-500/60 hover:bg-sf-raised hover:text-sf-text"
            }`}
          >
            {/* (v4.8.0) Mini airline logo in the filter chip. */}
            <AirlineLogo icao={a.icao} name={a.name} size={15} />
            <span className="font-mono font-semibold tracking-wide">
              {a.icao ?? a.name.slice(0, 3).toUpperCase()}
            </span>
            <span
              className={`rounded-full px-1.5 py-px text-[10px] font-semibold tabular-nums transition-colors ${
                isActive
                  ? "bg-brand-500/25 text-brand-100"
                  : "bg-sf-raised text-sf-muted group-hover:bg-sf-border group-hover:text-sf-text"
              }`}
            >
              {a.flightCount}
            </span>
          </button>
        );
      })}
    </div>
  );
}

/** (v3.6.0 Phase H — Epic E) Checklist widget (score breakdown).
 *  It opens as a glass overlay over the map when the user clicks
 *  the Checklist button in the DetailActionsBar.
 *
 *  Two modes:
 *    · `expanded = false` → compact, 360x520, top-right corner.
 *    · `expanded = true`  → fullsize, almost the whole map, scrollable.
 *
 *  Loads the report via `api.scoreGetReport(flightId)`, which returns the
 *  persisted one if it exists, or computes it on the fly. Each phase is shown
 *  with its "X/Y" total, expandable on click to see the individual
 *  rules (passed/failed) + evidence.
 */
/** (v4.1.0) Canonical chronological order of the phases for the checklist.
 *  Mirrors `scoring::rubric::phase_order` in the backend. `general` (limits
 *  for the whole flight) goes last; unknown ones at the bottom. */
const PHASE_ORDER: Record<string, number> = {
  pre_departure: 0,
  preflight: 0,
  pushback: 1,
  taxi_out: 2,
  takeoff: 3,
  takeoff_accel: 4,
  initial_climb: 5,
  climb: 6,
  climbing: 6,
  cruise: 7,
  descent: 8,
  initial_approach: 9,
  final_approach: 10,
  approach: 10,
  landing: 11,
  taxi_in: 12,
  landed_rollout: 12,
  arrived: 13,
  parking: 13,
  deboarding: 13,
  general: 14,
};
const phaseOrder = (p: string): number =>
  p in PHASE_ORDER ? PHASE_ORDER[p] : 99;

function ChecklistWidget({
  flightId,
  flight,
  techlogManaged,
  onClose,
}: {
  flightId: number;
  /** (21/10) To show the flight's Tech Log note inside the score. */
  flight?: FlightLogEntry | null;
  techlogManaged?: boolean;
  onClose: () => void;
}) {
  const [report, setReport] = useState<import("../lib/types").ScoreReport | null>(
    null,
  );
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [expanded, setExpanded] = useState(false);
  const [openPhases, setOpenPhases] = useState<Set<string>>(new Set());

  useEffect(() => {
    let cancelled = false;
    setLoading(true);
    setError(null);
    import("../lib/tauri")
      .then(({ api }) => api.scoreGetReport(flightId))
      .then((rep) => {
        if (!cancelled) {
          setReport(rep);
          setLoading(false);
        }
      })
      .catch((e) => {
        if (!cancelled) {
          setError(String(e));
          setLoading(false);
        }
      });
    return () => {
      cancelled = true;
    };
  }, [flightId]);

  // (v4.17.0) LIVE refresh: when the backend scoring finishes
  // (`score:done`, emitted when the flight ends or after a re-score), if the
  // report belongs to THIS flight we apply it straight from the payload, without
  // having to close/reopen the widget or switch screens (reported bug:
  // "the evaluation doesn't show up until I switch screens").
  useEffect(() => {
    let unsub: (() => void) | null = null;
    let cancelled = false;
    import("../lib/tauri")
      .then(({ api }) =>
        api.onScoreDone((rep) => {
          if (!cancelled && rep.flightId === flightId) {
            setReport(rep);
            setLoading(false);
            setError(null);
          }
        }),
      )
      .then((u) => {
        if (cancelled) u();
        else unsub = u;
      })
      .catch(() => {});
    return () => {
      cancelled = true;
      if (unsub) unsub();
    };
  }, [flightId]);

  // (v4.1.0) Groups by phase, counts passed/applicable (the "na" ones don't
  // count), and SORTS chronologically. Before, the render preserved the
  // order of `items`, which came persisted in alphabetical order → "approach"
  // on top and "taxi" at the bottom. Now it always goes pre-departure → … → arrived.
  const byPhase = useMemo(() => {
    if (!report) return [];
    type Group = {
      phase: string;
      items: typeof report.items;
      done: number;
      applicable: number;
    };
    const groups: Group[] = [];
    for (const item of report.items) {
      let g = groups.find((x) => x.phase === item.phase);
      if (!g) {
        g = { phase: item.phase, items: [], done: 0, applicable: 0 };
        groups.push(g);
      }
      g.items.push(item);
      if (item.status === "done") {
        g.done += 1;
        g.applicable += 1;
      } else if (item.status === "missed") {
        g.applicable += 1;
      }
    }
    groups.sort((a, b) => phaseOrder(a.phase) - phaseOrder(b.phase));
    return groups;
  }, [report]);

  return (
    <div
      className={`pointer-events-auto absolute z-30 rounded-2xl border border-sf-border/80 bg-sf-bg/90 shadow-2xl ring-1 ring-sf-border/70 backdrop-blur-xl transition-all ${
        expanded
          ? "inset-3 flex flex-col"
          : "right-3 top-16 flex max-h-[60vh] w-[340px] flex-col"
      }`}
    >
      <header className="flex shrink-0 items-center justify-between gap-2 border-b border-sf-border px-3 py-2">
        <div className="flex min-w-0 items-center gap-2">
          <ClipboardCheck className="h-3.5 w-3.5 shrink-0 text-emerald-300" />
          <span className="truncate text-xs font-semibold text-sf-text">
            {t("fb.checklist.title")}
          </span>
          {report && (
            <span
              className={`shrink-0 rounded px-1.5 py-0.5 font-mono text-[10px] font-bold ${gradeBadgeClass(
                report.grade,
              )}`}
            >
              {Math.round(report.percentage)}% · {report.total}/{report.max}
            </span>
          )}
        </div>
        <div className="flex shrink-0 items-center gap-1">
          <button
            onClick={() => setExpanded((v) => !v)}
            title={expanded ? t("fb.checklist.shrink") : t("fb.checklist.expand")}
            className="rounded p-1 text-sf-muted hover:bg-sf-raised hover:text-sf-text"
          >
            {expanded ? "⤢" : "⤡"}
          </button>
          <button
            onClick={onClose}
            title={t("common.close")}
            className="rounded p-1 text-sf-muted hover:bg-sf-raised hover:text-sf-text"
          >
            ×
          </button>
        </div>
      </header>
      <div className="min-h-0 flex-1 overflow-y-auto p-2">
        {loading && (
          <div className="px-2 py-6 text-center text-xs text-sf-muted">
            {t("fb.checklist.loading")}
          </div>
        )}
        {error && (
          <div className="rounded bg-rose-500/10 px-3 py-2 text-xs text-rose-300 ring-1 ring-rose-500/30">
            {error}
          </div>
        )}
        {!loading && !error && byPhase.length === 0 && (
          <div className="px-2 py-6 text-center text-xs text-sf-muted">
            {t("fb.checklist.empty")}
          </div>
        )}
        {/* (21/10) The flight's Tech Log note and events (TechLog or SimFleet). */}
        {flight && (
          <div className="mb-2">
            <TechLogFlightCard flight={flight} own={!techlogManaged} fallback={null} />
          </div>
        )}
        {byPhase.map((group) => {
          const isOpen = openPhases.has(group.phase);
          const pct =
            group.applicable > 0 ? (group.done / group.applicable) * 100 : 100;
          const phaseColor =
            pct >= 95
              ? "text-emerald-300"
              : pct >= 70
                ? "text-amber-300"
                : "text-rose-300";
          return (
            <div
              key={group.phase}
              className="mb-1 rounded-lg border border-sf-border/70 bg-sf-surface"
            >
              <button
                onClick={() =>
                  setOpenPhases((s) => {
                    const next = new Set(s);
                    if (next.has(group.phase)) next.delete(group.phase);
                    else next.add(group.phase);
                    return next;
                  })
                }
                className="flex w-full items-center justify-between gap-2 px-3 py-2 text-left text-[11px] font-medium text-sf-text hover:bg-sf-raised/70"
              >
                <span className="flex items-center gap-2">
                  <span className="text-[10px] text-sf-muted">
                    {isOpen ? "▾" : "▸"}
                  </span>
                  <span className="capitalize">
                    {phaseLabelText(group.phase)}
                  </span>
                </span>
                <span className={`font-mono tabular-nums ${phaseColor}`}>
                  {group.done}/{group.applicable}
                </span>
              </button>
              {isOpen && (
                <ul className="space-y-1 border-t border-sf-border/70 px-3 py-2">
                  {group.items.map((it) => {
                    // (v4.1.0) Pure checklist: ✓ passed / ✗ not passed
                    // / — not applicable (missing data, or not applicable to this
                    // aircraft type). The "—" do NOT penalize the phase's %.
                    const ruleLabel = ruleLabelText(it.ruleId, it.label);
                    const why = evidenceText(it);
                    const icon =
                      it.status === "done"
                        ? "✓"
                        : it.status === "missed"
                          ? "✗"
                          : "—";
                    const iconClass =
                      it.status === "done"
                        ? "text-emerald-400"
                        : it.status === "missed"
                          ? "text-rose-400"
                          : "text-sf-muted/70";
                    return (
                      <li
                        key={it.ruleId}
                        className="flex items-baseline gap-2 text-[10px]"
                      >
                        <span
                          className={`w-3 shrink-0 text-center font-bold ${iconClass}`}
                          title={
                            it.status === "na"
                              ? t("fb.checklist.severity.skipped")
                              : undefined
                          }
                        >
                          {icon}
                        </span>
                        <span
                          className={`min-w-0 ${
                            it.status === "na"
                              ? "text-sf-muted"
                              : "text-sf-text/90"
                          }`}
                        >
                          {ruleLabel}
                          {/* (21/10) Why: what was measured (✗) or the reason (—). */}
                          {why && (
                            <span className="block text-[9px] text-sf-muted">{why}</span>
                          )}
                        </span>
                      </li>
                    );
                  })}
                </ul>
              )}
            </div>
          );
        })}
      </div>
    </div>
  );
}

/** Maps the stable phase id to a translated label (no dictionary for
 *  each one; we use an i18n fallback with a dynamic key). */
function phaseLabelText(phase: string): string {
  const key = `fb.checklist.phase.${phase}`;
  const translated = t(key);
  if (translated === key) {
    // No translation → human-readable fallback of the ID.
    return phase.replace(/_/g, " ");
  }
  return translated;
}

/** (21/10) Technical evidence that is of no use to the pilot. */
const HIDDEN_EVIDENCE = new Set([
  "samples",
  "samples_considered",
  "takeoff_roll_samples_skipped",
  "rollout_exit_samples_skipped",
  "app",
  "limit_kt",
]);
/** (21/10) Counters that only say something when they are not 0. */
const COUNT_EVIDENCE = new Set(["gear_up", "flaps_not_landing", "sink_over_1100_fpm", "bank_over_15", "warnings", "cautions"]);

/** (21/10) Why an item: for ✗, the measured values ("Max IAS: 305");
 *  for — (no data), the reason if known. */
function evidenceText(it: import("../lib/types").ScoreItem): string | null {
  const ev = it.evidence as Record<string, unknown> | null;
  if (!ev || typeof ev !== "object") return null;
  if (it.status === "na") {
    const reason = ev.reason;
    if (typeof reason !== "string") return null;
    const key = `fb.reason.${reason}`;
    const text = t(key);
    return text === key ? null : text;
  }
  if (it.status !== "missed") return null;
  const parts = Object.entries(ev)
    .filter(
      ([k, v]) =>
        !HIDDEN_EVIDENCE.has(k) && v !== null && typeof v !== "object" && !(COUNT_EVIDENCE.has(k) && v === 0),
    )
    .map(([k, v]) => {
      const key = `fb.ev.${k}`;
      const label = t(key) === key ? k.replace(/_/g, " ") : t(key);
      const value =
        typeof v === "boolean" ? t(v ? "common.yes" : "common.no") : typeof v === "number" ? v.toLocaleString("en-US") : String(v);
      return `${label}: ${value}`;
    });
  return parts.length > 0 ? parts.join(" · ") : null;
}

/** (v3.7.0 Phase O) Maps the stable rule_id to a translated label.
 *  If there is no translation for the id, we use the `fallback` (the EN
 *  label that comes from the backend in `ScoreItem.label`). This lets
 *  old pre-v3.7 rules keep showing something reasonable until
 *  the flight is re-evaluated with the new rubric. */
function ruleLabelText(ruleId: string, fallback: string): string {
  const key = `fb.rule.${ruleId}`;
  const translated = t(key);
  if (translated === key) {
    return fallback;
  }
  return translated;
}

/** (#32) The flight was flown with time acceleration: its times are not
 *  real-time times. Shows the highest rate ("x4"). */
function AcceleratedBadge({ rate }: { rate: number }) {
  const r = Number.isInteger(rate) ? String(rate) : rate.toFixed(1);
  return (
    <span
      title={t("fb.accelerated.tooltip", { rate: r })}
      className="rounded border border-violet-400/30 bg-violet-500/10 px-1 py-px text-[9px] font-semibold text-violet-300"
    >
      {t("fb.accelerated.badge", { rate: r })}
    </span>
  );
}

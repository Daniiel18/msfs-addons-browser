import { create } from "zustand";
import type { AirlineTag, FlightLogEntry, FlightStatus } from "../lib/types";
import { api } from "../lib/tauri";
import { t } from "../lib/i18n";
import { nativeNotify } from "../lib/nativeNotify";
import { cleanAtcType } from "../lib/aircraft";

/**
 * (v4.0.0 — P1 fix flicker) Smart merger for the `FlightStatus`
 * coming from the watcher (`flight://current` event).
 *
 * **Why it exists**: the watcher has two paths that emit that event:
 *
 *   1. **SimConnect FFI thread**: 4Hz, full state (lat/lon/heading/
 *      phase/airport/gate populated).
 *   2. **Process+SimBrief fallback thread**: every 5s, partial
 *      (the "live" fields come out as `null` because the fallback has
 *      no SimConnect).
 *
 * Before, this store did `set({ status: s })`, a total REPLACE, and
 * when the fallback overwrote the SC thread's state, the live fields
 * were emptied → `FlyingNowBadge` disappeared until the next
 * SC thread frame (~250ms). Flicker reported by the user.
 *
 * Even with the backend fix (fallback doesn't emit when sc_connected),
 * this function is defense in depth: if for any reason an emit
 * arrives with `null` live fields while `simconnectConnected`
 * stays `true` on both sides, we preserve the last
 * known value. Last-known-good at the store level.
 *
 * Precise rule: for EACH field in `LIVE_FIELDS`, if
 *   · the new event brings it as `null`/`undefined`, AND
 *   · the previous state had it with a value, AND
 *   · both states have `simconnectConnected = true`
 * → keep the previous value.
 *
 * If `simconnectConnected` goes true→false, that is a real
 * disconnect: we accept the new state without merging (the fallback's
 * wipe queries must be visible so the UI reflects the disconnect).
 */
const LIVE_FIELDS = [
  "currentLat",
  "currentLon",
  "currentAltFt",
  "currentGroundSpeedKt",
  "currentHeadingDeg",
  "onGround",
  "phaseLabel",
  "currentGate",
  "currentAirportIcao",
] as const;

function mergeFlightStatus(
  prev: FlightStatus | null,
  next: FlightStatus,
): FlightStatus {
  if (!prev) return next;
  const bothConnected = !!prev.simconnectConnected && !!next.simconnectConnected;
  if (!bothConnected) {
    // No SC on either side → the new event is authoritative.
    return next;
  }
  const merged: FlightStatus = { ...next };
  const prevRec = prev as unknown as Record<string, unknown>;
  const nextRec = next as unknown as Record<string, unknown>;
  const mergedRec = merged as unknown as Record<string, unknown>;
  for (const field of LIVE_FIELDS) {
    const nextVal = nextRec[field];
    const prevVal = prevRec[field];
    if ((nextVal === null || nextVal === undefined) && prevVal != null) {
      mergedRec[field] = prevVal;
    }
  }
  return merged;
}

/**
 * Flight log state. The entries are inserted by the SimConnect
 * watcher (Rust) and the app draws them on the map as solid green
 * lines (unlike SimBrief, which uses dashed cyan).
 *
 * The store subscribes to the `flightlog://changed` event in the
 * bootstrap to refresh the list when the watcher detects a
 * takeoff/landing without needing polling.
 */
interface FlightLogState {
  entries: FlightLogEntry[];
  /** Watcher state: is MSFS running? Which OFP matches as the
   *  active flight? The watcher emits events on change; we
   *  store it here so the UI reads it without polling. */
  status: FlightStatus | null;
  loading: boolean;
  lastError: string | null;

  /** (v3.6.0 Phase H — Epic D) Airlines detected in the history.
   *  Loaded in the bootstrap + after each reload of entries. */
  airlines: AirlineTag[];
  /** (v3.6.0) Selected airline tag. `null` = no filter (all the
   *  flights). When set, RoutesMapView dims routes that don't
   *  match and StatsWidget shows specific KPIs. The key is the ICAO
   *  when available (preferred), otherwise the `name` as a fallback. */
  selectedAirline: { icao: string | null; name: string } | null;
  setSelectedAirline: (
    tag: { icao: string | null; name: string } | null,
  ) => void;

  /** (v3.6.3 fix J2) VAS-ACARS import progress. Global so that
   *  when the user closes Settings and reopens it, the button keeps
   *  showing the progress bar where it was. `null` = idle. */
  vasImport: {
    running: boolean;
    current: number;
    total: number;
    phase: "started" | "importing" | "done";
  } | null;
  setVasImport: (
    p:
      | {
          running: boolean;
          current: number;
          total: number;
          phase: "started" | "importing" | "done";
        }
      | null,
  ) => void;

  bootstrap: () => Promise<void>;
  reload: () => Promise<void>;
  reloadAirlines: () => Promise<void>;
  remove: (id: number) => Promise<void>;
  /** Testing helper: inserts a demo EBBR→LEMD flight. Available
   *  from the console to validate the UI without MSFS running. */
}

export const useFlightLogStore = create<FlightLogState>((set, get) => ({
  entries: [],
  status: null,
  loading: false,
  lastError: null,
  airlines: [],
  selectedAirline: null,
  vasImport: null,

  setSelectedAirline(tag) {
    set({ selectedAirline: tag });
  },
  setVasImport(p) {
    set({ vasImport: p });
  },

  async bootstrap() {
    await get().reload();
    await get().reloadAirlines();
    // We load the watcher's current flight state.
    api
      .getFlightStatus()
      .then((s) => set({ status: s }))
      .catch((e) => console.warn("flight status fetch failed:", e));
    // Subscription to the watcher event: a fire-and-forget
    // listener lives as long as the app does.
    api
      .onFlightLogChange(() => {
        get()
          .reload()
          .then(() => get().reloadAirlines())
          .catch((e) =>
            console.warn("flightlog reload after change failed:", e),
          );
      })
      .catch((e) => console.warn("flightlog onChange subscribe failed:", e));
    api
      .onFlightStatus((s) => set((state) => ({ status: mergeFlightStatus(state.status, s) })))
      .catch((e) => console.warn("flight status subscribe failed:", e));
    // (v3.6.3 fix J2 → v3.6.4 fix K4) Subscription to import progress.
    // The backend emits "vas:import:progress" with { current, total, phase,
    // imported?, updated?, skipped? }. On "done" we trigger:
    //   · Native Windows notification (Web Notification API: needs no
    //     plugin, works in the WebView). Useful when the
    //     user is focused on MSFS or another app.
    //   · In-app toast via useToastStore.
    import("@tauri-apps/api/event").then(({ listen }) => {
      listen<{
        current: number;
        total: number;
        phase: "started" | "importing" | "done";
        imported?: number;
        updated?: number;
        skipped?: number;
      }>("vas:import:progress", (event) => {
        const p = event.payload;
        if (p.phase === "done") {
          set({ vasImport: { running: true, ...p } });
          notifyImportDone(p.imported ?? 0, p.updated ?? 0);
          // In-app toast: use dynamic import to avoid a circular
          // dependency with useToastStore.
          import("./useToastStore").then(({ useToastStore }) => {
            useToastStore.getState().push({
              kind: "success",
              title: "VAS-ACARS",
              message: t("flightLog.vas_toast.message", {
                imported: String(p.imported ?? 0),
                updated: String(p.updated ?? 0),
              }),
              ttlMs: 5000,
            });
          });
          // Auto-clear the progress bar after 1.5s.
          setTimeout(() => {
            const s = useFlightLogStore.getState();
            if (s.vasImport?.phase === "done") {
              set({ vasImport: null });
            }
          }, 1500);
        } else {
          set({ vasImport: { running: true, ...p } });
        }
      }).catch((e) => console.warn("vas:import:progress subscribe failed:", e));
    });
  },

  async reload() {
    set({ loading: true, lastError: null });
    try {
      const raw = await api.listFlightLog();
      // (v5.2.9) We sanitize the garbage ATC TYPE ("ATCCOM.ATC_NAME …") so that
      // the UI shows the aircraft title instead; this affects ALL
      // the views that read entries (card, list, detail) and already
      // saved flights, without having to fly again.
      const entries = raw.map((e) => ({
        ...e,
        aircraftAtcType: cleanAtcType(e.aircraftAtcType),
      }));
      set({ entries, loading: false });
    } catch (e) {
      set({ lastError: String(e), loading: false });
    }
  },

  async reloadAirlines() {
    try {
      const tags = await api.listAirlines();
      set({ airlines: tags });
    } catch (e) {
      console.warn("listAirlines failed:", e);
    }
  },

  async remove(id) {
    try {
      await api.deleteFlightLogEntry(id);
      set((s) => ({ entries: s.entries.filter((e) => e.id !== id) }));
      // (v3.6.4 fix K3) Refreshes airlines: if it was the last flight of
      // that airline, the chip must disappear. Before, the tags
      // stayed persistent after deleting all the flights.
      await get().reloadAirlines();
      // If the selected airline no longer exists in the list,
      // the filter is deactivated automatically.
      const sel = get().selectedAirline;
      if (sel) {
        const stillExists = get().airlines.some((a) =>
          sel.icao ? a.icao === sel.icao : a.name === sel.name,
        );
        if (!stillExists) set({ selectedAirline: null });
      }
    } catch (e) {
      console.warn("flightlog delete failed:", e);
    }
  },

}));


/** Desktop notice when the VAS-ACARS import ends (SimFleet's own notice,
 *  shown while the app is in the background and the user allows them). */
function notifyImportDone(imported: number, updated: number) {
  const body =
    imported === 0 && updated === 0
      ? t("import.notify.none")
      : t("import.notify.done", { imported, updated });
  void nativeNotify({ title: t("import.notify.title"), body, kind: "success" });
}

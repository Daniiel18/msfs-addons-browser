import { create } from "zustand";
import type { SimBriefFlight } from "../lib/types";
import { api } from "../lib/tauri";
import { t } from "../lib/i18n";

/**
 * SimBrief state: configured pilotId + flight history
 * persisted in SQLite + loading flags.
 *
 * The bootstrap is called once on mounting `App`. If a pilotId
 * is configured, it also fires a background refresh so that
 * the latest OFP is available instantly.
 */
interface SimBriefState {
  pilotId: string | null;
  flights: SimBriefFlight[];
  /** (19/10) All the OFPs of the shared account — ONLY for the
   *  rival's plan in Crew VS. The rest of the app uses `flights` (only mine). */
  allFlights: SimBriefFlight[];
  refreshing: boolean;
  lastError: string | null;

  bootstrap: () => Promise<void>;
  setPilotId: (id: string) => Promise<void>;
  refresh: () => Promise<void>;
  reload: () => Promise<void>;
  remove: (ofpId: string) => Promise<void>;
  /** (19/10) "Not mine": excludes it forever and reloads the list. */
  excludeOfp: (ofpId: string) => Promise<void>;
}

export const useSimBriefStore = create<SimBriefState>((set, get) => ({
  pilotId: null,
  flights: [],
  allFlights: [],
  refreshing: false,
  lastError: null,

  async bootstrap() {
    try {
      const [pilotId, flights, allFlights] = await Promise.all([
        api.getSimbriefPilotId(),
        api.listSimbriefFlights(),
        api.listSimbriefFlightsAll().catch(() => [] as SimBriefFlight[]),
      ]);
      set({ pilotId, flights, allFlights });
      if (pilotId) {
        // Background — doesn't block bootstrap if the API is down.
        get().refresh().catch((e) => console.warn("simbrief refresh bg:", e));
      }
    } catch (e) {
      console.warn("simbriefStore.bootstrap failed:", e);
    }
  },

  async setPilotId(id) {
    set({ lastError: null });
    try {
      await api.setSimbriefPilotId(id);
      set({ pilotId: id });
      await get().refresh();
    } catch (e) {
      set({ lastError: String(e) });
    }
  },

  async refresh() {
    if (get().refreshing) return;
    if (!get().pilotId) {
      set({ lastError: t("simbrief.pilot_id_missing") });
      return;
    }
    set({ refreshing: true, lastError: null });
    try {
      await api.refreshSimbrief();
      await get().reload();
    } catch (e) {
      set({ lastError: String(e) });
    } finally {
      set({ refreshing: false });
    }
  },

  async reload() {
    try {
      const [flights, allFlights] = await Promise.all([
        api.listSimbriefFlights(),
        api.listSimbriefFlightsAll().catch(() => [] as SimBriefFlight[]),
      ]);
      set({ flights, allFlights });
    } catch (e) {
      console.warn("simbrief reload failed:", e);
    }
  },

  async remove(ofpId) {
    try {
      await api.deleteSimbriefFlight(ofpId);
      set((s) => ({ flights: s.flights.filter((f) => f.ofpId !== ofpId) }));
    } catch (e) {
      console.warn("simbrief delete failed:", e);
    }
  },

  async excludeOfp(ofpId) {
    try {
      await api.simbriefExcludeOfp(ofpId);
      set((s) => ({ flights: s.flights.filter((f) => f.ofpId !== ofpId) }));
      await get().reload();
    } catch (e) {
      console.warn("simbrief exclude failed:", e);
    }
  },
}));

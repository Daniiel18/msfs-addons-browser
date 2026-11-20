import { create } from "zustand";
import type { Addon, AvailableUpdate, SourceDescriptor } from "../lib/types";
import { api } from "../lib/tauri";
import { useCommunityStore } from "./useCommunityStore";

/** (25/10) Browsing or searching saves versions in the local catalog: the
 *  bell and the updates modal re-read them immediately. */
const catalogSeen = () => void useCommunityStore.getState().reloadUpdates();

/** (26/10) The type filter only exists in AeroHub. */
export const kindFor = (source: string, kind: string | null) =>
  source === "aerohub" && kind ? kind : null;

type Status = "idle" | "loading" | "success" | "error";

/** Active view in `App`. Dashboard (default home, totals) /
 *  Search / Map (scenery only) / Addons (the rest: aircraft,
 *  livery, sound, etc) / FlightBook (history of real flights
 *  with SimConnect metrics). */
export type View =
  | "dashboard"
  | "search"
  | "map"
  | "addons"
  | "flightbook"
  // (8.4.x) «In flight» screen (live flight, plan and the other pilot).
  | "inflight"
  | "hangar"
  | "economy"
  // (Settings 19/10) Settings is just another screen (it used to be a modal).
  | "settings";

/** (01/11) Stage 5a: Maintenance sub-tabs (like TechLog's rail). */
export type TechLogSubTab = "status" | "cockpit" | "cabin" | "flights";

export interface HangarFocusTarget {
  sub: TechLogSubTab;
  /** TechLog flight to open in «Flights». */
  techlogFlightId?: number;
}

interface AppState {
  sources: SourceDescriptor[];
  activeSourceId: string;
  query: string;
  results: Addon[];
  status: Status;
  error: string | null;
  view: View;

  /** (v6.1) Airline focused on the Finances screen. `null` = show
   *  all. Set by `openEconomy` when an airline is clicked in the Hangar. */
  economyFocus: string | null;
  /** (v6.1) Registration to open maintenance DIRECTLY (click in the Hangar).
   *  Consumed once by EconomyView and then cleared. */
  economyMaintReg: string | null;

  /** Browse-mode page (when the query is empty). */
  browsePage: number;
  /** Are there more pages? Returned by the last browse response. */
  browseHasMore: boolean;
  /** "browse" when the `results` come from the paginated catalog;
   *  "search" when they come from a user query. The UI uses this
   *  to decide whether to draw the paginator or a "No results" message. */
  browseMode: "search" | "browse";

  /** Cache of page 1 of each source's catalog — we
   *  preload it in the splash so that switching between
   *  SceneryAddons↔Simplaza is instant and does not fire another
   *  HTTP request. Key = sourceId. */
  catalogCache: Record<string, { addons: Addon[]; hasMore: boolean }>;

  setSources: (s: SourceDescriptor[]) => void;
  setActiveSource: (id: string) => void;
  /** (26/10) AeroHub catalog type filter (`plane`,
   *  `helicopter`, `scenery`, `utility`); `null` = everything. */
  browseKind: string | null;
  /** Changes the filter and reloads page 1 (or repeats the search). */
  setBrowseKind: (kind: string | null) => Promise<void>;
  setQuery: (q: string) => void;
  setResults: (r: Addon[]) => void;
  setStatus: (s: Status) => void;
  setError: (e: string | null) => void;
  setView: (v: View) => void;
  /** (v6.1) Opens the Finances screen. With `airlineKey` it focuses it on that
   *  airline (ICAO or key); with no argument it shows all. With `maintReg`
   *  it opens that registration's maintenance directly. */
  openEconomy: (airlineKey?: string | null, maintReg?: string | null) => void;
  /** (v6.1) Clears the maintenance registration after consuming it. */
  clearEconomyMaintReg: () => void;
  /** Preloads page 1 of a source's catalog. Idempotent:
   *  if already cached, it does not touch the network. */
  preloadCatalog: (sourceId: string) => Promise<void>;

  /** Switches to the search view, sets the query, and fires the
   *  search. Used from the notifications panel when the
   *  user clicks an update — we want to take them to the result
   *  with its download methods already loaded. */
  triggerSearch: (query: string, sourceId?: string) => Promise<void>;
  /** (25/10) Takes you to the card of an addon with a pending update, whatever
   *  catalog it belongs to (updates modal and bell). */
  openCatalogAddon: (u: AvailableUpdate) => Promise<void>;
  /** (26/10) Shows in Browse the card of an addon we already have
   *  in full (radar novelties), without searching for it again. */
  showAddon: (addon: Addon) => void;
  /** (25/10) Increments with each search requested from outside Browse
   *  (bell, updates modal, palette): Browse leaves the flightsim.to
   *  tab, whose embedded web would cover the result. */
  searchRequest: number;
  /** (25/10) Increments when the flightsim.to tab of Browse is requested from
   *  outside (flightsim.to update in the modal or the bell). */
  fstoTabRequest: number;
  openFlightsimTab: () => void;
  /** Loads page `n` (1-based) of the active source's catalog. */
  loadBrowsePage: (page: number) => Promise<void>;

  /** (v6.2.27 / R4) Filter seed for the Addons tab — set
   *  by the Ctrl+K palette when jumping to an installed package. AddonsView
   *  consumes it once (setFilter) and clears it. `null` = no seed. */
  addonsSeedFilter: string | null;
  /** Jumps to the Addons tab with a preloaded filter. */
  jumpToAddon: (filter: string) => void;
  /** Clears the seed after consuming it. */
  clearAddonsSeed: () => void;

  /** (v6.2.35) Request to open the Crew VS of a specific flight — set
   *  by the bell when clicking the "Crew VS ready" notice. FlightBookView
   *  consumes it: selects the flight that matches origin/destination/date and opens
   *  the combat modal. `null` = no request. */
  crewVsRequest: { origin: string; dest: string; at: number } | null;
  /** Jumps to the FlightBook and asks to open the Crew VS of the matching flight. */
  requestCrewVs: (origin: string, dest: string, at: number) => void;
  /** Clears the request after consuming it. */
  clearCrewVsRequest: () => void;
  /** (19/10) Request to focus a specific flight in the FlightBook (e.g.
   *  when clicking a recent flight on Home). FlightBookView consumes it:
   *  selects the flight, removes filters that hide it and brings it into view.
   *  `null` = no request. */
  flightFocusRequest: number | null;
  /** Jumps to the FlightBook and asks to focus that flight. */
  requestFlightFocus: (flightId: number) => void;
  /** Clears the request after consuming it. */
  clearFlightFocusRequest: () => void;
  /** (19/10) Request to open a registration's maintenance in the Hangar
   *  (preflight / notices). HangarView consumes it. */
  hangarFocusRequest: string | null;
  /** (01/11) Stage 5a: Maintenance sub-tab (and TechLog flight) to open. */
  hangarFocusTarget: HangarFocusTarget | null;
  requestHangarFocus: (registration: string, target?: HangarFocusTarget) => void;
  clearHangarFocusRequest: () => void;
  /** (26/10) Request to open an airport's card on the FlightBook
   *  map (Hangar cards). RoutesMapView consumes it. */
  airportCardRequest: { icao: string; name: string | null } | null;
  requestAirportCard: (icao: string, name: string | null) => void;
  clearAirportCardRequest: () => void;
}

export const useAppStore = create<AppState>((set, get) => ({
  sources: [],
  activeSourceId: "sceneryaddons",
  query: "",
  results: [],
  status: "idle",
  error: null,
  view: "dashboard",
  economyFocus: null,
  economyMaintReg: null,
  browsePage: 1,
  browseHasMore: false,
  browseMode: "browse",
  catalogCache: {},

  setSources: (sources) => set({ sources }),
  browseKind: null,

  async setBrowseKind(kind) {
    set({ browseKind: kind });
    const { query, activeSourceId } = get();
    if (!query.trim()) {
      await get().loadBrowsePage(1);
      return;
    }
    set({ status: "loading", error: null, results: [] });
    try {
      const r = await api.search(query.trim(), activeSourceId, kindFor(activeSourceId, kind));
      if (get().browseKind !== kind) return;
      set({ results: r, status: "success" });
      catalogSeen();
    } catch (e) {
      set({ error: String(e), status: "error" });
    }
  },

  setActiveSource: (activeSourceId) => {
    const cached = get().catalogCache[activeSourceId];
    set({
      activeSourceId,
      // (26/10) The type filter is per visit to the catalog.
      browseKind: null,
      query: "",
      // If we have this source's catalog preloaded, we
      // show it instantly without HTTP. If not, it stays empty and
      // we fire browse below.
      results: cached ? cached.addons : [],
      status: cached ? "success" : "idle",
      error: null,
      browsePage: 1,
      browseHasMore: cached ? cached.hasMore : false,
      browseMode: "browse",
    });
    // Only if there was no cache do we fire browse — avoids the double
    // request when switching between sources.
    if (!cached) {
      void get().loadBrowsePage(1);
    }
  },
  async preloadCatalog(sourceId) {
    if (get().catalogCache[sourceId]) return;
    try {
      const res = await api.browseSource(sourceId, 1);
      catalogSeen();
      set((s) => {
        const isActiveAndIdle =
          s.activeSourceId === sourceId &&
          s.status === "idle" &&
          s.query === "" &&
          s.results.length === 0;
        return {
          catalogCache: {
            ...s.catalogCache,
            [sourceId]: { addons: res.addons, hasMore: res.hasMore },
          },
          // Bug fix v0.1.9: the bootstrap calls `preloadCatalog` for
          // each source, but `setActiveSource` is not fired if
          // `activeSourceId` already matches the default
          // ("sceneryaddons"). Result: `status` stays "idle"
          // and the "Search" tab shows the "Loading
          // catalog…" spinner forever until the user clicks another
          // tab/source. Now if this source is the active one and
          // we are still idle, we seed the visible results.
          ...(isActiveAndIdle
            ? {
                results: res.addons,
                status: "success" as const,
                browseHasMore: res.hasMore,
                browseMode: "browse" as const,
              }
            : {}),
        };
      });
    } catch (e) {
      console.warn("preloadCatalog failed:", sourceId, e);
    }
  },
  setQuery: (query) => set({ query }),
  setResults: (results) => set({ results, browseMode: "search" }),
  setStatus: (status) => set({ status }),
  setError: (error) => set({ error }),
  setView: (view) => set({ view }),
  openEconomy: (airlineKey = null, maintReg = null) =>
    set({ view: "economy", economyFocus: airlineKey, economyMaintReg: maintReg }),
  clearEconomyMaintReg: () => set({ economyMaintReg: null }),

  addonsSeedFilter: null,
  jumpToAddon: (filter) => set({ view: "addons", addonsSeedFilter: filter }),
  clearAddonsSeed: () => set({ addonsSeedFilter: null }),

  crewVsRequest: null,
  requestCrewVs: (origin, dest, at) =>
    set({ view: "flightbook", crewVsRequest: { origin, dest, at } }),
  clearCrewVsRequest: () => set({ crewVsRequest: null }),

  flightFocusRequest: null,
  requestFlightFocus: (flightId) =>
    set({ view: "flightbook", flightFocusRequest: flightId }),
  clearFlightFocusRequest: () => set({ flightFocusRequest: null }),

  hangarFocusRequest: null,
  hangarFocusTarget: null,
  requestHangarFocus: (registration, target) =>
    set({ view: "hangar", hangarFocusRequest: registration, hangarFocusTarget: target ?? null }),
  clearHangarFocusRequest: () => set({ hangarFocusRequest: null, hangarFocusTarget: null }),

  airportCardRequest: null,
  requestAirportCard: (icao, name) => set({ view: "flightbook", airportCardRequest: { icao, name } }),
  clearAirportCardRequest: () => set({ airportCardRequest: null }),

  searchRequest: 0,
  fstoTabRequest: 0,
  openFlightsimTab: () => set({ view: "search", fstoTabRequest: get().fstoTabRequest + 1 }),

  async triggerSearch(query, sourceId) {
    const targetSource = sourceId ?? get().activeSourceId;
    set({
      searchRequest: get().searchRequest + 1,
      browseKind: null,
      view: "search",
      activeSourceId: targetSource,
      query,
      status: "loading",
      error: null,
      results: [],
      browseMode: "search",
    });
    try {
      const r = await api.search(query, targetSource);
      set({ results: r, status: "success" });
      catalogSeen();
    } catch (e) {
      set({ error: String(e), status: "error" });
    }
  },

  showAddon(addon) {
    set({
      searchRequest: get().searchRequest + 1,
      browseKind: null,
      view: "search",
      activeSourceId: addon.source,
      query: addon.name,
      status: "success",
      error: null,
      results: [addon],
      browseMode: "search",
    });
  },

  async openCatalogAddon(u) {
    set({
      searchRequest: get().searchRequest + 1,
      browseKind: null,
      view: "search",
      activeSourceId: u.source,
      query: u.title,
      status: "loading",
      error: null,
      results: [],
      browseMode: "search",
    });
    try {
      const r = await api.catalogAddon(u.addonId);
      // The user may have gone off to something else while it loaded.
      if (get().query !== u.title || get().activeSourceId !== u.source) return;
      set({ results: r, status: "success" });
      catalogSeen();
    } catch (e) {
      set({ error: String(e), status: "error" });
    }
  },

  async loadBrowsePage(page) {
    const targetSource = get().activeSourceId;
    // (26/10) With a type filter (AeroHub) it is always requested: the cache is
    // for the whole catalog.
    const kind = kindFor(targetSource, get().browseKind);
    // If we request page 1 and have it preloaded, serve it from the
    // cache — no HTTP. This avoids the "stuck loading"
    // when switching SA→Simplaza→SA.
    if (page === 1 && !kind) {
      const cached = get().catalogCache[targetSource];
      if (cached) {
        set({
          results: cached.addons,
          status: "success",
          browseHasMore: cached.hasMore,
          browseMode: "browse",
          browsePage: 1,
          error: null,
        });
        return;
      }
    }
    set({
      status: "loading",
      error: null,
      browseMode: "browse",
      browsePage: page,
    });
    try {
      const res = await api.browseSource(targetSource, page, kind);
      // The user changed the filter or the catalog while it loaded.
      if (get().activeSourceId !== targetSource || kindFor(targetSource, get().browseKind) !== kind) return;
      set({
        results: res.addons,
        status: "success",
        browseHasMore: res.hasMore,
        browseMode: "browse",
      });
      catalogSeen();
      // We update the cache on page 1 — the results may have
      // changed between the preload and now.
      if (page === 1 && !kind) {
        set((s) => ({
          catalogCache: {
            ...s.catalogCache,
            [targetSource]: { addons: res.addons, hasMore: res.hasMore },
          },
        }));
      }
    } catch (e) {
      set({ error: String(e), status: "error" });
    }
  },
}));

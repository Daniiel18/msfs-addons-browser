import { create } from "zustand";
import type {
  AvailableUpdate,
  BrokenLink,
  CommunityPackage,
  ToggleReport,
} from "../lib/types";
import { api } from "../lib/tauri";

/**
 * State shared between the map view and the header's
 * notification bell. It keeps in memory:
 *   · The inventory of packages in Community (what the scanner
 *     read last time).
 *   · The list of detected updates (already filtered of "dismissed").
 *   · The "Update all" wizard queue.
 *   · Loading flags for manual refreshes.
 *
 * The bootstrap is called once when mounting `App` and triggers the
 * scan + the active refresh in the background; it does not block the UI.
 */
interface CommunityState {
  packages: CommunityPackage[];
  updates: AvailableUpdate[];

  /** Package focused on the map: the camera centers on it and it is
   *  highlighted in the sidebar. It does **not** open the modal; that is a
   *  separate action (`detailsFor`) so the user can
   *  appreciate the zoom without an overlay on top. */
  focused: string | null;

  /** Package whose detail modal is open. Independent of
   *  `focused`: the user can have something focused on the map
   *  without the modal being visible. */
  detailsFor: string | null;

  /** Queue of the "Update all" wizard. When non-empty, the
   *  `UpdateWizard` component is mounted over the rest of the app
   *  and shows the first item. On choosing a method (or skipping), it shifts
   *  and continues; when it is empty the wizard closes. */
  updateQueue: AvailableUpdate[];

  scanning: boolean;
  refreshing: boolean;
  lastScanError: string | null;
  /** (05/11) Community links whose real folder no longer exists. */
  brokenLinks: BrokenLink[];
  lastRefreshError: string | null;

  bootstrap: () => Promise<void>;
  /** Only the FS scan + sync to the DB, without touching the network.
   *  Exposed separately so the splash can show it as an
   *  individual bootstrap step. */
  scanFromFS: () => Promise<void>;
  /** Only the active refresh against sources; it depends on a recent
   *  scan. Exposed separately so the splash counts it as a
   *  visible step. */
  refreshUpdatesActive: () => Promise<void>;
  /** (25/10) Re-reads the already known updates (no network): after browsing or
   *  searching a catalog, so the bell and the modal see them right away. */
  reloadUpdates: () => Promise<void>;
  rescan: () => Promise<void>;
  /** Manual refresh: first clears all the dismissed ones so
   *  the user always sees what is still pending. */
  refreshUpdates: () => Promise<void>;
  setFocused: (folderName: string | null) => void;
  openDetails: (folderName: string | null) => void;

  /** (v4.25.0) Turns ONE package on/off with cascade through the Link Map
   *  (linked ones follow the parent). Updates the in-memory state
   *  for all the folders the backend reports as changed. */
  setEnabled: (folderName: string, enabled: boolean) => Promise<ToggleReport>;
  /** (v4.25.0) Toggle masivo — Enable All / Disable All. */
  /** (04/11) Stars of an addon (`null` removes them). */
  setRating: (folderName: string, stars: number | null) => Promise<void>;
  setManyEnabled: (
    folderNames: string[],
    enabled: boolean,
  ) => Promise<ToggleReport>;

  // Dismiss API (delegan a backend)
  dismissUpdate: (folderName: string) => Promise<void>;
  dismissAll: () => Promise<void>;

  // Wizard API
  startUpdateAll: () => void;
  shiftUpdateQueue: () => void;
  cancelUpdateQueue: () => void;
}

export const useCommunityStore = create<CommunityState>((set, get) => ({
  packages: [],
  updates: [],
  focused: null,
  detailsFor: null,
  updateQueue: [],
  scanning: false,
  refreshing: false,
  lastScanError: null,
  brokenLinks: [],
  lastRefreshError: null,

  /**
   * Full bootstrap: FS scan + active refresh against sources.
   * Awaited by the splash so the user doesn't see «loading»
   * after entering the app.
   */
  async bootstrap() {
    try {
      await get().scanFromFS();
      await get().refreshUpdatesActive();
    } catch (e) {
      console.warn("communityStore.bootstrap failed:", e);
    }
  },

  /** Only the FS scan: cheap (reads disk, doesn't touch the network). */
  async scanFromFS() {
    set({ scanning: true, lastScanError: null });
    try {
      const report = await api.scanCommunity();
      const pkgs = await api.listCommunityPackages();
      set({ packages: pkgs, brokenLinks: report.brokenLinks ?? [] });
    } catch (e) {
      set({ lastScanError: String(e) });
      throw e;
    } finally {
      set({ scanning: false });
    }
  },

  /** Active refresh against the sources (HTTP queries cached 6h). */
  async refreshUpdatesActive() {
    set({ refreshing: true, lastRefreshError: null });
    try {
      await api.refreshUpdatesForInstalled();
      const updates = await api.listAvailableUpdates();
      set({ updates });
    } catch (e) {
      set({ lastRefreshError: String(e) });
      throw e;
    } finally {
      set({ refreshing: false });
    }
  },

  async reloadUpdates() {
    try {
      const updates = await api.listAvailableUpdates();
      set({ updates });
    } catch (e) {
      console.warn("reloadUpdates failed:", e);
    }
  },

  async rescan() {
    if (get().scanning) return;
    set({ scanning: true, lastScanError: null });
    try {
      const report = await api.scanCommunity();
      const [pkgs, updates] = await Promise.all([
        api.listCommunityPackages(),
        api.listAvailableUpdates(),
      ]);
      set({ packages: pkgs, updates, brokenLinks: report.brokenLinks ?? [] });
    } catch (e) {
      set({ lastScanError: String(e) });
    } finally {
      set({ scanning: false });
    }
  },

  async refreshUpdates() {
    if (get().refreshing) return;
    set({ refreshing: true, lastRefreshError: null });
    try {
      // Reset of the dismissed ones: the user pressed refresh, so
      // they want to see EVERYTHING pending, not stay with the filter
      // from the previous session.
      await api.clearDismissedUpdates().catch(() => {});
      await api.refreshUpdatesForInstalled();
      const updates = await api.listAvailableUpdates();
      set({ updates });
    } catch (e) {
      set({ lastRefreshError: String(e) });
    } finally {
      set({ refreshing: false });
    }
  },

  setFocused: (folderName) => set({ focused: folderName }),
  openDetails: (folderName) => set({ detailsFor: folderName }),

  async setEnabled(folderName, enabled) {
    // cascade=true ALWAYS from the UI: turning an aircraft on turns on
    // its linked liveries/sounds; turning it off turns them off. The backend
    // does a cycle-safe BFS and returns the real list of changed ones.
    const report = await api.setPackageEnabled(folderName, enabled, true);
    const changed = new Set(report.changed);
    set((s) => ({
      packages: s.packages.map((p) =>
        changed.has(p.folderName) ? { ...p, enabled } : p,
      ),
    }));
    return report;
  },

  async setRating(folderName, stars) {
    const before = get().packages;
    const mark = (list: CommunityPackage[]) =>
      list.map((p) => (p.folderName === folderName ? { ...p, rating: stars } : p));
    set({ packages: mark(before) });
    try {
      await api.addonSetRating(folderName, stars);
    } catch (e) {
      console.warn("setRating failed:", e);
      set({ packages: before });
    }
  },

  async setManyEnabled(folderNames, enabled) {
    const report = await api.setPackagesEnabled(folderNames, enabled);
    const changed = new Set(report.changed);
    set((s) => ({
      packages: s.packages.map((p) =>
        changed.has(p.folderName) ? { ...p, enabled } : p,
      ),
    }));
    return report;
  },

  async dismissUpdate(folderName) {
    // (v6.2.22) The dismissal is scoped to the CURRENT version of the notice: if the
    // developer publishes a newer one, the notice reappears on its own.
    const latest = get().updates.find(
      (u) => u.folderName === folderName,
    )?.latestVersion;
    // Optimistic: we remove it from the in-memory list immediately.
    set((s) => ({ updates: s.updates.filter((u) => u.folderName !== folderName) }));
    try {
      await api.dismissUpdate(folderName, latest);
    } catch (e) {
      console.warn("dismissUpdate failed:", e);
      // Reload the list: if persistence failed we want
      // the UI to reflect the real state again.
      const updates = await api.listAvailableUpdates().catch(() => get().updates);
      set({ updates });
    }
  },

  async dismissAll() {
    set({ updates: [] });
    try {
      await api.dismissAllUpdates();
    } catch (e) {
      console.warn("dismissAllUpdates failed:", e);
      const updates = await api.listAvailableUpdates().catch(() => []);
      set({ updates });
    }
  },

  startUpdateAll() {
    // Snapshot of the current list when the button is pressed. If new
    // updates arrive while the wizard runs, we don't put them in
    // the queue so as not to confuse the user; they will see them next time.
    set({ updateQueue: [...get().updates] });
  },
  shiftUpdateQueue() {
    set((s) => ({ updateQueue: s.updateQueue.slice(1) }));
  },
  cancelUpdateQueue() {
    set({ updateQueue: [] });
  },
}));

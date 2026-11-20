import { create } from "zustand";
import { api } from "../lib/tauri";
import type { GsxLocalProfile, GsxProfileUpdate } from "../lib/types";

/**
 * (v1.1.4) Minimal store for the list of ICAOs with a GSX profile
 * installed locally in `%APPDATA%\Virtuali\GSX\MSFS`. Consumed by
 * `ResultCard` and `PackageDetailModal` to show a check next to
 * the scenery's ICAO when the user already has its matching
 * GSX profile.
 *
 * It is hydrated on app startup (`refresh()` in the bootstrap) and
 * refreshed after an install (`gsxInstallProfile` updates the list).
 * It does no polling — profiles don't appear on their own, the user
 * or this same app puts them there.
 *
 * (v6.2.44) It also stores `updates`: for each installed ICAO, whether
 * flightsim.to published a version newer than the local .ini. The
 * map badge goes from green to amber (clickable → profile link)
 * and the preflight indicates it with the download link.
 */
interface GsxLocalState {
  /** Set of ICAOs with at least one .ini profile in the folder. */
  installedIcaos: Set<string>;
  /** (05/11) Perfiles del disco. */
  profiles: GsxLocalProfile[];
  /** ICAO(upper) → update info, ONLY those with `hasUpdate`. */
  updates: Map<string, GsxProfileUpdate>;
  refresh: () => Promise<void>;
  /** Checks updates of the installed profiles (slow: hits the network
   *  for each ICAO). Called in the background after `refresh()`. */
  refreshUpdates: () => Promise<void>;
  /** (v6.2.58) Marks an update as handled: advances the baseline in the
   *  backend and removes the badge locally instantly. */
  ackUpdate: (icao: string) => void;
}

export const useGsxLocalStore = create<GsxLocalState>((set, get) => ({
  installedIcaos: new Set<string>(),
  profiles: [],
  updates: new Map<string, GsxProfileUpdate>(),
  async refresh() {
    try {
      const list = await api.gsxListInstalledIcaos();
      set({
        installedIcaos: new Set(list.map((s) => s.toUpperCase())),
      });
    } catch (e) {
      console.warn("gsxListInstalledIcaos failed:", e);
    }
    try {
      set({ profiles: await api.gsxLocalProfiles() });
    } catch (e) {
      console.warn("gsxLocalProfiles failed:", e);
    }
  },
  async refreshUpdates() {
    // (v6.2.58) BASELINE detection (backend): the first time an installed
    // profile is seen, the catalog's current `updatedAt` is saved as the
    // baseline and it is NOT flagged; it only flags when the catalog advances beyond the
    // baseline (genuine update). This eliminates EHAM's false positive
    // without removing the feature.
    try {
      const list = await api.gsxCheckProfileUpdates();
      const map = new Map<string, GsxProfileUpdate>();
      for (const u of list) {
        if (u.hasUpdate) map.set(u.icao.toUpperCase(), u);
      }
      set({ updates: map });
    } catch (e) {
      console.warn("gsxCheckProfileUpdates failed:", e);
    }
  },
  ackUpdate(icao) {
    const key = icao.toUpperCase();
    // Removes the badge instantly (optimistic)…
    const next = new Map(get().updates);
    if (next.delete(key)) set({ updates: next });
    // …and advances the baseline in the backend so it doesn't reappear.
    void api.gsxAckUpdate(key);
  },
}));

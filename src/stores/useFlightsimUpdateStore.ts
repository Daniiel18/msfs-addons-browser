import { useMemo } from "react";
import { create } from "zustand";
import { api } from "../lib/tauri";
import type { FlightsimUpdate } from "../lib/types";
import { useCommunityStore } from "./useCommunityStore";

/**
 * (v6.2.60) Updates of addons downloaded from flightsim.to via the embedded
 * browser. Forward-only and RELIABLE: when installing we save the `file_id` +
 * `updatedAt` (baseline) in the backend; here we only request the check's
 * result (it compares the current updatedAt against the baseline). Indexed by
 * `folderName` (= Community folder) to match the badge in AddonsView.
 *
 * It is refreshed in the app bootstrap and after installing something from the embedded browser.
 */
interface FlightsimUpdateState {
  /** folderName → update info, ONLY those with `hasUpdate`. */
  updates: Map<string, FlightsimUpdate>;
  /** (v6.2.72) ALL the tracked flightsim.to addons (with or without an update)
   *  feeds the "flightsim.to Center" inside Addons. */
  tracked: FlightsimUpdate[];
  /** (v6.2.75) folderName → flightsim.to image (for card/modal in Addons). */
  thumbs: Map<string, string>;
  refreshUpdates: () => Promise<void>;
  /** Marks an addon as handled: removes the badge instantly and advances the
   *  baseline in the backend (called when the badge is pressed). */
  ackUpdate: (folderName: string) => void;
}

export const useFlightsimUpdateStore = create<FlightsimUpdateState>((set, get) => ({
  updates: new Map<string, FlightsimUpdate>(),
  tracked: [],
  thumbs: new Map<string, string>(),
  async refreshUpdates() {
    try {
      const list = await api.flightsimCheckUpdates();
      const map = new Map<string, FlightsimUpdate>();
      const thumbs = new Map<string, string>();
      for (const u of list) {
        if (u.hasUpdate) map.set(u.folderName, u);
        if (u.thumbnail) thumbs.set(u.folderName, u.thumbnail);
      }
      set({ updates: map, tracked: list, thumbs });
    } catch (e) {
      console.warn("flightsimCheckUpdates failed:", e);
    }
  },
  ackUpdate(folderName) {
    const next = new Map(get().updates);
    if (next.delete(folderName)) set({ updates: next });
    void api.flightsimAckUpdate(folderName);
  },
}));

/** (v6.2.63) Only those of addons STILL installed (defensive: it covers
 *  manual uninstalls outside the app; the app's own uninstall already deletes
 *  the tracking). (25/10) A single list for the bell, the updates modal
 *  and the Home count. */
export function useInstalledFlightsimUpdates(): FlightsimUpdate[] {
  const map = useFlightsimUpdateStore((s) => s.updates);
  const packages = useCommunityStore((s) => s.packages);
  return useMemo(
    () => Array.from(map.values()).filter((u) => packages.some((p) => p.folderName === u.folderName)),
    [map, packages],
  );
}

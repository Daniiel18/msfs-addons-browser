import { create } from "zustand";
import { api } from "../lib/tauri";
import type { AchievementProgress } from "../lib/types";

/**
 * (v7) Achievements. They are computed in the backend from the flight history
 * (`flight_log`), so there is no persistent state here: only the last
 * result + an on-demand refresh (when opening the panel) and after each flight.
 */
interface AchievementsState {
  list: AchievementProgress[];
  loading: boolean;
  loadedAt: number | null;
  refresh: () => Promise<void>;
  /** Refreshes only if it was never loaded or more than `maxAgeMs` has passed. */
  ensureFresh: (maxAgeMs?: number) => void;
}

export const useAchievementsStore = create<AchievementsState>((set, get) => ({
  list: [],
  loading: false,
  loadedAt: null,
  async refresh() {
    if (get().loading) return;
    set({ loading: true });
    try {
      const list = await api.listAchievements();
      set({ list, loadedAt: Date.now() });
    } catch (e) {
      console.warn("listAchievements failed:", e);
    } finally {
      set({ loading: false });
    }
  },
  ensureFresh(maxAgeMs = 60_000) {
    const { loadedAt, refresh } = get();
    if (loadedAt == null || Date.now() - loadedAt > maxAgeMs) void refresh();
  },
}));

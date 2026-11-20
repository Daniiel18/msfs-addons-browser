import { create } from "zustand";
import { api } from "../lib/tauri";
import type { AiracUpdateInfo } from "../lib/types";

/**
 * (v6.2.8) AIRAC (navigation data) update state. The backend
 * `airac_check_update` computes the current cycle from the fixed 28-day calendar and
 * compares it with the installed one. The app queries at startup and every hour; it is
 * shared here for Notifications + Dashboard.
 *
 * On updating (click) we open Navigraph Hub (path resolved per user in the
 * backend; if it is not found, we open the website) and mark the cycle as installed
 * so as not to warn again. The notification PERSISTS until updated (it is not
 * dismissible), just like the GSX one.
 */

const NAVIGRAPH_URL = "https://navigraph.com/";

interface AiracUpdateState {
  info: AiracUpdateInfo | null;
  check: () => Promise<void>;
  /** Opens Navigraph Hub (or the website) and marks the current cycle as installed. */
  openUpdater: () => Promise<void>;
}

export const useAiracUpdateStore = create<AiracUpdateState>((set, get) => ({
  info: null,

  check: async () => {
    try {
      const info = await api.airacCheckUpdate();
      set({ info });
    } catch (e) {
      console.warn("airacCheckUpdate failed:", e);
    }
  },

  openUpdater: async () => {
    const info = get().info;
    try {
      const path = await api.airacUpdaterPath();
      if (path) {
        await api.openLocalPath(path);
      } else {
        await api.openExternal(NAVIGRAPH_URL);
      }
    } catch (e) {
      console.warn("no pude abrir Navigraph Hub:", e);
      try {
        await api.openExternal(NAVIGRAPH_URL);
      } catch {
        /* ignore */
      }
    }
    // (v7.4.2) If the installed cycle is read from Navigraph's navdata, we do NOT
    // mark it blindly: the truth is what Navigraph Hub installs, and it is
    // re-checked when returning to the app (focus). Before it was marked "installed" by
    // merely opening Hub, even if nothing was updated.
    if (info?.installedSource === "navigraph") return;
    // Manual mode (no detectable navdata): marks the current cycle as
    // installed → clears the notice (hasUpdate=false).
    if (info?.latestCycle) {
      try {
        await api.airacSetInstalledCycle(info.latestCycle);
      } catch {
        /* ignore */
      }
      set({
        info: {
          ...info,
          installedCycle: info.latestCycle,
          hasUpdate: false,
        },
      });
    }
  },
}));

/** Is there an AIRAC update to show? It persists until updated (not dismissible). */
export function airacUpdateVisible(info: AiracUpdateInfo | null): boolean {
  return !!info?.hasUpdate;
}

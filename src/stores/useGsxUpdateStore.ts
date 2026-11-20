import { create } from "zustand";
import { api } from "../lib/tauri";
import type { GsxUpdateInfo } from "../lib/types";
import { useFlightLogStore } from "./useFlightLogStore";

/**
 * (v6.2.4) GSX (FSDreamTeam couatl) update state. The backend
 * `gsx_check_update` parses FSDT's notes and compares them with the installed
 * version. The app checks every hour; the result is shared here to
 * display it in Notifications and on the Dashboard.
 *
 * On updating (click on the notification) we open the "FSDT Installer" and mark
 * the latest version as installed, so we don't warn again for the same one.
 */

// Start menu shortcut to the FSDT installer (Windows).
const FSDT_INSTALLER_LNK =
  "C:\\ProgramData\\Microsoft\\Windows\\Start Menu\\Programs\\FSDreamTeam\\FSDT Installer.lnk";

const DISMISSED_KEY = "simfleet:gsx-update-dismissed-version";

function loadDismissed(): string | null {
  try {
    return typeof localStorage !== "undefined"
      ? localStorage.getItem(DISMISSED_KEY)
      : null;
  } catch {
    return null;
  }
}

interface GsxUpdateState {
  info: GsxUpdateInfo | null;
  dismissedVersion: string | null;
  /** (v6.2.6) `true` while we wait for the user to CLOSE the sim so
   *  GSX can be updated. In the meantime the gate (warning) is visible and the
   *  installer is NOT opened nor is the notification deleted. */
  pendingInstall: boolean;
  /** Queries the backend (called at startup and every hour). */
  check: () => Promise<void>;
  /** (v6.2.6) Tries to update. If the sim is OPEN → activates the gate
   *  (warning) and waits; if it is closed → opens the installer directly. */
  requestInstall: () => void;
  /** Opens the FSDT Installer, marks the version as installed and deletes the notice.
   *  Called by the gate when it detects the sim closed (or `requestInstall` if no
   *  sim was open). */
  performInstall: () => Promise<void>;
  /** Cancels the gate (keeps the notification to retry). */
  cancelInstall: () => void;
  /** Hides the notice for the current version (it does not come back until a newer one). */
  dismiss: () => void;
}

export const useGsxUpdateStore = create<GsxUpdateState>((set, get) => ({
  info: null,
  dismissedVersion: loadDismissed(),
  pendingInstall: false,

  check: async () => {
    try {
      const info = await api.gsxCheckUpdate();
      set({ info });
    } catch (e) {
      console.warn("gsxCheckUpdate failed:", e);
    }
  },

  requestInstall: () => {
    // (v6.2.6) GSX CANNOT be updated with the sim open (couatl is in
    // use). If we detect it running, we open the gate (warning) and wait for
    // the user to close it; GsxUpdateGate triggers performInstall when
    // `simRunning` turns false.
    const simRunning =
      useFlightLogStore.getState().status?.simRunning ?? false;
    if (simRunning) {
      set({ pendingInstall: true });
    } else {
      void get().performInstall();
    }
  },

  performInstall: async () => {
    const info = get().info;
    set({ pendingInstall: false });
    try {
      await api.openLocalPath(FSDT_INSTALLER_LNK);
    } catch (e) {
      console.warn("no pude abrir FSDT Installer:", e);
    }
    // The user is going to update GSX → we mark the latest as installed and
    // DELETE the notice (do not warn again for the same version).
    if (info?.latestVersion) {
      const v = info.latestVersion;
      try {
        await api.gsxSetInstalledVersion(v);
      } catch {
        /* ignore */
      }
      // The notice is deleted by setting hasUpdate=false; we do NOT touch the
      // "dismissed" flag (that is only for the X) → so the next check, already with
      // installed=latest, does not warn either, and it can be re-tested without blocks.
      set({ info: { ...info, installedVersion: v, hasUpdate: false } });
    }
  },

  cancelInstall: () => set({ pendingInstall: false }),

  dismiss: () => {
    const v = get().info?.latestVersion ?? null;
    if (!v) return;
    try {
      localStorage.setItem(DISMISSED_KEY, v);
    } catch {
      /* ignore */
    }
    set({ dismissedVersion: v });
  },
}));

/**
 * Helper: is there a GSX update to show? (v6.2.6) The notification PERSISTS until
 * the user updates GSX; it is not dismissible (their intent: "whenever it
 * shows up, I'll update"). That is why it is NO longer filtered by a "dismissed" flag:
 * it is shown purely according to `hasUpdate` (which the backend sets to false when the
 * installed version reaches the latest). The parameter stays for compatibility.
 */
export function gsxUpdateVisible(
  info: GsxUpdateInfo | null,
  _dismissedVersion?: string | null,
): boolean {
  return !!info?.hasUpdate && info.latestVersion != null;
}

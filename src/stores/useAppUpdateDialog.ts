import { create } from "zustand";
import type { UpdateInfo } from "../lib/types";
import { useSettingsStore } from "./useSettingsStore";

/**
 * The app-update dialog (changelog, "Install now", restart when done). The
 * header badge draws it; anything else that shows a new version, like the
 * bell, opens it here so every place installs inside the app the same way.
 */
interface AppUpdateDialogState {
  /** The release the dialog shows; `null` while it is closed. */
  info: UpdateInfo | null;
  show: (info: UpdateInfo) => void;
  hide: () => void;
}

export const useAppUpdateDialog = create<AppUpdateDialogState>((set) => ({
  info: null,
  show: (info) => set({ info }),
  hide: () => set({ info: null }),
}));

/**
 * Whether SimFleet may look for app updates on its own (at startup, every
 * 15 minutes, on focus). Off by the user's setting, only the bell's
 * "Re-check" button looks. False until the settings are loaded.
 */
export function useAutoUpdateChecks(): boolean {
  return useSettingsStore((s) => s.loaded && s.settings.checkUpdatesOnStart);
}

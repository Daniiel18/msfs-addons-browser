import { create } from "zustand";
import { api } from "./tauri";
import { t } from "./i18n";
import type { DropInspection, DropItem } from "./types";
import { useToastStore } from "../stores/useToastStore";

/**
 * (v8.3) Content that does NOT go to MSFS (apps, installers, navdata, cracks…):
 * a folder is requested, the backend extracts it there (without opening inner .zip files)
 * and it is opened in Explorer. If the download brings installation notes
 * (aerohub), they are shown in a notice; otherwise, a toast is enough.
 */

export const isExternalKind = (kind: string) =>
  kind === "external_content" || kind === "external_rest";

const LAST_FOLDER_KEY = "simfleet.external.lastFolder";

function lastFolder(): string | undefined {
  try {
    return localStorage.getItem(LAST_FOLDER_KEY) ?? undefined;
  } catch {
    return undefined;
  }
}

function rememberFolder(folder: string) {
  try {
    localStorage.setItem(LAST_FOLDER_KEY, folder);
  } catch {
    /* no localStorage: the dialog opens in the default folder */
  }
}

export interface SavedInfo {
  name: string;
  path: string;
  isFile: boolean;
  notes: string | null;
}

/** "Saved" notice with the installation notes (painted by ExternalSavedDialog). */
export const useExternalSavedStore = create<{
  info: SavedInfo | null;
  show: (info: SavedInfo) => void;
  close: () => void;
}>((set) => ({
  info: null,
  show: (info) => set({ info }),
  close: () => set({ info: null }),
}));

/** Name of the folder to create: the addon's (catalog download) or the
 *  file's; the "rest" gets " (extras)". */
export function externalName(insp: DropInspection, item: DropItem): string {
  const fileStem = (insp.archivePath.split(/[\\/]/).pop() ?? "").replace(/\.[^.]+$/, "");
  if (item.kind === "external_rest") {
    return `${insp.displayName ?? fileStem} (${t("external.extras")})`;
  }
  return insp.displayName ?? item.label;
}

export function openSaved(path: string, isFile: boolean) {
  return api.revealPath(path, isFile).catch(() => {});
}

/** Asks for the folder, saves and opens it. Returns `null` if the user closed the
 *  dialog without choosing; throws if saving fails (the caller reports it). */
export async function saveExternalItem(
  insp: DropInspection,
  item: DropItem,
): Promise<SavedInfo | null> {
  const name = externalName(insp, item);
  const folder = await api.pickFolderPath({
    title: t("external.pick_title", { name }),
    defaultPath: lastFolder(),
  });
  if (!folder) return null;
  rememberFolder(folder);
  const res = await api.dropSaveExternal(insp.sessionId, item.sourcePath, folder, name);
  const info: SavedInfo = { name, path: res.path, isFile: res.isFile, notes: insp.notes ?? null };
  void openSaved(res.path, res.isFile);
  if (info.notes) {
    useExternalSavedStore.getState().show(info);
  } else {
    // Makes it clear that NOTHING was installed (when Explorer opened it looked like it was).
    useToastStore.getState().push({
      kind: "info",
      title: t("external.saved", { name }),
      message: t("external.saved_hint"),
      ttlMs: 9000,
      onClick: () => void openSaved(res.path, res.isFile),
    });
  }
  return info;
}

/** (v7) Translates backend error sentinels into readable messages.
 *  `NO_SPACE:<needed_bytes>:<free_bytes>` → clear notice with GB (the addon did not
 *  fit when decompressed or saved). Other errors pass through as they are. */
export function formatDropError(err: string): string {
  const m = err.match(/NO_SPACE:(\d+):(\d+)/);
  if (m) {
    const gb = (b: string) => (Number(b) / 1073741824).toFixed(1);
    const needed = Number(m[1]);
    // `needed=0` → the size could not be estimated (locked/encrypted file that
    // does not list); generic message with no false figure. If it was estimated, we give it.
    if (needed > 0) {
      return t("drop.no_space", { needed: gb(m[1]), free: gb(m[2]) });
    }
    return t("drop.no_space_generic", { free: gb(m[2]) });
  }
  return err;
}

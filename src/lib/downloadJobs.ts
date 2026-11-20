import { api } from "./tauri";

/**
 * (v8.3) Bridge between a file downloaded INSIDE SimFleet (hosters,
 * aerohub, flightsim.to) and its Downloads panel job, to report there what
 * happens when processing it: processing → ready → installed / saved / cancelled.
 * Used by the install overlay, the modal and the Notifications queue.
 */

export type DownloadJobStatus =
  | "processing"
  | "ready"
  | "installed"
  | "saved"
  | "failed"
  | "cancelled";

/** File path → job key (`hoster-dl-<job>` or the job's id). */
const keys = new Map<string, string>();

export function rememberJobKey(path: string, key: string) {
  keys.set(path, key);
}

export function hasJobKey(path: string): boolean {
  return keys.has(path);
}

/** Reports the state to the file's job (if it came from an internal download).
 *  (02/11) With «installed», `packages` are the installed folders: SimFleet
 *  records which catalog version ended up in each one (update notices).
 *  (04/11) And it removes what the download replaced: it is resolved when it is done.
 *  With «installed», `message` is the error of what could not be installed: in that
 *  case what was replaced stays, because it could be exactly what was missing. */
export async function jobStatus(
  path: string,
  status: DownloadJobStatus,
  message?: string,
  packages?: string[],
): Promise<void> {
  const key = keys.get(path);
  if (!key) return;
  const sent = api.downloadJobStatus(key, status, message, packages).catch(() => {});
  if (status === "installed" || status === "saved" || status === "failed" || status === "cancelled") {
    keys.delete(path);
  }
  await sent;
}

/** Is the file an internal SimFleet download (its own temporary folder)?
 *  Those the user drags are NEVER deleted without asking. */
export function isInternalDownload(path: string): boolean {
  const p = path.replace(/\\/g, "/");
  return p.includes("simfleet-livery-dl") || p.includes("simfleet-mirror-dl");
}

/** Cancelled (or impossible) installation of an internal download: the temporary
 *  file is DELETED right away (before it waited for the next startup's purge) and
 *  the job is left cancelled / with an error instead of "waiting". */
export async function discardInternalDownload(
  path: string,
  status: "cancelled" | "failed",
  message?: string,
) {
  jobStatus(path, status, message);
  if (isInternalDownload(path)) {
    await api.deleteDroppedArchive(path).catch(() => {});
  }
}

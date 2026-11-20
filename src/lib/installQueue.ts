import { api } from "./tauri";
import { t } from "./i18n";
import type { DropCommitReport } from "./types";
import { isEmbeddedDownload } from "../components/DropSelectModal";
import { useInstallQueueStore, batchLabel, type InstallBatch } from "../stores/useInstallQueueStore";
import { useToastStore } from "../stores/useToastStore";
import { useCommunityStore } from "../stores/useCommunityStore";
import { useGsxLocalStore } from "../stores/useGsxLocalStore";
import { useDownloadsStore } from "../stores/useDownloadsStore";
import { isExternalKind } from "./externalSave";
import { discardInternalDownload, jobStatus } from "./downloadJobs";

/**
 * (Settings 19/10) Installs a pending batch WITHOUT opening the modal ("Install"
 * button in the bell). Same criterion as the modal with its default
 * selection: all the items. What does not go to MSFS (apps, installers…)
 * needs a folder to be chosen, so if the batch carries them the modal opens instead.
 */
export async function installPendingNow(id: string): Promise<void> {
  const store = useInstallQueueStore.getState();
  const batch = store.pending.find((b) => b.id === id);
  if (!batch) return;
  const needsModal = batch.inspections.some((i) =>
    i.items.some((it) => isExternalKind(it.kind)),
  );
  if (needsModal) {
    store.openPending(id);
    return;
  }
  store.takePending(id);
  const toast = useToastStore.getState();
  const reports: DropCommitReport[] = [];
  for (const insp of batch.inspections) {
    try {
      const r = await api.dropCommit(
        insp.sessionId,
        insp.items.map((it) => it.sourcePath),
        batch.routing.get(insp.sessionId)?.communityPath ?? null,
      );
      reports.push(r);
      const installedSomething =
        r.installedGsx.length > 0 ||
        r.installedPackages.length > 0 ||
        (r.installedConfigs?.length ?? 0) > 0 ||
        (r.installedLiveries?.length ?? 0) > 0;
      // Same as the modal: the embedded browser's temporary download is
      // deleted on its own; a file the user dragged is NOT touched (there is no
      // confirmation step here).
      if (installedSomething && isEmbeddedDownload(insp.archivePath)) {
        await api.deleteDroppedArchive(insp.archivePath).catch(() => {});
      }
      // (v8.3) The Downloads panel job moves to "installed".
      if (installedSomething) await jobStatus(insp.archivePath, "installed", r.errors?.[0], r.installedPackages);
      else if (r.errors?.length) await discardInternalDownload(insp.archivePath, "failed", r.errors[0]);
    } catch (e) {
      reports.push({ installedGsx: [], installedPackages: [], errors: [String(e)] });
      await discardInternalDownload(insp.archivePath, "failed", String(e));
    }
  }
  const errors = reports.flatMap((r) => r.errors ?? []);
  toast.push(
    errors.length > 0
      ? { kind: "error", title: t("installq.done_errors"), message: errors[0] }
      : { kind: "success", title: t("installq.done"), message: batchLabel(batch) },
  );
  void useCommunityStore.getState().rescan().catch(() => {});
  void useGsxLocalStore.getState().refresh().catch(() => {});
  void useDownloadsStore.getState().refreshInstalled().catch(() => {});
}

/** (Settings 19/10) Cancels a pending batch and releases its sessions. */
export async function cancelPending(id: string): Promise<void> {
  const batch = useInstallQueueStore.getState().takePending(id);
  if (!batch) return;
  await cancelBatchSessions(batch);
}

export async function cancelBatchSessions(batch: InstallBatch): Promise<void> {
  for (const insp of batch.inspections) {
    await api.dropCancel(insp.sessionId).catch(() => {});
    // (v8.3) Internal download cancelled from Notifications: its file is
    // deleted right away and the job stops staying "waiting" in Downloads.
    await discardInternalDownload(insp.archivePath, "cancelled");
  }
}

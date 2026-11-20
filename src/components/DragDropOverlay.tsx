import { useEffect, useRef, useState } from "react";
import { AnimatePresence, motion } from "framer-motion";
import { KeyRound, Upload } from "lucide-react";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { WebviewWindow } from "@tauri-apps/api/webviewWindow";
import type { DropCommitReport, DropInspection } from "../lib/types";
import { api, isTauri } from "../lib/tauri";
import { playLandingSound } from "../lib/landingSound";
import { useDownloadsStore, downloadMetaForWindow } from "../stores/useDownloadsStore";
import { useCommunityStore } from "../stores/useCommunityStore";
import { useGsxLocalStore } from "../stores/useGsxLocalStore";
import { useToastStore } from "../stores/useToastStore";
import { DropSelectModal, DeleteConfirm, isEmbeddedDownload } from "./DropSelectModal";
import { ExternalSavedDialog } from "./ExternalSavedDialog";
import { t } from "../lib/i18n";
import { useInstallQueueStore } from "../stores/useInstallQueueStore";
import { formatDropError, isExternalKind, saveExternalItem } from "../lib/externalSave";
import { nativeNotify } from "../lib/nativeNotify";
import {
  discardInternalDownload,
  hasJobKey,
  isInternalDownload,
  jobStatus,
  rememberJobKey,
} from "../lib/downloadJobs";
import { useEscapeLayer } from "../lib/escapeLayers";

/** (v8.3) Addon name + notes of a catalog download. */
type DownloadMeta = { displayName?: string; notes: string | null };

/**
 * (v2.2.0) Universal Drag & Drop overlay with a multi-file modal.
 *
 * Flow:
 *   1. The user drops N files.
 *   2. The app inspects ALL of them in parallel (extracts each .zip/.rar
 *      to its tempdir, classifies the items).
 *   3. If there are items in ONLY 1 file → it does not open the modal, it installs directly.
 *   4. If there are items in >1 files → it opens 1 modal with internal
 *      pagination ("File 1 of 3 ← →"). The user navigates + selects.
 *   5. On "Install" → it commits all the sessions sequentially.
 *   6. Automatic cleanup of tempdirs at the end.
 *
 * Change from v2.1.x: we no longer process one file at a time with
 * one modal per file. We collect the inspections first and
 * show ONE single paginated modal.
 */
/** (v6.2.57) "Runway touchdown" sound + bring the app to the front. It is called
 *  when the installation/modal of an embedded-browser download is READY. */
async function notifyDownloadReady() {
  playLandingSound();
  try {
    const win = getCurrentWindow();
    await win.unminimize().catch(() => {});
    await win.show().catch(() => {});
    await win.setFocus().catch(() => {});
  } catch {
    /* ignore */
  }
}

/** (v6.2.74) 2020/2024 routing of an embedded-browser download according to the
 *  compatibility reported by flightsim.to (msfs2020/msfs2024). */
export type DropRouting = {
  communityPath: string | null;
  note: { level: "info" | "warn"; text: string } | null;
  forceModal: boolean;
};

async function computeRoutingFor(insp: DropInspection): Promise<DropRouting> {
  const none: DropRouting = { communityPath: null, note: null, forceModal: false };
  if (!isEmbeddedDownload(insp.archivePath)) return none;
  try {
    const [meta, targets] = await Promise.all([
      api.flightsimDownloadMeta(insp.archivePath),
      api.communityTargets(),
    ]);
    if (!meta) return none;
    const only2020 = meta.msfs2020 === true && meta.msfs2024 !== true;
    const only2024 = meta.msfs2024 === true && meta.msfs2020 !== true;
    // Compatible with both, or without flags → normal behavior (current version
    // + cross-link offer as today).
    if (!only2020 && !only2024) return none;
    if (only2020) {
      if (targets.folder2020) {
        const mismatch = targets.currentIs2024;
        return {
          communityPath: targets.folder2020,
          note: mismatch ? { level: "info", text: t("drop.compat.route_2020") } : null,
          forceModal: mismatch,
        };
      }
      return {
        communityPath: null,
        note: { level: "warn", text: t("drop.compat.missing_2020") },
        forceModal: true,
      };
    }
    // only2024
    if (targets.folder2024) {
      const mismatch = !targets.currentIs2024;
      return {
        communityPath: targets.folder2024,
        note: mismatch ? { level: "info", text: t("drop.compat.route_2024") } : null,
        forceModal: mismatch,
      };
    }
    return {
      communityPath: null,
      note: { level: "warn", text: t("drop.compat.missing_2024") },
      forceModal: true,
    };
  } catch {
    return none;
  }
}

export function DragDropOverlay() {
  const [hovering, setHovering] = useState(false);
  // (Settings 19/10) The batch the modal shows comes from the installation
  // QUEUE: a new batch no longer replaces the open one (it is queued) and a
  // click outside parks it in Notifications instead of cancelling it.
  const activeBatch = useInstallQueueStore((s) => s.active);
  const activeInspections = activeBatch?.inspections ?? null;
  const [results, setResults] = useState<DropFlowResult[]>([]);
  // (v4.23.0) Confirmation to delete the source file for the
  // FAST-PATH (single-item files, e.g. liveries): before, that
  // path installed directly and never asked whether to delete the file —
  // the modal only appeared with GSX/multi-item sceneries (reported bug).
  const [fastDelete, setFastDelete] = useState<{
    archives: string[];
  } | null>(null);
  const [fastDeleting, setFastDeleting] = useState(false);
  // Escape on the delete prompt keeps the archives.
  useEscapeLayer(() => {
    if (!fastDeleting) setFastDelete(null);
  }, !!fastDelete);
  // (v5.2.0) Path of an encrypted file waiting for a password. `wrong` =
  // the last attempt failed due to a wrong key.
  const [pwPrompt, setPwPrompt] = useState<{ path: string; wrong: boolean } | null>(
    null,
  );
  // (v5.2.1) Accumulator of already-installed source files, pending
  // being offered for deletion. It is flushed (flushDeletePrompt) only when NO
  // passwords are pending — so the delete prompt does not appear
  // half-way or overlap with the password one in a mass drop with
  // several encrypted ones.
  const deleteAccumRef = useRef<string[]>([]);
  // (v8.3) Name/notes of the download by file path — they survive the
  // retry with a password (which calls processDropBatch again).
  const metaByPathRef = useRef(new Map<string, DownloadMeta>());

  // (v8.3) UNIFIED notices: each file is reported with the normal notices
  // (the "Download started" ones), not with a panel of its own. "Extracting…" stays
  // pinned while it lasts; when done it changes to "Installed" or the error. States
  // with their own window (modal, password, pending) do not notify.
  const extractingToastRef = useRef(new Map<string, string>());
  const lastStateRef = useRef(new Map<string, DropFlowResult["state"]>());
  useEffect(() => {
    const toast = useToastStore.getState();
    const seen = new Set<string>();
    const done: string[] = [];
    for (const r of results) {
      seen.add(r.path);
      const prev = lastStateRef.current.get(r.path);
      lastStateRef.current.set(r.path, r.state);
      if (prev === r.state) continue;
      const file = r.path.split(/[\\/]/).pop() ?? r.path;
      const extracting = extractingToastRef.current.get(r.path);
      if (extracting && r.state !== "inspecting") {
        toast.dismiss(extracting);
        extractingToastRef.current.delete(r.path);
      }
      if (r.state === "inspecting" && !extracting) {
        const id = toast.push({ kind: "info", title: t("drop.extracting"), message: file, ttlMs: null });
        extractingToastRef.current.set(r.path, id);
      } else if (r.state === "installed") {
        const errors = r.report.errors;
        // Internal download that installed nothing: its job's notice already reports it.
        const nothing = installedSummary(r.report) === t("drop.installed.nothing");
        if (errors.length === 0 || !nothing || !isInternalDownload(r.path)) {
          toast.push({
            kind: errors.length > 0 ? "error" : "success",
            title: errors.length > 0 ? t("installq.done_errors") : t("drop.installed.prefix"),
            message: `${file} · ${installedSummary(r.report)}${errors.length > 0 ? ` · ${errors[0]}` : ""}`,
            ttlMs: errors.length > 0 ? null : 6000,
          });
        }
        done.push(r.path);
      } else if (r.state === "error") {
        toast.push({ kind: "error", title: t("drop.error_title"), message: `${file}: ${r.error}` });
        done.push(r.path);
      } else if (r.state === "cancelled") {
        done.push(r.path);
      }
    }
    // Rows that are no longer there (saved to a folder, etc.): no dangling notice.
    for (const [p, id] of extractingToastRef.current) {
      if (!seen.has(p)) {
        toast.dismiss(id);
        extractingToastRef.current.delete(p);
      }
    }
    for (const p of lastStateRef.current.keys()) {
      if (!seen.has(p)) lastStateRef.current.delete(p);
    }
    // Already notified: out of the list (there is no panel to show them).
    if (done.length > 0) {
      setResults((prev) => prev.filter((r) => !done.includes(r.path)));
    }
  }, [results]);

  const refreshInstalled = useDownloadsStore((s) => s.refreshInstalled);
  const rescanCommunity = useCommunityStore((s) => s.rescan);
  const refreshGsx = useGsxLocalStore((s) => s.refresh);

  useEffect(() => {
    if (!isTauri) return;
    const unlisteners: Array<Promise<() => void>> = [];

    unlisteners.push(
      listen("tauri://drag-enter", () => setHovering(true)),
      listen("tauri://drag-over", () => setHovering(true)),
      listen("tauri://drag-leave", () => setHovering(false)),
      listen<DragDropPayload>("tauri://drag-drop", async (event) => {
        setHovering(false);
        const paths = event.payload?.paths ?? [];
        if (paths.length === 0) return;
        await processDropBatch(paths);
      }),
      // (v6.2.49) Download intercepted from the embedded livery browser →
      // we treat it EXACTLY like a dropped file (inspect → modal →
      // install). This way the livery downloaded with the user's account is installed
      // with the same pipeline (nested-zip, variant detection, etc.).
      listen<{ path?: string; job?: string | null } | string>("livery-download://finished", async (event) => {
        const payload = event.payload;
        const path = typeof payload === "string" ? payload : payload?.path;
        if (!path) return;
        // (v8.3) Downloads panel job → processing is visible there.
        const job = typeof payload === "string" ? null : payload?.job;
        if (job) rememberJobKey(path, job);
        // (v6.2.57) The sound + bring-to-front NO longer go here (when starting
        // to process), but when the MODAL is READY — it fires inside
        // processDropBatch right before showing it / installing.
        await processDropBatch([path]);
      }),
      // (v7) Download captured from the HOSTERS browser (modsfire, mixdrop,
      // sceneryaddons' get.php). Same pipeline as liveries: inspect →
      // modal/installation → auto-delete of the temp file (`simfleet-mirror-dl`).
      // The payload brings {path, window}: we install and THEN close the hoster's
      // window (when the modal is already ready, not before).
      listen<
        { path?: string; window?: string; password?: string | null } | string
      >(
        "embedded-download://finished",
        async (event) => {
          const payload = event.payload;
          const path = typeof payload === "string" ? payload : payload?.path;
          const win = typeof payload === "string" ? undefined : payload?.window;
          // (v7) The key is sent by the backend (Skybound reads it from the entry) →
          // we pass it to the extraction so it does NOT ask for a password.
          const password =
            typeof payload === "string" ? undefined : payload?.password ?? undefined;
          if (!path) return;
          // (v8.3) The window is `hoster-dl-<job>` → addon name and notes.
          const meta = win ? downloadMetaForWindow(win) : undefined;
          if (meta) metaByPathRef.current.set(path, meta);
          if (win) rememberJobKey(path, win);
          await processDropBatch([path], password);
          if (win) {
            try {
              const w = await WebviewWindow.getByLabel(win);
              await w?.close();
            } catch {
              /* the window no longer exists / manual close */
            }
          }
        },
      ),
      // (v7) The download STARTED in the embedded browser (flightsim.to
      // liveries, mirrors, modsfire, rapidgator…) → SimFleet toast so
      // the user knows it did start (before there was no feedback at all).
      // (v8.3) The download window is hidden when it starts: progress continues in
      // the Downloads panel (click the notice to open it).
      listen<string>("embedded-download://started", () => {
        useToastStore.getState().push({
          kind: "success",
          title: t("toast.download.started"),
          message: t("toast.download.in_panel"),
          onClick: () => useDownloadsStore.getState().openPanelAt("active"),
        });
      }),
    );

    return () => {
      Promise.all(unlisteners).then((fns) => fns.forEach((f) => f()));
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // (v8.3) "Ready" + a Windows notice if SimFleet is not in front: before, if
  // you went off to something else, you did not find out it had already been processed.
  const announceReady = (insps: DropInspection[]) => {
    for (const insp of insps) jobStatus(insp.archivePath, "ready");
    const names = insps.map(
      (i) => i.displayName ?? i.archivePath.split(/[\\/]/).pop() ?? "",
    );
    if (names.length > 0 && insps.some((i) => hasJobKey(i.archivePath))) {
      void nativeNotify({ title: t("downloads.ready_title"), body: names.join(", "), kind: "success" });
    }
  };

  const processDropBatch = async (paths: string[], password?: string) => {
    // (04/11) Waiting: a broken file fails in a millisecond and its «failed»
    // arrived before this notice, which covered it: it stayed on «Processing».
    await Promise.all(paths.map((p) => jobStatus(p, "processing")));
    // (v5.2.0) Upsert by path: on the retry with a password, the path
    // already exists in the list — we set it back to "inspecting" instead of
    // duplicating it. It supports files AND folders (the backend resolves).
    setResults((prev) => {
      const next = [...prev];
      for (const p of paths) {
        const i = next.findIndex((r) => r.path === p);
        const entry: DropFlowResult = { path: p, state: "inspecting" };
        if (i === -1) next.push(entry);
        else next[i] = entry;
      }
      return next;
    });

    const inspections = await Promise.all(
      paths.map(async (path) => {
        try {
          const insp = (await api.dropInspect(path, password)) as DropInspection;
          return { path, inspection: insp, error: null as string | null };
        } catch (e) {
          return { path, inspection: null, error: String(e) };
        }
      }),
    );

    // (v5.2.1) Files that (still) require a password. In a mass
    // drop there may be several — we collect ALL of them to retry them
    // together with the same key (those of one package usually
    // share it) instead of leaving the others hanging.
    const pwPendingList = inspections.filter(
      (i) =>
        !!i.error &&
        (i.error.includes("NEEDS_PASSWORD") ||
          i.error.includes("WRONG_PASSWORD")),
    );
    for (const i of inspections) {
      if (i.error && !pwPendingList.includes(i)) {
        void discardInternalDownload(i.path, "failed", formatDropError(i.error));
      } else if (i.inspection && i.inspection.items.length === 0) {
        void discardInternalDownload(i.path, "failed", t("drop.no_installable"));
      } else if (pwPendingList.includes(i)) {
        jobStatus(i.path, "ready");
      }
    }

    setResults((prev) =>
      prev.map((r) => {
        const m = inspections.find((i) => i.path === r.path);
        if (!m || r.state !== "inspecting") return r;
        if (m.error) {
          if (
            m.error.includes("NEEDS_PASSWORD") ||
            m.error.includes("WRONG_PASSWORD")
          ) {
            return { path: r.path, state: "awaiting_password" };
          }
          return { path: r.path, state: "error", error: formatDropError(m.error) };
        }
        if (m.inspection && m.inspection.items.length === 0) {
          void api.dropCancel(m.inspection.sessionId).catch(() => {});
          return {
            path: r.path,
            state: "error",
            error: t("drop.no_installable"),
          };
        }
        return {
          path: r.path,
          state: "awaiting_modal",
          items: m.inspection?.items.length ?? 0,
        };
      }),
    );

    let validInspections = inspections
      .map((i) => i.inspection)
      .filter((i): i is DropInspection => !!i && i.items.length > 0);
    // (v8.3) Addon name and notes of the catalog downloads.
    for (const insp of validInspections) {
      const meta = metaByPathRef.current.get(insp.archivePath);
      if (meta) {
        insp.displayName = meta.displayName;
        insp.notes = meta.notes;
      }
    }

    // (v6.2.57) Does the batch come from the embedded browser? Only then do we play a sound +
    // bring the app to the front — and RIGHT when the modal/installation is ready.
    const fromEmbedded = validInspections.some((i) =>
      isEmbeddedDownload(i.archivePath),
    );
    let readyNotified = false;
    const notifyReadyOnce = () => {
      if (!fromEmbedded || readyNotified) return;
      readyNotified = true;
      void notifyDownloadReady();
    };

    // (v8.3) Nothing goes to MSFS (installer, app, navdata…) → straight to the folder
    // dialog, without a modal: it is saved there, Explorer is opened and a notice is given
    // (with the notes if any). If they close the dialog or it fails, it goes to the usual
    // modal (and from there to Notifications) so as not to lose the download.
    const directExternal = validInspections.filter(
      (i) => i.items.length === 1 && i.items[0].kind === "external_content",
    );
    if (directExternal.length > 0) {
      notifyReadyOnce();
      announceReady(directExternal);
      const handled = new Set<string>();
      for (const insp of directExternal) {
        try {
          const saved = await saveExternalItem(insp, insp.items[0]);
          if (!saved) continue;
          handled.add(insp.sessionId);
          jobStatus(insp.archivePath, "saved");
          await api.dropCancel(insp.sessionId).catch(() => {});
          if (isEmbeddedDownload(insp.archivePath)) {
            await api.deleteDroppedArchive(insp.archivePath).catch(() => {});
          }
          metaByPathRef.current.delete(insp.archivePath);
          // (v8.3) No row in "Results": it looked "installed" and nothing
          // was installed. The "Saved" notice already reports it.
          setResults((prev) => prev.filter((r) => r.path !== insp.archivePath));
        } catch (e) {
          useToastStore.getState().push({
            kind: "error",
            title: t("external.err"),
            message: formatDropError(String(e)),
          });
        }
      }
      validInspections = validInspections.filter((i) => !handled.has(i.sessionId));
    }

    // (v6.2.74) 2020/2024 routing: for each embedded-browser download we decide which
    // Community it goes to according to its compatibility. If there is a version mismatch (or the
    // required version is missing), we force the modal to WARN.
    const routingMap = new Map<string, DropRouting>();
    for (const insp of validInspections) {
      routingMap.set(insp.sessionId, await computeRoutingFor(insp));
    }
    const anyForceModal = [...routingMap.values()].some((r) => r.forceModal);

    const allSingle =
      validInspections.length > 0 &&
      validInspections.every(
        (i) => i.items.length === 1 && !isExternalKind(i.items[0].kind),
      );

    if (validInspections.length > 0 && allSingle && !anyForceModal && !fromEmbedded) {
      // FAST-PATH: everything with 1 item (liveries, loose aircraft…). Direct
      // commit, marks installed NOW and accumulates the files to offer
      // their deletion at the end (when no key is pending).
      // (v7) Embedded-browser downloads ALWAYS go through the modal
      // (even if 1 item) — the user asked to see what gets installed before
      // installing it, even for single-package sceneries/addons.
      const reports: DropCommitReport[] = [];
      const committed: string[] = [];
      for (const insp of validInspections) {
        try {
          const r = await api.dropCommit(
            insp.sessionId,
            [insp.items[0].sourcePath],
            routingMap.get(insp.sessionId)?.communityPath ?? null,
          );
          reports.push(r);
          const installedSomething =
            r.installedGsx.length > 0 ||
            r.installedPackages.length > 0 ||
            (r.installedConfigs?.length ?? 0) > 0 ||
            (r.installedLiveries?.length ?? 0) > 0;
          // (v6.2.56) Embedded-browser download (temporary folder
          // `simfleet-livery-dl`): we DELETE it automatically after installing, without
          // asking (the user neither knows nor cares where it ended up).
          if (isEmbeddedDownload(insp.archivePath) && installedSomething) {
            await api.deleteDroppedArchive(insp.archivePath).catch(() => {});
          } else if (!insp.isFolder && installedSomething) {
            // File that YOU dragged → we do offer to delete (confirm).
            committed.push(insp.archivePath);
          }
        } catch (e) {
          reports.push({
            installedGsx: [],
            installedPackages: [],
            errors: [String(e)],
          });
        }
      }
      // (v6.2.57) Installation ready (fast-path) → sound + app to the front.
      notifyReadyOnce();
      await onDoneBatch(validInspections, reports);
      deleteAccumRef.current.push(...committed);
    } else if (validInspections.length > 0) {
      // Multi-item → paginated selection modal. We play a sound + bring to the front
      // NOW that the modal is ready (not when starting to process).
      notifyReadyOnce();
      announceReady(validInspections.filter((i) => !directExternal.includes(i)));
      useInstallQueueStore.getState().enqueue({
        id: `${Date.now()}-${Math.random().toString(36).slice(2, 8)}`,
        inspections: validInspections,
        routing: routingMap,
        createdAt: Date.now(),
      });
    }

    // (v5.2.1) Password resolution: if encrypted files remain,
    // we ask for ONE key (they will all be retried together). If none
    // remains, only then do we flush the delete prompt for the
    // source files — so it does not appear half-way or overlap with the
    // password one.
    if (pwPendingList.length > 0) {
      setPwPrompt({
        path: pwPendingList[0].path,
        wrong: pwPendingList[0].error!.includes("WRONG_PASSWORD"),
      });
    } else {
      flushDeletePrompt();
    }
  };

  /** (v5.2.1) Flushes the accumulated files into the delete prompt, if
   *  there are any. It is called when no passwords are pending anymore. */
  const flushDeletePrompt = () => {
    const archives = Array.from(new Set(deleteAccumRef.current));
    deleteAccumRef.current = [];
    if (archives.length > 0) setFastDelete({ archives });
  };

  const refreshUis = async () => {
    refreshInstalled().catch(() => {});
    rescanCommunity().catch(() => {});
    refreshGsx().catch(() => {});
  };

  const onDoneBatch = async (
    inspections: DropInspection[],
    reports: DropCommitReport[],
  ) => {
    for (const insp of inspections) {
      const idx = inspections.indexOf(insp);
      const r = reports[idx];
      if (r && (r.installedGsx.length > 0 || r.installedPackages.length > 0 ||
        (r.installedConfigs?.length ?? 0) > 0 || (r.installedLiveries?.length ?? 0) > 0)) {
        await jobStatus(insp.archivePath, "installed", r.errors?.[0], r.installedPackages);
      } else if (r?.errors?.length) {
        // (04/11) Nothing was installed (MSFS open, disk full…): the job
        // reports it instead of staying in waiting.
        await discardInternalDownload(insp.archivePath, "failed", r.errors[0]);
      }
    }
    // Updates the result toaster per file.
    setResults((prev) =>
      prev.map((r) => {
        if (r.state !== "awaiting_modal" && r.state !== "pending") return r;
        const idx = inspections.findIndex((i) => i.archivePath === r.path);
        if (idx === -1) return r;
        const report = reports[idx] ?? {
          installedGsx: [],
          installedPackages: [],
          errors: [],
        };
        return { path: r.path, state: "installed", report };
      }),
    );
    await refreshUis();
  };

  const onModalClose = () => {
    if (!activeInspections) return;
    // (v8.3) Cancelling the installation of an INTERNAL download deletes its temporary
    // file right away (before it stayed until the next startup's purge) and leaves
    // its job "cancelled". What the user dragged is not touched.
    for (const insp of activeInspections) {
      void discardInternalDownload(insp.archivePath, "cancelled");
    }
    setResults((prev) =>
      prev.map((r) =>
        (r.state === "awaiting_modal" || r.state === "pending") &&
        activeInspections.some((i) => i.archivePath === r.path)
          ? { path: r.path, state: "cancelled" }
          : r,
      ),
    );
    useInstallQueueStore.getState().finishActive();
  };

  // (Settings 19/10) Click outside / Escape / X → the installation stays PENDING
  // in Notifications (Install / Cancel) instead of being lost.
  const onModalDefer = () => {
    if (!activeInspections) return;
    setResults((prev) =>
      prev.map((r) =>
        r.state === "awaiting_modal" &&
        activeInspections.some((i) => i.archivePath === r.path)
          ? { path: r.path, state: "pending" }
          : r,
      ),
    );
    useInstallQueueStore.getState().deferActive();
    useToastStore.getState().push({
      kind: "success",
      title: t("installq.deferred.title"),
      message: t("installq.deferred.body"),
    });
  };

  return (
    <>
      <AnimatePresence>
        {hovering && (
          <motion.div
            initial={{ opacity: 0 }}
            animate={{ opacity: 1 }}
            exit={{ opacity: 0 }}
            transition={{ duration: 0.12 }}
            className="pointer-events-none fixed inset-0 z-40 flex items-center justify-center bg-brand-500/10 backdrop-blur-sm"
          >
            <div className="rounded-2xl border-2 border-dashed border-brand-400 bg-slate-950/80 px-8 py-10 text-center shadow-2xl">
              <Upload className="mx-auto h-12 w-12 text-brand-300" />
              <p className="mt-3 text-base font-semibold text-sf-text">
                {t("drop.drop_to_install")}
              </p>
              <p className="mt-1 text-xs text-sf-muted">
                {t("drop.formats_hint")}
              </p>
            </div>
          </motion.div>
        )}
      </AnimatePresence>

      {activeBatch && activeInspections && (
        <DropSelectModal
          /* (v7) per-batch key: if the set of inspections changes (shrinks), the
             modal REMOUNTS fresh, resetting pageIdx and re-initializing the
             selections — otherwise, a stale pageIdx would point to an index that no longer
             exists and `inspections[pageIdx].sessionId` would blow up (TypeError). */
          key={activeBatch.id}
          inspections={activeInspections}
          routing={activeBatch.routing}
          onClose={onModalClose}
          onDefer={onModalDefer}
          onSaved={(archivePath) => {
            jobStatus(archivePath, "saved");
            setResults((prev) => prev.filter((r) => r.path !== archivePath));
          }}
          onInstalled={(reports) => void onDoneBatch(activeInspections, reports)}
          onDone={(reports) => {
            void onDoneBatch(activeInspections, reports);
            useInstallQueueStore.getState().finishActive();
          }}
        />
      )}

      {/* (v8.3) "Saved" with the external content's installation notes. */}
      <ExternalSavedDialog />

      {/* (v4.23.0) Confirmation to delete the source file for the
          fast-path (liveries and any 1-item drop). */}
      {fastDelete && (
        <div role="dialog" aria-modal="true" className="fixed inset-0 z-[60] flex items-center justify-center bg-slate-950/80 px-4 backdrop-blur-sm">
          <div className="w-full max-w-md overflow-hidden rounded-2xl border border-sf-border/80 bg-sf-bg shadow-2xl ring-1 ring-sf-border/70">
            <DeleteConfirm
              archives={fastDelete.archives}
              deleting={fastDeleting}
              onResolve={async (doDelete) => {
                if (doDelete) {
                  setFastDeleting(true);
                  for (const p of fastDelete.archives) {
                    await api.deleteDroppedArchive(p).catch(() => {});
                  }
                  setFastDeleting(false);
                }
                // (v5.2.1) The packages were already marked "installed" via
                // onDoneBatch on commit; here we only close.
                setFastDelete(null);
              }}
            />
          </div>
        </div>
      )}

      {/* (v5.2.0) Password prompt for encrypted files. */}
      {pwPrompt && (
        <PasswordModal
          fileName={pwPrompt.path.split(/[\\/]/).pop() ?? pwPrompt.path}
          wrong={pwPrompt.wrong}
          onSubmit={(pw) => {
            const fallback = pwPrompt.path;
            setPwPrompt(null);
            // (v5.2.1) Retry ALL the files waiting for a
            // password with this key — those of one package usually
            // share it. Those that keep failing will ask for a key again.
            const awaiting = results
              .filter((r) => r.state === "awaiting_password")
              .map((r) => r.path);
            void processDropBatch(awaiting.length > 0 ? awaiting : [fallback], pw);
          }}
          onCancel={() => {
            setPwPrompt(null);
            // (v5.2.1) Cancel = abort key entry: marks
            // ALL those that were waiting for a password as cancelled (not just
            // this one) so the app does not stay "processing" indefinitely,
            // and offers to delete those that did install.
            for (const r of results) {
              if (r.state === "awaiting_password") {
                void discardInternalDownload(r.path, "cancelled");
              }
            }
            setResults((prev) =>
              prev.map((r) =>
                r.state === "awaiting_password"
                  ? { path: r.path, state: "cancelled" }
                  : r,
              ),
            );
            flushDeletePrompt();
          }}
        />
      )}

    </>
  );
}

/** (v5.2.0) Modal to enter the password of an encrypted file
 *  (.rar/.7z/.zip). It retries the inspection with the key. */
function PasswordModal({
  fileName,
  wrong,
  onSubmit,
  onCancel,
}: {
  fileName: string;
  wrong: boolean;
  onSubmit: (pw: string) => void;
  onCancel: () => void;
}) {
  useEscapeLayer(() => onCancel());
  const [pw, setPw] = useState("");
  return (
    <div role="dialog" aria-modal="true"
      className="fixed inset-0 z-[70] flex items-center justify-center bg-slate-950/75 p-4 backdrop-blur-sm"
      onClick={onCancel}
    >
      <div
        className="w-full max-w-sm rounded-xl border border-sf-border bg-sf-surface p-5 shadow-2xl"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex items-center gap-2">
          <KeyRound className="h-4 w-4 text-amber-300" />
          <h3 className="text-sm font-semibold text-sf-text">
            {t("drop.pw.title")}
          </h3>
        </div>
        <p className="mt-1.5 truncate font-mono text-[11px] text-sf-muted" title={fileName}>
          {fileName}
        </p>
        <input
          autoFocus
          type="password"
          value={pw}
          onChange={(e) => setPw(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && pw.trim()) onSubmit(pw);
            else if (e.key === "Escape") {
              // The prompt takes the key: the dialog under it stays.
              e.preventDefault();
              onCancel();
            }
          }}
          placeholder={t("drop.pw.placeholder")}
          className="mt-3 w-full rounded-md border border-sf-border bg-sf-bg/60 px-3 py-2 text-sm text-sf-text placeholder:text-sf-muted/70 focus:border-brand-500/50 focus:outline-none"
        />
        {wrong && (
          <p className="mt-1.5 text-[11px] text-rose-300">{t("drop.pw.wrong")}</p>
        )}
        <div className="mt-4 flex justify-end gap-2">
          <button
            onClick={onCancel}
            className="rounded-md border border-sf-border px-3 py-1.5 text-xs text-sf-text/90 hover:bg-sf-raised"
          >
            {t("common.cancel")}
          </button>
          <button
            onClick={() => pw.trim() && onSubmit(pw)}
            disabled={!pw.trim()}
            className="rounded-md bg-brand-500 px-3 py-1.5 text-xs font-medium text-slate-950 hover:bg-brand-400 disabled:opacity-50"
          >
            {t("drop.pw.unlock")}
          </button>
        </div>
      </div>
    </div>
  );
}

interface DragDropPayload {
  paths?: string[];
}

type DropFlowResult =
  | { path: string; state: "inspecting" }
  | { path: string; state: "awaiting_password" }
  | { path: string; state: "awaiting_modal"; items: number }
  | { path: string; state: "installed"; report: DropCommitReport }
  | { path: string; state: "cancelled" }
  // (Settings 19/10) Parked in Notifications (click outside the modal).
  | { path: string; state: "pending" }
  | { path: string; state: "error"; error: string };

/** (v8.3) Text of the "Installed" notice: what was installed from a file. */
function installedSummary(report: DropCommitReport): string {
  const parts: string[] = [];
  if (report.installedGsx.length > 0) {
    parts.push(t("drop.installed.gsx", { count: String(report.installedGsx.length) }));
  }
  if (report.installedPackages.length > 0) {
    parts.push(t("drop.installed.packages", { count: String(report.installedPackages.length) }));
  }
  if ((report.installedLiveries?.length ?? 0) > 0) {
    parts.push(t("drop.installed.liveries", { count: String(report.installedLiveries?.length ?? 0) }));
  }
  if ((report.installedConfigs?.length ?? 0) > 0) {
    parts.push(t("drop.installed.configs", { count: String(report.installedConfigs?.length ?? 0) }));
  }
  if (parts.length === 0) parts.push(t("drop.installed.nothing"));
  return parts.join(" + ");
}

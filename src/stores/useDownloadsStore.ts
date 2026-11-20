import { create } from "zustand";
import type {
  Addon,
  CommunityInfo,
  DownloadJob,
  DownloadMethod,
  InstalledAddon,
} from "../lib/types";
import { api } from "../lib/tauri";
import { t } from "../lib/i18n";
import { useCommunityStore } from "./useCommunityStore";
import { useToastStore } from "./useToastStore";
import { nativeNotify } from "../lib/nativeNotify";

/** Tabs inside the side panel. The active-downloads one is the one
 *  that already existed; «installed» is the new tab with the persistent
 *  history read from `installed_addons`. */
export type PanelTab = "active" | "installed";

/** (v7.1) Data to re-offer downloads after a torrent failure (no seeds /
 *  timeout): the modal shows the mirrors and lets you retry the torrent. */
export type DownloadRecovery = {
  addonId: string;
  addonTitle: string;
  source: string;
  addonSimulator?: string;
  methods: DownloadMethod[];
  reason: string;
  /** (04/11) What the download replaced: kept when switching links. */
  replaces?: string | null;
};

/** (v7.1) Methods per addon stored when starting a download, to re-offer
 *  mirrors if the torrent fails. Outside the store — needs no reactivity. */
const recoveryMeta = new Map<
  string,
  { source: string; addonSimulator?: string; methods: DownloadMethod[] }
>();

/** (v8.3) Addon install notes by job id (aerohub), to
 *  show them when saving an installer in the user's folder. */
const jobNotes = new Map<string, string>();

/** (v8.3) Name of the addon and notes of the download that opened the hoster
 *  window `label` (`hoster-dl-<jobId>`). `undefined` if it is not from a job. */
export function downloadMetaForWindow(
  label: string,
): { displayName?: string; notes: string | null } | undefined {
  const prefix = "hoster-dl-";
  if (!label.startsWith(prefix)) return undefined;
  const id = label.slice(prefix.length);
  const job = useDownloadsStore.getState().jobs[id];
  return { displayName: job?.addonTitle, notes: jobNotes.get(id) ?? null };
}

interface DownloadsState {
  /** Jobs indexed by id → keeps reconciliation O(1) and gives stable iteration order. */
  jobs: Record<string, DownloadJob>;
  /** Persistent list read from the DB. It is refreshed in bootstrap and
   *  after every change (manual install, forgetting a row…). */
  installed: InstalledAddon[];
  isPanelOpen: boolean;
  panelTab: PanelTab;
  community: CommunityInfo | null;
  /** State of the manual «Install from file…» flow: we
   *  expose it so the button can show a spinner without every
   *  component having to carry its own local state. */
  manualInstallBusy: boolean;
  manualInstallError: string | null;

  setPanelOpen: (open: boolean) => void;
  togglePanel: () => void;
  setPanelTab: (tab: PanelTab) => void;
  /** Shortcut: opens the panel and selects a specific tab. */
  openPanelAt: (tab: PanelTab) => void;

  bootstrap: () => Promise<void>;
  reconcile: (job: DownloadJob) => void;

  start: (input: {
    addonId: string;
    addonTitle: string;
    source: string;
    method: DownloadMethod;
    /** (v6 #1 fix) Sim compatibility ("MSFS 2020/2024") for the
     *  cross-link offer after installing. */
    addonSimulator?: string;
    /** (v7.1) FULL list of the addon's methods — stored to re-offer
     *  mirrors if the torrent fails. */
    allMethods?: DownloadMethod[];
    /** (v8.3) Install notes from the page (aerohub). */
    notes?: string | null;
    /** (04/11) Installed folder that this replaces when it finishes (Reinstall and
     *  Update). Nothing is deleted before. */
    replaces?: string | null;
  }) => Promise<void>;
  /** (v7.1) State of the recovery modal after a torrent failure. */
  recovery: DownloadRecovery | null;
  dismissRecovery: () => void;
  cancel: (id: string) => Promise<void>;
  pause: (id: string) => Promise<void>;
  resume: (id: string) => Promise<void>;
  clear: (id: string) => Promise<void>;
  /** (25/10) Retries a download that failed or was cut off: continues from what was already
   *  downloaded if possible; otherwise, requests it again through the same link. */
  retry: (job: DownloadJob) => Promise<void>;
  /** (25/10) The addon of a job with all its links (for «Other link»).
   *  `null` if it is no longer in its catalog. */
  addonOf: (job: DownloadJob) => Promise<Addon | null>;
  /** (25/10) Requests the addon of `job` again via `method` and removes the old job. */
  startWith: (job: DownloadJob, addon: Addon, method: DownloadMethod) => Promise<void>;

  /** Refreshes the persistent list from the backend. */
  refreshInstalled: () => Promise<void>;
  /** Opens the file picker and triggers the installation. Returns
   *  `true` if something was installed, `false` if the user canceled. */
  installFromFile: () => Promise<boolean>;
  forgetInstalled: (id: string) => Promise<void>;
}

export const useDownloadsStore = create<DownloadsState>((set, get) => ({
  jobs: {},
  installed: [],
  isPanelOpen: false,
  panelTab: "active",
  community: null,
  manualInstallBusy: false,
  manualInstallError: null,
  recovery: null,

  dismissRecovery: () => set({ recovery: null }),

  setPanelOpen: (isPanelOpen) => set({ isPanelOpen }),
  togglePanel: () => set((s) => ({ isPanelOpen: !s.isPanelOpen })),
  setPanelTab: (panelTab) => set({ panelTab }),
  openPanelAt: (panelTab) => set({ panelTab, isPanelOpen: true }),

  async bootstrap() {
    // Force the panel closed on every fresh mount. Zustand preserves
    // store state across Vite HMR by default, which can otherwise leave
    // the panel stuck open after a code reload and make the scrim hide
    // the whole UI — that was a real bug seen during development.
    set({ isPanelOpen: false, panelTab: "active" });

    // Initial snapshot + live updates. The reconciler is "last write
    // wins" so the order of listen-vs-list doesn't matter.
    await api.onDownloadUpdate((job) => get().reconcile(job));
    const initial = await api.listDownloads();
    const map: Record<string, DownloadJob> = {};
    for (const j of initial) map[j.id] = j;
    set({ jobs: map });

    try {
      const community = await api.communityFolder();
      set({ community });
    } catch {
      set({ community: null });
    }

    // Load the persistent history. If it fails, it is non-blocking:
    // the «Installed» tab will show an empty list and a button
    // to retry.
    try {
      const installed = await api.listInstalled();
      set({ installed });
    } catch (e) {
      console.warn("listInstalled failed:", e);
      set({ installed: [] });
    }
  },

  reconcile(job) {
    // Backend uses the magic message "__removed__" to signal deletion
    // because Tauri events don't carry a separate "removed" channel —
    // keeping one event stream is simpler than two.
    if (job.message === "__removed__") {
      set((s) => {
        const next = { ...s.jobs };
        delete next[job.id];
        return { jobs: next };
      });
      return;
    }
    const prev = get().jobs[job.id];
    set((s) => ({ jobs: { ...s.jobs, [job.id]: job } }));

    // Toasts on transitions to terminal states. We check the
    // delta `prev?.phase` so as not to spam if several events arrive
    // with the same state (race between invoke-return and onDownloadUpdate).
    // (v7 fix) Only TORRENTs really install through this job. The embedded browser's
    // Mirror/Direct downloads go to `completed` as soon as they are opened/
    // captured, and the real installation is done (and reported) by the drop
    // installer in its own modal. Showing "Installation complete" + rescan
    // here for mirror/direct was a false positive (premature toast and refresh).
    if (
      job.phase === "completed" &&
      prev?.phase !== "completed" &&
      job.methodKind === "torrent"
    ) {
      useToastStore.getState().push({
        kind: "success",
        title: t("toast.download.installed"),
        message: job.addonTitle,
        onClick: () => useDownloadsStore.getState().openPanelAt("installed"),
      });
      // (v7.4.0) Native OS notice — especially if the app is in the
      // tray while the user flies. No-op if the window has focus.
      void nativeNotify({
        title: t("toast.download.installed"),
        body: job.addonTitle,
        kind: "success",
      });
      get()
        .refreshInstalled()
        .catch((e) => console.warn("refreshInstalled failed:", e));
      useCommunityStore
        .getState()
        .rescan()
        .catch((e) => console.warn("community rescan failed:", e));
    }
    // (04/11) The new one was installed, but what was replaced is still there.
    if (job.phase === "completed" && job.replaces && job.error && prev?.error !== job.error) {
      useToastStore.getState().push({
        kind: "error",
        title: t("toast.download.replace_failed"),
        message: job.error,
        onClick: () => useDownloadsStore.getState().openPanelAt("active"),
        ttlMs: null,
      });
    }
    if (job.phase === "error" && prev?.phase !== "error") {
      // (v7.1) If the one that failed was a TORRENT (typically no seeds or timeout)
      // and we have the addon's methods, we re-offer the mirrors in a modal instead
      // of leaving the user in a dead end. Otherwise, a normal toast.
      const meta = recoveryMeta.get(job.addonId);
      const wasCancelled = (job.error ?? "").toLowerCase().includes("cancel");
      if (
        job.methodKind === "torrent" &&
        !wasCancelled &&
        meta &&
        meta.methods.length > 0
      ) {
        set({
          recovery: {
            addonId: job.addonId,
            addonTitle: job.addonTitle,
            source: meta.source,
            addonSimulator: meta.addonSimulator,
            methods: meta.methods,
            reason: job.error ?? "",
            replaces: job.replaces,
          },
        });
      } else {
        useToastStore.getState().push({
          kind: "error",
          title: t("toast.download.failed"),
          message: job.error ?? job.addonTitle,
          onClick: () => useDownloadsStore.getState().openPanelAt("active"),
          ttlMs: null, // errors stay until the user closes them
        });
        // (v7.4.0) Native OS notice. `force`: a failure matters even if
        // the window is focused.
        void nativeNotify({
          title: t("toast.download.failed"),
          body: job.error ?? job.addonTitle,
          force: true,
        });
      }
    }
  },

  async start({ addonId, addonTitle, source, method, addonSimulator, allMethods, notes, replaces }) {
    // Intentionally do NOT auto-open the panel here. The button in the
    // header has a live badge count, and surprising the user with a
    // full-screen scrim on every click is worse UX than letting them
    // open the panel themselves when they care.
    // (v7.1) We store the addon's methods in case the torrent fails and mirrors have to be
    // re-offered. Starting a new download clears a previous recovery.
    if (allMethods && allMethods.length > 0) {
      recoveryMeta.set(addonId, { source, addonSimulator, methods: allMethods });
    }
    set({ recovery: null });
    try {
      const job = await api.startDownload({ addonId, addonTitle, source, method, addonSimulator, replaces });
      if (notes) jobNotes.set(job.id, notes);
      // Ensure the store has the initial state even if the event for
      // "queued" beat us (race between invoke-return and event-emit).
      get().reconcile(job);
      // Immediate toast — confirms to the user that the click worked
      // without forcing them to open the downloads panel.
      useToastStore.getState().push({
        kind: "info",
        title: t("toast.download.started"),
        message: `${addonTitle} (${method.kind})`,
        onClick: () => useDownloadsStore.getState().openPanelAt("active"),
      });
    } catch (e) {
      useToastStore.getState().push({
        kind: "error",
        title: t("toast.download.start_error"),
        message: String(e),
      });
      throw e;
    }
  },

  async cancel(id) {
    await api.cancelDownload(id);
  },

  async pause(id) {
    await api.pauseDownload(id);
  },

  async resume(id) {
    await api.resumeDownload(id);
  },

  async clear(id) {
    await api.clearDownload(id);
  },

  async retry(job) {
    if (job.resumable) {
      await api.resumeDownload(job.id);
      return;
    }
    const addon = await get().addonOf(job);
    const methods = addon?.downloadMethods ?? [];
    const method =
      methods.find((m) => m.name === job.methodName && m.url === job.url) ??
      methods.find((m) => m.name === job.methodName) ??
      methods[0];
    if (!addon || !method) {
      useToastStore.getState().push({ kind: "error", title: t("downloads.retry_failed"), message: job.addonTitle });
      return;
    }
    await get().startWith(job, addon, method);
  },

  async addonOf(job) {
    if (!job.addonId) return null;
    const found = await api.catalogAddon(job.addonId).catch(() => [] as Addon[]);
    return found.find((a) => a.id === job.addonId) ?? null;
  },

  async startWith(job, addon, method) {
    await get().start({
      addonId: addon.id,
      addonTitle: job.addonTitle || addon.name,
      source: addon.source,
      method,
      addonSimulator: addon.simulator,
      allMethods: addon.downloadMethods,
      notes: addon.notes,
      replaces: job.replaces,
    });
    await get().clear(job.id);
  },

  async refreshInstalled() {
    const installed = await api.listInstalled();
    set({ installed });
  },

  async installFromFile() {
    set({ manualInstallBusy: true, manualInstallError: null });
    try {
      const result = await api.installFromFile();
      if (!result) {
        // The user canceled the picker — it is not an error.
        return false;
      }
      // After installing, we refresh the history and open the panel
      // on the «Installed» tab so the user sees
      // the result of their action right away.
      await get().refreshInstalled();
      get().openPanelAt("installed");
      return true;
    } catch (e) {
      const msg = e instanceof Error ? e.message : String(e);
      set({ manualInstallError: msg });
      return false;
    } finally {
      set({ manualInstallBusy: false });
    }
  },

  async forgetInstalled(id) {
    await api.forgetInstall(id);
    // Local optimism: we remove the row without waiting for a new fetch.
    set((s) => ({ installed: s.installed.filter((x) => x.id !== id) }));
  },
}));

/**
 * Derive a newest-first jobs array from the store's jobs map.
 *
 * Why a standalone helper instead of a zustand selector: passing a
 * selector that returns `Object.values().sort()` directly to
 * `useDownloadsStore` produces a new array reference on every call,
 * which under React 18 + StrictMode trips the "result of getSnapshot
 * should be cached" check and can stall rendering. Components should
 * subscribe to `state.jobs` (stable ref) and call this helper inside
 * a `useMemo` keyed on the jobs map.
 */
export function toJobsList(jobs: Record<string, DownloadJob>): DownloadJob[] {
  return Object.values(jobs).sort((a, b) => b.createdAt.localeCompare(a.createdAt));
}

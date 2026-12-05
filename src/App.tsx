import { useEffect, useRef, useState } from "react";
import { ConfirmHost } from "./components/ConfirmHost";
import { FlaskConical, Search } from "lucide-react";
import { getCurrentWindow, LogicalSize } from "@tauri-apps/api/window";
import { listen } from "@tauri-apps/api/event";
import { api, isTauri } from "./lib/tauri";
import { setActiveLocale, t } from "./lib/i18n";
import { kindFor, useAppStore } from "./stores/useAppStore";
import { useDownloadsStore } from "./stores/useDownloadsStore";
import { useCommunityStore } from "./stores/useCommunityStore";
import { useReportStore } from "./stores/useReportStore";
import { usePilotStore } from "./stores/usePilotStore";
import { PilotNameModal } from "./components/PilotNameModal";
import { useSimBriefStore } from "./stores/useSimBriefStore";
import { useFlightLogStore } from "./stores/useFlightLogStore";
import { useSettingsStore } from "./stores/useSettingsStore";
import { useGsxUpdateStore } from "./stores/useGsxUpdateStore";
import { useAiracUpdateStore } from "./stores/useAiracUpdateStore";
import { useGsxLocalStore } from "./stores/useGsxLocalStore";
import { useSimContentStore } from "./stores/useSimContentStore";
import { useFlightsimUpdateStore } from "./stores/useFlightsimUpdateStore";
import { SourceToggle } from "./components/SourceToggle";
import { FlightsimEmbed, FlightsimReloadButton } from "./components/FlightsimEmbed";
import { initTechLogSync } from "./stores/useTechLogStore";
import { initLaunchSync } from "./stores/useLaunchStore";
import { initDispatchSync } from "./stores/useDispatchStore";
import { initRecorderNotices } from "./lib/recorderNotices";
import { SearchBar } from "./components/SearchBar";
import { ResultsList } from "./components/ResultsList";
import { DownloadsButton } from "./components/DownloadsButton";
import { PilotBadge } from "./components/PilotBadge";
import { DownloadsPanel } from "./components/DownloadsPanel";
import { NotificationsBell } from "./components/NotificationsBell";
import { FriendsButton } from "./components/FriendsPanel";
import { MapView } from "./components/MapView";
import { AddonsView } from "./components/AddonsView";
import { DashboardView } from "./components/DashboardView";
import { FlightBookView } from "./components/FlightBookView";
import { InFlightView } from "./components/InFlightView";
import { HangarView } from "./components/HangarView";
import { EconomyView } from "./components/EconomyView";
import { TitleBar } from "./components/TitleBar";
import { Sidebar } from "./components/Sidebar";
import { LiveUpdateBadge } from "./components/LiveUpdateBadge";
import { DragDropOverlay } from "./components/DragDropOverlay";
import { UpdateWizard } from "./components/UpdateWizard";
import { PendingUpdatesModal } from "./components/PendingUpdatesModal";
import { UpdateBanner } from "./components/UpdateBanner";
import { Toaster } from "./components/Toaster";
import { LiveVsManager } from "./components/LiveVsManager";
import { GsxUpdateGate } from "./components/GsxUpdateGate";
import { GsxOfferModal } from "./components/GsxOfferModal";
import { GpuTuningOfferModal } from "./components/GpuTuningOfferModal";
import { useGsxOfferStore } from "./stores/useGsxOfferStore";
import {
  WhatsNewModal,
  isWhatsNewPending,
  WHATS_NEW_CLOSED_EVENT,
} from "./components/WhatsNewModal";
import { DownloadRecoveryModal } from "./components/DownloadRecoveryModal";
import { IncompleteFlightModal } from "./components/IncompleteFlightModal";
import { ReportProblemModal } from "./components/ReportProblemModal";
import { PmdgEulaModal } from "./components/PmdgEulaModal";
import { ReplayBanner } from "./components/ReplayBanner";
import { GsxSearchSummary } from "./components/GsxSearchSummary";
import { SettingsView } from "./components/SettingsModal";
import { CommandPalette } from "./components/CommandPalette";
import { PreflightHost } from "./components/PreflightHost";
import { LaunchEditorHost } from "./components/LaunchEditorModal";
import { LaunchProgressCard } from "./components/LaunchProgressCard";
import { DispatchHost } from "./components/DispatchHost";
import { SplashScreen, type SplashTask } from "./components/SplashScreen";
import type { LicenseStatus, UpdateInfo } from "./lib/types";
import { watchLicenseChanges } from "./lib/licenseLive";
import { FlyingNowBadge } from "./components/FlyingNowBadge";
import { GsxRemoteBadge } from "./components/GsxRemoteBadge";
import { OnboardingTour } from "./components/OnboardingTour";
import { SimVersionModal } from "./components/SimVersionModal";
import { ImportInventoryModal } from "./components/ImportInventoryModal";
import { CrossLinkModal } from "./components/CrossLinkModal";
import type { CrossLinkOffer } from "./lib/types";
import { isTestEnv } from "./lib/testEnv";
import { AerohubKindChips } from "./components/AerohubKindChips";

/**
 * Centralized bootstrap: a single async task awaits Promise.all
 * of each store's bootstraps. The splash screen stays
 * until they all finish (or fail, marked with an error). The
 * main app only mounts when `ready === true`.
 */
export default function App() {
  const {
    sources, activeSourceId, query, results, status, error, view,
    browsePage, browseHasMore, browseMode, browseKind,
    setSources, setActiveSource, setQuery, setResults, setStatus, setError,
    loadBrowsePage,
  } = useAppStore();

  // (29/11) Report the screen the pilot is on to the live view (admin site).
  const activeView = useAppStore((s) => s.view);
  useEffect(() => {
    void api.setActiveView(activeView).catch(() => {});
  }, [activeView]);

  const bootstrapDownloads = useDownloadsStore((s) => s.bootstrap);
  const isPanelOpen = useDownloadsStore((s) => s.isPanelOpen);
  const setPanelOpen = useDownloadsStore((s) => s.setPanelOpen);
  const scanFromFS = useCommunityStore((s) => s.scanFromFS);
  const refreshUpdatesActive = useCommunityStore((s) => s.refreshUpdatesActive);
  const preloadCatalog = useAppStore((s) => s.preloadCatalog);
  const bootstrapSimBrief = useSimBriefStore((s) => s.bootstrap);
  const refreshSimBrief = useSimBriefStore((s) => s.refresh);
  const simBriefPilotId = useSimBriefStore((s) => s.pilotId);
  const bootstrapFlightLog = useFlightLogStore((s) => s.bootstrap);
  const flightStatus = useFlightLogStore((s) => s.status);
  const simRunning = !!flightStatus?.simRunning;

  // (v6.1) Block F5 / Ctrl+R: reloading the webview restarts the whole app
  // (loses state, re-bootstraps). It is not a browser — manual reload
  // must not exist. Capture in the capture phase to beat the webview.
  useEffect(() => {
    const blockReload = (e: KeyboardEvent) => {
      const isReload =
        e.key === "F5" ||
        ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "r");
      if (isReload) {
        e.preventDefault();
        e.stopPropagation();
      }
    };
    window.addEventListener("keydown", blockReload, { capture: true });
    // (v6.2.3) Block the context menu (right click): it gives the impression of a
    // browser and exposes "Reload / Inspect". It is not a website.
    const blockContextMenu = (e: MouseEvent) => e.preventDefault();
    window.addEventListener("contextmenu", blockContextMenu, { capture: true });
    return () => {
      window.removeEventListener("keydown", blockReload, { capture: true });
      window.removeEventListener("contextmenu", blockContextMenu, {
        capture: true,
      });
    };
  }, []);

  // (v6.2.4) GSX update check: once at startup and then every hour.
  // The result is shared by Notifications and Dashboard via the store.
  useEffect(() => {
    const checkGsx = useGsxUpdateStore.getState().check;
    // (v6.2.8) AIRAC: the cycle follows a fixed calendar (28 days). (v6.2.9) No
    // hourly polling, at the user's request. (v7.4.2) But checking ONLY at
    // startup failed with the app open for days in the tray: the notice came out on
    // the day it was restarted, not the effective day. Now (all local, no
    // network): at startup, on returning to the window (e.g. after updating in
    // Navigraph Hub) and on crossing local midnight.
    const checkAirac = useAiracUpdateStore.getState().check;
    void checkAirac();
    let midnightTimer = 0;
    const scheduleMidnight = () => {
      const now = new Date();
      const next = new Date(now.getFullYear(), now.getMonth(), now.getDate() + 1, 0, 0, 30);
      midnightTimer = window.setTimeout(() => {
        void checkAirac();
        scheduleMidnight();
      }, next.getTime() - now.getTime());
    };
    scheduleMidnight();
    // GSX is re-checked: its release does not follow a calendar.
    void checkGsx();
    const id = window.setInterval(() => void checkGsx(), 60 * 60 * 1000);
    const onFocus = () => {
      void checkGsx();
      void checkAirac();
    };
    window.addEventListener("focus", onFocus);
    return () => {
      window.clearInterval(id);
      window.clearTimeout(midnightTimer);
      window.removeEventListener("focus", onFocus);
    };
  }, []);

  const bootstrapSettings = useSettingsStore((s) => s.bootstrap);
  const settingsLoaded = useSettingsStore((s) => s.loaded);
  const simVersion = useSettingsStore((s) => s.settings.simVersion);
  // (v6.2.38) Sources visible according to the MSFS version. (v7.4.2) Simplaza
  // returns to MSFS2024 like SceneryAddons (the backend labels/filters
  // each post according to the chosen sim). Skybound would only apply to 2024, but today
  // the backend does not even list it (down since 10/10).
  // (19/10) flightsim.to is the 3rd option of the Explore switch: it is not a
  // catalog with its own search, but its website INSIDE the app. Persisted.
  const [fstoMode, setFstoModeState] = useState(() => {
    try {
      return localStorage.getItem("simfleet.explore.fsto") === "1";
    } catch {
      return false;
    }
  });
  // (25/10) A search requested from outside (bell, updates modal,
  // Ctrl+K) is visible even if the last tab was flightsim.to.
  // (05/11) Airports that the simulator itself provides.
  useEffect(() => {
    void useSimContentStore.getState().load();
  }, []);

  // (26/10) New read of the flightsim.to account: GSX (amber on the map)
  // and flightsim.to addons are recalculated immediately.
  useEffect(() => {
    if (!isTauri) return;
    // (#23) Answers from the developer to the pilot's reports: first look
    // on startup; the backend announces new ones with "report://replies".
    void useReportStore.getState().loadMine();
    // (05/12) A chime too: an answer or a report resolved is worth hearing.
    const offReplies = listen<{ replies?: number; resolved?: number } | null>("report://replies", (e) => {
      if ((e.payload?.replies ?? 0) + (e.payload?.resolved ?? 0) > 0) {
        void import("./lib/sound").then((m) => m.playNoticeChime());
      }
      void useReportStore.getState().loadMine();
    });
    // (04/12) A new pilot name (this window or another) reaches every view.
    const offPilot = listen<import("./lib/types").PilotProfile>("pilot://profile", (e) =>
      usePilotStore.getState().set(e.payload),
    );
    // (#22) A load sent to the sim (or refused by it).
    const offLoaded = listen<{ ok: boolean; reason: string }>("autosave://loaded", async (e) => {
      const { useToastStore } = await import("./stores/useToastStore");
      useToastStore.getState().push(
        e.payload.ok
          ? { kind: "success", title: t("autosave.load.sent"), message: t("autosave.load.sent_hint") }
          : { kind: "error", title: t("autosave.load.failed"), message: t(`autosave.load.err.${e.payload.reason}`) },
      );
    });
    const off = listen("fsto-account://updated", () => {
      void useGsxLocalStore.getState().refreshUpdates();
      void useFlightsimUpdateStore.getState().refreshUpdates();
    });
    return () => {
      void off.then((f) => f());
      void offReplies.then((f) => f());
      void offLoaded.then((f) => f());
      void offPilot.then((f) => f());
    };
  }, []);
  const searchRequest = useAppStore((s) => s.searchRequest);
  useEffect(() => {
    if (searchRequest > 0) setFstoMode(false);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [searchRequest]);
  // (25/10) …and a flightsim.to update opens its Explore tab.
  const fstoTabRequest = useAppStore((s) => s.fstoTabRequest);
  useEffect(() => {
    if (fstoTabRequest > 0) setFstoMode(true);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [fstoTabRequest]);
  const setFstoMode = (on: boolean) => {
    setFstoModeState(on);
    try {
      if (on) localStorage.setItem("simfleet.explore.fsto", "1");
      else localStorage.removeItem("simfleet.explore.fsto");
    } catch {
      // localStorage unavailable — the in-memory state is still fine.
    }
  };

  const visibleSources = sources.filter((s) => {
    if (s.id === "skybound") return simVersion === "msfs2024";
    return true;
  });
  // If the active source stops being visible (version change), we jump
  // to the first visible one so as not to be left on an empty tab.
  useEffect(() => {
    if (
      visibleSources.length > 0 &&
      !visibleSources.some((s) => s.id === activeSourceId)
    ) {
      setActiveSource(visibleSources[0].id);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [simVersion, sources.length]);
  const theme = useSettingsStore((s) => s.settings.theme);
  const language = useSettingsStore((s) => s.settings.language);

  // (v3.1.0) Syncs the i18n module's active locale with the
  // persisted setting. When the user changes language, this effect
  // re-resolves and all later `t()` calls use the new dict (the
  // app asks for a reload so components with inline strings
  // update too — handled by the restart modal).
  useEffect(() => {
    setActiveLocale((language ?? "auto") as "auto" | "es" | "en");
  }, [language]);

  // (v3.6.0 Phase H — H16) Subscriptions to the score
  // auto-upload events. Each flight that ends fires `score:done` +
  // `score:upload:success`/`error`. We show a toast with the result
  // (Q15: "the logs of what was done or whether it failed must be shown").
  useEffect(() => {
    const unsubs: (() => void)[] = [];
    let cancelled = false;
    void (async () => {
      try {
        const toast = (await import("./stores/useToastStore")).useToastStore;
        const u1 = await api.onScoreUploadSuccess(() => {
          if (cancelled) return;
          toast.getState().push({
            kind: "success",
            title: t("fb.sync.auto_upload_success"),
            ttlMs: 4000,
          });
        });
        const u2 = await api.onScoreUploadError((err) => {
          if (cancelled) return;
          toast.getState().push({
            kind: "error",
            title: t("fb.sync.auto_upload_error", { error: err.error }),
            ttlMs: 10000,
          });
        });
        unsubs.push(u1, u2);
        // (v4.26.0) The backend downloads Wikipedia images for
        // airports without a thumbnail after each scan — when it finishes
        // we invalidate the cache so cards/popovers refresh
        // without restarting the app.
        const { clearThumbnailCache } = await import("./lib/thumbnails");
        const u3 = await api.onThumbsUpdated(() => {
          if (!cancelled) clearThumbnailCache();
        });
        unsubs.push(u3);
        // (v6 #1) 2020/2024 cross-link offer after a dual-compat install.
        const u4 = await api.onCrossLinkOffer((offer) => {
          if (!cancelled) setCrossLinkOffer(offer);
        });
        unsubs.push(u4);
      } catch (e) {
        console.warn("score event subscribe failed:", e);
      }
    })();
    return () => {
      cancelled = true;
      unsubs.forEach((u) => u());
    };
  }, []);

  // Apply the theme to `<html>` every time the setting changes.
  // Tailwind has `darkMode: "class"`, so adding/removing the
  // `dark` class enables/disables all the `dark:` modifiers.
  useEffect(() => {
    const root = document.documentElement;
    if (theme === "light") {
      root.classList.remove("dark");
      root.classList.add("light");
    } else {
      root.classList.remove("light");
      root.classList.add("dark");
    }
  }, [theme]);

  const [ready, setReady] = useState(false);
  // (19/10) Stage 2: sync with Fenix/PMDG TechLog (managed registrations
  // + listening for live changes) once the app has loaded.
  useEffect(() => {
    if (ready) {
      initTechLogSync();
      initRecorderNotices();
      initLaunchSync();
      initDispatchSync();
    }
  }, [ready]);
  // Tasks that the splash AWAITS before giving way to the app.
  //
  // Change v0.1.9: we added "Check for app update" as the
  // first task (if there is an update and the user accepts, we install it
  // before continuing), and "Check for addon updates" + "Pre-
  // load catalogs" at the end (which used to run in the background
  // after dismiss). Result: the user opens the app and sees the
  // Search tab with results ALREADY there + the bell with notifications
  // ALREADY there, with no additional waiting after the splash.
  // (v3.4.0) Labels resolved at render time via `t()` so the
  // OS language or the persisted preference applies to the
  // splash on the first paint (not after the bootstrap).
  const [splashTasks, setSplashTasks] = useState<SplashTask[]>([
    { label: t("splash.task.update_check"), status: "pending" },
    { label: t("splash.task.sources"), status: "pending" },
    { label: t("splash.task.settings"), status: "pending" },
    { label: t("splash.task.simbrief"), status: "pending" },
    { label: t("splash.task.flightlog"), status: "pending" },
    { label: t("splash.task.downloads"), status: "pending" },
    { label: t("splash.task.scan_community"), status: "pending" },
    { label: t("splash.task.refresh_updates"), status: "pending" },
    { label: t("splash.task.preload_catalogs"), status: "pending" },
  ]);

  // State of the app update flow (auto-update embedded
  // in the splash). If `appUpdate` is non-null the splash shows the
  // banner "vX.Y.Z is available, install now?". If the user accepts,
  // `installing=true` and `updateProgress` fills up with downloaded
  // bytes. When it finishes, the backend does exit(0) and the app
  // reopens on the new version. If the user skips, we continue
  // with the normal bootstrap.
  const [appUpdate, setAppUpdate] = useState<UpdateInfo | null>(null);
  const [updateInstalling, setUpdateInstalling] = useState(false);
  const [updateProgress, setUpdateProgress] = useState<{
    downloadedBytes: number;
    totalBytes: number | null;
  } | null>(null);
  const [appVersion, setAppVersion] = useState<string | null>(null);

  // LICENCE: the app does not open until a valid licence is confirmed
  // (Google sign-in + the licence service; see `licensing.rs`). The backend
  // refuses every other command meanwhile, so the bootstrap waits for it right
  // after the update check. In demo mode (browser) there is no licence.
  const [unlocked, setUnlocked] = useState(!isTauri);
  const unlockedRef = useRef(!isTauri);
  const unlockWaiterRef = useRef<(() => void) | null>(null);
  const [license, setLicense] = useState<LicenseStatus | null>(null);
  const [lockBusy, setLockBusy] = useState(false);
  const [lockError, setLockError] = useState<string | null>(null);
  const [bootWaitingUnlock, setBootWaitingUnlock] = useState(false);
  const markUnlocked = () => {
    unlockedRef.current = true;
    setUnlocked(true);
    setLockError(null);
    unlockWaiterRef.current?.();
    unlockWaiterRef.current = null;
  };
  const applyLicense = (st: LicenseStatus) => {
    setLicense(st);
    if (st.state === "ok") {
      markUnlocked();
      return;
    }
    // Revoked or refused while the app was open: show the licence screen again
    // IN PLACE. (Before, this reloaded the page; with the frequent re-check a
    // stuck non-ok state — e.g. device_limit — reloaded, re-validated, got the
    // same answer and reloaded again: an infinite start-up loop. Re-locking in
    // place just unmounts the app and shows the lock, with no loop.)
    if (unlockedRef.current) {
      unlockedRef.current = false;
      setUnlocked(false);
    }
  };
  useEffect(() => {
    if (!isTauri) return;
    // (v8.3) If the page reloaded with flightsim.to open, its native
    // webview is still alive and would be left floating over the lock: remove it.
    void api.fstoEmbedHide().catch(() => {});
    let alive = true;
    (async () => {
      try {
        const local = await api.licenseStatus();
        if (!alive) return;
        setLicense(local);
        if (local.state === "ok") markUnlocked();
        // Online renewal: picks up revocations and renews the offline lease.
        const online = await api.licenseRefresh();
        if (!alive) return;
        // Unreachable service: the stored lease keeps working until it ends.
        if (online.state === "offline_expired" && local.state === "ok") return;
        applyLicense(online);
      } catch (e) {
        if (alive) setLockError(String(e));
      }
    })();
    const off = listen<LicenseStatus>("license://status", (ev) => {
      if (ev.payload.state !== "ok") applyLicense(ev.payload);
    });
    return () => {
      alive = false;
      void off.then((f) => f());
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  // (05/12) Suspending or revoking the licence on the admin site locks the app
  // at once: the database announces the change and the app re-checks.
  useEffect(() => {
    if (!unlocked || !isTauri) return;
    return watchLicenseChanges(() => {
      void api
        .licenseRefresh()
        .then(applyLicense)
        .catch(() => {});
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [unlocked]);
  // (04/12) Once the licence lets the pilot in, ask for his name if he has none.
  useEffect(() => {
    if (unlocked && isTauri) void usePilotStore.getState().checkName();
  }, [unlocked]);
  const pilotNameOpen = usePilotStore((s) => s.nameDialog !== null);
  const licenseAction = async (fn: () => Promise<LicenseStatus>) => {
    setLockBusy(true);
    setLockError(null);
    try {
      applyLicense(await fn());
    } catch (e) {
      setLockError(String(e));
    } finally {
      setLockBusy(false);
    }
  };
  // Promise that resolves when the user decides what to do with the
  // update (install or skip). The bootstrap waits for this.
  const [updateDecision, setUpdateDecision] = useState<{
    resolve: () => void;
  } | null>(null);

  // (v6 · v7.4.2) TEST ENVIRONMENT: 2nd instance alongside the main one with its own
  // data, WebView2, Drive, Supabase and autostart.
  // Indicators: red banner + badge in the header + WINDOW TITLE (to
  // tell it apart in the main instance's taskbar/Alt-Tab). The flag
  // arrives injected by the backend → it is known from the first render.
  const [safeMode, setSafeMode] = useState(isTestEnv);
  const [watcherActive, setWatcherActive] = useState(false);
  const [testDataDir, setTestDataDir] = useState<string | null>(null);
  useEffect(() => {
    if (!isTauri) return;
    api
      .isSafeMode()
      .then((sm) => {
        setSafeMode(sm);
        // (The window title is set by the backend at startup.)
        if (sm) api.testEnvDataDir().then(setTestDataDir).catch(() => {});
      })
      .catch(() => {});
    api
      .isWatcherActive()
      .then(setWatcherActive)
      .catch(() => {});
  }, []);

  // (Settings 19/10) Settings is a view (useAppStore.view === "settings").
  const openSettings = () => useAppStore.getState().setView("settings");
  const [tourOpen, setTourOpen] = useState(false);
  // (v6 — #4) Anti-skip "What's New" modal. It opens after `ready`:
  // in the main instance only when the app IS UPDATED (the version
  // stored in localStorage differs from the current one), once per version; in
  // SAFE MODE always. It does not coexist with the welcome tour.
  // (v6 — #1) 2020/2024 cross-link offer after installing a
  // dual-compat scenery. The backend emits it through `cross-link://offer`.
  const [crossLinkOffer, setCrossLinkOffer] = useState<CrossLinkOffer | null>(
    null,
  );
  // (v5.2.3) MSFS version gate DURING the splash. If it is the first
  // launch (simVersion empty), the bootstrap shows the chooser BEFORE
  // scanning Community and waits for this promise to continue with the
  // version already applied in the backend.
  const [simVersionChoice, setSimVersionChoice] = useState<{
    resolve: () => void;
  } | null>(null);
  // (v1.1.4) Inventory import modal. It opens via a custom
  // event dispatched from the Settings UI (`ImportInventoryRow`).
  const [importInventoryPath, setImportInventoryPath] = useState<string | null>(
    null,
  );

  const markTask = (idx: number, status: SplashTask["status"], err?: string) =>
    setSplashTasks((prev) => {
      const next = [...prev];
      next[idx] = { ...next[idx], status, error: err };
      return next;
    });

  // Ref so the bootstrap's async block can check the current
  // "installing" state without re-rendering.
  const useInstallingFlagRef = useRef(false);

  // Handler: the user pressed "Install now" on the splash.
  // It calls the backend; the backend downloads the setup, launches it silently
  // and does exit(0). The splash keeps showing the progress
  // bar until the app dies.
  const handleInstallUpdate = async (autoRestart = true) => {
    if (!appUpdate?.assetUrl) return;
    setUpdateInstalling(true);
    useInstallingFlagRef.current = true;
    setUpdateProgress({ downloadedBytes: 0, totalBytes: null });
    try {
      const unsub = await api.onUpdateProgress((p) => setUpdateProgress(p));
      try {
        await api.installUpdate(appUpdate.assetUrl, autoRestart);
      } finally {
        unsub();
      }
    } catch (e) {
      console.warn("installUpdate failed:", e);
      setUpdateInstalling(false);
      useInstallingFlagRef.current = false;
      setUpdateProgress(null);
      // We resolve the promise so the bootstrap continues without
      // the update — the user will see the current app.
      updateDecision?.resolve();
      setUpdateDecision(null);
    }
  };

  // Handler: the user pressed "Skip". We continue with the bootstrap
  // without installing; the global banner (`UpdateBanner`) will keep
  // offering the update inside the app.
  const handleSkipUpdate = () => {
    // (fix) Persist the skipped version so the splash's BLOCKING modal
    // does NOT reappear on every launch. Before it was only dismissed per
    // session → it kept coming back (the in-app banner `UpdateBanner`
    // keeps offering the update inside the app).
    try {
      if (appUpdate?.latestVersion) {
        localStorage.setItem("sf_splash_update_skipped", appUpdate.latestVersion);
      }
    } catch {
      /* ignore */
    }
    updateDecision?.resolve();
    setUpdateDecision(null);
  };

  // (v2.2.0 → v5.3.3) SimBrief auto-refresh while MSFS runs. The
  // watcher reports `simRunning` when it detects the process or the SimConnect
  // handshake. While it is true + there is a pilotId, we poll every 30s.
  //
  // (v5.3.3) REMOVED the stop conditions `planSyncedWithAirport` and
  // `atDepartureGate`: they stopped polling BEFORE the user generated
  // their OFP (when positioning at the gate), and with several OFPs from the same origin
  // cached `planSyncedWithAirport` gave false positives. Result: the
  // freshly generated OFP was NOT captured and had to be refreshed by hand (reported
  // bug). Now we poll constantly while the sim runs,
  // so the new OFP comes in within ≤30s — whether the aircraft is at the gate or already flying.
  useEffect(() => {
    if (!ready) return;
    if (!simRunning) return;
    if (!simBriefPilotId) return;
    let cancelled = false;
    const tick = () => {
      if (cancelled) return;
      void refreshSimBrief().catch((e) =>
        console.warn("auto-refresh simbrief:", e),
      );
    };
    // Trigger inicial.
    tick();
    const interval = setInterval(tick, 30_000);
    return () => {
      cancelled = true;
      clearInterval(interval);
    };
  }, [ready, simRunning, simBriefPilotId, refreshSimBrief]);

  useEffect(() => {
    let cancelled = false;
    const run = async () => {
      const wrap = async (idx: number, fn: () => Promise<unknown>) => {
        try {
          await fn();
          if (!cancelled) markTask(idx, "done");
        } catch (e) {
          if (!cancelled) markTask(idx, "error", String(e));
        }
      };

      // (v2.1.1) We resize the WINDOW to the splash's size at
      // startup — if the user hit F5 with the app maximized, the
      // splash was floating in a huge window. Now the
      // window shrinks to the card's size during the bootstrap
      // and expands back after `ready=true`.
      if (isTauri) {
        try {
          const win = getCurrentWindow();
          // Remove maximized if it is, before changing size,
          // because setSize on a maximized window does nothing.
          if (await win.isMaximized().catch(() => false)) {
            await win.unmaximize();
          }
          await win.setResizable(false);
          await win.setSize(new LogicalSize(480, 640));
          await win.center();
        } catch (e) {
          console.warn("splash resize failed:", e);
        }
      }

      // PHASE 0 — version + app update check. This goes
      // first because if there is an update and the user accepts, installing
      // kills the process and there is no point loading anything else.
      if (isTauri) {
        try {
          const { getVersion } = await import("@tauri-apps/api/app");
          const v = await getVersion();
          if (!cancelled) setAppVersion(v);
        } catch (e) {
          console.warn("getVersion failed:", e);
        }
      }
      await wrap(0, async () => {
        // Automatic checks can be turned off in Settings. The settings store
        // loads later, so the value is read here directly.
        const prefs = await api.getAppSettings().catch(() => null);
        if (prefs && !prefs.checkUpdatesOnStart) return;
        const u = await api.checkForUpdate().catch(() => null);
        if (cancelled) return;
        if (!u) return; // we are up to date
        // (fix) If the user already SKIPPED this version on the splash, do not block
        // again on every launch — the in-app banner is still available.
        try {
          if (localStorage.getItem("sf_splash_update_skipped") === u.latestVersion) {
            return;
          }
        } catch {
          /* ignore */
        }
        // Show the banner and block until the user decides.
        setAppUpdate(u);
        await new Promise<void>((resolve) => {
          setUpdateDecision({ resolve });
        });
        // If the user chose "Install", the effect that listens to
        // `updateInstalling` already fired `api.installUpdate` and the app
        // will close by itself. Here we simply wait a good while
        // so the UI is NOT seen before the exit.
        if (useInstallingFlagRef.current) {
          await new Promise<void>((r) => setTimeout(r, 60_000));
        }
      });

      // Licence: nothing else loads until it is confirmed (the backend
      // refuses other commands until then).
      if (!unlockedRef.current) {
        setBootWaitingUnlock(true);
        await new Promise<void>((resolve) => {
          unlockWaiterRef.current = resolve;
        });
        if (cancelled) return;
      }

      // PHASE 1 — sources + DB bootstraps in parallel.
      const sourcesPromise = (async () => {
        const s = await api.listSources();
        if (cancelled) return;
        setSources(s);
        const sourceId =
          s.length && !s.find((x) => x.id === activeSourceId)
            ? s[0].id
            : activeSourceId;
        if (s.length && sourceId !== activeSourceId) {
          setActiveSource(sourceId);
        }
        return s;
      })();
      const sourcesTask = wrap(1, () => sourcesPromise);

      // (v5.2.3) Settings FIRST + MSFS version gate. The Community
      // scan and the catalog filter depend on the chosen version,
      // so on the FIRST launch it has to be asked for HERE (on the splash)
      // before scanning — not after opening the app, which was the reported
      // bug. The rest of phase1's bootstraps do NOT depend on the
      // version, so they keep running in parallel while we wait.
      const settingsTask = wrap(2, () => bootstrapSettings());
      const otherPhase1 = Promise.all([
        sourcesTask,
        wrap(3, () => bootstrapSimBrief()),
        wrap(4, () => bootstrapFlightLog()),
        wrap(5, () => bootstrapDownloads()),
        // (v1.1.4) We hydrate the list of local GSX profiles without
        // blocking the splash — it runs in parallel with the rest. With no
        // task mark of its own, it fails silently if there is no folder.
        // (v6.2.44) Once the installed ones are known, we check for updates in the
        // background (hits flightsim.to by ICAO) without blocking anything.
        useGsxLocalStore
          .getState()
          .refresh()
          .then(() => useGsxLocalStore.getState().refreshUpdates()),
        // (v6.2.60) Updates for addons downloaded from flightsim.to (baseline by
        // file_id, reliable). In the background, without blocking the splash.
        useFlightsimUpdateStore.getState().refreshUpdates(),
      ]);

      // (v6.2.64) GSX profile offer when installing a new scenery with an
      // ICAO. It subscribes to the diff of the Community listing (idempotent).
      useGsxOfferStore.getState().start();

      // (v5.3.4) MSFS version gate based on what is INSTALLED:
      //   · Both 2020 AND 2024 installed → ask on the splash EVERY launch
      //     (the user chooses which version to work with this session).
      //   · Only one installed → auto-select it, without asking.
      //   · None detected + no previous preference → ask (1st run).
      // The backend sets its atomic when persisting (`set_app_setting` →
      // `sim::set_from_str`), so the scan that follows uses the correct version.
      await settingsTask;
      if (isTauri && !cancelled) {
        const sims = await api
          .getInstalledSims()
          .catch(() => ({ has2020: false, has2024: false }));
        const ver = useSettingsStore.getState().settings.simVersion;
        if (sims.has2020 && sims.has2024) {
          // (v6 fix) If the user has just changed the version from Settings and
          // the app reloaded ("restart now"), do NOT ask again — the
          // choice is already persisted. The flag is single-use.
          let skipOnce = false;
          try {
            skipOnce =
              localStorage.getItem("simfleet:skip-version-prompt-once") !==
              null;
            if (skipOnce)
              localStorage.removeItem("simfleet:skip-version-prompt-once");
          } catch {
            /* ignore */
          }
          if (!skipOnce) {
            await new Promise<void>((resolve) => {
              setSimVersionChoice({ resolve });
            });
          }
        } else if (sims.has2020 && !sims.has2024) {
          if (ver !== "msfs2020") {
            await useSettingsStore.getState().setSimVersion("msfs2020");
          }
        } else if (sims.has2024 && !sims.has2020) {
          if (ver !== "msfs2024") {
            await useSettingsStore.getState().setSimVersion("msfs2024");
          }
        } else if (!ver) {
          await new Promise<void>((resolve) => {
            setSimVersionChoice({ resolve });
          });
        }
      }
      if (cancelled) return;

      // PHASE 2 — FS scan. Independent of the network. We limit it
      // to 8 seconds max so as not to block the splash if the Community
      // folder is very large; the full scan continues in the
      // background if truncated.
      const phase2 = wrap(6, () =>
        Promise.race([
          scanFromFS(),
          new Promise<void>((resolve) =>
            setTimeout(() => {
              console.warn("scan FS hit 8s timeout, continuing in background");
              resolve();
            }, 8000),
          ),
        ]),
      );

      await Promise.allSettled([otherPhase1, phase2]);

      // PHASE 3 — updates refresh against catalogs + catalog
      // pre-load. Before they ran in the background after dismiss;
      // now they are part of the splash so that when the user
      // sees the UI everything is ready (notifications populated +
      // Search tab with visible results). Capped at 12s so as not to
      // block forever if a source is down.
      await wrap(7, () =>
        Promise.race([
          refreshUpdatesActive(),
          new Promise<void>((resolve) =>
            setTimeout(() => {
              console.warn("refresh updates hit 12s timeout");
              resolve();
            }, 12000),
          ),
        ]),
      );

      await wrap(8, async () => {
        const srcs = await sourcesPromise;
        if (!srcs || cancelled) return;
        await Promise.race([
          Promise.all(srcs.map((src) => preloadCatalog(src.id))),
          new Promise<void>((resolve) =>
            setTimeout(() => {
              console.warn("preload catalogs hit 10s timeout");
              resolve();
            }, 10000),
          ),
        ]);
      });

      if (!cancelled) {
        await new Promise((r) => setTimeout(r, 350));
        if (cancelled) return;
        // (19/10) Startup lock: we wait for the user to verify
        // BEFORE enlarging the window and showing the app.
        if (!unlockedRef.current) {
          setBootWaitingUnlock(true);
          await new Promise<void>((resolve) => {
            unlockWaiterRef.current = resolve;
          });
          if (cancelled) return;
        }
        if (isTauri) {
          try {
            const win = getCurrentWindow();
            // "Normal app" mode: we do NOT use the native title bar — we paint
            // a custom titlebar (`<TitleBar />`) with the same dark
            // theme as the app. We keep `decorations: false` and
            // only enlarge + center the window.
            //
            // We do NOT call `maximize()` at startup — the user
            // reported that the window started maximized and could not
            // be moved to another monitor (Windows blocks drag on
            // maximize). We leave it a comfortable size + centered and
            // the user decides whether to maximize via the titlebar
            // button.
            await win.setResizable(true);
            await win.setMinSize(new LogicalSize(960, 640));
            await win.setSize(new LogicalSize(1280, 820));
            await win.center();
            try {
              await win.setFocus();
            } catch {
              /* ignore */
            }
          } catch (e) {
            console.warn("window resize failed:", e);
          }
        }
        setReady(true);
        // We launch the welcome tour if it has not been completed
        // or skipped this session. A small delay so the app
        // finishes painting before the tour measures the rects.
        setTimeout(() => {
          if (cancelled) return;
          const skipped =
            typeof window !== "undefined" &&
            window.sessionStorage.getItem(
              "msfs-addons:onboarding-skip-session",
            );
          const done = useSettingsStore.getState().settings.onboardingCompleted;
          const firstRun = !skipped && !done;

          // "What's new" (`WhatsNewModal`) shows itself after an update
          // that brings new notes, never on a fresh install.

          // The welcome tour is for new users. When the blocking "What's new"
          // dialog is due (an update before the tour was finished), the tour
          // waits for it to close: its backdrop would cover the dialog's button.
          if (firstRun) {
            if (isWhatsNewPending()) {
              window.addEventListener(
                WHATS_NEW_CLOSED_EVENT,
                () => setTourOpen(true),
                { once: true },
              );
            } else {
              setTourOpen(true);
            }
          }
        }, 600);
      }
    };

    run().catch((e) => {
      console.error("bootstrap failed:", e);
      setError(String(e));
      setReady(true);
    });

    // Silent auto-rescan when the window gets focus — most
    // users install/uninstall addons outside the
    // app (drag-drop to Community, third-party tools) and
    // then come back; we want them to see their real state instantly.
    const onFocus = () => {
      // Only if the splash has already passed. Without this, a focus during the
      // bootstrap would trigger a duplicate scan.
      if (!cancelled) {
        useCommunityStore
          .getState()
          .scanFromFS()
          .catch((e) => console.warn("focus rescan failed:", e));
      }
    };
    window.addEventListener("focus", onFocus);

    // Listener for the "Watch the tour again" button from settings.
    const onShowTour = () => setTourOpen(true);
    window.addEventListener(
      "msfs-addons:show-tour" as never,
      onShowTour as never,
    );

    // (v1.1.4) Listener for the "Import..." button in Settings —
    // opens the inventory import modal with the path of the
    // selected file.
    const onImportInventory = (e: Event) => {
      const detail = (e as CustomEvent).detail as { path?: string };
      if (detail?.path) setImportInventoryPath(detail.path);
    };
    window.addEventListener(
      "msfs-addons:import-inventory" as never,
      onImportInventory as never,
    );

    return () => {
      cancelled = true;
      window.removeEventListener("focus", onFocus);
      window.removeEventListener(
        "msfs-addons:show-tour" as never,
        onShowTour as never,
      );
      window.removeEventListener(
        "msfs-addons:import-inventory" as never,
        onImportInventory as never,
      );
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const runSearch = async () => {
    if (status === "loading") return;
    if (!query.trim()) {
      loadBrowsePage(1).catch((e) => setError(String(e)));
      return;
    }
    setStatus("loading");
    setError(null);
    try {
      const r = await api.search(query.trim(), activeSourceId, kindFor(activeSourceId, browseKind));
      setResults(r);
      setStatus("success");
    } catch (e) {
      setError(String(e));
      setStatus("error");
    }
  };

  // (19/10) Without unlocking the app is not shown, not even if the
  // bootstrap failed (its catch does setReady(true)).
  if (!ready || !unlocked) {
    return (
      <>
        <SplashScreen
          tasks={splashTasks}
          appVersion={appVersion}
          appUpdate={appUpdate}
          installing={updateInstalling}
          updateProgress={updateProgress}
          onInstallUpdate={handleInstallUpdate}
          onSkipUpdate={handleSkipUpdate}
          lock={{
            required: !unlocked,
            status: license,
            busy: lockBusy,
            error: lockError,
            waiting: bootWaitingUnlock,
            onSignIn: () => void licenseAction(api.licenseSignIn),
            onRetry: () => void licenseAction(api.licenseRefresh),
            onSignOut: () => void licenseAction(api.licenseSignOut),
            onRequest: () => api.licenseRequest(),
          }}
        />
        {/* (v5.2.3) MSFS version choice on the splash, BEFORE the
            Community scan. On choosing, it sets the backend's atomic and
            resolves the gate so the bootstrap continues. */}
        {simVersionChoice && (
          <SimVersionModal
            onChosen={() => {
              simVersionChoice.resolve();
              setSimVersionChoice(null);
            }}
          />
        )}
      </>
    );
  }

  return (
    /* (v4.29.0) Viewport-height shell + overflow hidden. The body no
       longer scrolls — each view has its own scroll.
       (Redesign F1) Side menu on the left and, to its right, a
       column with the single top bar + banners + content. */
    <div className="app-shell flex h-screen overflow-hidden bg-sf-bg text-sf-text">
      <Sidebar safeMode={safeMode} />

      <div className="flex min-w-0 flex-1 flex-col">
        <TitleBar
          leading={
            <button
              onClick={() => window.dispatchEvent(new Event("simfleet:palette"))}
              title={t("palette.tooltip")}
              aria-label={t("palette.tooltip")}
              className="flex h-8 w-8 min-w-0 shrink-0 items-center justify-center gap-2 rounded-lg border border-sf-border bg-sf-surface text-sf-muted transition-colors hover:border-brand-500/40 hover:text-sf-text lg:w-72 lg:shrink lg:justify-start lg:px-3 xl:w-96"
            >
              <Search className="h-4 w-4 shrink-0" />
              <span className="hidden truncate text-[13px] lg:inline">
                {t("topbar.search_placeholder")}
              </span>
              <kbd className="ml-auto hidden shrink-0 rounded border border-sf-border bg-sf-bg px-1.5 py-0.5 text-[10px] font-medium text-sf-muted lg:inline">
                Ctrl K
              </kbd>
            </button>
          }
          actions={
            <>
              {/* Status badges: if width is short, they get clipped before
                  the shortcuts or the window controls. */}
              <div className="flex min-w-0 shrink items-center gap-2 overflow-hidden">
                <FlyingNowBadge />
                <GsxRemoteBadge />
                <LiveUpdateBadge />
              </div>
              <span className="shrink-0">
                <FriendsButton />
              </span>
              <span data-tour-id="header-notifications" className="shrink-0">
                <NotificationsBell />
              </span>
              <span className="shrink-0">
                <DownloadsButton />
              </span>
              <span className="shrink-0">
                <PilotBadge />
              </span>
            </>
          }
        />
        {/* (v2.2.0) Update banner always visible when there is a new
            version and the user has not dismissed it. Below the top
            bar. */}
        <UpdateBanner />
        {safeMode && (
          <div className="flex items-center justify-center gap-2 border-b border-rose-500/30 bg-rose-500/15 px-4 py-1.5 text-xs font-semibold text-rose-200">
            🧪{" "}
            {t(watcherActive ? "safeMode.bannerActive" : "safeMode.bannerIdle", {
              dir: testDataDir ?? "…",
            })}
          </div>
        )}
        {!isTauri && (
          <div className="flex items-center justify-center gap-2 border-b border-amber-500/20 bg-amber-500/10 px-4 py-1.5 text-xs text-amber-200">
            <FlaskConical className="h-3.5 w-3.5" />
            {/* (v3.4.0) i18n text with a `{cmd}` placeholder that we split
                at render to inject the <code> with Tailwind styling. More
                readable than concatenation + dangerouslySetInnerHTML. */}
            <span>
              {t("demo.title", { cmd: "__CMD__" })
                .split("__CMD__")
                .flatMap((chunk, i, arr) =>
                  i < arr.length - 1
                    ? [
                        <span key={`t${i}`}>{chunk}</span>,
                        <code
                          key={`c${i}`}
                          className="rounded bg-amber-500/20 px-1 font-mono"
                        >
                          npm run tauri dev
                        </code>,
                      ]
                    : [<span key={`t${i}`}>{chunk}</span>],
                )}
            </span>
          </div>
        )}

        <main
          className={`min-h-0 flex-1 w-full overflow-hidden px-6 pb-5 pt-5 ${
            view === "search" ? "mx-auto max-w-[2200px]" : ""
          }`}
        >
          {/* (v4.29.0) Dashboard and Search can have tall content;
              we wrap them in an INNER scrollable wrapper. Map, Addons and
              FlightBook already have their own h-full layouts. */}
          {view === "dashboard" && (
            <div className="h-full overflow-y-auto">
              <DashboardView />
            </div>
          )}

          {view === "search" && (
            <div
              className={
                fstoMode ? "flex h-full min-h-0 flex-col" : "h-full overflow-y-auto"
              }
            >
              <div
                className={
                  fstoMode ? "flex min-h-0 flex-1 flex-col gap-4" : "space-y-4 pb-2"
                }
              >
                {/* (Redesign F3) Explore header: the catalog selector
                    and flightsim.to live here, next to the search box
                    (before they were in the top bar only in this view). */}
                <header className="flex flex-wrap items-end justify-between gap-3">
                  <div className="min-w-0">
                    <h1 className="text-xl font-semibold tracking-tight text-sf-text">
                      {t("explore.title")}
                    </h1>
                    <p className="mt-0.5 text-sm text-sf-muted">
                      {t("explore.subtitle")}
                    </p>
                  </div>
                  <div className="flex flex-wrap items-center gap-2">
                    {/* (v8.3) flightsim.to without its own bar: reload only. */}
                    {fstoMode && <FlightsimReloadButton />}
                    {/* (19/10) flightsim.to enters the switch as the 3rd option
                        (before it was a separate button that opened another window). */}
                    <SourceToggle
                      sources={[
                        ...visibleSources,
                        { id: "flightsim", name: "flightsim.to", homeUrl: "https://flightsim.to" },
                      ]}
                      activeId={fstoMode ? "flightsim" : activeSourceId}
                      onChange={(id) => {
                        if (id === "flightsim") {
                          setFstoMode(true);
                        } else {
                          setFstoMode(false);
                          setActiveSource(id);
                        }
                      }}
                    />
                  </div>
                </header>
                {fstoMode ? (
                  <FlightsimEmbed />
                ) : (
                <>
                <SearchBar
                  value={query}
                  onChange={setQuery}
                  onSubmit={runSearch}
                  loading={status === "loading"}
                  placeholder={
                    activeSourceId === "simplaza"
                      ? t("search.placeholder.simplaza")
                      : activeSourceId === "aerohub"
                        ? t("search.placeholder.aerohub")
                        : t("search.placeholder.scenery")
                  }
                />
                {/* (26/10) AeroHub type filters. */}
                {activeSourceId === "aerohub" && <AerohubKindChips />}
                {activeSourceId === "sceneryaddons" && (
                  <div className="flex justify-center empty:hidden">
                    <GsxSearchSummary query={query} />
                  </div>
                )}
                <ResultsList
                  results={results}
                  status={status}
                  error={error}
                  query={query}
                  browseMode={browseMode}
                />
                {browseMode === "browse" && results.length > 0 && (
                  <div className="flex items-center justify-center gap-2 pt-2">
                    <button
                      onClick={() => loadBrowsePage(Math.max(1, browsePage - 1))}
                      disabled={status === "loading" || browsePage <= 1}
                      className="rounded-lg border border-sf-border bg-sf-surface px-3 py-1.5 text-xs font-medium text-sf-text hover:border-brand-500/40 disabled:opacity-40"
                    >
                      {t("common.previous")}
                    </button>
                    <span className="px-2 text-xs tabular-nums text-sf-muted">
                      {t("common.page")} {browsePage}
                    </span>
                    <button
                      onClick={() => loadBrowsePage(browsePage + 1)}
                      disabled={status === "loading" || !browseHasMore}
                      className="rounded-lg border border-sf-border bg-sf-surface px-3 py-1.5 text-xs font-medium text-sf-text hover:border-brand-500/40 disabled:opacity-40"
                    >
                      {t("common.next")}
                    </button>
                  </div>
                )}
                </>
                )}
              </div>
            </div>
          )}
          {view === "map" && <MapView />}
          {view === "addons" && <AddonsView />}
          {view === "flightbook" && <FlightBookView />}
          {view === "inflight" && <InFlightView />}
          {view === "hangar" && <HangarView />}
          {view === "economy" && <EconomyView />}
          {view === "settings" && <SettingsView />}
        </main>
      </div>

      <DownloadsPanel open={isPanelOpen} onClose={() => setPanelOpen(false)} />

      {/* (v6.2.27 / R4) Global command palette — Ctrl/Cmd+K. */}
      <CommandPalette onOpenSettings={openSettings} />
      {/* (v6.2.34) "Ready to fly?" pre-flight — auto-alert for the day's OFP. */}
      <PreflightHost />
      {/* (02/11) Stage 6: launch sequence (editor and progress). */}
      <LaunchEditorHost />
      <LaunchProgressCard />
      <DispatchHost />
      <ConfirmHost />
      {/* (04/12) The pilot's name (first start, or edited later). The tour waits for it. */}
      <PilotNameModal />
      {tourOpen && !pilotNameOpen && (
        <OnboardingTour
          onClose={() => setTourOpen(false)}
          onSettingsOpenChange={(o) => {
            const s = useAppStore.getState();
            if (o) s.setView("settings");
            else if (s.view === "settings") s.setView("dashboard");
          }}
        />
      )}
      {importInventoryPath && (
        <ImportInventoryModal
          path={importInventoryPath}
          onClose={() => setImportInventoryPath(null)}
        />
      )}
      <DragDropOverlay />
      <UpdateWizard />
      <PendingUpdatesModal />
      <Toaster />
      <LiveVsManager />
      <GsxUpdateGate />
      <GsxOfferModal />
      <GpuTuningOfferModal />
      <WhatsNewModal />
      <DownloadRecoveryModal />
      <IncompleteFlightModal />
      {/* (#23) Report a problem (sidebar, command palette). */}
      <ReportProblemModal />
      {/* (16/11) PMDG EULA before using its SDK (Tech Log failures). */}
      <PmdgEulaModal />
      <ReplayBanner />
      {/* (v5.1.0) MSFS version choice on first launch. */}
      {settingsLoaded && simVersion === "" && <SimVersionModal />}
      {/* (v6 — #4) Anti-skip "What's New". On closing, in the main
          instance we persist the seen version (once per
          update); in SAFE MODE we do not, so that it always reappears. */}
      {/* (v6.2.55) What's New REMOVED entirely (user's request). */}
      {/* (v6 — #1) 2020/2024 cross-link offer after a dual-compat install. */}
      {crossLinkOffer && (
        <CrossLinkModal
          offer={crossLinkOffer}
          onClose={() => setCrossLinkOffer(null)}
        />
      )}
    </div>
  );
}

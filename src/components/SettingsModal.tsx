import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { motion, AnimatePresence } from "framer-motion";
import {
  Activity,
  Users,
  AlertCircle,
  Archive,
  Bell,
  CheckCircle2,
  Boxes,
  Gauge,
  Cpu,
  ChevronDown,
  Cloud,
  CloudOff,
  Compass,
  Database,
  Download,
  FileJson,
  FilePlus,
  FileSpreadsheet,
  FileText,
  FolderOpen,
  ExternalLink,
  MessageCircle,
  HardDrive,
  Info,
  Link2,
  Loader2,
  MinusSquare,
  Plane,
  Power,
  Radar,
  RotateCcw,
  Search,
  Settings as SettingsIcon,
  Trash2,
  Unlink,
  Upload,
  X,
  Wrench,
  Joystick,
  LifeBuoy,
  Plug,
  Save,
} from "lucide-react";
import type { CloudConfig, ExportFormat } from "../lib/types";
import { isTestEnv } from "../lib/testEnv";
import { useSettingsStore } from "../stores/useSettingsStore";
import { useAppStore } from "../stores/useAppStore";
import { usePilotStore } from "../stores/usePilotStore";
import { CrewSettings } from "./CrewSettings";
import { useSimBriefStore } from "../stores/useSimBriefStore";
import { useGsxLocalStore } from "../stores/useGsxLocalStore";
import { useCommunityStore } from "../stores/useCommunityStore";
import { useFlightLogStore } from "../stores/useFlightLogStore";
import { api } from "../lib/tauri";
import { signOutWithConfirm } from "../lib/signOut";
import { askConfirm } from "../lib/confirmDialog";
import { sceneriesFor } from "../lib/dispatch";
import { gsxStatusFor } from "../lib/gsxStatus";
import { t, intlLocale } from "../lib/i18n";
import { RecordingSettings } from "./RecordingSettings";
import { AutosaveSettings } from "./AutosaveSettings";
import { MxWearRateSetting } from "./MxWearRateSetting";
import { MxFailuresSetting } from "./MxFailuresSetting";
import { OpenSkySetting } from "./OpenSkySetting";
import { DiagnosticsSettings } from "./DiagnosticsSettings";
import { ContentXmlPanel } from "./ContentXmlPanel";
import { OptimizerPanel } from "./OptimizerPanel";
import { AdrenalinFixPanel } from "./AdrenalinFixPanel";
import { useEscapeLayer } from "../lib/escapeLayers";

/** How the Settings banner shows a message. */
type FeedbackTone = "success" | "error" | "info";

/**
 * Settings modal.
 *
 * Layout: a single column with sections (General, Flights, Map,
 * Folders, Storage, About). Toggles apply instantly,
 * with no "Save" button. Errors are rendered at the top of the modal.
 *
 * It lives globally in `App.tsx` to float over any view.
 */
/** (v6.2.22) Metadata of each section. With an active search ALL are rendered
 *  and the per-row (DOM) filter shows only the options that match;
 *  no need to maintain keyword lists per section. */
const SECTION_META: Array<{ key: string; labelKey: string }> = [
  { key: "general", labelKey: "settings.section.general" },
  { key: "flights", labelKey: "settings.section.flights" },
  { key: "autosave", labelKey: "settings.section.autosave" },
  { key: "maintenance", labelKey: "settings.section.maintenance" },
  { key: "real_flights", labelKey: "settings.section.real_flights" },
  { key: "crew", labelKey: "settings.section.crew" },
  { key: "map_display", labelKey: "settings.section.map_display" },
  { key: "discord", labelKey: "settings.section.discord" },
  { key: "folders", labelKey: "settings.section.folders" },
  { key: "gsx", labelKey: "settings.section.gsx" },
  { key: "optimizer", labelKey: "settings.section.optimizer" },
  { key: "adrenalin", labelKey: "settings.section.adrenalin" },
  { key: "sim_content", labelKey: "settings.section.sim_content" },
  { key: "cloud", labelKey: "settings.section.cloud" },
  { key: "msfs_logbook", labelKey: "settings.section.msfs_logbook" },
  { key: "backup", labelKey: "settings.section.backup" },
  { key: "import", labelKey: "settings.section.import" },
  { key: "export", labelKey: "settings.section.export" },
  { key: "storage", labelKey: "settings.section.storage" },
  { key: "tour", labelKey: "settings.section.tour" },
  { key: "about", labelKey: "settings.section.about" },
  { key: "diagnostics", labelKey: "settings.section.diagnostics" },
];

/** (04/12) Settings by what belongs together: nine short groups instead of
 *  four long ones. Each group shows its sections stacked; its header has a
 *  chip per section to jump to it. The search box filters option by option
 *  across every group. */
const SETTINGS_GROUPS: Array<{
  id: string;
  labelKey: string;
  icon: React.ReactNode;
  sections: string[];
}> = [
  { id: "general", labelKey: "settings.group.general", icon: <Power className="h-4 w-4" />, sections: ["general"] },
  {
    id: "flight",
    labelKey: "settings.group.flight",
    icon: <Plane className="h-4 w-4" />,
    // (v7.4.2) "skybound" hidden while the source is down.
    sections: ["flights", "autosave", "map_display", "real_flights", "crew"],
  },
  { id: "maintenance", labelKey: "settings.group.maintenance", icon: <Wrench className="h-4 w-4" />, sections: ["maintenance"] },
  { id: "simulator", labelKey: "settings.group.simulator", icon: <Joystick className="h-4 w-4" />, sections: ["gsx", "sim_content"] },
  { id: "performance", labelKey: "settings.group.performance", icon: <Gauge className="h-4 w-4" />, sections: ["optimizer", "adrenalin"] },
  { id: "integrations", labelKey: "settings.group.integrations", icon: <Plug className="h-4 w-4" />, sections: ["discord", "cloud"] },
  { id: "data", labelKey: "settings.group.data", icon: <Database className="h-4 w-4" />, sections: ["msfs_logbook", "import", "export", "backup"] },
  { id: "storage", labelKey: "settings.group.storage", icon: <HardDrive className="h-4 w-4" />, sections: ["folders", "storage"] },
  { id: "help", labelKey: "settings.group.help", icon: <LifeBuoy className="h-4 w-4" />, sections: ["about", "diagnostics", "tour"] },
];

function sectionTitle(key: string): string {
  const meta = SECTION_META.find((s) => s.key === key);
  return meta ? t(meta.labelKey) : key;
}

/** (Settings 19/10) Group requested by the tour while Settings is not yet
 *  mounted (it happens when switching views in the same tick). */
let pendingSettingsGroup: string | null = null;
function takePendingSettingsGroup(): string | null {
  const g = pendingSettingsGroup;
  pendingSettingsGroup = null;
  return g;
}
/** (04/12) Scrolls Settings' own panel to a section. `scrollIntoView` also
 *  scrolled the whole window, leaving an empty strip under the app. */
export function scrollToSettingsSection(key: string) {
  const el = document.getElementById(`settings-sec-${key}`);
  if (!el) return;
  let box = el.parentElement;
  while (box && !/(auto|scroll)/.test(getComputedStyle(box).overflowY)) box = box.parentElement;
  if (!box) return;
  const top = el.getBoundingClientRect().top - box.getBoundingClientRect().top + box.scrollTop - 16;
  box.scrollTo({ top, behavior: "smooth" });
}

/** Asks Settings to show a group (mounted or not). */
export function requestSettingsGroup(id: string) {
  pendingSettingsGroup = id;
  window.dispatchEvent(new CustomEvent("simfleet:settings-group", { detail: id }));
}

/** (Settings 19/10) Settings as its own screen inside the app. */
export function SettingsView() {
  const setView = useAppStore((s) => s.setView);
  return <SettingsModal open asPage onClose={() => setView("dashboard")} />;
}

export function SettingsModal({
  open,
  onClose,
  asPage = false,
}: {
  open: boolean;
  onClose: () => void;
  /** (Settings 19/10) true = screen inside the app (no overlay). */
  asPage?: boolean;
}) {
  const settings = useSettingsStore((s) => s.settings);
  const lastError = useSettingsStore((s) => s.lastError);
  const setBoolean = useSettingsStore((s) => s.setBoolean);
  const setDiscordAppId = useSettingsStore((s) => s.setDiscordAppId);
  const setAutostart = useSettingsStore((s) => s.setAutostart);
  const setMinimizeToTray = useSettingsStore((s) => s.setMinimizeToTray);
  const setUnitPref = useSettingsStore((s) => s.setUnitPref);
  const applyUnitPreset = useSettingsStore((s) => s.applyUnitPreset);
  // (v4.14.1 #1 → v4.21.0) Collapse/expand the units options.
  // It starts COLLAPSED (user's request); they decide when to expand.
  const [unitsOpen, setUnitsOpen] = useState(false);
  const clearCaches = useSettingsStore((s) => s.clearCaches);
  const resetSettings = useSettingsStore((s) => s.resetSettings);

  const pilotId = useSimBriefStore((s) => s.pilotId);
  const setPilotId = useSimBriefStore((s) => s.setPilotId);
  const refreshSimBrief = useSimBriefStore((s) => s.refresh);

  const [pilotDraft, setPilotDraft] = useState("");
  // (v7) Draft of the Discord Application ID (saved with the button).
  const [discordDraft, setDiscordDraft] = useState("");
  const [savingPilot, setSavingPilot] = useState(false);
  const [clearing, setClearing] = useState(false);
  const [resetting, setResetting] = useState(false);
  const [backing, setBacking] = useState(false);
  const [exporting, setExporting] = useState<ExportFormat | null>(null);
  // The banner under the section menu: a result (green), an error (red) or
  // a neutral note such as "opening the browser…".
  const [feedback, setFeedbackState] = useState<{ text: string; tone: FeedbackTone } | null>(null);
  const setFeedback = useCallback(
    (text: string | null, tone: FeedbackTone = "success") =>
      setFeedbackState(text === null ? null : { text, tone }),
    [],
  );
  // Real installed version: Tauri reads it from tauri.conf.json at
  // runtime, so it is never hardcoded in the JS bundle.
  const [appVersion, setAppVersion] = useState<string | null>(null);
  // (v3.1.0) Restart notice modal after a language change.
  const [showRestartHint, setShowRestartHint] = useState(false);
  const [simReload, setSimReload] = useState(false);
  // (v6.1) Active section of the side menu (one at a time, navigable).
  // (v6.2.19) Active group + section search. With an active search, the
  // sections whose name matches, from ANY group, are shown.
  // (Settings 19/10) If the tour requested a group before the screen was mounted,
  // we start in it right away.
  // Read without clearing: React may run this twice (development); the
  // request is cleared once mounted.
  const [group, setGroup] = useState<string>(() => pendingSettingsGroup ?? "general");
  useEffect(() => {
    takePendingSettingsGroup();
  }, []);
  const [navQuery, setNavQuery] = useState("");
  // (Redesign F6) The tour requests the group containing the section it is going to
  // point at (Folders → storage, Drive → data).
  useEffect(() => {
    const onGroup = (e: Event) => {
      const id = (e as CustomEvent<string>).detail;
      if (typeof id === "string") {
        setNavQuery("");
        setGroup(id);
      }
    };
    window.addEventListener("simfleet:settings-group", onGroup);
    return () => window.removeEventListener("simfleet:settings-group", onGroup);
  }, []);
  const contentRef = useRef<HTMLDivElement | null>(null);
  const activeGroup = SETTINGS_GROUPS.find((g) => g.id === group) ?? null;
  // A new group starts at its top.
  useEffect(() => {
    contentRef.current?.scrollTo({ top: 0 });
  }, [group]);
  const visibleSections = useMemo(() => {
    const q = navQuery.trim().toLowerCase();
    if (q) {
      // (v6.2.22) With an active search ALL the sections are RENDERED and the
      // per-row filter (effect below) decides which options are visible, so
      // any option of any group can be found, not just those of
      // sections whose title matches.
      return new Set(SECTION_META.map((s) => s.key));
    }
    return new Set(
      SETTINGS_GROUPS.find((g) => g.id === group)?.sections ?? [],
    );
  }, [group, navQuery]);

  // (v6.2.21) ROW-level search: when typing, the options
  // that do not match the text (title + each control's hint) and the sections
  // left empty are HIDDEN, so "msfs" shows ONLY «MSFS version», not all of
  // General. It works on the DOM (the rows are the direct children of the
  // body of each <Section>), without touching each control.
  useEffect(() => {
    const root = contentRef.current;
    if (!root) return;
    const q = navQuery.trim().toLowerCase();
    // The section wrappers are the direct children of the container (the
    // <Section> components render <div data-tour-id?><h3/><div.space-y-2>rows</div></div>).
    const wrappers = Array.from(root.children) as HTMLElement[];
    for (const w of wrappers) {
      const body = w.querySelector(":scope > .space-y-2");
      if (!body) continue; // error banner or something else — leave it alone
      // (v6.2.22) If the section's TITLE matches ("GSX", "Backup"…), the
      // whole section is shown with all its options.
      const title = (
        w.querySelector(":scope > h3")?.textContent ?? ""
      ).toLowerCase();
      const titleMatch = q !== "" && title.includes(q);
      const rows = Array.from(body.children) as HTMLElement[];
      let visible = 0;
      for (const row of rows) {
        const match =
          !q ||
          titleMatch ||
          (row.textContent ?? "").toLowerCase().includes(q);
        row.style.display = match ? "" : "none";
        if (match) visible += 1;
      }
      // Section with no visible rows → it is hidden entirely (title included).
      w.style.display = q && visible === 0 ? "none" : "";
    }
  }, [navQuery, visibleSections]);
  const setLanguage = useSettingsStore((s) => s.setLanguage);
  const setSimVersion = useSettingsStore((s) => s.setSimVersion);

  useEffect(() => {
    if (open) setPilotDraft(pilotId ?? "");
  }, [open, pilotId]);

  // (v7) On open, preload the already saved Discord Application ID.
  useEffect(() => {
    if (open) setDiscordDraft(settings.discordAppId ?? "");
  }, [open, settings.discordAppId]);

  useEffect(() => {
    if (!open) return;
    let cancelled = false;
    // Lazy-import: in demo mode (pure browser) `@tauri-apps/api/app`
    // does not exist; we fall back to the frontend's package.json string, which
    // is embedded by Vite.
    import("@tauri-apps/api/app")
      .then(({ getVersion }) => getVersion())
      .then((v) => {
        if (!cancelled) setAppVersion(v);
      })
      .catch(() => {
        // Fallback to the version bundled by Vite. It is not the binary's
        // version, but at least it doesn't show "—".
        import("../../package.json")
          .then((pkg) => {
            if (!cancelled) setAppVersion((pkg as { version: string }).version);
          })
          .catch(() => {
            if (!cancelled) setAppVersion(null);
          });
      });
    return () => {
      cancelled = true;
    };
  }, [open]);

  useEscapeLayer(() => onClose(), open && !asPage);

  const onSavePilot = async () => {
    const trimmed = pilotDraft.trim();
    if (!trimmed || trimmed === pilotId) return;
    setSavingPilot(true);
    try {
      await setPilotId(trimmed);
    } finally {
      setSavingPilot(false);
    }
  };

  const onClearCaches = async () => {
    setClearing(true);
    setFeedback(null);
    try {
      const n = await clearCaches();
      setFeedback(t("settings.feedback.caches_cleared", { count: String(n) }));
    } catch (e) {
      setFeedback(`${t("common.error")}: ${String(e)}`, "error");
    } finally {
      setClearing(false);
    }
  };

  const onReset = async () => {
    if (!(await askConfirm(t("settings.reset.confirm")))) return;
    setResetting(true);
    setFeedback(null);
    try {
      const n = await resetSettings();
      setFeedback(t("settings.feedback.reset_done", { count: String(n) }));
    } catch (e) {
      setFeedback(`${t("common.error")}: ${String(e)}`, "error");
    } finally {
      setResetting(false);
    }
  };

  const openPath = (path: string | null) => {
    if (!path) return;
    api
      .openLocalPath(path)
      .catch((e) => setFeedback(`${t("settings.feedback.open_failed")}: ${String(e)}`, "error"));
  };

  const onBackup = async () => {
    setBacking(true);
    setFeedback(null);
    try {
      const folder = await api.pickFolderPath();
      if (!folder) {
        setBacking(false);
        return;
      }
      const r = await api.backupCommunity(folder);
      setFeedback(
        t("settings.feedback.backup_done", {
          path: r.outputPath,
          count: String(r.packageCount),
          mb: (r.totalBytes / 1_000_000).toFixed(0),
          secs: (r.elapsedMs / 1000).toFixed(1),
        }),
      );
    } catch (e) {
      setFeedback(`${t("settings.feedback.backup_error")}: ${String(e)}`, "error");
    } finally {
      setBacking(false);
    }
  };

  const onExport = async (format: ExportFormat) => {
    setExporting(format);
    setFeedback(null);
    try {
      const ts = new Date().toISOString().replace(/[:.]/g, "-").slice(0, 19);
      const ext = format === "csv" ? "csv" : format === "txt" ? "txt" : "json";
      const filename = `msfs-addons-${ts}.${ext}`;
      const filterMap: Record<ExportFormat, { name: string; extensions: string[] }> = {
        csv: { name: "CSV (Excel)", extensions: ["csv"] },
        txt: { name: t("settings.export.filter.txt"), extensions: ["txt"] },
        json: { name: "JSON", extensions: ["json"] },
      };
      const dest = await api.pickSavePath(filename, [filterMap[format]]);
      if (!dest) {
        setExporting(null);
        return;
      }
      const r = await api.exportAddons(dest, format);
      setFeedback(
        t("settings.feedback.export_done", {
          count: String(r.rowCount),
          path: r.outputPath,
        }),
      );
    } catch (e) {
      setFeedback(`${t("settings.feedback.export_error")}: ${String(e)}`, "error");
    } finally {
      setExporting(null);
    }
  };

  // (Settings 19/10) The body (section menu + content) is the same in
  // the Settings screen (asPage) and in the legacy modal.
  const bodyEl = (
            <div className={asPage ? "flex min-h-0 flex-1" : "flex max-h-[78vh]"}>
              {/* (v6.2.19) REDESIGNED side menu: search box + 4 groups with the
   list of what each one contains, so everything is located at a
   glance. The group's sections are shown stacked. */}
              {/* (Redesign F5) Section menu with the same look as the sidebar. */}
              <nav className="w-60 shrink-0 space-y-1 overflow-y-auto border-r border-sf-border bg-sf-surface/60 p-3">
                <div className="relative">
                  <Search className="pointer-events-none absolute left-2 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-sf-muted" />
                  <input
                    type="text"
                    value={navQuery}
                    onChange={(e) => setNavQuery(e.target.value)}
                    placeholder={t("settings.search.placeholder")}
                    className="w-full rounded-md border border-sf-border bg-sf-surface py-1.5 pl-7 pr-6 text-xs text-sf-text placeholder:text-sf-muted/70 focus:border-brand-500/50 focus:outline-none"
                  />
                  {navQuery && (
                    <button aria-label={t("settings.search.clear")}
                      type="button"
                      onClick={() => setNavQuery("")}
                      className="absolute right-1.5 top-1/2 -translate-y-1/2 rounded p-0.5 text-sf-muted hover:text-sf-text"
                    >
                      <X className="h-3 w-3" />
                    </button>
                  )}
                </div>
                {navQuery.trim() ? (
                  <p className="px-1 pt-1 text-[11px] text-sf-muted">
                    {t("settings.search.filtering")}
                  </p>
                ) : (
                  SETTINGS_GROUPS.map((g) => {
                    const active = group === g.id;
                    return (
                      <button
                        key={g.id}
                        type="button"
                        onClick={() => setGroup(g.id)}
                        aria-current={active ? "page" : undefined}
                        className={`relative flex w-full items-center gap-2.5 rounded-lg px-2.5 py-2 text-left transition-colors ${
                          active ? "bg-brand-500/15" : "hover:bg-sf-raised/70"
                        }`}
                      >
                        {active && (
                          <span aria-hidden className="absolute -left-3 bottom-2 top-2 w-[3px] rounded-r-full bg-brand-500" />
                        )}
                        <span
                          className={`flex h-7 w-7 shrink-0 items-center justify-center rounded-md ${
                            active ? "bg-brand-500/20 text-brand-200" : "bg-sf-raised text-sf-muted"
                          }`}
                        >
                          {g.icon}
                        </span>
                        <span className="min-w-0">
                          <span className={`block text-[13px] font-medium ${active ? "text-brand-100" : "text-sf-text"}`}>
                            {t(g.labelKey)}
                          </span>
                          <span className="block truncate text-[11px] text-sf-muted">{t(`${g.labelKey}.desc`)}</span>
                        </span>
                      </button>
                    );
                  })
                )}
              </nav>
              <SettingsNavContext.Provider value={visibleSections}>
                <div
                  ref={contentRef}
                  className="min-h-0 flex-1 space-y-5 overflow-y-auto p-5 [&>*]:mx-auto [&>*]:max-w-[1200px]"
                >
              {(lastError || feedback) && (() => {
                const tone: FeedbackTone = lastError ? "error" : (feedback?.tone ?? "success");
                return (
                  <div
                    role={tone === "error" ? "alert" : "status"}
                    className={`flex items-start gap-2 rounded-md border px-3 py-2 text-xs ${
                      tone === "error"
                        ? "border-rose-500/30 bg-rose-500/10 text-rose-200"
                        : tone === "info"
                          ? "border-sf-border bg-sf-surface text-sf-text/90"
                          : "border-emerald-500/30 bg-emerald-500/10 text-emerald-200"
                    }`}
                  >
                    {tone === "error" ? (
                      <AlertCircle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
                    ) : tone === "info" ? (
                      <Info className="mt-0.5 h-3.5 w-3.5 shrink-0" />
                    ) : (
                      <CheckCircle2 className="mt-0.5 h-3.5 w-3.5 shrink-0" />
                    )}
                    <span>{lastError ?? feedback?.text}</span>
                  </div>
                );
              })()}

              {!navQuery.trim() && activeGroup && (
                <header className="flex flex-wrap items-end justify-between gap-3 border-b border-sf-border pb-3">
                  <div className="flex items-center gap-3">
                    <span className="flex h-9 w-9 items-center justify-center rounded-lg bg-brand-500/15 text-brand-300">
                      {activeGroup.icon}
                    </span>
                    <div>
                      <h2 className="text-base font-semibold text-sf-text">{t(activeGroup.labelKey)}</h2>
                      <p className="text-xs text-sf-muted">{t(`${activeGroup.labelKey}.desc`)}</p>
                    </div>
                  </div>
                  {activeGroup.sections.length > 1 && (
                    <div className="flex flex-wrap gap-1.5">
                      {activeGroup.sections.map((k) => (
                        <button
                          key={k}
                          type="button"
                          onClick={() => scrollToSettingsSection(k)}
                          className="rounded-full border border-sf-border bg-sf-surface px-2.5 py-1 text-[11px] text-sf-text/90 hover:border-brand-500/40 hover:text-sf-text"
                        >
                          {sectionTitle(k)}
                        </button>
                      ))}
                    </div>
                  )}
                </header>
              )}

              <Section navKey="general" title={t("settings.section.general")} icon={<Power className="h-3.5 w-3.5" />} tourId="settings-general">
                <AccountRow />
                <PilotNameRow />
                <ThemeRow
                  current={settings.theme}
                  onChange={(t) => void api.setAppSetting("pref_theme", t).then(() => useSettingsStore.getState().bootstrap())}
                />
                <LanguageRow
                  current={settings.language}
                  onChange={(l) => void setLanguage(l)}
                  onRequestRestart={() => setShowRestartHint(true)}
                />
                <SimVersionRow
                  current={settings.simVersion}
                  onChange={(v) => {
                    void setSimVersion(v);
                    // (v6 fix) The user already chose the version here: it sets a
                    // single-use flag so the splash does NOT ask again
                    // on reload ("restart now"). Without this, with
                    // 2020+2024 installed the splash gate asked again
                    // even though the choice was already persisted.
                    try {
                      localStorage.setItem(
                        "simfleet:skip-version-prompt-once",
                        "1",
                      );
                    } catch {
                      /* ignore */
                    }
                    setSimReload(true);
                  }}
                />
                {/* (v6.2.20) Quick restart: reloads the app (splash) WITHOUT
   asking again for the sim version; it uses the same single-use
   flag as the version change. */}
                <div className="flex items-center justify-between rounded-md border border-sf-border bg-sf-surface px-3 py-2.5">
                  <div className="min-w-0 pr-3">
                    <div className="text-xs font-medium text-sf-text">
                      {t("settings.restart.label")}
                    </div>
                    <p className="mt-0.5 text-[11px] leading-relaxed text-sf-muted">
                      {t("settings.restart.hint")}
                    </p>
                  </div>
                  <button
                    type="button"
                    onClick={() => {
                      try {
                        localStorage.setItem(
                          "simfleet:skip-version-prompt-once",
                          "1",
                        );
                      } catch {
                        /* ignore */
                      }
                      window.location.reload();
                    }}
                    className="inline-flex shrink-0 items-center gap-1.5 rounded-md border border-sf-border bg-sf-surface px-3 py-1.5 text-xs font-medium text-sf-text hover:border-brand-500/50 hover:text-brand-200"
                  >
                    <RotateCcw className="h-3.5 w-3.5" />
                    {t("settings.restart.button")}
                  </button>
                </div>
                {/* (v6 #2b) Best Landings: recording config. */}
                <RecordingSettings />
                {/* (v6.1) Live VS removed from Settings: it is not used. */}
                {/* (v4.14.1 #1) Units PER CATEGORY: ALL the selectors
   (segmented buttons) nested inside the SAME "Units" box,
   to choose each option directly without expanding anything.
   The quick presets above keep updating all the rows. */}
                <div className="rounded-md border border-sf-border bg-sf-surface px-3 py-2.5">
                  <button
                    type="button"
                    onClick={() => setUnitsOpen((v) => !v)}
                    className="flex w-full items-center justify-between gap-2 text-left"
                    aria-expanded={unitsOpen}
                  >
                    <span>
                      <span className="text-xs text-sf-text">{t("settings.units.title")}</span>
                      <span className="mt-0.5 block text-[11px] text-sf-muted">
                        {t("settings.units.description")}
                      </span>
                    </span>
                    <ChevronDown
                      className={`h-4 w-4 shrink-0 text-sf-muted transition-transform duration-150 ${
                        unitsOpen ? "rotate-180" : ""
                      }`}
                    />
                  </button>
                  {unitsOpen && (
                  <>
                  <div className="mt-2 flex items-center gap-2">
                    <span className="text-[11px] text-sf-muted">
                      {t("settings.units.preset")}:
                    </span>
                    <button
                      onClick={() => void applyUnitPreset("imperial")}
                      className="rounded border border-sf-border bg-sf-bg/50 px-2.5 py-1 text-[11px] text-sf-text/90 hover:text-sf-text"
                    >
                      {t("settings.units.imperial")}
                    </button>
                    <button
                      onClick={() => void applyUnitPreset("metric")}
                      className="rounded border border-sf-border bg-sf-bg/50 px-2.5 py-1 text-[11px] text-sf-text/90 hover:text-sf-text"
                    >
                      {t("settings.units.metric")}
                    </button>
                  </div>
                  <div className="mt-2.5 divide-y divide-sf-border/70 border-t border-sf-border/70">
                    <UnitRow
                      title={t("settings.units.weight")}
                      current={settings.unitWeight}
                      options={[
                        { value: "kg", label: "kg" },
                        { value: "lb", label: "lb" },
                      ]}
                      onChange={(v) => void setUnitPref("unitWeight", v)}
                    />
                    <UnitRow
                      title={t("settings.units.altitude")}
                      current={settings.unitAltitude}
                      options={[
                        { value: "ft", label: "ft" },
                        { value: "m", label: "m" },
                      ]}
                      onChange={(v) => void setUnitPref("unitAltitude", v)}
                    />
                    <UnitRow
                      title={t("settings.units.speed")}
                      current={settings.unitSpeed}
                      options={[
                        { value: "kt", label: "kt" },
                        { value: "kmh", label: "km/h" },
                        { value: "mph", label: "mph" },
                      ]}
                      onChange={(v) => void setUnitPref("unitSpeed", v)}
                    />
                    <UnitRow
                      title={t("settings.units.vs")}
                      current={settings.unitVs}
                      options={[
                        { value: "fpm", label: "fpm" },
                        { value: "ms", label: "m/s" },
                      ]}
                      onChange={(v) => void setUnitPref("unitVs", v)}
                    />
                    <UnitRow
                      title={t("settings.units.distance")}
                      current={settings.unitDistance}
                      options={[
                        { value: "nm", label: "nm" },
                        { value: "km", label: "km" },
                        { value: "mi", label: "mi" },
                      ]}
                      onChange={(v) => void setUnitPref("unitDistance", v)}
                    />
                    <UnitRow
                      title={t("settings.units.pressure")}
                      current={settings.unitPressure}
                      options={[
                        { value: "inHg", label: "inHg" },
                        { value: "hPa", label: "hPa" },
                      ]}
                      onChange={(v) => void setUnitPref("unitPressure", v)}
                    />
                    <UnitRow
                      title={t("settings.temp.title")}
                      current={settings.tempUnit}
                      options={[
                        { value: "C", label: "°C" },
                        { value: "F", label: "°F" },
                      ]}
                      onChange={(v) => void setUnitPref("tempUnit", v)}
                    />
                  </div>
                  </>
                  )}
                </div>
                <Toggle
                  label={t("settings.autostart.title")}
                  hint={t("settings.autostart.hint")}
                  checked={settings.autostartEnabled}
                  onChange={(v) => setAutostart(v)}
                />
                <Toggle
                  label={t("settings.updates.title")}
                  hint={t("settings.updates.hint")}
                  checked={settings.checkUpdatesOnStart}
                  onChange={(v) => setBoolean("checkUpdatesOnStart", v)}
                />
                <Toggle
                  label={t("settings.tray.title")}
                  hint={t("settings.tray.hint")}
                  checked={settings.minimizeToTray}
                  onChange={(v) => setMinimizeToTray(v)}
                />
                <Toggle
                  label={t("settings.desktopNotices.title")}
                  hint={t("settings.desktopNotices.hint")}
                  checked={settings.desktopNotices}
                  onChange={(v) => setBoolean("desktopNotices", v)}
                />
              </Section>

              <Section navKey="flights" title={t("settings.section.flights")} icon={<Plane className="h-3.5 w-3.5" />}>
                <div className="rounded-md border border-sf-border bg-sf-surface px-3 py-2.5">
                  <div className="text-xs text-sf-text">{t("settings.simbrief.pilot_id_title")}</div>
                  <p className="mt-0.5 text-[11px] text-sf-muted">
                    {t("settings.simbrief.pilot_id_hint")}
                  </p>
                  <div className="mt-2 flex items-center gap-2">
                    <input
                      type="text"
                      value={pilotDraft}
                      onChange={(e) => setPilotDraft(e.target.value)}
                      placeholder="50956"
                      className="flex-1 rounded-md border border-sf-border bg-slate-950/80 px-2 py-1.5 text-xs text-sf-text focus:border-brand-500/40 focus:outline-none focus:ring-1 focus:ring-brand-500/30"
                    />
                    <button
                      onClick={onSavePilot}
                      disabled={savingPilot || pilotDraft.trim() === (pilotId ?? "")}
                      className="rounded-md bg-brand-500/80 px-3 py-1.5 text-xs font-medium text-sf-text hover:bg-brand-500 disabled:opacity-40"
                    >
                      {savingPilot ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : t("common.save")}
                    </button>
                    <button
                      onClick={() => refreshSimBrief()}
                      disabled={!pilotId || savingPilot}
                      title={t("settings.simbrief.refresh_tooltip")}
                      className="rounded-md border border-sf-border bg-sf-surface px-3 py-1.5 text-xs text-sf-text/90 hover:border-brand-500/40 disabled:opacity-40"
                    >
                      {t("common.refresh")}
                    </button>
                  </div>
                </div>
                <div className="mt-2 rounded-md border border-sf-border bg-sf-surface px-3 py-2 text-[11px] text-sf-muted">
                  <Activity className="mr-1 inline h-3 w-3 text-emerald-300" />
                  {t("settings.simbrief.simconnect_hint")}
                </div>
              </Section>

              {/* (#22) Own flight autosave. */}
              <Section navKey="autosave" title={t("settings.section.autosave")} icon={<Save className="h-3.5 w-3.5" />}>
                <AutosaveSettings />
              </Section>

              {/* (19/10) Stage 3B — SimFleet's Tech Log. */}
              <Section navKey="maintenance" title={t("settings.section.maintenance")} icon={<Wrench className="h-3.5 w-3.5" />}>
                <MxWearRateSetting />
                <MxFailuresSetting />
              </Section>

              {/* (v8.3 · Stage 6.2a) Real OpenSky flights (your account). */}
              <Section navKey="real_flights" title={t("settings.section.real_flights")} icon={<Radar className="h-3.5 w-3.5" />}>
                <OpenSkySetting />
              </Section>

              {/* (04/12) Crew VS friends. */}
              <Section navKey="crew" title={t("settings.section.crew")} icon={<Users className="h-3.5 w-3.5" />}>
                <CrewSettings />
              </Section>

              <Section navKey="map_display" title={t("settings.section.map_display")} icon={<Bell className="h-3.5 w-3.5" />}>
                <Toggle
                  label={t("settings.map.simconnect_lines")}
                  hint={t("settings.map.simconnect_lines.hint")}
                  checked={settings.showSimconnectLines}
                  onChange={(v) => setBoolean("showSimconnectLines", v)}
                />
              </Section>

              {/* (v7) Discord Rich Presence: opt-in. It needs an Application
   ID from the Discord portal (explained in the hint). */}
              <Section navKey="discord" title={t("settings.section.discord")} icon={<MessageCircle className="h-3.5 w-3.5" />}>
                <Toggle
                  label={t("settings.discord.enabled")}
                  hint={t("settings.discord.enabled.hint")}
                  checked={settings.discordRpcEnabled}
                  onChange={(v) => setBoolean("discordRpcEnabled", v)}
                />
                <div className="mt-2 rounded-md border border-sf-border bg-sf-surface px-3 py-2.5">
                  <div className="text-xs text-sf-text">{t("settings.discord.app_id")}</div>
                  <p className="mt-0.5 text-[11px] text-sf-muted">
                    {t("settings.discord.app_id.hint")}
                  </p>
                  <div className="mt-2 flex items-center gap-2">
                    <input
                      type="text"
                      value={discordDraft}
                      onChange={(e) => setDiscordDraft(e.target.value)}
                      placeholder="1234567890123456789"
                      className="flex-1 rounded-md border border-sf-border bg-slate-950/80 px-2 py-1.5 font-mono text-xs text-sf-text focus:border-brand-500/40 focus:outline-none focus:ring-1 focus:ring-brand-500/30"
                    />
                    <button
                      onClick={() => void setDiscordAppId(discordDraft.trim())}
                      disabled={discordDraft.trim() === settings.discordAppId}
                      className="rounded-md bg-brand-500/80 px-3 py-1.5 text-xs font-medium text-sf-text hover:bg-brand-500 disabled:opacity-40"
                    >
                      {t("common.save")}
                    </button>
                  </div>
                  <button
                    onClick={() => api.openExternal("https://discord.com/developers/applications")}
                    className="mt-2 inline-flex items-center gap-1 text-[11px] text-brand-300 hover:text-brand-200"
                  >
                    <ExternalLink className="h-3 w-3" />
                    {t("settings.discord.portal")}
                  </button>
                </div>
              </Section>

              <Section navKey="folders" title={t("settings.section.folders")} icon={<FolderOpen className="h-3.5 w-3.5" />} tourId="settings-folders">
                <PathRow
                  label={t("settings.folders.community")}
                  hint={t("settings.folders.community.hint")}
                  path={settings.communityPath}
                  onOpen={() => openPath(settings.communityPath)}
                />
                <PathRow
                  label={t("settings.folders.logs")}
                  hint={t("settings.folders.logs.hint")}
                  path={settings.logsPath}
                  onOpen={() => openPath(settings.logsPath)}
                />
              </Section>

              <Section navKey="backup" title={t("settings.section.backup")} icon={<Archive className="h-3.5 w-3.5" />}>
                <div className="rounded-md border border-sf-border bg-sf-surface px-3 py-2.5">
                  <div className="flex items-center gap-1.5 text-xs text-sf-text">
                    <Archive className="h-3 w-3 text-sf-muted" />
                    {t("settings.backup.title")}
                  </div>
                  <p className="mt-0.5 text-[11px] text-sf-muted">
                    {t("settings.backup.hint")}
                  </p>
                  <div className="mt-2">
                    <button
                      onClick={onBackup}
                      disabled={backing}
                      className="inline-flex items-center gap-1 rounded-md border border-sf-border bg-sf-surface px-2.5 py-1.5 text-xs text-sf-text/90 hover:border-brand-500/40 disabled:opacity-50"
                    >
                      {backing ? (
                        <Loader2 className="h-3.5 w-3.5 animate-spin" />
                      ) : (
                        <Archive className="h-3.5 w-3.5" />
                      )}
                      {t("settings.backup.button")}…
                    </button>
                  </div>
                </div>
              </Section>

              <Section navKey="gsx" title={t("settings.section.gsx")} icon={<CheckCircle2 className="h-3.5 w-3.5" />}>
                <GsxProfilesPanel onFeedback={setFeedback} />
              </Section>

              <Section navKey="optimizer" title={t("settings.section.optimizer")} icon={<Gauge className="h-3.5 w-3.5" />}>
                <OptimizerPanel />
              </Section>

              {/* (16/11) AMD Adrenalin fix (before, a script with its scheduled task). */}
              <Section navKey="adrenalin" title={t("settings.section.adrenalin")} icon={<Cpu className="h-3.5 w-3.5" />}>
                <AdrenalinFixPanel />
              </Section>

              <Section
                navKey="sim_content"
                title={t("settings.section.sim_content")}
                icon={<Boxes className="h-3.5 w-3.5" />}
              >
                <ContentXmlPanel />
              </Section>

              <Section
                navKey="cloud"
                title={t("settings.section.cloud")}
                icon={<Cloud className="h-3.5 w-3.5" />}
                tourId="settings-cloud"
              >
                <CloudSyncPanel onFeedback={setFeedback} />
              </Section>

              <Section navKey="msfs_logbook" title={t("settings.section.msfs_logbook")} icon={<FileText className="h-3.5 w-3.5" />}>
                <MsfsLogbookRow onFeedback={setFeedback} />
              </Section>

              <Section navKey="import" title={t("settings.section.import")} icon={<Upload className="h-3.5 w-3.5" />}>
                <ImportInventoryRow onFeedback={setFeedback} />
              </Section>

              <Section navKey="export" title={t("settings.section.export")} icon={<Download className="h-3.5 w-3.5" />}>
                <div className="rounded-md border border-sf-border bg-sf-surface px-3 py-2.5">
                  <div className="text-xs text-sf-text">
                    {t("settings.export.title")}
                  </div>
                  <p className="mt-0.5 text-[11px] text-sf-muted">
                    {t("settings.export.hint")}
                  </p>
                  <div className="mt-2 flex flex-wrap gap-1.5">
                    <ExportButton
                      icon={<FileSpreadsheet className="h-3.5 w-3.5" />}
                      label="CSV (Excel)"
                      busy={exporting === "csv"}
                      onClick={() => onExport("csv")}
                    />
                    <ExportButton
                      icon={<FileText className="h-3.5 w-3.5" />}
                      label="TXT"
                      busy={exporting === "txt"}
                      onClick={() => onExport("txt")}
                    />
                    <ExportButton
                      icon={<FileJson className="h-3.5 w-3.5" />}
                      label="JSON"
                      busy={exporting === "json"}
                      onClick={() => onExport("json")}
                    />
                  </div>
                </div>
              </Section>

              <Section navKey="storage" title={t("settings.section.storage")} icon={<HardDrive className="h-3.5 w-3.5" />}>
                <ActionRow
                  icon={<Database className="h-3 w-3 text-sf-muted" />}
                  label={t("settings.storage.clear_caches.label")}
                  hint={t("settings.storage.clear_caches.hint")}
                  buttonLabel={t("settings.storage.clear_caches.button")}
                  buttonIcon={<Trash2 className="h-3.5 w-3.5" />}
                  buttonTone="rose"
                  busy={clearing}
                  onClick={onClearCaches}
                />
                <ActionRow
                  icon={<RotateCcw className="h-3 w-3 text-sf-muted" />}
                  label={t("settings.storage.reset.label")}
                  hint={t("settings.storage.reset.hint")}
                  buttonLabel={t("settings.storage.reset.button")}
                  buttonIcon={<MinusSquare className="h-3.5 w-3.5" />}
                  buttonTone="amber"
                  busy={resetting}
                  onClick={onReset}
                />
              </Section>

              <Section navKey="tour" title={t("settings.section.tour")} icon={<Compass className="h-3.5 w-3.5" />}>
                <ActionRow
                  icon={<Compass className="h-3 w-3 text-sf-muted" />}
                  label={t("settings.tour.label")}
                  hint={t("settings.tour.hint")}
                  buttonLabel={t("settings.tour.button")}
                  buttonIcon={<Compass className="h-3.5 w-3.5" />}
                  buttonTone="brand"
                  busy={false}
                  onClick={async () => {
                    await useSettingsStore
                      .getState()
                      .setOnboardingCompleted(false);
                    if (typeof window !== "undefined") {
                      window.sessionStorage.removeItem(
                        "msfs-addons:onboarding-skip-session",
                      );
                    }
                    onClose();
                    // App.tsx already has the tour mounted conditionally
                    // on `onboardingCompleted`, but since the flag is
                    // checked only on App's first mount, I force the
                    // dispatch of an event so a global listener
                    // opens it right now.
                    window.dispatchEvent(new CustomEvent("msfs-addons:show-tour"));
                  }}
                />
              </Section>

              <Section navKey="about" title={t("settings.section.about")} icon={<Info className="h-3.5 w-3.5" />}>
                <div className="space-y-1 rounded-md border border-sf-border bg-sf-surface px-3 py-2.5 text-[11px] text-sf-muted">
                  <div>
                    <span className="text-sf-muted">{t("settings.about.version")}:</span>{" "}
                    <span className="font-mono text-sf-text">
                      {appVersion ?? "—"}
                    </span>
                  </div>
                  <div>
                    <span className="text-sf-muted">GitHub:</span>{" "}
                    {/* (v2.2.0) Fix: the <a> with target="_blank" in
   Tauri WebView2 does NOT open the external browser;
   it tries to open it in the WebView and nothing happens.
   The opener plugin has to be used via api.openExternal. */}
                    <button
                      onClick={() =>
                        void api.openExternal(
                          "https://github.com/Daniiel18/SimFleet/releases/latest",
                        )
                      }
                      className="text-brand-300 hover:underline"
                    >
                      {t("settings.about.github_link")}
                    </button>
                  </div>
                </div>
                <RollbackButton />
              </Section>

              <Section navKey="diagnostics" title={t("settings.section.diagnostics")} icon={<Activity className="h-3.5 w-3.5" />}>
                <DiagnosticsSettings />
              </Section>
                </div>
              </SettingsNavContext.Provider>
            </div>
  );

  if (asPage) {
    return (
      <div className="flex h-full flex-col gap-4 overflow-hidden">
        <header className="shrink-0">
          <h1 className="text-xl font-semibold tracking-tight text-sf-text">
            {t("settings.title")}
          </h1>
          <p className="mt-0.5 text-sm text-sf-muted">{t("settings.page.subtitle")}</p>
        </header>
        <section className="flex min-h-0 flex-1 flex-col overflow-hidden rounded-xl border border-sf-border/80 bg-sf-bg">
          {bodyEl}
        </section>
        {showRestartHint && (
          <RestartHintModal onClose={() => setShowRestartHint(false)} />
        )}
        {simReload && (
          <SimReloadModal onConfirm={() => window.location.reload()} />
        )}
      </div>
    );
  }

  return (
    <AnimatePresence>
      {open && (
        <motion.div role="dialog" aria-modal="true"
          className="fixed inset-0 z-50 flex items-start justify-center overflow-y-auto bg-slate-950/70 px-4 py-12 backdrop-blur-sm"
          initial={{ opacity: 0 }}
          animate={{ opacity: 1 }}
          exit={{ opacity: 0 }}
          onClick={onClose}
        >
          <motion.div
            className="relative w-full max-w-4xl overflow-hidden rounded-2xl border border-sf-border bg-sf-bg shadow-2xl shadow-black/40"
            initial={{ y: 20, opacity: 0 }}
            animate={{ y: 0, opacity: 1 }}
            exit={{ y: 20, opacity: 0 }}
            transition={{ duration: 0.18 }}
            onClick={(e) => e.stopPropagation()}
          >
            <header className="flex items-center justify-between border-b border-sf-border px-5 py-3.5">
              <div className="flex items-center gap-2">
                <SettingsIcon className="h-4 w-4 text-brand-300" />
                <h2 className="text-base font-semibold text-sf-text">
                  {t("settings.title")}
                </h2>
              </div>
              <button aria-label={t("common.close")}
                onClick={onClose}
                className="rounded-md p-1 text-sf-muted hover:bg-sf-raised hover:text-sf-text"
              >
                <X className="h-4 w-4" />
              </button>
            </header>

            {bodyEl}
          </motion.div>
        </motion.div>
      )}
      {showRestartHint && (
        <RestartHintModal onClose={() => setShowRestartHint(false)} />
      )}
      {simReload && (
        <SimReloadModal onConfirm={() => window.location.reload()} />
      )}
    </AnimatePresence>
  );
}

/** Settings section to configure where PMDG OC is. It lives
 *  here because it has its own local state (diagnostics) and it
 *  did not fit the shared `Toggle/PathRow` pattern. */
/** Compact dark/light theme selector. The app is optimized
 *  for dark, so light mode is marked as "Experimental"
 *  (some components hardcoded to dark colors will stay the same).
 *  The FlightBook map does change basemap according to the theme. */
function RollbackButton() {
  const [state, setState] = useState<"idle" | "checking" | "confirming" | "rolling" | "none" | "error">("idle");
  const [info, setInfo] = useState<{ available: boolean; version: string } | null>(null);

  const check = async () => {
    setState("checking");
    try {
      const r = await api.checkRollback();
      setInfo(r);
      // (04/12) No older version published: say so instead of doing nothing.
      setState(r.available ? "confirming" : "none");
    } catch {
      setState("error");
    }
  };

  const doRollback = async () => {
    setState("rolling");
    try {
      await api.rollbackToPrevious();
    } catch {
      setState("idle");
    }
  };

  const ver = info?.version ?? "";

  if (state === "confirming") {
    return (
      <div className="mt-2 rounded-md border border-amber-500/40 bg-amber-500/10 px-3 py-2.5 text-[11px]">
        <p className="text-sf-text">{t("settings.about.rollback_confirm", { version: ver })}</p>
        <div className="mt-2 flex gap-2">
          <button
            onClick={() => void doRollback()}
            className="rounded bg-amber-600 px-3 py-1 text-[11px] font-medium text-white hover:bg-amber-500"
          >
            {t("settings.about.rollback")}
          </button>
          <button
            onClick={() => setState("idle")}
            className="rounded border border-sf-border px-3 py-1 text-[11px] text-sf-muted hover:text-sf-text"
          >
            {t("common.cancel")}
          </button>
        </div>
      </div>
    );
  }

  if (state === "rolling") {
    return (
      <div className="mt-2 flex items-center gap-2 text-[11px] text-sf-muted">
        <Loader2 className="h-3.5 w-3.5 animate-spin" />
        {t("settings.about.rolling_back")}
      </div>
    );
  }

  return (
    <div className="mt-2">
      <button
        onClick={() => void check()}
        disabled={state === "checking"}
        className="flex items-center gap-1.5 rounded border border-sf-border px-3 py-1.5 text-[11px] text-sf-muted hover:border-sf-border-hover hover:text-sf-text disabled:opacity-50"
      >
        {state === "checking" ? (
          <Loader2 className="h-3.5 w-3.5 animate-spin" />
        ) : (
          <RotateCcw className="h-3.5 w-3.5" />
        )}
        {t("settings.about.rollback")}
      </button>
      <p className="mt-1 text-[10px] text-sf-muted/70">
        {state === "none"
          ? t("settings.about.rollback_none")
          : state === "error"
            ? t("settings.about.rollback_unavailable")
            : t("settings.about.rollback_desc_any")}
      </p>
    </div>
  );
}

/** (05/12) The Google account holding the licence on this PC, and sign-out. */
function AccountRow() {
  const [email, setEmail] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    void api
      .licenseStatus()
      .then((s) => setEmail(s.email))
      .catch(() => {});
  }, []);
  const signOut = async () => {
    setBusy(true);
    setError(null);
    try {
      if (!(await signOutWithConfirm())) setBusy(false);
    } catch (e) {
      setError(String(e));
      setBusy(false);
    }
  };
  return (
    <div className="flex items-start justify-between gap-3 rounded-md border border-sf-border bg-sf-surface px-3 py-2.5">
      <div className="min-w-0 flex-1">
        <div className="text-xs text-sf-text">{t("settings.account.title")}</div>
        <p className="mt-0.5 text-[11px] text-sf-muted">{t("settings.account.desc")}</p>
        {error && <p className="mt-1 text-[11px] text-rose-300">{error}</p>}
      </div>
      <div className="flex shrink-0 items-center gap-2">
        <span className="max-w-[14rem] truncate text-xs font-medium text-sf-text">
          {email ?? t("settings.account.none")}
        </span>
        <button
          onClick={() => void signOut()}
          disabled={busy}
          className="rounded-md border border-sf-border bg-sf-bg/50 px-2.5 py-1 text-[11px] text-sf-text hover:border-rose-500/40 hover:text-rose-200 disabled:opacity-50"
        >
          {t("settings.account.sign_out")}
        </button>
      </div>
    </div>
  );
}

/** (04/12) What SimFleet calls the pilot; edited in the shared name dialog. */
function PilotNameRow() {
  const profile = usePilotStore((s) => s.profile);
  useEffect(() => {
    void usePilotStore.getState().load();
  }, []);
  return (
    <div className="flex items-start justify-between gap-3 rounded-md border border-sf-border bg-sf-surface px-3 py-2.5">
      <div className="min-w-0 flex-1">
        <div className="text-xs text-sf-text">{t("settings.pilot_name.title")}</div>
        <p className="mt-0.5 text-[11px] text-sf-muted">{t("settings.pilot_name.desc")}</p>
      </div>
      <div className="flex shrink-0 items-center gap-2">
        <span className="max-w-[14rem] truncate text-xs font-medium text-sf-text">
          {profile?.pilotName ? profile.name : t("settings.pilot_name.unset")}
        </span>
        <button
          onClick={() => usePilotStore.getState().openEdit()}
          className="rounded-md border border-sf-border bg-sf-bg/50 px-2.5 py-1 text-[11px] text-sf-text hover:border-brand-500/40"
        >
          {t("pilot.name.change")}
        </button>
      </div>
    </div>
  );
}

function ThemeRow({
  current,
  onChange,
}: {
  current: string;
  onChange: (t: string) => void;
}) {
  return (
    <div className="flex items-start justify-between gap-3 rounded-md border border-sf-border bg-sf-surface px-3 py-2.5">
      <div className="min-w-0 flex-1">
        <div className="text-xs text-sf-text">{t("settings.theme.title")}</div>
        <p className="mt-0.5 text-[11px] text-sf-muted">
          {t("settings.theme.description")}
        </p>
      </div>
      <div className="flex shrink-0 rounded-md border border-sf-border bg-sf-bg/50 p-0.5">
        <button
          onClick={() => onChange("dark")}
          className={`rounded px-2.5 py-1 text-[11px] ${
            current === "dark"
              ? "bg-slate-700/80 text-sf-text"
              : "text-sf-muted hover:text-sf-text"
          }`}
        >
          {t("settings.theme.dark")}
        </button>
        <button
          onClick={() => onChange("light")}
          className={`rounded px-2.5 py-1 text-[11px] ${
            current === "light"
              ? "bg-slate-700/80 text-sf-text"
              : "text-sf-muted hover:text-sf-text"
          }`}
        >
          {t("settings.theme.light")}
        </button>
      </div>
    </div>
  );
}

/** (v3.1.0 / v3.1.3) Language selector row. It triggers a restart
 *  notice modal because a good part of the app still uses inline
 *  strings that do not react to a hot change.
 *  NOW we await setLanguage before showing the modal; before
 *  it was fire-and-forget and let the user close the app
 *  BEFORE the DB write completed, losing the value. */
export function LanguageRow({
  current,
  onChange,
  onRequestRestart,
}: {
  current: string;
  onChange: (l: "auto" | "es" | "en") => Promise<void> | void;
  onRequestRestart: () => void;
}) {
  const handle = async (next: "auto" | "es" | "en") => {
    if (next === current) return;
    try {
      // We wait for the setting to be persisted in the DB before
      // offering the restart. If it fails, we don't show the modal.
      const result = onChange(next);
      if (result instanceof Promise) {
        await result;
      }
      onRequestRestart();
    } catch (e) {
      console.warn("language change failed:", e);
    }
  };
  return (
    <div className="flex items-start justify-between gap-3 rounded-md border border-sf-border bg-sf-surface px-3 py-2.5">
      <div className="min-w-0 flex-1">
        <div className="text-xs text-sf-text">{t("settings.language.title")}</div>
        <p className="mt-0.5 text-[11px] text-sf-muted">
          {t("settings.language.description")}
        </p>
      </div>
      <div className="flex shrink-0 rounded-md border border-sf-border bg-sf-bg/50 p-0.5">
        <button
          onClick={() => void handle("auto")}
          className={`rounded px-2.5 py-1 text-[11px] ${
            current === "auto"
              ? "bg-slate-700/80 text-sf-text"
              : "text-sf-muted hover:text-sf-text"
          }`}
        >
          Auto
        </button>
        <button
          onClick={() => void handle("es")}
          className={`rounded px-2.5 py-1 text-[11px] ${
            current === "es"
              ? "bg-slate-700/80 text-sf-text"
              : "text-sf-muted hover:text-sf-text"
          }`}
        >
          ES
        </button>
        <button
          onClick={() => void handle("en")}
          className={`rounded px-2.5 py-1 text-[11px] ${
            current === "en"
              ? "bg-slate-700/80 text-sf-text"
              : "text-sf-muted hover:text-sf-text"
          }`}
        >
          EN
        </button>
      </div>
    </div>
  );
}

/** (v3.28.0 P7.11) Generic row with a segmented control (same style
 *  as the language selector). Used for Units and Temperature.
 *  Unlike language, it does NOT require a restart: the change is
 *  reactive across the whole UI via `useUnits()`. */
/**
 * (v4.14.1 #1) Per-category unit row: visible segmented buttons
 * (no dropdown), meant to nest inside the "Units" box. Each
 * option is chosen directly with a click. Reactive to the global presets
 * (Imperial/Metric) via the store's `current`.
 */
function UnitRow({
  title,
  current,
  options,
  onChange,
}: {
  title: string;
  current: string;
  options: { value: string; label: string }[];
  onChange: (value: string) => void;
}) {
  return (
    <div className="flex items-center justify-between gap-3 py-2">
      <div className="min-w-0 flex-1 text-[11px] text-sf-text/90">{title}</div>
      <div className="flex shrink-0 rounded-md border border-sf-border bg-sf-bg/50 p-0.5">
        {options.map((opt) => (
          <button
            key={opt.value}
            type="button"
            onClick={() => onChange(opt.value)}
            className={`rounded px-2.5 py-1 text-[11px] transition-colors ${
              current === opt.value
                ? "bg-brand-500/20 text-sf-text"
                : "text-sf-muted hover:text-sf-text"
            }`}
          >
            {opt.label}
          </button>
        ))}
      </div>
    </div>
  );
}

/** (v3.1.0) "Restart SimFleet" notice modal after a
 *  language change. */
export function RestartHintModal({ onClose }: { onClose: () => void }) {
  return (
    <div role="dialog" aria-modal="true"
      className="fixed inset-0 z-50 flex items-center justify-center bg-slate-950/70 backdrop-blur-sm"
      onClick={onClose}
    >
      <div
        className="w-full max-w-sm rounded-xl border border-sf-border bg-sf-surface p-5 shadow-2xl"
        onClick={(e) => e.stopPropagation()}
      >
        <h3 className="text-sm font-semibold text-sf-text">
          {t("restart.title")}
        </h3>
        <p className="mt-2 text-xs leading-relaxed text-sf-muted">
          {t("restart.body")}
        </p>
        <div className="mt-4 flex justify-end">
          <button
            onClick={onClose}
            className="rounded-md bg-sf-border px-3 py-1.5 text-xs font-medium text-sf-text hover:bg-slate-600"
          >
            {t("restart.button")}
          </button>
        </div>
      </div>
    </div>
  );
}

/** (v5.1.0) MSFS version selector row (2020 / 2024). On
 *  change, the caller asks for a restart to reapply Community + the catalog
 *  filter. */
function SimVersionRow({
  current,
  onChange,
}: {
  current: string;
  onChange: (v: "msfs2020" | "msfs2024") => void;
}) {
  return (
    <div className="flex items-start justify-between gap-3 rounded-md border border-sf-border bg-sf-surface px-3 py-2.5">
      <div className="min-w-0 flex-1">
        <div className="text-xs text-sf-text">{t("simver.settings.title")}</div>
        <p className="mt-0.5 text-[11px] text-sf-muted">
          {t("simver.settings.description")}
        </p>
      </div>
      <div className="flex shrink-0 rounded-md border border-sf-border bg-sf-bg/50 p-0.5">
        {(["msfs2020", "msfs2024"] as const).map((v) => (
          <button
            key={v}
            onClick={() => v !== current && onChange(v)}
            className={`rounded px-2.5 py-1 text-[11px] ${
              current === v
                ? "bg-slate-700/80 text-sf-text"
                : "text-sf-muted hover:text-sf-text"
            }`}
          >
            {v === "msfs2020" ? "2020" : "2024"}
          </button>
        ))}
      </div>
    </div>
  );
}

/** (v5.1.0) Restart confirmation after changing the MSFS version.
 *  (v6.1) BLOCKING: changing version requires a reload to reapply the
 *  Community folder + the catalog filter. It cannot be postponed or closed
 *  (no backdrop-dismiss, no "later"): the only way out is to reload. */
function SimReloadModal({ onConfirm }: { onConfirm: () => void }) {
  return (
    <div role="dialog" aria-modal="true" className="fixed inset-0 z-[60] flex items-center justify-center bg-slate-950/80 backdrop-blur-sm">
      <div className="w-full max-w-sm rounded-xl border border-sf-border bg-sf-surface p-5 shadow-2xl">
        <h3 className="text-sm font-semibold text-sf-text">
          {t("simver.reload.title")}
        </h3>
        <p className="mt-2 text-xs leading-relaxed text-sf-muted">
          {t("simver.reload.body")}
        </p>
        <div className="mt-4 flex justify-end">
          <button
            onClick={onConfirm}
            className="rounded-md bg-brand-500 px-3 py-1.5 text-xs font-medium text-slate-950 hover:bg-brand-400"
          >
            {t("simver.reload.now")}
          </button>
        </div>
      </div>
    </div>
  );
}

/** (v6.2.19) VISIBLE sections of the Settings modal: those of the active group (or
 *  those matching the search). `<Section>`s with a `navKey` outside the set
 *  are not rendered. */
const SettingsNavContext = createContext<Set<string> | null>(null);

function Section({
  title,
  icon,
  children,
  tourId,
  navKey,
}: {
  title: string;
  icon?: React.ReactNode;
  children: React.ReactNode;
  /** Optional anchor for the guided tour (`[data-tour-id="X"]`). */
  tourId?: string;
  /** (v6.1) Menu key; if it is not the active section, it is not rendered. */
  navKey?: string;
}) {
  const visible = useContext(SettingsNavContext);
  // We only gate the top-level sections (the ones with a navKey). The nested
  // sub-sections (units, etc.) don't have one and are rendered inside.
  if (navKey && visible && !visible.has(navKey)) return null;
  return (
    <div data-tour-id={tourId} id={navKey ? `settings-sec-${navKey}` : undefined} className="scroll-mt-4">
      <h3 className="mb-2 inline-flex items-center gap-1.5 text-[11px] font-semibold uppercase tracking-wider text-sf-muted">
        {icon}
        {title}
      </h3>
      <div className="space-y-2">{children}</div>
    </div>
  );
}

function Toggle({
  label,
  hint,
  checked,
  onChange,
}: {
  label: string;
  hint?: string;
  checked: boolean;
  onChange: (next: boolean) => void;
}) {
  return (
    <button
      type="button"
      onClick={() => onChange(!checked)}
      className="flex w-full cursor-pointer items-center justify-between gap-3 rounded-md border border-sf-border bg-sf-surface px-3 py-2.5 text-left hover:border-sf-border"
    >
      <div className="min-w-0 flex-1">
        <div className="text-xs text-sf-text">{label}</div>
        {hint && <div className="text-[11px] text-sf-muted">{hint}</div>}
      </div>
      <div
        className={`relative h-6 w-11 shrink-0 rounded-full border transition-colors ${
          checked
            ? "border-brand-400 bg-brand-500"
            : "border-slate-600 bg-sf-border"
        }`}
      >
        <span
          className={`absolute top-0.5 h-5 w-5 rounded-full bg-white shadow-md transition-transform ${
            checked ? "translate-x-5" : "translate-x-0.5"
          }`}
        />
      </div>
    </button>
  );
}

function PathRow({
  label,
  hint,
  path,
  onOpen,
}: {
  label: string;
  hint?: string;
  path: string | null;
  onOpen: () => void;
}) {
  return (
    <div className="flex items-center justify-between gap-3 rounded-md border border-sf-border bg-sf-surface px-3 py-2.5">
      <div className="min-w-0 flex-1">
        <div className="text-xs text-sf-text">{label}</div>
        {hint && <div className="text-[11px] text-sf-muted">{hint}</div>}
        {path ? (
          <div className="mt-1 truncate font-mono text-[11px] text-sf-muted/70">{path}</div>
        ) : (
          <div className="mt-1 text-[11px] italic text-sf-muted/70">{t("settings.path.not_detected")}</div>
        )}
      </div>
      <button
        onClick={onOpen}
        disabled={!path}
        className="inline-flex shrink-0 items-center gap-1 rounded-md border border-sf-border px-2.5 py-1.5 text-xs text-sf-text/90 hover:border-brand-500/40 disabled:cursor-not-allowed disabled:opacity-40"
      >
        <FolderOpen className="h-3.5 w-3.5" />
        {t("common.open")}
      </button>
    </div>
  );
}

function ExportButton({
  icon,
  label,
  busy,
  onClick,
}: {
  icon: React.ReactNode;
  label: string;
  busy: boolean;
  onClick: () => void;
}) {
  return (
    <button
      onClick={onClick}
      disabled={busy}
      className="inline-flex items-center gap-1 rounded-md border border-sf-border bg-sf-surface px-2.5 py-1.5 text-xs text-sf-text/90 hover:border-brand-500/40 disabled:opacity-50"
    >
      {busy ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : icon}
      {label}
    </button>
  );
}

function ActionRow({
  icon,
  label,
  hint,
  buttonLabel,
  buttonIcon,
  buttonTone,
  busy,
  onClick,
}: {
  icon: React.ReactNode;
  label: string;
  hint?: string;
  buttonLabel: string;
  buttonIcon: React.ReactNode;
  buttonTone: "rose" | "amber" | "brand";
  busy: boolean;
  onClick: () => void;
}) {
  const toneClass =
    buttonTone === "rose"
      ? "hover:border-rose-500/40 hover:text-rose-300"
      : buttonTone === "amber"
        ? "hover:border-amber-500/40 hover:text-amber-300"
        : "hover:border-brand-500/40 hover:text-brand-300";
  return (
    <div className="flex items-start justify-between gap-3 rounded-md border border-sf-border bg-sf-surface px-3 py-2.5">
      <div className="min-w-0 flex-1">
        <div className="flex items-center gap-1.5 text-xs text-sf-text">
          {icon}
          {label}
        </div>
        {hint && <p className="mt-0.5 text-[11px] text-sf-muted">{hint}</p>}
      </div>
      <button
        onClick={onClick}
        disabled={busy}
        className={`inline-flex shrink-0 items-center gap-1 rounded-md border border-sf-border px-2.5 py-1.5 text-xs text-sf-text/90 disabled:opacity-50 ${toneClass}`}
      >
        {busy ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : buttonIcon}
        {buttonLabel}
      </button>
    </div>
  );
}

/** (v1.1.4) GSX profiles panel: counter + install profile
 *  + open Virtuali's native folder. The user referenced
 *  `DragAndDropInstaller.exe` as the desired flow; here it is done
 *  with a file picker (.ini/.py) + copy to `%APPDATA%\Virtuali\GSX\MSFS`.
 */
function GsxProfilesPanel({
  onFeedback,
}: {
  onFeedback: (msg: string | null, tone?: FeedbackTone) => void;
}) {
  const installedIcaos = useGsxLocalStore((s) => s.installedIcaos);
  const refresh = useGsxLocalStore((s) => s.refresh);
  const [installing, setInstalling] = useState(false);

  const onPick = async () => {
    setInstalling(true);
    onFeedback(null);
    try {
      const paths = await api.pickFilePaths([
        { name: "GSX profiles", extensions: ["ini", "py", "zip", "rar"] },
      ]);
      if (paths.length === 0) {
        setInstalling(false);
        return;
      }
      let totalInstalled = 0;
      const skippedAll: string[] = [];
      for (const p of paths) {
        try {
          const report = await api.gsxInstallProfile(p);
          totalInstalled += report.installedFiles.length;
          skippedAll.push(...report.skippedFiles);
        } catch (e) {
          onFeedback(t("settings.gsx.feedback.failed", { path: p, error: String(e) }), "error");
          setInstalling(false);
          return;
        }
      }
      await refresh();
      const skippedMsg =
        skippedAll.length > 0
          ? t("settings.gsx.feedback.skipped_suffix", { count: String(skippedAll.length) })
          : "";
      onFeedback(
        t("settings.gsx.feedback.installed", {
          count: String(totalInstalled),
          skipped: skippedMsg,
        }),
      );
    } catch (e) {
      onFeedback(`${t("common.error")}: ${String(e)}`, "error");
    } finally {
      setInstalling(false);
    }
  };

  return (
    <div className="rounded-md border border-sf-border bg-sf-surface px-3 py-2.5">
      <div className="flex items-start justify-between gap-3">
        <div className="min-w-0 flex-1">
          <div className="text-xs text-sf-text">
            {t("settings.gsx.installed_count")}:{" "}
            <span className="font-mono text-violet-300">
              {installedIcaos.size}
            </span>
          </div>
          <p className="mt-0.5 text-[11px] text-sf-muted">
            {t("settings.gsx.installed_hint")}
          </p>
        </div>
        <button
          onClick={onPick}
          disabled={installing}
          className="inline-flex shrink-0 items-center gap-1 rounded-md border border-sf-border bg-sf-surface px-2.5 py-1.5 text-xs text-sf-text/90 hover:border-violet-500/40 hover:text-violet-200 disabled:opacity-50"
          title={t("settings.gsx.install_tooltip")}
        >
          {installing ? (
            <Loader2 className="h-3.5 w-3.5 animate-spin" />
          ) : (
            <FilePlus className="h-3.5 w-3.5" />
          )}
          {t("settings.gsx.install_button")}…
        </button>
      </div>
      <GsxProfileList />
    </div>
  );
}

/** (05/11) Your profiles and what happens with each one. Informational only. */
function GsxProfileList() {
  const profiles = useGsxLocalStore((s) => s.profiles);
  const packages = useCommunityStore((s) => s.packages);
  const [open, setOpen] = useState(false);
  if (profiles.length === 0) return null;
  const folder = profiles[0].path.replace(/[\\/][^\\/]*$/, "");
  return (
    <div className="mt-2 border-t border-sf-border pt-2">
      <div className="flex items-center justify-between gap-2">
        <button
          onClick={() => setOpen((v) => !v)}
          aria-expanded={open}
          className="text-[11px] font-medium text-sf-text hover:underline"
        >
          {t(open ? "settings.gsx.hide_profiles" : "settings.gsx.show_profiles", { n: String(profiles.length) })}
        </button>
        <button onClick={() => void api.openLocalPath(folder)} className="text-[11px] text-sf-muted hover:text-sf-text">
          {t("settings.gsx.open_folder")}
        </button>
      </div>
      {open && (
        <ul className="mt-1.5 max-h-56 space-y-0.5 overflow-y-auto">
          {profiles.map((p) => {
            const s = gsxStatusFor(p.icao, sceneriesFor(p.icao, packages), profiles).status;
            return (
              <li key={p.file} className="flex items-center gap-2 text-[11px]" title={p.creator ?? undefined}>
                <span className="w-10 shrink-0 font-mono text-sf-text">{p.icao}</span>
                <span className="min-w-0 flex-1 truncate text-sf-muted">{p.file}</span>
                <span className={`shrink-0 ${s === "ok" ? "text-emerald-300" : s === "orphan" ? "text-sf-muted" : "text-amber-300"}`}>
                  {t(`settings.gsx.state.${s}`)}
                </span>
              </li>
            );
          })}
        </ul>
      )}
    </div>
  );
}

/** (v2.0.0) Google Drive sync. Three states:
 *
 *   1. No credentials → shows Client ID + Client Secret inputs.
 *   2. With credentials, not connected → "Connect with Google" button.
 *   3. Connected → shows email + last sync + "Sync now" + "Disconnect".
 *
 *  The OAuth flow is started with `cloudStartOauth()`, which returns the
 *  URL to open in the browser. We subscribe to the event
 *  `cloud://oauth-completed` to refresh the config when it finishes.
 */
function CloudSyncPanel({
  onFeedback,
}: {
  onFeedback: (msg: string | null, tone?: FeedbackTone) => void;
}) {
  const [config, setConfig] = useState<CloudConfig | null>(null);
  // (v3.2.0) Credentials form removed: the OAuth credentials
  // are embedded in the binary. We only keep the flags for
  // active operations.
  const [connecting, setConnecting] = useState(false);
  // (v3.5.0 F3) Separate states for upload / download. Before there was
  // a single "syncing" that was confusing: you couldn't tell which direction it was going.
  const [uploading, setUploading] = useState(false);
  const [downloading, setDownloading] = useState(false);
  // (v3.5.0) State of the purge button: independent so it does not
  // block/get confused with sync.
  const [purging, setPurging] = useState(false);
  // (v2.0.2) Step-by-step diagnostics: visible when the button is pressed.
  const [testing, setTesting] = useState(false);
  const [testReport, setTestReport] = useState<{
    overallOk: boolean;
    steps: { name: string; ok: boolean; detail: string }[];
    hint: string | null;
  } | null>(null);
  const [showHelp, setShowHelp] = useState(false);
  // (v4.14.1 #2) Cloud sync progress. The cloud transfers a SINGLE
  // compressed file (all the flights inside) in <1s for small
  // datasets, so there is no real "stretchable" progress. Solution chosen by
  // the user: a bar that ALWAYS animates for ~1.5s (via CSS) + real MB/s on
  // finishing (file size / real duration measured in the frontend).
  // `pct` is controlled by the frontend (0→90 on click, →100 on done).
  const [progress, setProgress] = useState<{
    phase: "upload" | "download";
    pct: number;
    sizeMb: number; // real transferred size (0 until done)
    mbps: number; // real speed (0 until done)
  } | null>(null);
  // Timestamp of the start of the operation, to derive real MB/s.
  const opStartRef = useRef<number>(0);

  // (v4.14.1 #2) The backend emits ONE final event (`done`) with the real
  // size in bytes (`total`). We compute MB/s = bytes / real duration.
  useEffect(() => {
    let unsub: (() => void) | null = null;
    api
      .onCloudProgress((e) => {
        if (!e.done) return;
        const bytes = e.total;
        const elapsedSec = Math.max(
          0.05,
          (performance.now() - opStartRef.current) / 1000,
        );
        const sizeMb = bytes / 1_048_576;
        const mbps = sizeMb / elapsedSec;
        setProgress({ phase: e.phase, pct: 100, sizeMb, mbps });
        window.setTimeout(() => setProgress(null), 1100);
      })
      .then((u) => {
        unsub = u;
      })
      .catch(() => {});
    return () => {
      if (unsub) unsub();
    };
  }, []);

  // (v4.14.1 #2) Starts the bar: it draws a minimal fraction and, on the
  // next frame, takes it to 90% so the CSS transition (~1.5s) is
  // seen animating even if the real transfer is instant. The `done`
  // completes it to 100%.
  const startProgressAnim = (phase: "upload" | "download") => {
    opStartRef.current = performance.now();
    setProgress({ phase, pct: 5, sizeMb: 0, mbps: 0 });
    requestAnimationFrame(() =>
      setProgress((p) =>
        p && p.pct < 90 ? { ...p, pct: 90 } : p,
      ),
    );
  };

  const refresh = async () => {
    try {
      const c = await api.cloudGetConfig();
      setConfig(c);
    } catch (e) {
      onFeedback(`${t("common.error")}: ${String(e)}`, "error");
    }
  };

  useEffect(() => {
    void refresh();
    let unsub: (() => void) | null = null;
    api
      .onCloudOauthCompleted(async (evt) => {
        setConnecting(false);
        if (evt.ok) {
          onFeedback(
            t("settings.cloud.feedback.connected", {
              email: evt.userEmail ?? t("settings.cloud.no_email"),
            }),
          );
        } else {
          onFeedback(
            t("settings.cloud.feedback.oauth_failed", {
              error: evt.error ?? t("common.unknown"),
            }),
            "error",
          );
        }
        await refresh();
      })
      .then((u) => {
        unsub = u;
      })
      .catch(() => {});
    return () => {
      if (unsub) unsub();
    };
  }, []);

  const onConnect = async () => {
    setConnecting(true);
    onFeedback(t("settings.cloud.feedback.opening_browser"), "info");
    try {
      const start = await api.cloudStartOauth();
      // We open the URL in the system browser.
      await api.openExternal(start.authUrl);
    } catch (e) {
      setConnecting(false);
      onFeedback(`${t("settings.cloud.feedback.oauth_start_error")}: ${String(e)}`, "error");
    }
  };

  const onDisconnect = async () => {
    if (!(await askConfirm(t("settings.cloud.disconnect_confirm")))) return;
    try {
      await api.cloudDisconnect();
      onFeedback(t("settings.cloud.feedback.disconnected"));
      await refresh();
    } catch (e) {
      onFeedback(`${t("common.error")}: ${String(e)}`, "error");
    }
  };

  // (v3.5.0 F3/F4) Upload: push of EVERYTHING local → cloud. Neutral message
  // with no counters: the user reported that showing "131 flights, 270378
  // points" was too much info and preferred a simple confirm.
  const onUpload = async () => {
    setUploading(true);
    onFeedback(null);
    startProgressAnim("upload");
    try {
      await api.cloudUploadAll();
      onFeedback(t("settings.cloud.feedback.upload_done"));
      await refresh();
    } catch (e) {
      setProgress(null);
      onFeedback(`${t("settings.cloud.feedback.upload_error")}: ${String(e)}`, "error");
    } finally {
      setUploading(false);
      // Safety net (longer than the `done` event's clear, 1100ms)
      // in case no `done` ever arrives.
      window.setTimeout(() => setProgress(null), 1600);
    }
  };

  // (v3.5.0 F3/F4) Download: pull from the cloud, skip the ones already local.
  const reloadFlightLog = useFlightLogStore((s) => s.reload);
  const onDownload = async () => {
    setDownloading(true);
    onFeedback(null);
    startProgressAnim("download");
    try {
      await api.cloudDownloadMissing();
      onFeedback(t("settings.cloud.feedback.download_done"));
      await refresh();
      await reloadFlightLog();
    } catch (e) {
      setProgress(null);
      onFeedback(`${t("settings.cloud.feedback.download_error")}: ${String(e)}`, "error");
    } finally {
      setDownloading(false);
      window.setTimeout(() => setProgress(null), 1600);
    }
  };

  const onTestConnection = async () => {
    setTesting(true);
    setTestReport(null);
    onFeedback(null);
    try {
      const r = await api.cloudTestConnection();
      setTestReport(r);
      onFeedback(null);
    } catch (e) {
      onFeedback(`${t("settings.cloud.feedback.test_error")}: ${String(e)}`, "error");
    } finally {
      setTesting(false);
    }
  };

  // (v3.5.0) Cloud purge: only accessible when the user is
  // connected to Google (without auth nothing can be deleted). The confirm
  // uses the same i18n texts that already existed as placeholders.
  const onPurge = async () => {
    if (!(await askConfirm(t("settings.cloud.purge.confirm.body")))) return;
    setPurging(true);
    onFeedback(null);
    try {
      const r = await api.cloudPurge();
      onFeedback(
        t("settings.cloud.purge.success", {
          count: String(r.deletedFlights),
        }),
      );
      await refresh();
    } catch (e) {
      onFeedback(t("settings.cloud.purge.error", { message: String(e) }), "error");
    } finally {
      setPurging(false);
    }
  };

  if (config === null) {
    return (
      <div className="rounded-md border border-sf-border bg-sf-surface px-3 py-2.5 text-[11px] text-sf-muted">
        {t("settings.cloud.loading_state")}
      </div>
    );
  }

  return (
    <div className="space-y-2">
      {/* (v7.4.2) In the test environment, where it downloads from and uploads to. */}
      {isTestEnv() && (
        <div className="rounded-md border border-rose-500/30 bg-rose-500/10 px-3 py-2 text-[11px] text-rose-200">
          🧪 {t("settings.cloud.test_env_hint")}
        </div>
      )}
      {/* Current status */}
      <div className="rounded-md border border-sf-border bg-sf-surface px-3 py-2.5">
        <div className="flex items-start justify-between gap-3">
          <div className="min-w-0 flex-1">
            <div className="flex items-center gap-1.5 text-xs text-sf-text">
              {config.connected ? (
                <Cloud className="h-3 w-3 text-emerald-300" />
              ) : (
                <CloudOff
                  className={
                    config.sessionExpired
                      ? "h-3 w-3 text-amber-300"
                      : "h-3 w-3 text-sf-muted"
                  }
                />
              )}
              {config.connected
                ? t("settings.cloud.status.connected_as", {
                    email: config.userEmail ?? t("settings.cloud.no_email_short"),
                  })
                : config.sessionExpired
                  ? t("settings.cloud.status.session_expired", {
                      email: config.userEmail ?? t("settings.cloud.no_email_short"),
                    })
                  : t("settings.cloud.status.not_connected")}
            </div>
            <p
              className={
                !config.connected && config.sessionExpired
                  ? "mt-0.5 text-[11px] text-amber-300/80"
                  : "mt-0.5 text-[11px] text-sf-muted"
              }
            >
              {config.connected
                ? t("settings.cloud.status.connected_hint", {
                    last_sync: config.lastSyncAt
                      ? new Date(config.lastSyncAt).toLocaleString(intlLocale())
                      : t("settings.cloud.never"),
                  })
                : config.sessionExpired
                  ? t("settings.cloud.status.session_expired_hint")
                  : t("settings.cloud.status.not_connected_hint")}
            </p>
          </div>
          <div className="flex shrink-0 flex-col gap-1.5">
            {config.connected && (
              <>
                {/* (v3.5.0 F3) Separate Upload / Download buttons to
   avoid the confusion of the previous single "Sync now". */}
                <button
                  onClick={onUpload}
                  disabled={uploading || downloading}
                  className="inline-flex items-center gap-1 rounded-md border border-sf-border bg-sf-surface px-2.5 py-1.5 text-xs text-sf-text/90 hover:border-emerald-500/40 hover:text-emerald-200 disabled:opacity-50"
                  title={t("settings.cloud.upload.tooltip")}
                >
                  {uploading ? (
                    <Loader2 className="h-3.5 w-3.5 animate-spin" />
                  ) : (
                    <Upload className="h-3.5 w-3.5" />
                  )}
                  {t("settings.cloud.upload")}
                </button>
                <button
                  onClick={onDownload}
                  disabled={uploading || downloading}
                  className="inline-flex items-center gap-1 rounded-md border border-sf-border bg-sf-surface px-2.5 py-1.5 text-xs text-sf-text/90 hover:border-sky-500/40 hover:text-sky-200 disabled:opacity-50"
                  title={t("settings.cloud.download.tooltip")}
                >
                  {downloading ? (
                    <Loader2 className="h-3.5 w-3.5 animate-spin" />
                  ) : (
                    <Download className="h-3.5 w-3.5" />
                  )}
                  {t("settings.cloud.download")}
                </button>
                <button
                  onClick={onTestConnection}
                  disabled={testing}
                  className="inline-flex items-center gap-1 rounded-md border border-sf-border bg-sf-surface px-2.5 py-1.5 text-xs text-sf-text/90 hover:border-sky-500/40 hover:text-sky-200 disabled:opacity-50"
                  title={t("settings.cloud.test_connection.tooltip")}
                >
                  {testing ? (
                    <Loader2 className="h-3.5 w-3.5 animate-spin" />
                  ) : (
                    <CheckCircle2 className="h-3.5 w-3.5" />
                  )}
                  {t("settings.cloud.test_connection")}
                </button>
                <button
                  onClick={onPurge}
                  disabled={purging}
                  className="inline-flex items-center gap-1 rounded-md border border-rose-500/30 bg-rose-500/5 px-2.5 py-1.5 text-xs text-rose-300 hover:border-rose-500/60 hover:bg-rose-500/15 disabled:opacity-50"
                  title={t("settings.cloud.purge.hint")}
                >
                  {purging ? (
                    <Loader2 className="h-3.5 w-3.5 animate-spin" />
                  ) : (
                    <Trash2 className="h-3.5 w-3.5" />
                  )}
                  {t("settings.cloud.purge.button")}
                </button>
                <button
                  onClick={onDisconnect}
                  className="inline-flex items-center gap-1 rounded-md border border-sf-border bg-sf-surface px-2.5 py-1.5 text-xs text-sf-text/90 hover:border-rose-500/40 hover:text-rose-300"
                >
                  <Unlink className="h-3.5 w-3.5" />
                  {t("settings.cloud.disconnect")}
                </button>
              </>
            )}
            {!config.connected && config.hasCredentials && (
              <>
                <button
                  onClick={onConnect}
                  disabled={connecting}
                  className="inline-flex items-center gap-1 rounded-md border border-emerald-500/40 bg-emerald-500/10 px-2.5 py-1.5 text-xs font-medium text-emerald-200 hover:bg-emerald-500/20 disabled:opacity-50"
                >
                  {connecting ? (
                    <Loader2 className="h-3.5 w-3.5 animate-spin" />
                  ) : (
                    <Link2 className="h-3.5 w-3.5" />
                  )}
                  {t("settings.cloud.connect")}
                </button>
                <button
                  onClick={onTestConnection}
                  disabled={testing}
                  className="inline-flex items-center gap-1 rounded-md border border-sf-border bg-sf-surface px-2.5 py-1.5 text-xs text-sf-text/90 hover:border-sky-500/40 hover:text-sky-200 disabled:opacity-50"
                  title={t("settings.cloud.test_creds.tooltip")}
                >
                  {testing ? (
                    <Loader2 className="h-3.5 w-3.5 animate-spin" />
                  ) : (
                    <CheckCircle2 className="h-3.5 w-3.5" />
                  )}
                  {t("settings.cloud.test")}
                </button>
              </>
            )}
          </div>
        </div>

        {/* (v4.14.1 #2) Progress bar INSIDE the "Google Drive
   sync" card: smooth ~1.5s animation + real size/MB/s on finishing. */}
        {progress && (
          <div className="mt-2.5 border-t border-sf-border/70 pt-2.5">
            <div className="mb-1.5 flex items-center justify-between text-[11px]">
            <span className="flex items-center gap-1.5 font-medium text-sf-text">
              {progress.phase === "upload" ? (
                <Upload className="h-3.5 w-3.5 text-emerald-300" />
              ) : (
                <Download className="h-3.5 w-3.5 text-sky-300" />
              )}
              {progress.phase === "upload"
                ? t("settings.cloud.progress.uploading")
                : t("settings.cloud.progress.downloading")}
            </span>
            <span className="font-mono text-sf-muted">
              {`${Math.round(progress.pct)}%`}
            </span>
          </div>
          <div className="h-1.5 w-full overflow-hidden rounded-full bg-sf-raised">
            <div
              className={`h-full rounded-full ease-out ${
                progress.phase === "upload" ? "bg-emerald-400" : "bg-sky-400"
              }`}
              style={{
                width: `${progress.pct}%`,
                transition: "width 1500ms ease-out",
              }}
            />
          </div>
          <div className="mt-1 flex items-center justify-between font-mono text-[11px] text-sf-muted">
            <span>
              {progress.pct >= 100 && progress.sizeMb > 0
                ? `${progress.sizeMb.toFixed(progress.sizeMb < 1 ? 2 : 1)} MB · ${progress.mbps.toFixed(1)} MB/s`
                : progress.pct >= 100
                  ? t("settings.cloud.progress.done")
                  : t("settings.cloud.progress.preparing")}
            </span>
            </div>
          </div>
        )}
      </div>

      {/* (v3.2.0) Credentials UI removed: the OAuth keys
   are embedded in the binary via `build.rs` from
   `secrets.local.toml`. Only a login with an authorized
   Gmail is required (hardcoded whitelist). The user asked for this
   tab to stay clean. */}

      {/* (v2.0.2) Diagnostic report: visible after pressing Test */}
      {testReport && (
        <div className="rounded-md border border-sf-border bg-sf-surface px-3 py-2.5">
          <div className="mb-1.5 flex items-center justify-between gap-2">
            <div
              className={`flex items-center gap-1.5 text-xs font-semibold ${
                testReport.overallOk ? "text-emerald-300" : "text-amber-300"
              }`}
            >
              {testReport.overallOk ? (
                <CheckCircle2 className="h-3.5 w-3.5" />
              ) : (
                <AlertCircle className="h-3.5 w-3.5" />
              )}
              {testReport.overallOk
                ? t("settings.cloud.diag.ok")
                : t("settings.cloud.diag.problems")}
            </div>
            <button
              onClick={() => setTestReport(null)}
              className="rounded p-1 text-sf-muted hover:text-sf-text/90"
              title={t("common.close")}
            >
              <X className="h-3 w-3" />
            </button>
          </div>
          <ol className="space-y-1">
            {testReport.steps.map((s, i) => (
              <li
                key={i}
                className={`flex items-start gap-2 rounded border px-2 py-1.5 text-[11px] ${
                  s.ok
                    ? "border-emerald-500/30 bg-emerald-500/5"
                    : "border-amber-500/30 bg-amber-500/10"
                }`}
              >
                <span
                  className={`mt-0.5 inline-flex h-3 w-3 shrink-0 items-center justify-center rounded-full text-[11px] font-bold ${
                    s.ok
                      ? "bg-emerald-500/30 text-emerald-100"
                      : "bg-amber-500/30 text-amber-100"
                  }`}
                >
                  {s.ok ? "✓" : "!"}
                </span>
                <div className="min-w-0 flex-1">
                  <div className="font-medium text-sf-text">{s.name}</div>
                  <div className="mt-0.5 break-words text-sf-muted">
                    {s.detail}
                  </div>
                </div>
              </li>
            ))}
          </ol>
          {testReport.hint && (
            <p
              className={`mt-2 text-[11px] ${
                testReport.overallOk ? "text-emerald-300" : "text-amber-200"
              }`}
            >
              💡 {testReport.hint}
            </p>
          )}
        </div>
      )}

      {/* (v2.0.2) Step-by-step guide: collapsible */}
      <div className="rounded-md border border-sf-border bg-sf-surface px-3 py-2.5">
        <button
          onClick={() => setShowHelp((v) => !v)}
          className="flex w-full items-center justify-between text-left text-xs text-sf-text hover:text-sf-text"
        >
          <span className="inline-flex items-center gap-1.5">
            <Info className="h-3.5 w-3.5 text-sky-300" />
            {t("settings.cloud.help.toggle")}
          </span>
          <span className="text-sf-muted">{showHelp ? "▲" : "▼"}</span>
        </button>
        {showHelp && (
          <ol className="mt-2 space-y-2 text-[11px] text-sf-muted">
            {/* (v6.2.24) Data-driven and i18n guide: before it was hardcoded
   in Spanish and did not respect the selected language. */}
            {[
              { n: 1, url: "https://console.cloud.google.com/projectcreate", link: "console.cloud.google.com/projectcreate" },
              { n: 2, url: "https://console.cloud.google.com/apis/library/drive.googleapis.com", link: "apis/library/drive.googleapis.com" },
              { n: 3, url: "https://console.cloud.google.com/auth/overview", link: "auth/overview" },
              { n: 4, url: "https://console.cloud.google.com/apis/credentials", link: "apis/credentials" },
              { n: 5 },
              { n: 6 },
              { n: 7 },
            ].map((st) => (
              <li key={st.n}>
                <span className="font-semibold text-sf-text">
                  {st.n}. {t(`settings.cloud.guide.s${st.n}.title`)}
                </span>
                <p className="mt-0.5">
                  {t(`settings.cloud.guide.s${st.n}.body`)}
                  {st.url && (
                    <>
                      {" "}
                      <a
                        href="#"
                        onClick={(e) => {
                          e.preventDefault();
                          void api.openExternal(st.url!);
                        }}
                        className="text-brand-300 hover:underline"
                      >
                        {st.link}
                      </a>
                    </>
                  )}
                </p>
              </li>
            ))}
            <li className="rounded border border-rose-500/30 bg-rose-500/10 p-2">
              <span className="font-semibold text-rose-200">
                {t("settings.cloud.guide.err403.title")}
              </span>
              <ul className="mt-1 list-disc pl-4 text-rose-100/80">
                <li>{t("settings.cloud.guide.err403.b1")}</li>
                <li>{t("settings.cloud.guide.err403.b2")}</li>
                <li>
                  {t("settings.cloud.guide.err403.b3")}{" "}
                  <a
                    href="#"
                    onClick={(e) => {
                      e.preventDefault();
                      void api.openExternal(
                        "https://myaccount.google.com/permissions",
                      );
                    }}
                    className="underline"
                  >
                    myaccount.google.com/permissions
                  </a>
                </li>
              </ul>
            </li>
          </ol>
        )}
      </div>
    </div>
  );
}

/** (v1.1.4) Imports the 3 export formats (CSV/TXT/JSON) and
 *  opens a modal for the user to choose what to re-download. Case
/** (v3.5.0) VAS-ACARS importer row.
 *
 *  (v3.5.0 F2 v5) MSFS LOGBOOK.BIN removed: the folder
 *  `%APPDATA%\Microsoft Flight Simulator\LOGBOOK.BIN` no longer exists in
 *  MSFS 2024 (logbook moved to the cloud) and the user reported that the
 *  Simulator button never had data to import. We keep only
 *  VAS-ACARS, which does work consistently with real tracking. */
function MsfsLogbookRow({
  onFeedback,
}: {
  onFeedback: (msg: string | null, tone?: FeedbackTone) => void;
}) {
  // (v3.6.3 fix J2) The import state now lives in the global store:
  // the progress persists when closing and reopening Settings.
  const vasImport = useFlightLogStore((s) => s.vasImport);
  const setVasImport = useFlightLogStore((s) => s.setVasImport);
  const reload = useFlightLogStore((s) => s.reload);
  const reloadAirlines = useFlightLogStore((s) => s.reloadAirlines);
  const importing = !!vasImport?.running;
  const percent = vasImport && vasImport.total > 0
    ? Math.round((vasImport.current / vasImport.total) * 100)
    : 0;

  const onImportVas = async () => {
    console.log("[logbook] VAS-ACARS import clicked");
    // Immediate state set so the button shows 0% even
    // before the first backend event arrives (latency ~50ms).
    setVasImport({ running: true, current: 0, total: 0, phase: "started" });
    onFeedback(t("settings.msfs_logbook.importing"), "info");
    try {
      const vas = await api.vasAcarsImport();
      console.log("[logbook] vas result:", vas);
      if (!vas.sourceDir || vas.candidatesFound === 0) {
        onFeedback(t("settings.msfs_logbook.no_logbook"), "error");
        return;
      }
      onFeedback(
        t("settings.msfs_logbook.vas_success", {
          count: String(vas.importedCount),
          updated: String(vas.updatedCount),
          invalid: String(vas.skippedInvalid),
        }),
      );
      // (v3.6.5 fix L1) Refreshes entries + airlines in parallel. The
      // backend already emits flightlog://changed, but the double fetch here
      // guarantees the UI is ready when the user returns to the
      // FlightBook (without waiting for the event, which is async).
      await Promise.all([reload(), reloadAirlines()]);
    } catch (e) {
      console.error("[logbook] vas import error:", e);
      onFeedback(t("settings.msfs_logbook.error", { message: String(e) }), "error");
      setVasImport(null); // clear the bar on error
    }
  };

  return (
    <div className="rounded-md border border-sf-border bg-sf-surface px-3 py-2.5">
      <div className="flex items-start justify-between gap-3">
        <div className="min-w-0 flex-1">
          <div className="text-xs text-sf-text">
            {t("settings.msfs_logbook.title")}
          </div>
          <p className="mt-0.5 text-[11px] text-sf-muted">
            {t("settings.msfs_logbook.hint")}
          </p>
          {/* (v3.6.3 fix J2) Progress bar under the title.
   It appears only during import; it shows "23/138 (16%)". */}
          {importing && vasImport && (
            <div className="mt-2 space-y-1">
              <div className="flex items-baseline justify-between gap-2 text-[11px]">
                <span className="text-sf-text/90">
                  {vasImport.phase === "done"
                    ? t("settings.msfs_logbook.progress_done")
                    : t("settings.msfs_logbook.progress_label", {
                        current: String(vasImport.current),
                        total: String(vasImport.total),
                      })}
                </span>
                <span className="font-mono tabular-nums text-emerald-300">
                  {percent}%
                </span>
              </div>
              <div className="h-1 w-full overflow-hidden rounded-full bg-sf-raised">
                <div
                  className="h-full rounded-full bg-emerald-500 transition-all duration-200"
                  style={{ width: `${percent}%` }}
                />
              </div>
            </div>
          )}
        </div>
        <div className="flex shrink-0 items-center gap-2">
          <button
            onClick={onImportVas}
            disabled={importing}
            title={t("settings.msfs_logbook.button_vas_hint")}
            className="inline-flex shrink-0 items-center gap-1 rounded-md border border-sf-border bg-sf-surface px-2.5 py-1.5 text-xs text-sf-text/90 hover:border-emerald-500/40 hover:text-emerald-200 disabled:opacity-50"
          >
            {importing ? (
              <Loader2 className="h-3.5 w-3.5 animate-spin" />
            ) : (
              <FileText className="h-3.5 w-3.5" />
            )}
            {importing
              ? `${percent}%`
              : t("settings.msfs_logbook.button_vas")}
          </button>
          <DeleteImportsButton onFeedback={onFeedback} />
        </div>
      </div>
    </div>
  );
}

/** (v3.5.0 F2) "Delete all" button to clean up wrong imports
 *  during VAS-ACARS trial and error. It uses the browser's native `confirm()`
 *  (no custom modal: it is destructive, we want a blocker).
 *  It only deletes `source IN ('vas-acars', 'msfs-logbook')` and NEVER touches
 *  the SimConnect captures (the user's real flights).
 */
function DeleteImportsButton({
  onFeedback,
}: {
  onFeedback: (msg: string | null, tone?: FeedbackTone) => void;
}) {
  const [deleting, setDeleting] = useState(false);
  const reload = useFlightLogStore((s) => s.reload);
  const reloadAirlines = useFlightLogStore((s) => s.reloadAirlines);
  const setSelectedAirline = useFlightLogStore((s) => s.setSelectedAirline);

  const onDelete = async () => {
    if (
      !(await askConfirm(
        t("settings.msfs_logbook.delete_confirm"),
      ))
    ) {
      return;
    }
    setDeleting(true);
    onFeedback(null);
    try {
      const vas = await api.deleteFlightsBySource("vas-acars");
      const msfs = await api.deleteFlightsBySource("msfs-logbook");
      const total = vas.flightsDeleted + msfs.flightsDeleted;
      onFeedback(
        t("settings.msfs_logbook.delete_success", {
          total: String(total),
        }),
      );
      await reload();
      // (v3.6.4 fix K3) Refreshes airlines + clears the selected tag;
      // the chips stayed "ghosts" after deleting everything.
      await reloadAirlines();
      setSelectedAirline(null);
    } catch (e) {
      onFeedback(`${t("common.error")}: ${String(e)}`, "error");
    } finally {
      setDeleting(false);
    }
  };

  return (
    <button
      onClick={onDelete}
      disabled={deleting}
      className="inline-flex shrink-0 items-center gap-1 rounded-md border border-rose-500/30 bg-rose-500/5 px-2.5 py-1.5 text-xs text-rose-300 hover:border-rose-400/50 hover:bg-rose-500/10 hover:text-rose-200 disabled:opacity-50"
      title={t("settings.msfs_logbook.delete_hint")}
    >
      {deleting ? (
        <Loader2 className="h-3.5 w-3.5 animate-spin" />
      ) : (
        <Trash2 className="h-3.5 w-3.5" />
      )}
      {t("settings.msfs_logbook.delete_button")}
    </button>
  );
}

/** (v1.1.4) Imports the 3 export formats (CSV/TXT/JSON) and
 *  opens a modal for the user to choose what to re-download. Use
 *  case: PC format, fresh install, back to the routine
 *  with their previous library. It lives as a lazy modal (`ImportInventoryModal`).
 */
function ImportInventoryRow({
  onFeedback,
}: {
  onFeedback: (msg: string | null, tone?: FeedbackTone) => void;
}) {
  const [pickingFile, setPickingFile] = useState(false);

  const onPick = async () => {
    setPickingFile(true);
    onFeedback(null);
    try {
      const path = await api.pickFilePath([
        { name: t("settings.import.file_filter"), extensions: ["csv", "txt", "json"] },
      ]);
      if (!path) {
        setPickingFile(false);
        return;
      }
      // The handler opens the modal: we dispatch a global event.
      window.dispatchEvent(
        new CustomEvent("msfs-addons:import-inventory", { detail: { path } }),
      );
    } catch (e) {
      onFeedback(`${t("common.error")}: ${String(e)}`, "error");
    } finally {
      setPickingFile(false);
    }
  };

  return (
    <div className="rounded-md border border-sf-border bg-sf-surface px-3 py-2.5">
      <div className="flex items-start justify-between gap-3">
        <div className="min-w-0 flex-1">
          <div className="text-xs text-sf-text">{t("settings.import.title")}</div>
          <p className="mt-0.5 text-[11px] text-sf-muted">
            {t("settings.import.hint")}
          </p>
        </div>
        <button
          onClick={onPick}
          disabled={pickingFile}
          className="inline-flex shrink-0 items-center gap-1 rounded-md border border-sf-border bg-sf-surface px-2.5 py-1.5 text-xs text-sf-text/90 hover:border-brand-500/40 hover:text-brand-200 disabled:opacity-50"
        >
          {pickingFile ? (
            <Loader2 className="h-3.5 w-3.5 animate-spin" />
          ) : (
            <Upload className="h-3.5 w-3.5" />
          )}
          {t("common.import")}…
        </button>
      </div>
    </div>
  );
}

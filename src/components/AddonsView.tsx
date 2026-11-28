import { useEffect, useMemo, useState } from "react";
import {
  Check,
  CheckSquare,
  Cog,
  GitBranch,
  Globe2,
  LayoutGrid,
  List,
  Loader2,
  MoreHorizontal,
  Layers,
  BookOpen,
  Music,
  Package,
  Pencil,
  Plane,
  Palette,
  Power,
  PowerOff,
  RefreshCcw,
  HelpCircle,
  Trash2,
} from "lucide-react";
import type { CommunityPackage, PmdgLivery, FlightsimUpdate } from "../lib/types";
import { useCommunityStore } from "../stores/useCommunityStore";
import { useDispatchStore } from "../stores/useDispatchStore";
import { useFlightsimUpdateStore } from "../stores/useFlightsimUpdateStore";
import { useAppStore } from "../stores/useAppStore";
import { useToastStore } from "../stores/useToastStore";
import { PackageDetailModal } from "./PackageDetailModal";
import { ActiveSetBadge } from "./ActiveSetBadge";
import { AddonBatchBar } from "./AddonBatchBar";
import {
  creatorOptions,
  groupByCreator,
  groupByMonth,
  matchesCreator,
  packageTags,
  readChoice,
  saveChoice,
  tagOptions,
} from "../lib/addonGroups";
import { LinkMapView } from "./LinkMapView";
import {
  derivedType,
  is3rdParty,
  isAddon,
  isAirport,
  looksLikePlaceholderTitle,
  type DerivedType,
} from "../lib/packageType";
import { useThumbnail } from "../lib/thumbnails";
import { disambiguateTitles } from "../lib/displayTitle";
import { ToggleSwitch, usePackageToggle } from "./AddonToggle";
import { AddonFallbackArt } from "./AddonArt";
import { FindSearch } from "./FindSearch";
import { expandVendorQuery } from "../lib/vendorSynonyms";
import { api } from "../lib/tauri";
import { t } from "../lib/i18n";
import { keptNote } from "../lib/packageLinks";
import { TypeChip } from "./TypeChip";
import { openInFlightsimTab } from "../lib/flightsimTab";
import { AddonDocsView } from "./AddonDocsView";
import { AddonSortSelect, LabeledSelect, StarsShown, fmtUpdate } from "./AddonStars";
import { compareAddons, readSort, saveSort, type AddonSort } from "../lib/addonSort";
import { useEscapeLayer } from "../lib/escapeLayers";

/** (v4.29.0) MSFS Marketplace-style pills — 5 clean buckets.
 *  STRICT NO-AIRPORTS: any package classified as SCENERY
 *  (no-airport-mods) falls into SOUND_MISC, it does not pollute the other
 *  categories. REAL airports live exclusively in Map. */
type PillFilter =
  | "ALL"
  | "AIRCRAFT"
  | "LIVERY"
  | "SOUND_MISC"
  | "UTILITIES"
  | "UNCLASSIFIED";

const PILLS: PillFilter[] = ["ALL", "AIRCRAFT", "LIVERY", "SOUND_MISC", "UTILITIES", "UNCLASSIFIED"];
const CATEGORY_KEY = "simfleet.addons.category";
const SORT_KEY = "simfleet.addons.sort";
const GROUP_KEY = "simfleet.addons.group";
const ADDON_GROUPS = ["type", "creator", "date"] as const;
type AddonGroup = (typeof ADDON_GROUPS)[number];

function pillMatches(pill: PillFilter, ty: DerivedType): boolean {
  switch (pill) {
    case "ALL":
      return true;
    case "AIRCRAFT":
      return ty === "AIRCRAFT";
    case "LIVERY":
      return ty === "LIVERY";
    case "SOUND_MISC":
      // Sound packs, VFX, replacements, mods — everything that is not
      // aircraft/livery/utility but IS classified.
      return ty === "MISC" || ty === "SCENERY";
    case "UTILITIES":
      return ty === "INSTRUMENT";
    case "UNCLASSIFIED":
      return ty === "UNKNOWN";
  }
}

/**
 * Non-scenery addons view: aircraft, liveries, instruments,
 * misc, unknown.
 *
 * (v4.25.0) "Control panel" redesign in the style of My Content:
 *   · Metrics row: total addons, active, disabled and
 *     total storage on disk.
 *   · Batch actions: Enable All / Disable All (with confirmation) +
 *     Refresh (Community re-scan).
 *   · Category pills (without Airports — they live in the Map).
 *   · Cards with a physical toggle to turn the addon on/off in the
 *     sim (renames layout.json; cascade via Link Map) + a
 *     metadata button that opens the detail modal.
 *   · Alternative **Link Map** view: dependency graph with
 *     cascade activation (LinkMapView).
 */
export function AddonsView() {
  const allPackages = useCommunityStore((s) => s.packages);
  const detailsFor = useCommunityStore((s) => s.detailsFor);
  const openDetails = useCommunityStore((s) => s.openDetails);
  const updates = useCommunityStore((s) => s.updates);
  // (v6.2.60) Updates of addons downloaded from flightsim.to (folderName → info).
  const flightsimUpdates = useFlightsimUpdateStore((s) => s.updates);
  // (v6.2.72) ALL the addons tracked from flightsim.to → "Hub" (filter).
  const flightsimTracked = useFlightsimUpdateStore((s) => s.tracked);
  const flightsimFolders = useMemo(
    () => new Set(flightsimTracked.map((u) => u.folderName)),
    [flightsimTracked],
  );
  const ackFlightsimUpdate = useFlightsimUpdateStore((s) => s.ackUpdate);
  const openFlightsimUpdate = (u: FlightsimUpdate) => {
    ackFlightsimUpdate(u.folderName); // clears the badge + moves the baseline forward
    openInFlightsimTab(u.link); // (26/10) its page in the Browse flightsim.to tab
  };
  const scanning = useCommunityStore((s) => s.scanning);
  const rescan = useCommunityStore((s) => s.rescan);
  const setManyEnabled = useCommunityStore((s) => s.setManyEnabled);
  const pushToast = useToastStore((s) => s.push);

  const [filter, setFilter] = useState("");
  // (06/11) Creator, tag, grouping and selection for batch editing.
  const [creator, setCreator] = useState("");
  const [tag, setTag] = useState("");
  const [groupBy, setGroupBy] = useState<AddonGroup>(() => readChoice(GROUP_KEY, ADDON_GROUPS, "type"));
  const [selected, setSelected] = useState<Set<string> | null>(null);
  // (03/11) View cleanup: opens in a category, the last one you used.
  const [typeFilter, setTypeFilter] = useState<PillFilter>(() => {
    try {
      const saved = localStorage.getItem(CATEGORY_KEY);
      return PILLS.includes(saved as PillFilter) ? (saved as PillFilter) : "AIRCRAFT";
    } catch {
      return "AIRCRAFT";
    }
  });
  useEffect(() => {
    try {
      localStorage.setItem(CATEGORY_KEY, typeFilter);
    } catch {
      // localStorage full: it stays in memory.
    }
  }, [typeFilter]);
  const [menu, setMenu] = useState(false);
  // (04/11) Stage 9: sort by name, date or stars.
  const [sort, setSortState] = useState<AddonSort>(() => readSort(SORT_KEY));
  const setSort = (s: AddonSort) => {
    setSortState(s);
    saveSort(SORT_KEY, s);
  };
  // (v6.2.72) flightsim.to Hub: when turned on, the grid shows ONLY the
  // addons you downloaded from flightsim.to (tracked), with their update status.
  const [flightsimOnly, setFlightsimOnly] = useState(false);
  // (v4.33.0) Active result of the grid's find-in-page (1-based).
  const [searchActive, setSearchActive] = useState(1);
  // (v4.27.0) Active view: the Link Map is now the default view
  // (user request), persistent between sessions. The pills and
  // the search box are ONLY shown when the view is grid (the Link Map
  // has its own search/Manage Links on the canvas).
  // (Redesign F3) + "list" view (table as in the mockup).
  const [view, setView] = useState<"grid" | "list" | "linkmap" | "docs">(() => {
    try {
      const saved = localStorage.getItem("simfleet.addons.view");
      return saved === "grid" || saved === "list" || saved === "docs" ? saved : "linkmap";
    } catch {
      return "linkmap";
    }
  });
  useEffect(() => {
    try {
      localStorage.setItem("simfleet.addons.view", view);
    } catch {
      // localStorage full — the state lives in memory anyway.
    }
  }, [view]);

  // (v6.2.27 / R4) The Ctrl+K palette can jump here with a
  // preloaded filter (name/ICAO of an installed package). We consume it
  // once: we force the grid view (where the search box lives), set the
  // filter and clear the seed so as not to re-apply it.
  const addonsSeed = useAppStore((s) => s.addonsSeedFilter);
  const clearAddonsSeed = useAppStore((s) => s.clearAddonsSeed);
  useEffect(() => {
    if (addonsSeed == null) return;
    setView((v) => (v === "linkmap" || v === "docs" ? "grid" : v));
    setFilter(addonsSeed);
    setTypeFilter("ALL");
    setSearchActive(1);
    clearAddonsSeed();
  }, [addonsSeed, clearAddonsSeed]);
  // (v4.25.0) Pending confirmation of a batch (null = none).
  const [confirmBatch, setConfirmBatch] = useState<"enable" | "disable" | null>(
    null,
  );
  const [batchBusy, setBatchBusy] = useState(false);
  useEscapeLayer(() => {
    if (!batchBusy) setConfirmBatch(null);
  }, confirmBatch !== null);
  useEscapeLayer(() => setMenu(false), menu);
  // (v5.0.0 N4) Does the batch also include the airports? The Link Map
  // shows aircraft AND airports, so Enable/Disable All must
  // be able to reach them (in the grid the airports are not listed).
  const [batchInclAirports, setBatchInclAirports] = useState(false);

  // We exclude sceneries — they belong to MapView. What remains is
  // AIRCRAFT, LIVERY (derived), INSTRUMENT, MISC, UNKNOWN.
  // (v4.26.0) Duplicate titles (generic manifest: two
  // "737-800", several "Liveries") are disambiguated with a suffix
  // derived from the folder — the same displayTitle is used in the grid and
  // in the Link Map.
  const addons = useMemo(() => {
    const base = allPackages.filter(isAddon);
    const display = disambiguateTitles(base);
    return base.map((p) => ({
      p: display.has(p.folderName)
        ? { ...p, title: display.get(p.folderName)! }
        : p,
      t: derivedType(p),
    }));
  }, [allPackages]);

  // (v4.33.0) Installed airports — the Link Map shows them in a
  // separate zone grouped by country (they are also still in the scenery Map).
  const airports = useMemo(
    () => allPackages.filter(isAirport),
    [allPackages],
  );

  // (v6.2.72) Hub items for flightsim.to: ALL the tracked packages,
  // INCLUDING airports (which the normal grid excludes). Without this, a
  // scenery downloaded from flightsim.to did not show up when filtering.
  const flightsimItems = useMemo(() => {
    const base = allPackages.filter((p) => flightsimFolders.has(p.folderName));
    const display = disambiguateTitles(base);
    return base.map((p) => ({
      p: display.has(p.folderName)
        ? { ...p, title: display.get(p.folderName)! }
        : p,
      t: derivedType(p),
    }));
  }, [allPackages, flightsimFolders]);

  const counts = useMemo(() => {
    const m = new Map<DerivedType, number>();
    for (const { t } of addons) m.set(t, (m.get(t) ?? 0) + 1);
    return m;
  }, [addons]);

  // Types present in canonical order.
  const presentTypes = useMemo<DerivedType[]>(() => {
    const order: DerivedType[] = [
      "AIRCRAFT",
      "LIVERY",
      "INSTRUMENT",
      "MISC",
      "UNKNOWN",
    ];
    return order.filter((t) => (counts.get(t) ?? 0) > 0);
  }, [counts]);

  // (03/11) A category without addons opens «All»: never an empty screen.
  useEffect(() => {
    if (addons.length > 0 && typeFilter !== "ALL" && !addons.some(({ t }) => pillMatches(typeFilter, t))) {
      setTypeFilter("ALL");
    }
  }, [addons, typeFilter]);

  // (v4.25.0) Global metrics of the panel. Storage = sum of bytes of
  // all the non-scenery addons; enabled treats undefined (demo)
  // as active.
  const metrics = useMemo(() => {
    let enabled = 0;
    let bytes = 0;
    for (const { p } of addons) {
      if (p.enabled !== false) enabled += 1;
      bytes += p.sizeBytes ?? 0;
    }
    return {
      total: addons.length,
      enabled,
      disabled: addons.length - enabled,
      bytes,
    };
  }, [addons]);

  const visible = useMemo(() => {
    const q = filter.trim().toLowerCase();
    // (v4.32.0) Vendor synonyms: the user types "fenix" but
    // the folders/manifests use "fnx"; "flybywire" vs "fbw"; etc. Without
    // this, searching "fenix" only matched the base aircraft (title "Fenix
    // Airbus A320") and NOT its liveries (folder "fnx-aircraft-320-…").
    const expanded = expandVendorQuery(q);
    // Source: with the flightsim.to Hub active we use EVERYTHING tracked
    // (includes airports); otherwise, the normal set of addons.
    const source = flightsimOnly ? flightsimItems : addons;
    // (03/11) The Link Map has no categories: its batch actions apply to everything.
    const pill = view === "linkmap" ? "ALL" : typeFilter;
    const compare = compareAddons(sort);
    return source
      .filter(({ p, t }) => {
        if (!pillMatches(pill, t)) return false;
        if (creator && !matchesCreator(p, creator)) return false;
        if (tag && !packageTags(p).includes(tag)) return false;
        if (!q) return true;
        const hay = `${p.title} ${p.creator ?? ""} ${p.folderName}`.toLowerCase();
        return expanded.some((term) => hay.includes(term));
      })
      .sort((a, b) => compare(a.p, b.p));
  }, [addons, flightsimItems, filter, typeFilter, flightsimOnly, view, sort, creator, tag]);

  // (06/11) Other groups; «Type» is the usual one, further below.
  const sections = useMemo(() => {
    const own = ({ p }: { p: CommunityPackage }) => p;
    if (groupBy === "creator") return groupByCreator(visible, own);
    if (groupBy === "date") return groupByMonth(visible, own);
    return null;
  }, [groupBy, visible]);
  const plainPackages = useMemo(() => addons.map(({ p }) => p), [addons]);
  const creatorChoices = useMemo(() => creatorOptions(plainPackages), [plainPackages]);
  const tagChoices = useMemo(() => tagOptions(plainPackages), [plainPackages]);
  const openItem = (folder: string) => {
    if (!selected) {
      openDetails(folder);
      return;
    }
    const next = new Set(selected);
    if (!next.delete(folder)) next.add(folder);
    setSelected(next);
  };

  // (v4.33.0) Find-in-page navigation: advances the active result
  // (with wrap) and scrolls to that card. The cards carry
  // data-folder=<folderName> to locate them in the DOM.
  const stepSearch = (delta: number) => {
    const total = visible.length;
    if (total === 0) return;
    const next = ((searchActive - 1 + delta + total) % total) + 1;
    setSearchActive(next);
    const folder = visible[next - 1]?.p.folderName;
    if (folder) {
      requestAnimationFrame(() => {
        const el = document.querySelector(
          `[data-addon-card="${CSS.escape(folder)}"]`,
        );
        el?.scrollIntoView({ behavior: "smooth", block: "center" });
      });
    }
  };

  // (v4.25.0) Batch Enable/Disable on the VISIBLE addons (what
  // the current filter shows is what gets touched — predictable).
  const runBatch = async (enabled: boolean) => {
    setBatchBusy(true);
    try {
      const folders = visible.map(({ p }) => p.folderName);
      if (batchInclAirports) {
        for (const a of airports) {
          if (!folders.includes(a.folderName)) folders.push(a.folderName);
        }
      }
      const report = await setManyEnabled(folders, enabled);
      pushToast({
        kind: report.failed.length > 0 ? "error" : "success",
        title: enabled
          ? t("addons.batch.enabled_toast", { n: report.changed.length })
          : t("addons.batch.disabled_toast", { n: report.changed.length }),
        message:
          report.failed.length > 0
            ? t("addons.batch.failed_toast", { n: report.failed.length })
            : undefined,
      });
    } catch (e) {
      pushToast({ kind: "error", title: t("addons.toggle.error"), message: String(e) });
    } finally {
      setBatchBusy(false);
      setConfirmBatch(null);
    }
  };

  // Group by type when there is no active type filter. In each
  // group the chosen order is respected, which `visible` already carries.
  const grouped = useMemo(() => {
    const m = new Map<DerivedType, { p: CommunityPackage; t: DerivedType }[]>();
    for (const item of visible) {
      const arr = m.get(item.t) ?? [];
      arr.push(item);
      m.set(item.t, arr);
    }
    return m;
  }, [visible]);

  const detailsPkg = useMemo(
    () => allPackages.find((p) => p.folderName === detailsFor) ?? null,
    [allPackages, detailsFor],
  );
  const detailsUpdate = useMemo(
    () =>
      detailsFor
        ? updates.find((u) => u.folderName === detailsFor) ?? null
        : null,
    [updates, detailsFor],
  );

  return (
    /* (v4.29.0) Full-height flex column: fixed header on top + body
       scrollable internally (overflow-y-auto on the cards/graph
       wrapper). The app's body does NOT scroll — the wheel over
       Addons moves only the grid/canvas, not the whole app. */
    <div className="flex h-full flex-col gap-3 overflow-hidden">
      {/* (Redesign F3) Header: title + metrics on the left, batch actions
          and view selector on the right. Below, in a single row,
          the type filters and the search box (Grid/List only: the Link Map
          has its own search box on the canvas). */}
      <header className="shrink-0 space-y-2.5">
        <BrokenLinksNotice />
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="min-w-0">
            <h1 className="text-xl font-semibold tracking-tight text-sf-text">
              {t("addons.title")}
            </h1>
            {/* (03/11) The figures, in one line under the title. */}
            <p className="mt-0.5 truncate text-sm text-sf-muted">
              {metrics.total} {t("addons.metrics.addons")} · {metrics.enabled} {t("addons.metrics.enabled")} ·{" "}
              {metrics.disabled} {t("addons.metrics.disabled")} · {formatStorage(metrics.bytes)} {t("addons.metrics.storage")}
            </p>
            <ActiveSetBadge className="mt-0.5" />
          </div>

          <div className="flex flex-wrap items-center gap-2">
            {/* (v4.33.0) Search find-in-page. Current/total counter + arrows
                that scroll to the next/previous card/row. */}
            {(view === "grid" || view === "list") && (
              <FindSearch
                value={filter}
                onChange={(v) => {
                  setFilter(v);
                  setSearchActive(1);
                }}
                total={visible.length}
                active={visible.length === 0 ? 0 : searchActive}
                onPrev={() => stepSearch(-1)}
                onNext={() => stepSearch(1)}
                onClose={() => setFilter("")}
              />
            )}

            {/* (v4.25.0 · Redesign F3) View selector Grid / List / Link Map. */}
            <div
              data-tour-id="addons-view-switch"
              className="flex shrink-0 overflow-hidden rounded-lg border border-sf-border bg-sf-surface p-0.5"
            >
              <ViewModeButton
                active={view === "grid"}
                onClick={() => setView("grid")}
                icon={<LayoutGrid className="h-3.5 w-3.5" />}
                label={t("addons.view.grid")}
              />
              <ViewModeButton
                active={view === "list"}
                onClick={() => setView("list")}
                icon={<List className="h-3.5 w-3.5" />}
                label={t("addons.view.list")}
              />
              <ViewModeButton
                active={view === "linkmap"}
                onClick={() => setView("linkmap")}
                icon={<GitBranch className="h-3.5 w-3.5" />}
                label={t("addons.view.linkmap")}
              />
              <ViewModeButton
                active={view === "docs"}
                onClick={() => setView("docs")}
                icon={<BookOpen className="h-3.5 w-3.5" />}
                label={t("addons.view.docs")}
              />
            </div>

            {/* Batch actions: they operate on the visible addons. */}
            <div data-tour-id="addons-batch" className="relative shrink-0">
              <button
                onClick={() => setMenu((m) => !m)}
                aria-label={t("addons.more")}
                title={t("addons.more")}
                className="flex h-8 w-8 items-center justify-center rounded-lg border border-sf-border bg-sf-surface text-sf-muted hover:text-sf-text"
              >
                {scanning || batchBusy ? <Loader2 className="h-4 w-4 animate-spin" /> : <MoreHorizontal className="h-4 w-4" />}
              </button>
              {menu && (
                <>
                  <div className="fixed inset-0 z-40" onClick={() => setMenu(false)} />
                  <div className="absolute right-0 top-full z-50 mt-1.5 w-48 overflow-hidden rounded-xl border border-sf-border bg-sf-surface p-1 shadow-2xl">
                    <button
                      onClick={() => {
                        setMenu(false);
                        setBatchInclAirports(view === "linkmap");
                        setConfirmBatch("enable");
                      }}
                      disabled={batchBusy || visible.length === 0 || view === "docs"}
                      className="flex w-full items-center gap-2 rounded-lg px-2.5 py-1.5 text-left text-xs font-medium text-emerald-300 hover:bg-emerald-500/10 disabled:opacity-50"
                    >
                      <Power className="h-3.5 w-3.5" />
                      {t("addons.batch.enable_all")}
                    </button>
                    <button
                      onClick={() => {
                        setMenu(false);
                        setBatchInclAirports(view === "linkmap");
                        setConfirmBatch("disable");
                      }}
                      disabled={batchBusy || visible.length === 0 || view === "docs"}
                      className="flex w-full items-center gap-2 rounded-lg px-2.5 py-1.5 text-left text-xs font-medium text-sf-muted hover:bg-rose-500/10 hover:text-rose-300 disabled:opacity-50"
                    >
                      <PowerOff className="h-3.5 w-3.5" />
                      {t("addons.batch.disable_all")}
                    </button>
                    {(view === "grid" || view === "list") && (
                      <button
                        onClick={() => {
                          setMenu(false);
                          setSelected(new Set());
                        }}
                        className="flex w-full items-center gap-2 rounded-lg px-2.5 py-1.5 text-left text-xs font-medium text-sf-text hover:bg-sf-raised"
                      >
                        <CheckSquare className="h-3.5 w-3.5" />
                        {t("addons.select.menu")}
                      </button>
                    )}
                    <button
                      onClick={() => {
                        setMenu(false);
                        void rescan();
                      }}
                      disabled={scanning}
                      className="flex w-full items-center gap-2 rounded-lg px-2.5 py-1.5 text-left text-xs font-medium text-sky-300 hover:bg-sky-500/10 disabled:opacity-50"
                    >
                      <RefreshCcw className="h-3.5 w-3.5" />
                      {t("addons.batch.refresh")}
                    </button>
                    {/* (03/11) Stage 7: sets, restore and «Never turn off». */}
                    <button
                      onClick={() => {
                        setMenu(false);
                        useDispatchStore.getState().openSets();
                      }}
                      className="flex w-full items-center gap-2 rounded-lg border-t border-sf-border px-2.5 py-1.5 text-left text-xs font-medium text-sf-text hover:bg-sf-raised"
                    >
                      <Layers className="h-3.5 w-3.5" />
                      {t("dispatch.menu.sets")}
                    </button>
                  </div>
                </>
              )}
            </div>
          </div>
        </div>

        {/* (v4.25.0) Category pills — All / Aircraft / Liveries /
            Utilities / Others. WITHOUT Airports (they live in the scenery Map).
            (v4.27.0) Only outside the Link Map: the graph focuses on
            relationships, not on type filters. */}
        {(view === "grid" || view === "list") && (
          <div className="flex flex-wrap items-center gap-2">
            <div className="flex w-full min-w-0 flex-wrap gap-1.5">
              <TypeChip
                active={typeFilter === "ALL"}
                onClick={() => setTypeFilter("ALL")}
                icon={<Package className="h-3.5 w-3.5" />}
                label={t("addons.chip.all")}
                count={addons.length}
              />
              <TypeChip
                active={typeFilter === "AIRCRAFT"}
                onClick={() => setTypeFilter("AIRCRAFT")}
                icon={<Plane className="h-3.5 w-3.5" />}
                label={t("addons.chip.aircraft")}
                count={counts.get("AIRCRAFT") ?? 0}
              />
              <TypeChip
                active={typeFilter === "LIVERY"}
                onClick={() => setTypeFilter("LIVERY")}
                icon={<Palette className="h-3.5 w-3.5" />}
                label={t("addons.chip.liveries")}
                count={counts.get("LIVERY") ?? 0}
              />
              <TypeChip
                active={typeFilter === "SOUND_MISC"}
                onClick={() => setTypeFilter("SOUND_MISC")}
                icon={<Music className="h-3.5 w-3.5" />}
                label={t("addons.chip.sound_misc")}
                count={(counts.get("MISC") ?? 0) + (counts.get("SCENERY") ?? 0)}
              />
              <TypeChip
                active={typeFilter === "UTILITIES"}
                onClick={() => setTypeFilter("UTILITIES")}
                icon={<Cog className="h-3.5 w-3.5" />}
                label={t("addons.chip.utilities")}
                count={counts.get("INSTRUMENT") ?? 0}
              />
              <TypeChip
                active={typeFilter === "UNCLASSIFIED"}
                onClick={() => setTypeFilter("UNCLASSIFIED")}
                icon={<HelpCircle className="h-3.5 w-3.5" />}
                label={t("addons.chip.unclassified")}
                count={counts.get("UNKNOWN") ?? 0}
              />
              {/* (v6.2.72) flightsim.to Hub: filters to what you downloaded from there.
                  (v7.2.1) We base the chip on the items ACTUALLY installed
                  (flightsimItems), not on the number of tracked rows: if a row ended up
                  orphaned (the addon was uninstalled outside the app) the filter cannot
                  show it → before, the chip said "2" but the grid came out empty. */}
              {flightsimItems.length > 0 && (
                <>
                  <span className="mx-0.5 h-5 w-px self-center bg-sf-border" aria-hidden />
                  <button
                    onClick={() => setFlightsimOnly((v) => !v)}
                    title={t("addons.fsto.tooltip")}
                    className={`inline-flex items-center gap-1.5 rounded-full border px-3 py-1 text-xs transition-colors ${
                      flightsimOnly
                        ? "border-sky-500 bg-sky-500/15 text-sky-100"
                        : "border-sf-border bg-sf-surface text-sf-text/90 hover:bg-sf-raised"
                    }`}
                  >
                    <Globe2 className="h-3.5 w-3.5 text-sky-400" />
                    flightsim.to
                    <span
                      className={`ml-0.5 rounded-full px-1.5 text-[11px] font-medium ${
                        flightsimOnly ? "bg-sky-500/30 text-sky-100" : "bg-sf-raised text-sf-muted"
                      }`}
                    >
                      {flightsimItems.length}
                    </span>
                  </button>
                </>
              )}
            </div>
            <div className="ml-auto flex flex-wrap items-center gap-x-3 gap-y-1.5">
              <LabeledSelect
                label={t("addons.filter.creator")}
                value={creator}
                onChange={setCreator}
                options={[{ value: "", label: t("addons.filter.all") }, ...creatorChoices]}
              />
              {tagChoices.length > 0 && (
                <LabeledSelect
                  label={t("addons.filter.tag")}
                  value={tag}
                  onChange={setTag}
                  options={[{ value: "", label: t("addons.filter.all_tags") }, ...tagChoices]}
                />
              )}
              <LabeledSelect
                label={t("addons.group.label")}
                value={groupBy}
                onChange={(value) => {
                  setGroupBy(value as AddonGroup);
                  saveChoice(GROUP_KEY, value);
                }}
                options={ADDON_GROUPS.map((g) => ({ value: g, label: t(`addons.group.${g}`) }))}
              />
              <AddonSortSelect value={sort} onChange={setSort} />
            </div>
          </div>
        )}
        {selected && (view === "grid" || view === "list") && (
          <AddonBatchBar
            selected={selected}
            visible={visible.map(({ p }) => p)}
            onChange={setSelected}
            onClose={() => setSelected(null)}
          />
        )}
      </header>

      {/* (v4.29.0) Scrollable body: in grid mode the cards can
          be many (~300) and need INTERNAL vertical scroll; in
          Link Map the canvas fills the space with no scroll. */}
      <div className={`min-h-0 flex-1 ${view !== "linkmap" ? "overflow-y-auto pr-1" : "overflow-hidden"}`}>
      {view === "linkmap" ? (
        <LinkMapView addons={addons} airports={airports} />
      ) : view === "docs" ? (
        <AddonDocsView />
      ) : (
        <>
          {/* (v6.2.72) flightsim.to Hub: summary when the filter is on. */}
          {flightsimOnly && (
            <div className="mb-3 flex items-center gap-3 rounded-lg border border-sky-500/20 bg-sky-500/5 px-4 py-2 text-xs text-sf-text/90">
              <Globe2 className="h-4 w-4 shrink-0 text-sky-400" />
              <span>
                {t("addons.fsto.summary", {
                  n: String(flightsimFolders.size),
                  u: String(flightsimUpdates.size),
                })}
              </span>
            </div>
          )}
          {visible.length === 0 ? (
            <EmptyState
              hasAny={addons.length > 0}
              hasFilter={!!filter || typeFilter !== "ALL" || flightsimOnly || !!creator || !!tag}
            />
          ) : sections ? (
            <div className="space-y-5">
              {sections.map((s) => (
                <section key={s.key}>
                  <h3 className="mb-2 inline-flex items-center gap-2 text-[11px] font-semibold uppercase tracking-wider text-sf-muted">
                    {s.label}
                    <span className="rounded-full bg-sf-raised px-2 py-0.5 text-[10px] font-medium text-sf-muted">
                      {s.items.length}
                    </span>
                  </h3>
                  <ItemsView
                    mode={view}
                    items={s.items}
                    updates={updates}
                    flightsimUpdates={flightsimUpdates}
                    onFlightsimUpdate={openFlightsimUpdate}
                    onOpen={openItem}
                    selected={selected}
                  />
                </section>
              ))}
            </div>
          ) : typeFilter !== "ALL" || filter.trim() !== "" || flightsimOnly ? (
            // Flat list — the user already filtered, we do not group.
            <ItemsView
              mode={view}
              items={visible}
              updates={updates}
              flightsimUpdates={flightsimUpdates}
              onFlightsimUpdate={openFlightsimUpdate}
              onOpen={openItem}
              selected={selected}
            />
          ) : (
            // Grouped by type with headers.
            <div className="space-y-5">
              {presentTypes.map((t) => {
                const items = grouped.get(t) ?? [];
                if (items.length === 0) return null;
                return (
                  <section key={t}>
                    <h3 className="mb-2 inline-flex items-center gap-2 text-[11px] font-semibold uppercase tracking-wider text-sf-muted">
                      {typeIcon(t)}
                      {typeLabel(t)}
                      <span className="rounded-full bg-sf-raised px-2 py-0.5 text-[10px] font-medium text-sf-muted normal-case tracking-normal">
                        {items.length}
                      </span>
                    </h3>
                    <ItemsView
                      mode={view}
                      items={items}
                      updates={updates}
                      flightsimUpdates={flightsimUpdates}
                      onFlightsimUpdate={openFlightsimUpdate}
                      onOpen={openItem}
                      selected={selected}
                    />
                  </section>
                );
              })}
            </div>
          )}

          {/* (v3.0.0 / v3.1.0 / v3.1.3) Aircraft Liveries section —
              dedicated scan of `*-aircraft-*` packages (PMDG + Fenix +
              iniBuilds + FlyByWire…) with parsing of aircraft.cfg.
              Receives the header's global search filter.
              v3.1.3: it is ONLY shown when typeFilter is "ALL" or
              "LIVERY". Before it also appeared with AIRCRAFT / MISC /
              UNKNOWN selected, which the user reported as
              "it sneaks into all the filters". */}
          {(typeFilter === "ALL" || typeFilter === "LIVERY") && (
            <AircraftLiveriesSection filter={filter} />
          )}
        </>
      )}
      </div>

      {detailsPkg && (
        <PackageDetailModal
          pkg={detailsPkg}
          update={detailsUpdate}
          onClose={() => openDetails(null)}
        />
      )}

      {/* (v4.25.0) Batch confirmation — turning N addons off/on at
          once touches Community's filesystem; it deserves an "are you sure?". */}
      {confirmBatch && (
        <div role="dialog" aria-modal="true"
          className="fixed inset-0 z-50 flex items-center justify-center bg-slate-950/70 backdrop-blur-sm"
          onClick={() => !batchBusy && setConfirmBatch(null)}
        >
          <div
            onClick={(e) => e.stopPropagation()}
            className="w-[min(420px,calc(100vw-2rem))] rounded-xl border border-sf-border bg-sf-bg p-5 shadow-2xl ring-1 ring-sf-border"
          >
            <h3 className="text-sm font-semibold text-sf-text">
              {confirmBatch === "enable"
                ? t("addons.batch.confirm_enable.title", {
                    n: visible.length + (batchInclAirports ? airports.length : 0),
                  })
                : t("addons.batch.confirm_disable.title", {
                    n: visible.length + (batchInclAirports ? airports.length : 0),
                  })}
            </h3>
            <p className="mt-2 text-xs text-sf-muted">
              {confirmBatch === "enable"
                ? t("addons.batch.confirm_enable.body")
                : t("addons.batch.confirm_disable.body")}
            </p>
            {/* (v5.0.0 N4) Option to also include the airports. */}
            {airports.length > 0 && (
              <label className="mt-3 flex cursor-pointer items-center gap-2 rounded-md border border-sf-border bg-sf-surface px-3 py-2 text-xs text-sf-text/90">
                <input
                  type="checkbox"
                  checked={batchInclAirports}
                  onChange={(e) => setBatchInclAirports(e.target.checked)}
                  disabled={batchBusy}
                  className="h-3.5 w-3.5 accent-emerald-500"
                />
                {t("addons.batch.include_airports", { n: airports.length })}
              </label>
            )}
            <div className="mt-4 flex justify-end gap-2">
              <button
                onClick={() => setConfirmBatch(null)}
                disabled={batchBusy}
                className="rounded-md border border-sf-border px-3 py-1.5 text-xs text-sf-text hover:bg-sf-raised disabled:opacity-50"
              >
                {t("common.cancel")}
              </button>
              <button
                onClick={() => void runBatch(confirmBatch === "enable")}
                disabled={batchBusy}
                className={`inline-flex items-center gap-1.5 rounded-md px-3 py-1.5 text-xs font-medium disabled:opacity-50 ${
                  confirmBatch === "enable"
                    ? "bg-emerald-500 text-emerald-950 hover:bg-emerald-400"
                    : "bg-rose-500 text-rose-950 hover:bg-rose-400"
                }`}
              >
                {batchBusy ? (
                  <Loader2 className="h-3 w-3 animate-spin" />
                ) : confirmBatch === "enable" ? (
                  <Power className="h-3 w-3" />
                ) : (
                  <PowerOff className="h-3 w-3" />
                )}
                {t("common.confirm")}
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}

/** (v4.25.0) Formats bytes as human storage (GB with 2 decimals
 *  like "205.86 GB", MB for small totals). */
export function formatStorage(bytes: number): string {
  const gb = bytes / 1_000_000_000;
  if (gb >= 1) return `${gb.toFixed(2)} GB`;
  return `${(bytes / 1_000_000).toFixed(0)} MB`;
}

// ----------------------------------------------------------------------------
// Aircraft Liveries section (v3.0.0 / v3.1.0)
// ----------------------------------------------------------------------------

/** Map of vendor → friendly label + accent color. */
function vendorLabel(vendor: string): { name: string; tone: string } {
  switch (vendor) {
    case "pmdg":
      return { name: "PMDG", tone: "text-amber-300" };
    case "fnx":
      return { name: "Fenix", tone: "text-sky-300" };
    case "inibuilds":
      return { name: "iniBuilds", tone: "text-emerald-300" };
    case "fbw":
      return { name: "FlyByWire", tone: "text-violet-300" };
    case "aerosoft":
      return { name: "Aerosoft", tone: "text-rose-300" };
    case "headwind":
      return { name: "Headwind", tone: "text-orange-300" };
    case "leonardo":
      return { name: "Leonardo", tone: "text-purple-300" };
    case "dc-designs":
      return { name: "DC Designs", tone: "text-cyan-300" };
    case "justflight":
      return { name: "JustFlight", tone: "text-lime-300" };
    default:
      return {
        name: vendor.charAt(0).toUpperCase() + vendor.slice(1),
        tone: "text-sf-text/90",
      };
  }
}

function modelLabel(vendor: string, m: string): string {
  // Known PMDG models.
  const pmdgMap: Record<string, string> = {
    "738": "737-800",
    "739": "737-900",
    "77er": "777-200ER",
    "77w": "777-300ER",
    "77f": "777F",
    "744": "747-400",
    "748": "747-8",
  };
  if (vendor === "pmdg" && pmdgMap[m]) return pmdgMap[m];
  if (vendor === "fnx" && m === "320") return "A320";
  if (vendor === "inibuilds" && m === "a350") return "A350";
  if (vendor === "fbw" && m === "a32nx") return "A32NX";
  return m.toUpperCase();
}


function AircraftLiveriesSection({ filter }: { filter: string }) {
  const [liveries, setLiveries] = useState<PmdgLivery[] | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // (v3.2.0) Expanded state PER VENDOR — each with its own
  // toggle. Default all collapsed on load so as not to flood the UI.
  const [expandedVendors, setExpandedVendors] = useState<Set<string>>(
    new Set(),
  );

  useEffect(() => {
    let cancelled = false;
    setLoading(true);
    api
      .listPmdgLiveries()
      .then((data) => {
        if (cancelled) return;
        setLiveries(data);
        // Auto-expand the first vendor with liveries so the
        // user sees content on first paint.
        const firstVendor = data[0]?.vendor;
        if (firstVendor) {
          setExpandedVendors(new Set([firstVendor]));
        }
        setLoading(false);
      })
      .catch((e) => {
        if (cancelled) return;
        setError(String(e));
        setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, []);

  // Applies the header's global filter on the liveries.
  const q = filter.trim().toLowerCase();
  const filtered = useMemo(() => {
    if (!liveries) return [] as PmdgLivery[];
    if (!q) return liveries;
    return liveries.filter((l) =>
      [
        l.title,
        l.airline,
        l.tailNumber,
        l.variation,
        l.texture,
        l.packageFolder,
        l.vendor,
        l.model,
        `${vendorLabel(l.vendor).name} ${modelLabel(l.vendor, l.model)}`,
      ]
        .filter(Boolean)
        .some((s) => s!.toLowerCase().includes(q)),
    );
  }, [liveries, q]);

  if (loading) {
    return (
      <section className="rounded-xl border border-sf-border bg-sf-surface px-4 py-8 text-center text-xs text-sf-muted">
        {t("addons.liveries.scanning")}
      </section>
    );
  }
  if (error) {
    return (
      <section className="rounded-xl border border-rose-500/30 bg-rose-500/10 px-4 py-3 text-xs text-rose-200">
        {t("addons.liveries.scan_error", { error })}
      </section>
    );
  }
  if (!liveries || liveries.length === 0) {
    return null;
  }
  if (q && filtered.length === 0) {
    return null;
  }

  // (v3.2.0) Group by VENDOR — each vendor its own collapse. Before,
  // everything was in a single "Aircraft Liveries" collapse. Now an
  // independent collapse per vendor (PMDG Liveries / Fenix Liveries / etc.)
  // with the vendor's models inside.
  const byVendor = new Map<string, PmdgLivery[]>();
  for (const l of filtered) {
    const arr = byVendor.get(l.vendor) ?? [];
    arr.push(l);
    byVendor.set(l.vendor, arr);
  }
  const vendorEntries = Array.from(byVendor.entries()).sort(([a], [b]) =>
    vendorLabel(a).name.localeCompare(vendorLabel(b).name),
  );

  const toggleVendor = (vendor: string) => {
    setExpandedVendors((prev) => {
      const next = new Set(prev);
      if (next.has(vendor)) next.delete(vendor);
      else next.add(vendor);
      return next;
    });
  };

  return (
    <div className="space-y-3">
      {vendorEntries.map(([vendor, items]) => {
        const v = vendorLabel(vendor);
        const isOpen = expandedVendors.has(vendor);
        // Subgroups by model within each vendor.
        const byModel = new Map<string, PmdgLivery[]>();
        for (const l of items) {
          const arr = byModel.get(l.model) ?? [];
          arr.push(l);
          byModel.set(l.model, arr);
        }
        return (
          <section
            key={vendor}
            className="rounded-xl border border-sf-border bg-sf-surface"
          >
            <header
              className="flex cursor-pointer items-center gap-2 border-b border-sf-border px-4 py-3 hover:bg-sf-surface"
              onClick={() => toggleVendor(vendor)}
            >
              <Plane className={`h-4 w-4 ${v.tone}`} />
              <h3 className={`text-sm font-semibold ${v.tone}`}>
                {v.name} Liveries
              </h3>
              <span className="rounded-full bg-sf-raised px-2 py-0.5 text-[10px] font-medium text-sf-muted">
                {items.length}
              </span>
              <span className="ml-auto text-[11px] text-sf-muted">
                {isOpen ? t("addons.liveries.collapse") : t("addons.liveries.expand")}
              </span>
            </header>
            {isOpen && (
              <div className="space-y-5 p-4">
                {Array.from(byModel.entries())
                  .sort(([a], [b]) => a.localeCompare(b))
                  .map(([model, modelItems]) => (
                    <div key={model}>
                      <h4 className="mb-2 inline-flex items-center gap-2 text-[11px] font-semibold uppercase tracking-wider text-sf-muted">
                        {modelLabel(vendor, model)}
                        <span className="rounded-full bg-sf-raised px-2 py-0.5 text-[10px] font-medium text-sf-muted normal-case tracking-normal">
                          {modelItems.length}
                        </span>
                      </h4>
                      <ul className="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-3 xl:grid-cols-4 2xl:grid-cols-5 min-[1900px]:grid-cols-6 min-[2400px]:grid-cols-7">
                        {modelItems.map((liv, idx) => (
                          <LiveryCard
                            key={`${liv.title}-${idx}`}
                            liv={liv}
                            onUninstalled={(folder) =>
                              setLiveries(
                                (prev) =>
                                  prev?.filter(
                                    (l) => l.packageFolder !== folder,
                                  ) ?? null,
                              )
                            }
                          />
                        ))}
                      </ul>
                    </div>
                  ))}
              </div>
            )}
          </section>
        );
      })}
    </div>
  );
}

function LiveryCard({
  liv,
  onUninstalled,
}: {
  liv: PmdgLivery;
  onUninstalled: (packageFolder: string) => void;
}) {
  const pushToast = useToastStore((s) => s.push);
  const rescan = useCommunityStore((s) => s.rescan);
  const [confirming, setConfirming] = useState(false);
  const [busy, setBusy] = useState(false);

  const doUninstall = async () => {
    setBusy(true);
    try {
      const report = await api.uninstallCommunityPackage(liv.packageFolder);
      pushToast({ kind: "success", title: t("livery.uninstall.ok"), message: keptNote(report), ttlMs: 2500 });
      onUninstalled(liv.packageFolder);
      void rescan().catch(() => {});
    } catch (e) {
      pushToast({ kind: "error", title: t("livery.uninstall.err"), message: String(e) });
      setBusy(false);
      setConfirming(false);
    }
  };

  return (
    <li className="group relative flex h-full flex-col overflow-hidden rounded-xl border border-sf-border bg-sf-bg/60 transition-colors hover:border-brand-500/40 hover:bg-sf-surface">
      {/* Rectangular thumbnail on top (~16:9), same as PackageCard. */}
      <div className="relative h-28 w-full overflow-hidden bg-sf-surface">
        {liv.thumbnailDataUrl ? (
          <img
            src={liv.thumbnailDataUrl}
            alt={liv.title}
            className="h-full w-full object-cover"
          />
        ) : (
          <div className="flex h-full w-full items-center justify-center">
            <Plane className="h-10 w-10 text-sf-muted/70" />
          </div>
        )}
        {liv.tailNumber && (
          <span className="absolute right-2 top-2 rounded bg-slate-950/80 px-1.5 py-0.5 font-mono text-[10px] font-medium text-sf-text ring-1 ring-sf-border">
            {liv.tailNumber}
          </span>
        )}
        {/* (v6.2.49) Uninstall (appears on hover). Two steps to avoid accidental
            deletions. */}
        {!confirming ? (
          <button
            onClick={() => setConfirming(true)}
            title={t("livery.uninstall")}
            className="absolute left-2 top-2 rounded bg-slate-950/80 p-1 text-sf-muted opacity-0 ring-1 ring-sf-border transition group-hover:opacity-100 hover:text-rose-300"
          >
            <Trash2 className="h-3.5 w-3.5" />
          </button>
        ) : (
          <div className="absolute inset-0 flex flex-col items-center justify-center gap-2 bg-sf-bg/90 px-3 text-center">
            <p className="text-[11px] text-sf-text">
              {t("livery.uninstall.confirm")}
            </p>
            <div className="flex gap-2">
              <button
                onClick={() => setConfirming(false)}
                disabled={busy}
                className="rounded border border-sf-border px-2 py-0.5 text-[11px] text-sf-text/90 hover:bg-sf-raised"
              >
                {t("drop.modal.cancel")}
              </button>
              <button
                onClick={doUninstall}
                disabled={busy}
                className="inline-flex items-center gap-1 rounded bg-rose-500 px-2 py-0.5 text-[11px] font-semibold text-rose-950 hover:bg-rose-400 disabled:opacity-50"
              >
                {busy ? (
                  <Loader2 className="h-3 w-3 animate-spin" />
                ) : (
                  <Trash2 className="h-3 w-3" />
                )}
                {t("livery.uninstall")}
              </button>
            </div>
          </div>
        )}
      </div>
      <div className="flex flex-1 flex-col gap-1 p-3">
        <p className="line-clamp-2 text-xs font-medium leading-tight text-sf-text">
          {liv.airline || liv.variation || liv.title}
        </p>
        {liv.variation && liv.airline && liv.variation !== liv.airline && (
          <p className="line-clamp-1 text-[10px] text-sf-muted">
            {liv.variation}
          </p>
        )}
        {liv.texture && (
          <p className="mt-auto truncate text-[10px] font-mono text-sf-muted/70">
            {liv.texture}
          </p>
        )}
      </div>
    </li>
  );
}

// ----------------------------------------------------------------------------
// Subcomponents
// ----------------------------------------------------------------------------

function CardsGrid({
  items,
  updates,
  flightsimUpdates,
  onFlightsimUpdate,
  onOpen,
  selected,
}: {
  items: { p: CommunityPackage; t: DerivedType }[];
  updates: { folderName: string }[];
  flightsimUpdates: Map<string, FlightsimUpdate>;
  onFlightsimUpdate: (u: FlightsimUpdate) => void;
  onOpen: (folder: string) => void;
  /** (06/11) With this, the cards get checked instead of opening. */
  selected: Set<string> | null;
}) {
  return (
    <ul className="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-3 xl:grid-cols-4 2xl:grid-cols-5 min-[1900px]:grid-cols-6 min-[2400px]:grid-cols-7">
      {items.map(({ p, t }) => (
        <PackageCard
          key={p.folderName}
          pkg={p}
          derived={t}
          hasUpdate={updates.some((u) => u.folderName === p.folderName)}
          flightsimUpdate={flightsimUpdates.get(p.folderName)}
          onFlightsimUpdate={onFlightsimUpdate}
          onClick={() => onOpen(p.folderName)}
          picked={selected ? selected.has(p.folderName) : undefined}
        />
      ))}
    </ul>
  );
}

/** (Redesign F3) Chooses Grid or List for a set of addons. */
function ItemsView({
  mode,
  ...rest
}: {
  mode: "grid" | "list" | "linkmap";
  items: { p: CommunityPackage; t: DerivedType }[];
  updates: { folderName: string }[];
  flightsimUpdates: Map<string, FlightsimUpdate>;
  onFlightsimUpdate: (u: FlightsimUpdate) => void;
  onOpen: (folder: string) => void;
  /** (06/11) With this, the cards get checked instead of opening. */
  selected: Set<string> | null;
}) {
  return mode === "list" ? <PackageTable {...rest} /> : <CardsGrid {...rest} />;
}

/** (Redesign F3) Columns shared by the List's header and rows. */
const LIST_COLS =
  "grid-cols-[minmax(0,1fr)_7.5rem_6rem_5.5rem_4.75rem_5.5rem_8.5rem_2.25rem]";

/** (Redesign F3) List view: one row per addon with thumbnail, type,
 *  version, size, switch and access to details. Same actions as
 *  the Grid's cards. */
function PackageTable({
  items,
  updates,
  flightsimUpdates,
  onFlightsimUpdate,
  onOpen,
  selected,
}: {
  items: { p: CommunityPackage; t: DerivedType }[];
  updates: { folderName: string }[];
  flightsimUpdates: Map<string, FlightsimUpdate>;
  onFlightsimUpdate: (u: FlightsimUpdate) => void;
  onOpen: (folder: string) => void;
  /** (06/11) With this, the cards get checked instead of opening. */
  selected: Set<string> | null;
}) {
  return (
    <div className="overflow-hidden rounded-xl border border-sf-border/80 bg-sf-surface">
      <div
        className={`grid ${LIST_COLS} items-center gap-3 border-b border-sf-border/70 bg-sf-raised/40 px-4 py-2 text-[11px] font-semibold uppercase tracking-wide text-sf-muted`}
      >
        <span>{t("addons.list.col.name")}</span>
        <span>{t("addons.list.col.type")}</span>
        <span>{t("addons.list.col.version")}</span>
        <span>{t("addons.list.col.updated")}</span>
        <span>{t("addons.list.col.rating")}</span>
        <span className="text-right">{t("addons.list.col.size")}</span>
        <span>{t("addons.list.col.status")}</span>
        <span className="sr-only">{t("addons.list.col.actions")}</span>
      </div>
      <ul className="divide-y divide-sf-border/50">
        {items.map(({ p, t: ty }) => (
          <PackageRow
            key={p.folderName}
            pkg={p}
            derived={ty}
            hasUpdate={updates.some((u) => u.folderName === p.folderName)}
            flightsimUpdate={flightsimUpdates.get(p.folderName)}
            onFlightsimUpdate={onFlightsimUpdate}
            onClick={() => onOpen(p.folderName)}
            picked={selected ? selected.has(p.folderName) : undefined}
          />
        ))}
      </ul>
    </div>
  );
}

function PackageRow({
  pkg,
  derived,
  hasUpdate,
  flightsimUpdate,
  onFlightsimUpdate,
  onClick,
  picked,
}: {
  pkg: CommunityPackage;
  derived: DerivedType;
  hasUpdate: boolean;
  flightsimUpdate?: FlightsimUpdate;
  onFlightsimUpdate: (u: FlightsimUpdate) => void;
  onClick: () => void;
  /** (06/11) Selection mode: checked or not. Without it, there is no selecting. */
  picked?: boolean;
}) {
  // Same thumbnail sources as PackageCard.
  const skipThumb = looksLikePlaceholderTitle(pkg.title);
  const thumb = useThumbnail(pkg.folderName, skipThumb);
  const fstoThumb = useFlightsimUpdateStore((s) => s.thumbs).get(pkg.folderName);
  const shownThumb = fstoThumb ?? thumb;
  const sizeLabel =
    pkg.sizeBytes != null ? formatStorage(pkg.sizeBytes) : null;
  const { enabled, busy, toggle } = usePackageToggle(pkg);

  return (
    <li>
      {/* clickable div (not <button>): the row nests the toggle and the details
          button. data-addon-card: used by find-in-page. */}
      <div
        data-addon-card={pkg.folderName}
        onClick={onClick}
        role="button"
        tabIndex={0}
        onKeyDown={(e) => e.key === "Enter" && onClick()}
        className={`grid ${LIST_COLS} ${picked ? "bg-brand-500/15" : ""} cursor-pointer items-center gap-3 px-4 py-2 transition-colors hover:bg-sf-raised/50`}
      >
        <div className="flex min-w-0 items-center gap-3">
          <PickBox picked={picked} />
          <div className="h-10 w-16 shrink-0 overflow-hidden rounded-md bg-sf-raised">
            {shownThumb ? (
              <img
                src={shownThumb}
                alt=""
                loading="lazy"
                decoding="async"
                className={`h-full w-full object-cover ${enabled ? "" : "opacity-40 grayscale"}`}
                onError={(e) => {
                  (e.currentTarget as HTMLImageElement).style.display = "none";
                }}
              />
            ) : (
              <div className={`h-full w-full ${enabled ? "" : "opacity-40 grayscale"}`}>
                <AddonFallbackArt derived={derived} title={pkg.title} />
              </div>
            )}
          </div>
          <div className="min-w-0">
            <div className="flex min-w-0 items-center gap-1.5">
              <span
                className={`truncate text-[13px] font-medium ${
                  enabled ? "text-sf-text" : "text-sf-muted"
                }`}
                title={pkg.title}
              >
                {pkg.title}
              </span>
              {hasUpdate && (
                <span className="shrink-0 rounded bg-amber-500 px-1.5 py-px text-[10px] font-bold uppercase tracking-wide text-amber-950">
                  Update
                </span>
              )}
              {flightsimUpdate && (
                <button
                  type="button"
                  onClick={(e) => {
                    e.stopPropagation();
                    onFlightsimUpdate(flightsimUpdate);
                  }}
                  title={t("addons.card.fsto_update_tip")}
                  className="shrink-0 rounded bg-sky-500 px-1.5 py-px text-[10px] font-bold uppercase tracking-wide text-sky-950 hover:bg-sky-400"
                >
                  ⬆ flightsim.to
                </button>
              )}
              {is3rdParty(pkg) && (
                <span className="shrink-0 rounded bg-orange-500/20 px-1.5 py-px text-[10px] font-semibold uppercase tracking-wide text-orange-300">
                  {t("addons.card.third_party")}
                </span>
              )}
            </div>
            <div className="truncate text-xs text-sf-muted">
              {pkg.creator ?? t("dashboard.unknown_author")}
            </div>
            <TagChips pkg={pkg} />
          </div>
        </div>
        <span className="inline-flex min-w-0 items-center gap-1.5 text-xs text-sf-muted">
          {typeIcon(derived)}
          <span className="truncate">{typeLabel(derived)}</span>
        </span>
        <span className="truncate font-mono text-xs text-sf-muted">
          {pkg.packageVersion ? `v${pkg.packageVersion}` : "—"}
        </span>
        <span className="truncate text-xs text-sf-muted">{fmtUpdate(pkg.lastUpdate) ?? "—"}</span>
        <span className="text-xs text-sf-muted">{pkg.rating ? <StarsShown value={pkg.rating} /> : "—"}</span>
        <span className="text-right font-mono text-xs tabular-nums text-sf-muted">
          {sizeLabel ?? "—"}
        </span>
        <span className="flex items-center gap-2">
          <ToggleSwitch on={enabled} busy={busy} onToggle={toggle} small />
          <span className={`text-xs ${enabled ? "text-emerald-300" : "text-sf-muted"}`}>
            {enabled ? t("addons.list.enabled") : t("addons.list.disabled")}
          </span>
        </span>
        <button
          onClick={(e) => {
            e.stopPropagation();
            onClick();
          }}
          title={t("addons.card.edit_title")}
          aria-label={t("addons.card.edit_title")}
          className="justify-self-end rounded-md p-1.5 text-sf-muted hover:bg-sf-raised hover:text-sf-text"
        >
          <MoreHorizontal className="h-4 w-4" />
        </button>
      </div>
    </li>
  );
}

/** (Redesign F3) Button of the Grid / List / Link Map view selector. */
/** (06/11) Selection mode checkbox. */
function PickBox({ picked }: { picked?: boolean }) {
  if (picked === undefined) return null;
  return (
    <span
      role="checkbox"
      aria-checked={picked}
      className={`flex h-4 w-4 shrink-0 items-center justify-center rounded border ${
        picked ? "border-brand-400 bg-brand-500 text-slate-950" : "border-sf-muted"
      }`}
    >
      {picked && <Check className="h-3 w-3" />}
    </span>
  );
}

/** (06/11) User tags. */
function TagChips({ pkg }: { pkg: CommunityPackage }) {
  const tags = packageTags(pkg);
  if (tags.length === 0) return null;
  return (
    <div className="mt-1 flex flex-wrap gap-1">
      {tags.map((tag) => (
        <span key={tag} className="rounded-full bg-sf-raised px-1.5 py-px text-[10px] text-sf-text">
          {tag}
        </span>
      ))}
    </div>
  );
}

function ViewModeButton({
  active,
  onClick,
  icon,
  label,
}: {
  active: boolean;
  onClick: () => void;
  icon: React.ReactNode;
  label: string;
}) {
  return (
    <button
      onClick={onClick}
      title={label}
      aria-pressed={active}
      className={`inline-flex items-center gap-1.5 rounded-md px-2.5 py-1 text-xs font-medium transition-colors ${
        active ? "bg-brand-500/15 text-brand-200" : "text-sf-muted hover:text-sf-text"
      }`}
    >
      {icon}
      {label}
    </button>
  );
}


function EmptyState({
  hasAny,
  hasFilter,
}: {
  hasAny: boolean;
  hasFilter: boolean;
}) {
  if (!hasAny) {
    return (
      <div className="rounded-xl border border-sf-border bg-sf-surface px-4 py-12 text-center">
        <Package className="mx-auto mb-3 h-8 w-8 text-sf-muted/70" />
        <p className="text-sm text-sf-muted">{t("addons.empty.non_scenery")}</p>
        <p className="mt-1 text-xs text-sf-muted/70">
          {t("addons.empty.install_hint")}
        </p>
      </div>
    );
  }
  if (hasFilter) {
    return (
      <div className="rounded-xl border border-sf-border bg-sf-surface px-4 py-12 text-center text-xs text-sf-muted">
        {t("addons.empty.no_filter_match")}
      </div>
    );
  }
  return null;
}

// ----------------------------------------------------------------------------
// Card individual
// ----------------------------------------------------------------------------

function PackageCard({
  pkg,
  derived,
  hasUpdate,
  flightsimUpdate,
  onFlightsimUpdate,
  onClick,
  picked,
}: {
  pkg: CommunityPackage;
  derived: DerivedType;
  hasUpdate: boolean;
  flightsimUpdate?: FlightsimUpdate;
  onFlightsimUpdate: (u: FlightsimUpdate) => void;
  onClick: () => void;
  /** (06/11) Selection mode: checked or not. Without it, there is no selecting. */
  picked?: boolean;
}) {
  // Skip thumbnails for titles with placeholder keywords
  // (NTEST, PAINTKIT, TEMPLATE, etc.) — many addons leave the gray
  // "PLACEHOLDER" PNG in those cases.
  const skipThumb = looksLikePlaceholderTitle(pkg.title);
  const thumb = useThumbnail(pkg.folderName, skipThumb);
  // (v6.2.75) If the addon came from flightsim.to, we prefer ITS image.
  const fstoThumb = useFlightsimUpdateStore((s) => s.thumbs).get(pkg.folderName);
  const shownThumb = fstoThumb ?? thumb;
  const sizeLabel =
    pkg.sizeBytes != null ? formatStorage(pkg.sizeBytes) : null;
  const { enabled, busy, toggle } = usePackageToggle(pkg);

  return (
    <li>
      {/* clickable div (not <button>) — the footer nests the toggle and the
          metadata button, and HTML does not allow a button inside a button.
          data-addon-card: used by find-in-page to scroll. */}
      <div
        data-addon-card={pkg.folderName}
        onClick={onClick}
        role="button"
        tabIndex={0}
        onKeyDown={(e) => e.key === "Enter" && onClick()}
        className="group flex h-full w-full cursor-pointer flex-col overflow-hidden rounded-xl border border-sf-border bg-sf-surface text-left transition-colors hover:border-brand-500/40 hover:bg-sf-surface"
      >
        {/* Rectangular thumbnail on top (16:9). When the addon is
            off, the image turns off with it (grayscale + dim). */}
        <div className="relative aspect-[16/9] w-full shrink-0 overflow-hidden bg-gradient-to-br from-slate-800 to-slate-950">
          {shownThumb ? (
            <img
              src={shownThumb}
              alt=""
              loading="lazy"
              decoding="async"
              className={`h-full w-full object-cover transition-transform duration-300 group-hover:scale-[1.04] ${
                enabled ? "" : "opacity-40 grayscale"
              }`}
              onError={(e) => {
                (e.currentTarget as HTMLImageElement).style.display = "none";
              }}
            />
          ) : (
            // (v4.26.0) No thumbnail → typed art (gradient +
            // initials + watermark) instead of the empty background.
            <div className={`h-full w-full ${enabled ? "" : "opacity-40 grayscale"}`}>
              <AddonFallbackArt derived={derived} title={pkg.title} />
            </div>
          )}
          {/* Badges overlaid on the image — type, 3rd-party,
              update and status. */}
          <div className="pointer-events-none absolute left-2 top-2 flex flex-wrap gap-1">
            <span className={typeBadgeClass(derived)}>
              {typeLabel(derived)}
            </span>
            {is3rdParty(pkg) && (
              <span className="rounded-md bg-orange-500/85 px-1.5 py-0.5 text-[10px] font-semibold uppercase tracking-wide text-orange-50 shadow-md backdrop-blur">
                {t("addons.card.third_party")}
              </span>
            )}
            {hasUpdate && (
              <span className="rounded bg-amber-500 px-1.5 py-0.5 text-[10px] font-bold uppercase tracking-wide text-amber-950 shadow-md shadow-amber-500/30">
                Update
              </span>
            )}
            {/* (v6.2.60) flightsim.to update (baseline by file_id). CLICKABLE
                badge — opens the addon's page in the embedded browser. It goes with
                pointer-events-auto because the container disables them. */}
            {flightsimUpdate && (
              <button
                type="button"
                onClick={(e) => {
                  e.stopPropagation();
                  onFlightsimUpdate(flightsimUpdate);
                }}
                title={t("addons.card.fsto_update_tip")}
                className="pointer-events-auto rounded bg-sky-500 px-1.5 py-0.5 text-[10px] font-bold uppercase tracking-wide text-sky-950 shadow-md shadow-sky-500/30 hover:bg-sky-400"
              >
                ⬆ flightsim.to
              </button>
            )}
            {!enabled && (
              <span className="rounded bg-sf-surface/90 px-1.5 py-0.5 text-[10px] font-bold uppercase tracking-wide text-sf-muted ring-1 ring-sf-border">
                {t("addons.card.disabled_badge")}
              </span>
            )}
          </div>
        </div>

        <div className="flex flex-1 flex-col p-3">
          <div
            className={`line-clamp-2 text-sm font-medium leading-snug ${
              enabled ? "text-sf-text" : "text-sf-muted"
            }`}
          >
            {pkg.title}
          </div>
          <div className="mt-1 truncate text-[11px] text-sf-muted">
            {pkg.creator ?? t("dashboard.unknown_author")}
            {pkg.packageVersion && ` · v${pkg.packageVersion}`}
          </div>
          <div className="mt-0.5 flex min-h-4 items-center gap-1.5 text-[11px] text-sf-muted">
            <PickBox picked={picked} />
            <StarsShown value={pkg.rating} />
            <span className="truncate">{fmtUpdate(pkg.lastUpdate)}</span>
          </div>
          <TagChips pkg={pkg} />
          {/* (v4.25.0) My Content-style footer: physical toggle on the
              left, size + metadata button on the right. */}
          <div className="mt-auto flex items-center gap-2 pt-2.5">
            <ToggleSwitch on={enabled} busy={busy} onToggle={toggle} small />
            <button
              onClick={(e) => {
                e.stopPropagation();
                onClick();
              }}
              title={t("addons.card.edit_title")}
              className="rounded p-1 text-sf-muted hover:bg-sf-raised hover:text-sf-text"
            >
              <Pencil className="h-3 w-3" />
            </button>
            <span className="ml-auto shrink-0 text-[10px] font-medium tabular-nums text-sf-muted">
              {sizeLabel}
            </span>
          </div>
        </div>
      </div>
    </li>
  );
}

// ----------------------------------------------------------------------------
// Type helpers (icon, label, badge color)
// ----------------------------------------------------------------------------

function typeIcon(t: DerivedType, className = "h-3.5 w-3.5"): React.ReactNode {
  switch (t) {
    case "AIRCRAFT":
      return <Plane className={className} />;
    case "LIVERY":
      return <Palette className={className} />;
    case "INSTRUMENT":
      return <Cog className={className} />;
    case "MISC":
      return <Music className={className} />;
    default:
      return <HelpCircle className={className} />;
  }
}

function typeLabel(ty: DerivedType): string {
  switch (ty) {
    case "AIRCRAFT":
      return t("addons.type.aircraft");
    case "LIVERY":
      return t("addons.type.livery");
    case "INSTRUMENT":
      return t("addons.type.instrument");
    case "MISC":
      return t("addons.type.misc");
    default:
      return t("addons.type.unknown");
  }
}

function typeBadgeClass(t: DerivedType): string {
  const base =
    "rounded-md px-1.5 py-0.5 text-[10px] uppercase tracking-wide font-semibold backdrop-blur shadow-md";
  switch (t) {
    case "AIRCRAFT":
      return `${base} bg-sky-500/80 text-sky-50`;
    case "LIVERY":
      return `${base} bg-violet-500/80 text-violet-50`;
    case "INSTRUMENT":
      return `${base} bg-fuchsia-500/80 text-fuchsia-50`;
    case "MISC":
      return `${base} bg-amber-500/80 text-amber-950`;
    default:
      return `${base} bg-slate-700/80 text-sf-text`;
  }
}

/** (05/11) Community links that point to a folder that no longer exists. */
function BrokenLinksNotice() {
  const links = useCommunityStore((s) => s.brokenLinks);
  const rescan = useCommunityStore((s) => s.rescan);
  const [busy, setBusy] = useState<string | null>(null);
  if (links.length === 0) return null;
  const remove = async (folder: string) => {
    setBusy(folder);
    try {
      await api.uninstallCommunityPackage(folder);
      await rescan();
    } catch (e) {
      useToastStore.getState().push({ kind: "error", title: t("addons.broken_links.error"), message: String(e) });
    } finally {
      setBusy(null);
    }
  };
  return (
    <div className="rounded-lg border border-rose-500/30 bg-rose-500/10 px-3 py-2 text-xs text-rose-100">
      <p className="font-medium">{t("addons.broken_links.title", { n: String(links.length) })}</p>
      <ul className="mt-1 space-y-1">
        {links.map((l) => (
          <li key={l.folderName} className="flex items-center gap-2">
            <span className="min-w-0 flex-1 truncate" title={l.target}>
              <span className="font-mono">{l.folderName}</span>
              <span className="text-rose-200/70"> → {l.target}</span>
            </span>
            <button
              onClick={() => void remove(l.folderName)}
              disabled={busy !== null}
              className="shrink-0 rounded-md border border-rose-400/40 px-2 py-0.5 hover:bg-rose-500/20 disabled:opacity-50"
            >
              {t("addons.broken_links.remove")}
            </button>
          </li>
        ))}
      </ul>
    </div>
  );
}

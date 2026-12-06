import { useEffect, useRef, useState, type ComponentType } from "react";
import { createPortal } from "react-dom";
import {
  BookOpen,
  Compass,
  Home,
  MapPinned,
  Package,
  PanelLeftClose,
  PanelLeftOpen,
  Plane,
  Radio,
  Settings,
  Wallet,
  Warehouse,
  Bug,
  Heart,
} from "lucide-react";
import { useAppStore, type View } from "../stores/useAppStore";
import { useFlightLogStore } from "../stores/useFlightLogStore";
import { useSettingsStore } from "../stores/useSettingsStore";
import { cn } from "../lib/cn";
import { t } from "../lib/i18n";
import { BrandMark } from "./BrandMark";
import { useFstoEmbedStore } from "./FlightsimEmbed";
import { friendFlying, useCrewLiveStore } from "../stores/useCrewLiveStore";
import { useEscapeLayer } from "../lib/escapeLayers";
import { useReportStore } from "../stores/useReportStore";
import { api } from "../lib/tauri";

/** (05/12) The owner's PayPal.me page, opened in the default browser. */
const DONATE_URL = "https://www.paypal.com/paypalme/Daniiel18";

/**
 * (Redesign F1) Main side menu — replaces the horizontal
 * tabs. Two states:
 *   · Expanded (232px): icons + labels + group titles.
 *   · Collapsed (68px): icons only, with a tooltip on mouse hover.
 *
 * In narrow windows (< 1200px) the menu starts collapsed and, when
 * expanded, overlays the content (it does not push it) so as not to leave
 * the view with ~700px usable. The expanded/collapsed preference for wide
 * windows is remembered in localStorage.
 *
 * It navigates with the same store as before (`useAppStore.view`) and keeps the
 * `data-tour-id`s used by the welcome tour.
 */

const STORAGE_KEY = "simfleet.sidebar.expanded";
const NARROW_BREAKPOINT = 1200;

type NavTarget = { kind: "view"; view: View };

interface NavItem {
  key: string;
  labelKey: string;
  icon: ComponentType<{ className?: string }>;
  tourId: string;
  target: NavTarget;
}

interface NavGroup {
  id: string;
  labelKey: string;
  items: NavItem[];
}

const GROUPS: NavGroup[] = [
  {
    id: "general",
    labelKey: "nav.group.general",
    items: [
      { key: "dashboard", labelKey: "nav.dashboard", icon: Home, tourId: "nav-dashboard", target: { kind: "view", view: "dashboard" } },
    ],
  },
  {
    id: "addons",
    labelKey: "nav.group.addons",
    items: [
      { key: "search", labelKey: "nav.search", icon: Compass, tourId: "nav-search", target: { kind: "view", view: "search" } },
      { key: "addons", labelKey: "nav.addons", icon: Package, tourId: "nav-addons", target: { kind: "view", view: "addons" } },
      { key: "map", labelKey: "nav.map", icon: MapPinned, tourId: "nav-map", target: { kind: "view", view: "map" } },
    ],
  },
  {
    id: "ops",
    labelKey: "nav.group.flight_ops",
    items: [
      // (8.4.x) Live flight, the day's plan and the other pilot.
      { key: "inflight", labelKey: "nav.inflight", icon: Plane, tourId: "nav-inflight", target: { kind: "view", view: "inflight" } },
      { key: "flightbook", labelKey: "nav.flightbook", icon: BookOpen, tourId: "nav-flightbook", target: { kind: "view", view: "flightbook" } },
      { key: "hangar", labelKey: "nav.hangar", icon: Warehouse, tourId: "nav-hangar", target: { kind: "view", view: "hangar" } },
      { key: "economy", labelKey: "nav.economy", icon: Wallet, tourId: "nav-economy", target: { kind: "view", view: "economy" } },
    ],
  },
  {
    id: "settings",
    labelKey: "nav.group.settings",
    items: [
      // The tour still points to `header-settings` (before it was the header's
      // gear); the id is kept so as not to break it.
      // (Settings 19/10) Settings is now a view, not a modal.
      { key: "settings", labelKey: "nav.settings", icon: Settings, tourId: "header-settings", target: { kind: "view", view: "settings" } },
    ],
  },
];

function readExpandedPref(): boolean {
  try {
    return localStorage.getItem(STORAGE_KEY) !== "0";
  } catch {
    return true;
  }
}

function writeExpandedPref(expanded: boolean) {
  try {
    localStorage.setItem(STORAGE_KEY, expanded ? "1" : "0");
  } catch {
    /* ignore */
  }
}

const isNarrow = () =>
  typeof window !== "undefined" && window.innerWidth < NARROW_BREAKPOINT;

interface Tip {
  label: string;
  top: number;
  left: number;
}

interface SidebarProps {
  safeMode: boolean;
}

export function Sidebar({ safeMode }: SidebarProps) {
  const view = useAppStore((s) => s.view);
  const setView = useAppStore((s) => s.setView);
  const openEconomy = useAppStore((s) => s.openEconomy);
  // (8.4.x) «LIVE» mark of «In flight»: your flight or, failing that, the other pilot's.
  const simStatus = useFlightLogStore((s) => s.status);
  const mateAt = useCrewLiveStore((s) => s.friendPosAt);
  const [nowTick, setNowTick] = useState(() => Date.now());
  useEffect(() => {
    const id = window.setInterval(() => setNowTick(Date.now()), 10_000);
    return () => window.clearInterval(id);
  }, []);
  const liveMark: "self" | "mate" | null =
    simStatus?.simconnectConnected && simStatus.currentLat != null
      ? "self"
      : friendFlying(mateAt, nowTick)
        ? "mate"
        : null;

  const [pinnedExpanded, setPinnedExpanded] = useState(readExpandedPref);
  const [narrow, setNarrow] = useState(isNarrow);
  const [overlayOpen, setOverlayOpen] = useState(false);
  const [tip, setTip] = useState<Tip | null>(null);
  const panelRef = useRef<HTMLDivElement>(null);

  const expanded = narrow ? overlayOpen : pinnedExpanded;
  const overlay = narrow && overlayOpen;

  useEffect(() => {
    const onResize = () => setNarrow(isNarrow());
    window.addEventListener("resize", onResize);
    return () => window.removeEventListener("resize", onResize);
  }, []);

  useEffect(() => {
    if (!narrow) setOverlayOpen(false);
  }, [narrow]);

  useEffect(() => {
    setTip(null);
  }, [expanded]);

  // Overlaid: it closes on a click outside or with Escape.
  useEffect(() => {
    if (!overlayOpen) return;
    const onDown = (e: MouseEvent) => {
      if (panelRef.current && !panelRef.current.contains(e.target as Node)) {
        setOverlayOpen(false);
      }
    };
    document.addEventListener("mousedown", onDown);
    return () => document.removeEventListener("mousedown", onDown);
  }, [overlayOpen]);
  useEscapeLayer(() => setOverlayOpen(false), overlayOpen);

  const toggle = () => {
    setTip(null);
    if (narrow) {
      setOverlayOpen((o) => !o);
      return;
    }
    setPinnedExpanded((prev) => {
      const next = !prev;
      writeExpandedPref(next);
      return next;
    });
  };

  const activate = (item: NavItem) => {
    setTip(null);
    if (item.target.view === "economy") openEconomy(null);
    else setView(item.target.view);
    if (narrow) setOverlayOpen(false);
  };

  const showTip = (el: HTMLElement, label: string) => {
    if (expanded) return;
    // (v8.3) With flightsim.to in view, its native webview is ALWAYS
    // above the HTML and would cover this tooltip → Windows' native
    // tooltip (`title`) is used, which does draw on top. Elsewhere, the usual one.
    if (useFstoEmbedStore.getState().visible) {
      el.title = label;
      setTip(null);
      return;
    }
    el.removeAttribute("title");
    const r = el.getBoundingClientRect();
    setTip({ label, top: r.top + r.height / 2, left: r.right + 10 });
  };
  const hideTip = () => setTip(null);

  const isActive = (item: NavItem) => view === item.target.view;

  const toggleLabel = expanded ? t("sidebar.collapse") : t("sidebar.expand");

  return (
    <aside
      aria-label={t("sidebar.aria")}
      className={cn(
        // z-[45]: above the top bar (z-40) when the menu
        // overlays in narrow windows; modals (z-50+) stay on top.
        "relative z-[45] h-full shrink-0 transition-[width] duration-200 ease-out",
        narrow || !pinnedExpanded ? "w-sidebar-collapsed" : "w-sidebar-expanded",
      )}
    >
      <div
        ref={panelRef}
        // (19/10) Overlaid on the content → hides the embedded flightsim.to.
        data-sf-overlay={overlay ? "" : undefined}
        className={cn(
          "flex h-full flex-col overflow-hidden border-r border-sf-border/70 bg-sf-sidebar transition-[width] duration-200 ease-out",
          expanded ? "w-sidebar-expanded" : "w-sidebar-collapsed",
          overlay && "absolute inset-y-0 left-0 shadow-2xl shadow-black/40",
        )}
      >
        {/* Brand — it is also the window's drag zone (Tauri). */}
        <div
          data-tauri-drag-region
          className={cn(
            "flex h-11 shrink-0 select-none items-center gap-2.5 border-b border-sf-border/70",
            expanded ? "px-4" : "justify-center",
          )}
        >
          <div
            data-tauri-drag-region
            className="pointer-events-none relative flex h-7 w-7 shrink-0 items-center justify-center"
          >
            {/* (19/10) New logo (S monogram), the same as the app icon. */}
            <BrandMark className="h-7 w-7 rounded-lg ring-1 ring-brand-500/30" />
            {!expanded && safeMode && (
              <span className="absolute -right-1 -top-1 h-2.5 w-2.5 rounded-full bg-rose-400 ring-2 ring-sf-sidebar" />
            )}
          </div>
          {expanded && (
            <span className="pointer-events-none truncate text-sm font-semibold tracking-wide text-sf-text">
              SimFleet
            </span>
          )}
          {expanded && safeMode && (
            <span className="pointer-events-none rounded bg-rose-500/20 px-1.5 py-0.5 text-[10px] font-bold uppercase tracking-wider text-rose-300 ring-1 ring-rose-500/40">
              {t("safeMode.badge")}
            </span>
          )}
        </div>

        <nav className="min-h-0 flex-1 overflow-y-auto overflow-x-hidden px-3 py-3">
          {GROUPS.map((group, gi) => (
            <div key={group.id} className={gi > 0 ? "mt-4" : undefined}>
              {expanded ? (
                <div className="mb-1.5 truncate px-3 text-[11px] font-semibold uppercase tracking-[0.08em] text-sf-muted/80">
                  {t(group.labelKey)}
                </div>
              ) : gi > 0 ? (
                <div className="mx-2 mb-3 h-px bg-sf-border/70" />
              ) : null}
              <ul className="space-y-1">
                {group.items.map((item) => {
                  const label = t(item.labelKey);
                  return (
                    <li key={item.key}>
                      <SidebarButton
                        icon={item.icon}
                        label={label}
                        expanded={expanded}
                        active={isActive(item)}
                        tourId={item.tourId}
                        live={item.key === "inflight" ? liveMark : null}
                        onClick={() => activate(item)}
                        onShowTip={(el) => showTip(el, label)}
                        onHideTip={hideTip}
                      />
                    </li>
                  );
                })}
              </ul>
            </div>
          ))}
        </nav>

        <div className="shrink-0 space-y-1 border-t border-sf-border/70 px-3 py-3">
          {/* (05/12) Donate: a pink pill (a heart alone when collapsed). */}
          <button
            type="button"
            onClick={() => void api.openExternal(DONATE_URL)}
            onMouseEnter={(e) => !expanded && showTip(e.currentTarget, t("nav.donate"))}
            onMouseLeave={hideTip}
            aria-label={t("nav.donate")}
            className={cn(
              "mb-1 flex items-center justify-center gap-2 rounded-full border border-pink-400/40 bg-pink-500/10 text-sm font-medium text-pink-200 transition-colors hover:border-pink-400/70 hover:bg-pink-500/20 focus:outline-none focus-visible:ring-2 focus-visible:ring-pink-400/60",
              expanded ? "ml-1 h-9 w-fit px-4" : "mx-auto h-9 w-9",
            )}
          >
            <Heart className="h-4 w-4 shrink-0 text-pink-300" strokeWidth={2.25} />
            {expanded && <span>{t("nav.donate")}</span>}
          </button>
          {/* (#23) Report a problem, from any screen. */}
          <SidebarButton
            icon={Bug}
            label={t("nav.report")}
            expanded={expanded}
            active={false}
            onClick={() => void useReportStore.getState().openReport()}
            onShowTip={(el) => showTip(el, t("nav.report"))}
            onHideTip={hideTip}
          />
          <SimStatus
            expanded={expanded}
            onShowTip={showTip}
            onHideTip={hideTip}
          />
          <SidebarButton
            icon={expanded ? PanelLeftClose : PanelLeftOpen}
            label={toggleLabel}
            expanded={expanded}
            active={false}
            ariaExpanded={expanded}
            onClick={toggle}
            onShowTip={(el) => showTip(el, toggleLabel)}
            onHideTip={hideTip}
          />
        </div>
      </div>

      {tip &&
        !expanded &&
        createPortal(
          <div
            role="tooltip"
            style={{ top: tip.top, left: tip.left }}
            className="pointer-events-none fixed z-[90] -translate-y-1/2 whitespace-nowrap rounded-md border border-sf-border bg-sf-raised px-2.5 py-1 text-xs font-medium text-sf-text shadow-lg shadow-black/30"
          >
            {tip.label}
          </div>,
          document.body,
        )}
    </aside>
  );
}

function SidebarButton({
  icon: Icon,
  label,
  expanded,
  active,
  tourId,
  ariaExpanded,
  live,
  onClick,
  onShowTip,
  onHideTip,
}: {
  icon: ComponentType<{ className?: string }>;
  label: string;
  expanded: boolean;
  active: boolean;
  tourId?: string;
  /** (8.4.x) «LIVE»: your flight ("self", red) or only the other pilot's ("mate", fuchsia). */
  live?: "self" | "mate" | null;
  ariaExpanded?: boolean;
  onClick: () => void;
  onShowTip: (el: HTMLElement) => void;
  onHideTip: () => void;
}) {
  return (
    <button
      type="button"
      data-tour-id={tourId}
      onClick={onClick}
      onMouseEnter={(e) => onShowTip(e.currentTarget)}
      onMouseLeave={onHideTip}
      onFocus={(e) => onShowTip(e.currentTarget)}
      onBlur={onHideTip}
      aria-label={expanded ? undefined : label}
      aria-current={active ? "page" : undefined}
      aria-expanded={ariaExpanded}
      className={cn(
        "relative flex h-10 w-full items-center rounded-lg text-sm font-medium outline-none transition-colors focus-visible:ring-2 focus-visible:ring-brand-500/60",
        expanded ? "gap-3 px-3" : "justify-center",
        active
          ? "bg-brand-500/15 text-brand-200"
          : "text-sf-muted hover:bg-sf-raised hover:text-sf-text",
      )}
    >
      {active && (
        <span
          aria-hidden
          className="absolute -left-3 bottom-2 top-2 w-[3px] rounded-r-full bg-brand-500"
        />
      )}
      <Icon className={cn("h-[18px] w-[18px] shrink-0", active && "text-brand-300")} />
      {expanded && <span className="truncate">{label}</span>}
      {live && expanded && (
        <span
          className={cn(
            "ml-auto inline-flex items-center gap-1 rounded px-1.5 py-px text-[9px] font-bold uppercase tracking-wider ring-1",
            live === "self" ? "bg-rose-500/15 text-rose-300 ring-rose-500/30" : "bg-fuchsia-500/15 text-fuchsia-300 ring-fuchsia-500/30",
          )}
        >
          <span className={cn("h-1.5 w-1.5 animate-pulse rounded-full", live === "self" ? "bg-rose-400" : "bg-fuchsia-400")} />
          {t("inflight.live")}
        </span>
      )}
      {live && !expanded && (
        <span
          className={cn(
            "absolute right-2 top-2 h-2 w-2 animate-pulse rounded-full ring-2 ring-sf-sidebar",
            live === "self" ? "bg-rose-400" : "bg-fuchsia-400",
          )}
        />
      )}
    </button>
  );
}

/** Simulator state at the foot of the menu (chosen version + connection). */
function SimStatus({
  expanded,
  onShowTip,
  onHideTip,
}: {
  expanded: boolean;
  onShowTip: (el: HTMLElement, label: string) => void;
  onHideTip: () => void;
}) {
  const status = useFlightLogStore((s) => s.status);
  const simVersion = useSettingsStore((s) => s.settings.simVersion);

  const simLabel =
    simVersion === "msfs2020"
      ? "MSFS 2020"
      : simVersion === "msfs2024"
        ? "MSFS 2024"
        : "MSFS";
  const state = status?.simconnectConnected
    ? "connected"
    : status?.simRunning
      ? "running"
      : "offline";
  const stateLabel = t(`sidebar.sim.${state}`);
  const dot =
    state === "connected"
      ? "bg-emerald-400"
      : state === "running"
        ? "bg-sf-warning"
        : "bg-slate-500";

  return (
    <div
      onMouseEnter={(e) => onShowTip(e.currentTarget, `${simLabel} · ${stateLabel}`)}
      onMouseLeave={onHideTip}
      className={cn(
        "flex items-center rounded-lg py-2",
        expanded ? "gap-3 px-3" : "justify-center",
      )}
    >
      <div className="relative flex h-[18px] w-[18px] shrink-0 items-center justify-center text-sf-muted">
        <Radio className="h-[18px] w-[18px]" />
        <span
          className={cn(
            "absolute -bottom-0.5 -right-0.5 h-2 w-2 rounded-full ring-2 ring-sf-surface",
            dot,
          )}
        />
      </div>
      {expanded && (
        <div className="min-w-0 leading-tight">
          <div className="truncate text-xs font-semibold text-sf-text">{simLabel}</div>
          <div className="truncate text-[11px] text-sf-muted">{stateLabel}</div>
        </div>
      )}
    </div>
  );
}

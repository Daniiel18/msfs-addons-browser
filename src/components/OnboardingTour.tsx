import { useEffect, useLayoutEffect, useMemo, useState } from "react";
import { AnimatePresence, motion } from "framer-motion";
import { ChevronLeft, ChevronRight, Sparkles, X } from "lucide-react";
import { useSettingsStore } from "../stores/useSettingsStore";
import { useAppStore } from "../stores/useAppStore";
import { requestSettingsGroup } from "./SettingsModal";
import { t } from "../lib/i18n";
import { useEscapeLayer } from "../lib/escapeLayers";

/**
 * Guided welcome tour — walks through the app's 5 main screens
 * + the essential configuration, **switching screens by itself**
 * as it advances (the user does not have to navigate by hand).
 *
 * It fires automatically the first time the app starts and
 * `pref_onboarding_completed` is not `true`. The user can
 * skip it at any step, or relaunch it from Settings → Tour.
 *
 * Implementation:
 *   · Each step can declare:
 *       - `setView`      → the main view the app must show
 *                          (the tour activates it via the store before measuring).
 *       - `openSettings` → shows/leaves the Settings screen.
 *       - `target`       → `data-tour-id="..."` to highlight with a spotlight.
 *     If a step has no `target`, the tooltip is centered (welcome /
 *     closing steps).
 *   · After switching view/opening a modal, the DOM takes a tick (+ the
 *     framer-motion transition). That is why we look for the target with
 *     retries (120/300/600/1000ms) until it is found.
 *   · Spotlight = a transparent div over the target with a giant
 *     `box-shadow` that darkens everything else. No clip-path.
 *
 * No external library — `framer-motion` + viewport-relative
 * positioning are enough. Clean bundle.
 */

type TourView = "dashboard" | "search" | "map" | "addons" | "flightbook";

interface TourStep {
  /** Main view to show before measuring the target. */
  setView?: TourView;
  /** Opens (true) / closes (false/undefined) the Settings modal. */
  openSettings?: boolean;
  /** (Redesign F6) Settings group that must be open for the
   *  target to exist (since v6.2.19 Settings only draws the sections of the
   *  active group; without this the Folders/Drive steps found nothing). */
  settingsGroup?: "general" | "flight" | "integrations" | "data" | "storage";
  /** Selector of the element to highlight (`[data-tour-id="X"]`). Optional:
   *  without it, the tooltip is centered. */
  target?: string;
  title: string;
  body: string;
  placement?: "bottom" | "top" | "left" | "right";
}

/** Returns the localized tour steps. Re-derive on language change. */
function buildSteps(): TourStep[] {
  return [
    // 0 — Welcome (centered).
    {
      title: t("tour.welcome.title"),
      body: t("tour.welcome.body"),
    },
    // 1..5 — The 5 main screens: the tour navigates to each one.
    {
      setView: "dashboard",
      target: "[data-tour-id='nav-dashboard']",
      title: t("tour.dashboard.title"),
      body: t("tour.dashboard.body"),
      placement: "right",
    },
    {
      setView: "search",
      target: "[data-tour-id='nav-search']",
      title: t("tour.search.title"),
      body: t("tour.search.body"),
      placement: "right",
    },
    {
      setView: "map",
      target: "[data-tour-id='nav-map']",
      title: t("tour.map.title"),
      body: t("tour.map.body"),
      placement: "right",
    },
    // (v5.0.0) FPS Optimizer — lives in the airport card of the
    // Map; it is explained centered because the card only appears on selection.
    {
      setView: "map",
      title: t("tour.perf.title"),
      body: t("tour.perf.body"),
    },
    {
      setView: "addons",
      target: "[data-tour-id='nav-addons']",
      title: t("tour.addons.title"),
      body: t("tour.addons.body"),
      placement: "right",
    },
    // (v5.0.0) Link Map + auto-organize + airports by region.
    {
      setView: "addons",
      target: "[data-tour-id='addons-view-switch']",
      title: t("tour.linkmap.title"),
      body: t("tour.linkmap.body"),
      placement: "bottom",
    },
    // (v5.0.0) Enable/Disable All + Refresh (which regenerates the perf configs).
    {
      setView: "addons",
      target: "[data-tour-id='addons-batch']",
      title: t("tour.addons_batch.title"),
      body: t("tour.addons_batch.body"),
      placement: "bottom",
    },
    {
      setView: "flightbook",
      target: "[data-tour-id='nav-flightbook']",
      title: t("tour.flightbook.title"),
      body: t("tour.flightbook.body"),
      placement: "right",
    },
    // 6 — Notifications (global chrome).
    {
      target: "[data-tour-id='header-notifications']",
      title: t("tour.notifications.title"),
      body: t("tour.notifications.body"),
      placement: "bottom",
    },
    // 7 — Settings in the side menu (modal not opened yet).
    {
      openSettings: false,
      target: "[data-tour-id='header-settings']",
      title: t("tour.settings.title"),
      body: t("tour.settings.body"),
      placement: "right",
    },
    // 8..10 — Inside Settings: essential sections.
    {
      openSettings: true,
      settingsGroup: "general",
      target: "[data-tour-id='settings-general']",
      title: t("tour.settings_units.title"),
      body: t("tour.settings_units.body"),
      placement: "right",
    },
    {
      openSettings: true,
      settingsGroup: "storage",
      target: "[data-tour-id='settings-folders']",
      title: t("tour.settings_folders.title"),
      body: t("tour.settings_folders.body"),
      placement: "right",
    },
    {
      openSettings: true,
      settingsGroup: "integrations",
      target: "[data-tour-id='settings-cloud']",
      title: t("tour.settings_cloud.title"),
      body: t("tour.settings_cloud.body"),
      placement: "right",
    },
    // 11 — Closing (centred; the modal closes).
    {
      openSettings: false,
      title: t("tour.finish.title"),
      body: t("tour.finish.body"),
    },
  ];
}

interface Props {
  onClose: () => void;
  /** Controls the opening of the Settings modal from the tour. */
  onSettingsOpenChange: (open: boolean) => void;
}

export function OnboardingTour({ onClose, onSettingsOpenChange }: Props) {
  const [stepIdx, setStepIdx] = useState(0);
  const [rect, setRect] = useState<DOMRect | null>(null);
  const setOnboardingCompleted = useSettingsStore((s) => s.setOnboardingCompleted);

  // Resolve translated steps once per mount.
  const STEPS = useMemo(() => buildSteps(), []);
  const step = STEPS[stepIdx];

  // Applies the step's navigation effects (switch view / open
  // modal) and measures the target with retries to tolerate transitions.
  useLayoutEffect(() => {
    if (step.setView) {
      useAppStore.getState().setView(step.setView);
    }
    onSettingsOpenChange(!!step.openSettings);
    if (step.openSettings && step.settingsGroup) {
      requestSettingsGroup(step.settingsGroup);
    }

    let cancelled = false;
    const timers: number[] = [];
    const find = () => {
      if (cancelled) return;
      if (!step.target) {
        setRect(null);
        return;
      }
      const el = document.querySelector(step.target) as HTMLElement | null;
      if (!el) {
        setRect(null);
        return;
      }
      el.scrollIntoView({ behavior: "smooth", block: "center" });
      setRect(el.getBoundingClientRect());
    };
    find();
    // The view switch + the modal transition (~180ms) mean
    // the target does not exist on the first paint. We retry.
    [120, 300, 600, 1000].forEach((d) =>
      timers.push(window.setTimeout(find, d)),
    );
    const onResize = () => find();
    window.addEventListener("resize", onResize);
    return () => {
      cancelled = true;
      timers.forEach((id) => clearTimeout(id));
      window.removeEventListener("resize", onResize);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [stepIdx]);

  // Arrow keys move between steps; Escape ends the tour.
  useEscapeLayer(() => finish());
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "ArrowRight") next();
      else if (e.key === "ArrowLeft") prev();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [stepIdx]);

  const next = () => {
    if (stepIdx >= STEPS.length - 1) {
      finish();
    } else {
      setStepIdx((i) => i + 1);
    }
  };
  const prev = () => setStepIdx((i) => Math.max(0, i - 1));

  const finish = () => {
    // We close the settings modal if it was left open and persist that
    // the user has already gone through the tour (skipped or completed).
    onSettingsOpenChange(false);
    void setOnboardingCompleted(true).catch(() => {});
    if (typeof window !== "undefined") {
      window.sessionStorage.setItem(
        "msfs-addons:onboarding-skip-session",
        "1",
      );
    }
    onClose();
  };

  const tooltipPos = computeTooltipPosition(rect, step.placement ?? "bottom");
  const isLast = stepIdx === STEPS.length - 1;

  return (
    <AnimatePresence>
      <motion.div
        key="tour-root"
        initial={{ opacity: 0 }}
        animate={{ opacity: 1 }}
        exit={{ opacity: 0 }}
        transition={{ duration: 0.18 }}
        className="fixed inset-0 z-[100] pointer-events-none"
      >
        {/* Backdrop with spotlight — the highlighter's box-shadow
            darkens everything except the target's rect. If there is no target
            (welcome/closing), we darken the whole screen. */}
        {rect ? (
          <div
            className="pointer-events-auto absolute"
            style={{
              top: rect.top - 6,
              left: rect.left - 6,
              width: rect.width + 12,
              height: rect.height + 12,
              boxShadow: "0 0 0 9999px rgba(8, 8, 10, 0.78)",
              borderRadius: 12,
              // (Redesign F5) The system's turquoise accent (before, green).
              border: "2px solid rgb(var(--sf-accent))",
              transition: "all 0.25s cubic-bezier(0.4, 0, 0.2, 1)",
            }}
            onClick={(e) => e.stopPropagation()}
          />
        ) : (
          <div className="pointer-events-auto absolute inset-0 bg-slate-950/80" />
        )}

        {/* Tooltip */}
        <motion.div
          key={`step-${stepIdx}`}
          initial={{ opacity: 0, y: 6 }}
          animate={{ opacity: 1, y: 0 }}
          exit={{ opacity: 0, y: 6 }}
          transition={{ duration: 0.18 }}
          style={{
            top: tooltipPos.top,
            left: tooltipPos.left,
            maxWidth: 360,
          }}
          className="pointer-events-auto absolute rounded-2xl border border-brand-500/40 bg-sf-surface p-4 shadow-2xl shadow-black/40"
        >
          <div className="flex items-start gap-2">
            <div className="mt-0.5 flex h-6 w-6 shrink-0 items-center justify-center rounded-lg bg-brand-500/15 ring-1 ring-brand-500/40">
              <Sparkles className="h-3.5 w-3.5 text-brand-300" />
            </div>
            <div className="min-w-0 flex-1">
              <div className="flex items-center gap-2">
                <span className="text-[11px] font-medium uppercase tracking-wider text-brand-300">
                  {t("tour.step_of", {
                    current: String(stepIdx + 1),
                    total: String(STEPS.length),
                  })}
                </span>
              </div>
              <h3 className="mt-1 text-sm font-semibold text-sf-text">
                {step.title}
              </h3>
              <p className="mt-1 text-[12px] leading-relaxed text-sf-text/90">
                {step.body}
              </p>
            </div>
            <button
              onClick={finish}
              title={t("tour.skip")}
              className="shrink-0 rounded-md p-1 text-sf-muted hover:bg-sf-raised hover:text-sf-text"
            >
              <X className="h-3.5 w-3.5" />
            </button>
          </div>

          {/* Progress bar */}
          <div className="mt-3 flex gap-1">
            {STEPS.map((_, i) => (
              <div
                key={i}
                className={`h-1 flex-1 rounded-full transition-colors ${
                  i <= stepIdx ? "bg-brand-400" : "bg-sf-raised"
                }`}
              />
            ))}
          </div>

          <div className="mt-3 flex items-center justify-between gap-2">
            <button
              onClick={finish}
              className="text-[11px] text-sf-muted hover:text-sf-text"
            >
              {t("tour.skip")}
            </button>
            <div className="flex items-center gap-1.5">
              <button
                onClick={prev}
                disabled={stepIdx === 0}
                className="inline-flex items-center gap-1 rounded-md border border-sf-border px-2.5 py-1 text-[11px] text-sf-text/90 hover:border-sf-border disabled:opacity-30"
              >
                <ChevronLeft className="h-3 w-3" />
                {t("common.back")}
              </button>
              <button
                onClick={next}
                className="inline-flex items-center gap-1 rounded-md bg-brand-500 px-3 py-1 text-xs font-semibold text-slate-950 hover:bg-brand-400"
              >
                {isLast ? t("tour.finish") : t("tour.next")}
                {!isLast && <ChevronRight className="h-3 w-3" />}
              </button>
            </div>
          </div>
        </motion.div>
      </motion.div>
    </AnimatePresence>
  );
}

/**
 * Computes the tooltip position relative to the target's rect.
 * By default it goes below; it adjusts automatically if the
 * space below is insufficient. Keeps the tooltip inside the viewport.
 */
function computeTooltipPosition(
  rect: DOMRect | null,
  placement: "bottom" | "top" | "left" | "right",
): { top: number; left: number } {
  // No target → screen center.
  if (!rect) {
    return {
      top: window.innerHeight / 2 - 100,
      left: window.innerWidth / 2 - 180,
    };
  }
  const TOOLTIP_W = 360;
  const TOOLTIP_H = 220; // estimated
  const GAP = 14;

  let top: number;
  let left: number;

  if (placement === "right") {
    // To the right of the target (used inside the settings modal, which
    // is centered — there is space on the right). Falls back to the left
    // if it does not fit.
    top = rect.top;
    left = rect.right + GAP;
    if (left + TOOLTIP_W > window.innerWidth - 12) {
      left = rect.left - TOOLTIP_W - GAP;
    }
  } else if (placement === "left") {
    top = rect.top;
    left = rect.left - TOOLTIP_W - GAP;
    if (left < 12) left = rect.right + GAP;
  } else {
    // bottom / top
    top = rect.bottom + GAP;
    left = rect.left + rect.width / 2 - TOOLTIP_W / 2;
    if (placement === "top" || top + TOOLTIP_H > window.innerHeight - 12) {
      top = rect.top - TOOLTIP_H - GAP;
      if (top < 12) top = 12;
    }
  }

  // Clamp al viewport.
  if (top < 12) top = 12;
  if (top + TOOLTIP_H > window.innerHeight - 12) {
    top = Math.max(12, window.innerHeight - TOOLTIP_H - 12);
  }
  if (left < 12) left = 12;
  if (left + TOOLTIP_W > window.innerWidth - 12) {
    left = window.innerWidth - TOOLTIP_W - 12;
  }
  return { top, left };
}

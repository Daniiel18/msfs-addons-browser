import { useEffect, useState } from "react";
import {
  CheckCircle2,
  Circle,
  CircleCheck,
  CircleSlash,
  Clock,
  ChevronUp,
  Loader2,
  Minus,
  MinusCircle,
  Rocket,
  X,
  XCircle,
} from "lucide-react";
import { t } from "../lib/i18n";
import { cn } from "../lib/cn";
import { launchError } from "../lib/launchFlow";
import type { LaunchRunStep } from "../lib/types";
import { useLaunchStore } from "../stores/useLaunchStore";

/** When finished, the card goes away by itself after 15 s. */
const AUTO_HIDE_MS = 15_000;
/** (05/12) The pilot's choice: the card minimized to a small pill. */
const MINI_KEY = "launch.card.minimized";

/**
 * (02/11) Stage 6 — card of the running sequence (bottom center, away
 * from the notices): steps with their state, countdown, «Continue now» and Cancel.
 */
export function LaunchProgressCard() {
  const run = useLaunchStore((s) => s.run);
  // Only redraws the countdown; the time is read when painting.
  const [, setTick] = useState(0);
  const [hover, setHover] = useState(false);
  const [mini, setMiniState] = useState(() => localStorage.getItem(MINI_KEY) === "1");
  const setMini = (v: boolean) => {
    setMiniState(v);
    localStorage.setItem(MINI_KEY, v ? "1" : "0");
  };

  const counting = run?.state === "running" && run.steps.some((s) => s.status === "waiting" && s.waitUntilMs);
  useEffect(() => {
    if (!counting) return;
    const id = window.setInterval(() => setTick((n) => n + 1), 500);
    return () => window.clearInterval(id);
  }, [counting]);

  const finished = !!run && run.state !== "running";
  useEffect(() => {
    // If a script stopped the startup, the reason stays until you close it.
    if (!finished || hover || run?.state === "stopped") return;
    const id = window.setTimeout(() => useLaunchStore.getState().dismissRun(), AUTO_HIDE_MS);
    return () => window.clearTimeout(id);
  }, [finished, hover, run?.runId]);

  if (!run) return null;
  const total = run.steps.length;
  const done = run.steps.filter((s) => !["pending", "waiting", "opening"].includes(s.status)).length;
  const failed = run.steps.filter((s) => s.status === "failed").length;
  const pct = total > 0 ? Math.round((done / total) * 100) : 0;

  if (mini) {
    // (05/12) Minimized: a small pill, bottom center, that leaves the screen free.
    return (
      <div
        onMouseEnter={() => setHover(true)}
        onMouseLeave={() => setHover(false)}
        className="fixed bottom-4 left-1/2 z-[66] flex -translate-x-1/2 items-center overflow-hidden rounded-full border border-sf-border bg-sf-bg shadow-2xl ring-1 ring-sf-border"
      >
        <button
          type="button"
          onClick={() => setMini(false)}
          title={t("launch.run.expand")}
          className="relative flex items-center gap-2 py-1.5 pl-3 pr-2.5 text-xs hover:bg-sf-raised"
        >
          {run.state === "running" ? (
            <Loader2 className="h-3.5 w-3.5 animate-spin text-brand-400" />
          ) : (
            <Rocket className="h-3.5 w-3.5 text-brand-400" />
          )}
          <span className="max-w-[180px] truncate font-semibold text-sf-text">{run.name}</span>
          <span className="tabular-nums text-sf-muted">
            {done}/{total}
          </span>
          <ChevronUp className="h-3.5 w-3.5 text-sf-muted" />
          <span
            className={cn("absolute bottom-0 left-0 h-0.5", failed > 0 ? "bg-amber-400" : "bg-emerald-400")}
            style={{ width: `${pct}%` }}
          />
        </button>
        {run.state !== "running" && (
          <button
            type="button"
            onClick={() => useLaunchStore.getState().dismissRun()}
            aria-label={t("launch.run.dismiss")}
            className="border-l border-sf-border px-2 py-1.5 text-sf-muted hover:bg-sf-raised hover:text-sf-text"
          >
            <X className="h-3.5 w-3.5" />
          </button>
        )}
      </div>
    );
  }

  return (
    <div
      onMouseEnter={() => setHover(true)}
      onMouseLeave={() => setHover(false)}
      className="fixed bottom-4 left-1/2 z-[66] w-[min(400px,calc(100vw-2rem))] -translate-x-1/2 overflow-hidden rounded-2xl border border-sf-border bg-sf-bg shadow-2xl ring-1 ring-sf-border"
    >
      <div className="flex items-center gap-2.5 px-4 pb-2 pt-3">
        <Rocket className="h-4 w-4 shrink-0 text-brand-400" />
        <div className="min-w-0 flex-1">
          <p className="truncate text-sm font-semibold text-sf-text">
            {run.state === "running"
              ? run.name
              : run.state === "cancelled"
                ? t("launch.run.cancelled_title")
                : run.state === "stopped"
                  ? t("launch.run.stopped_title")
                  : t("launch.run.done")}
            {run.testAll && (
              <span className="ml-2 rounded bg-sf-raised px-1.5 py-0.5 text-[10px] font-semibold uppercase tracking-wide text-sf-muted">
                {t("launch.run.title_test")}
              </span>
            )}
          </p>
          <p className="text-[11px] text-sf-muted">
            {run.state === "running" ? t("launch.run.progress", { done: String(done), total: String(total) }) : run.name}
          </p>
        </div>
        <button
          type="button"
          onClick={() => setMini(true)}
          aria-label={t("launch.run.minimize")}
          title={t("launch.run.minimize")}
          className="rounded-md p-1.5 text-sf-muted hover:bg-sf-raised hover:text-sf-text"
        >
          <Minus className="h-4 w-4" />
        </button>
        {run.state === "running" ? (
          <button
            type="button"
            onClick={() => void useLaunchStore.getState().cancel()}
            className="rounded-lg border border-sf-border px-2.5 py-1 text-xs font-medium text-sf-text hover:bg-sf-raised"
          >
            {t("launch.run.cancel")}
          </button>
        ) : (
          <button
            type="button"
            onClick={() => useLaunchStore.getState().dismissRun()}
            aria-label={t("launch.run.dismiss")}
            className="rounded-md p-1.5 text-sf-muted hover:bg-sf-raised hover:text-sf-text"
          >
            <X className="h-4 w-4" />
          </button>
        )}
      </div>
      <div className="mx-4 h-1 overflow-hidden rounded-full bg-sf-raised">
        <div
          className={cn("h-full rounded-full transition-all", failed > 0 ? "bg-amber-400" : "bg-emerald-400")}
          style={{ width: `${pct}%` }}
        />
      </div>
      <ul className="max-h-56 space-y-1 overflow-y-auto px-4 py-2.5">
        {run.steps.map((s) => (
          <StepLine key={s.id} step={s} />
        ))}
      </ul>
      {run.restartSim && (
        <p className="border-t border-sf-border px-4 py-2 text-[11px] font-medium leading-snug text-amber-300">
          {t("dispatch.restart_sim")}
        </p>
      )}
      {run.closing.length > 0 && (
        <p className="border-t border-sf-border px-4 py-2 text-[11px] leading-snug text-sf-muted">
          {t("launch.run.closing", { names: run.closing.join(", ") })}
        </p>
      )}
    </div>
  );
}

/**
 * (05/12) The running sequence's steps inside a dialog (the card sits
 * under dialogs' backdrops): the interrupted-flight notice shows them where
 * the pilot pressed «Open with …».
 */
export function LaunchRunSteps() {
  const run = useLaunchStore((s) => s.run);
  const [, setTick] = useState(0);
  const counting = run?.state === "running" && run.steps.some((s) => s.status === "waiting" && s.waitUntilMs);
  useEffect(() => {
    if (!counting) return;
    const id = window.setInterval(() => setTick((n) => n + 1), 500);
    return () => window.clearInterval(id);
  }, [counting]);
  if (!run) return null;
  const total = run.steps.length;
  const done = run.steps.filter((s) => !["pending", "waiting", "opening"].includes(s.status)).length;
  const failed = run.steps.some((s) => s.status === "failed");
  return (
    <div className="rounded-lg bg-sf-surface/70 px-3 py-2 ring-1 ring-sf-border">
      <div className="mb-1.5 flex items-center gap-2">
        <span className="min-w-0 flex-1 truncate text-[11px] font-semibold text-sf-text">{run.name}</span>
        <span className="text-[11px] tabular-nums text-sf-muted">
          {run.state === "running" ? t("launch.run.progress", { done: String(done), total: String(total) }) : t("launch.run.done")}
        </span>
        {run.state === "running" && (
          <button
            type="button"
            onClick={() => void useLaunchStore.getState().cancel()}
            className="rounded-md border border-sf-border px-2 py-0.5 text-[11px] font-medium text-sf-text hover:bg-sf-raised"
          >
            {t("launch.run.cancel")}
          </button>
        )}
      </div>
      <div className="mb-2 h-1 overflow-hidden rounded-full bg-sf-raised">
        <div
          className={cn("h-full rounded-full transition-all", failed ? "bg-amber-400" : "bg-emerald-400")}
          style={{ width: `${total > 0 ? Math.round((done / total) * 100) : 0}%` }}
        />
      </div>
      <ul className="max-h-40 space-y-1 overflow-y-auto">
        {run.steps.map((s) => (
          <StepLine key={s.id} step={s} />
        ))}
      </ul>
    </div>
  );
}

function StepLine({ step }: { step: LaunchRunStep }) {
  const now = Date.now();
  const icon = {
    pending: <Circle className="h-3.5 w-3.5 text-sf-muted/60" />,
    waiting: <Clock className="h-3.5 w-3.5 text-sky-400" />,
    opening: <Loader2 className="h-3.5 w-3.5 animate-spin text-sky-400" />,
    opened: <CheckCircle2 className="h-3.5 w-3.5 text-emerald-400" />,
    already: <CircleCheck className="h-3.5 w-3.5 text-sf-muted" />,
    skipped: <MinusCircle className="h-3.5 w-3.5 text-sf-muted" />,
    failed: <XCircle className="h-3.5 w-3.5 text-rose-400" />,
    cancelled: <CircleSlash className="h-3.5 w-3.5 text-sf-muted/60" />,
  }[step.status];

  let note: string | null = null;
  if (step.status === "waiting") {
    note =
      step.wait === "menu"
        ? t("launch.run.wait_menu")
        : step.wait === "loaded"
          ? t("launch.run.wait_loaded")
          : t("launch.run.wait_seconds", {
              n: String(Math.max(0, Math.ceil(((step.waitUntilMs ?? now) - now) / 1000))),
            });
  } else if (step.status === "opening") {
    note = t(step.kind === "script" ? "launch.run.running_script" : "launch.run.opening");
  }
  else if (step.status === "already") note = t("launch.run.already");
  else if (step.status === "skipped") note = t("launch.run.skipped");
  else if (step.status === "cancelled") note = t("launch.run.cancelled");
  else if (step.status === "failed") note = launchError(step.error);
  if (step.kind === "adrenalin" && step.status === "opening") note = t("launch.run.adrenalin_working");
  if (step.kind === "addons") {
    const a = step.addons;
    if (step.status === "opening") note = t("launch.run.addons_working");
    else if (a && a.failed > 0) note = t("dispatch.failed", { n: a.failed });
    else if (a) note = t("dispatch.applied", { on: a.on, off: a.off });
  }

  return (
    <li className="flex items-center gap-2 text-xs">
      <span className="shrink-0">{icon}</span>
      <span
        className={cn(
          "min-w-0 flex-1 truncate",
          ["pending", "cancelled"].includes(step.status) ? "text-sf-muted" : "text-sf-text",
        )}
      >
        {step.name}
        {note && (
          <span className={cn("ml-1.5", step.status === "failed" ? "text-rose-300" : "text-sf-muted")}>· {note}</span>
        )}
      </span>
      {step.status === "waiting" && (
        <button
          type="button"
          onClick={() => void useLaunchStore.getState().skipWait()}
          className="shrink-0 rounded-md px-1.5 py-0.5 text-[11px] font-semibold text-brand-300 hover:bg-sf-raised"
        >
          {t("launch.run.skip")}
        </button>
      )}
    </li>
  );
}

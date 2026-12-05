import { useEffect, useRef, useState } from "react";
import { ChevronDown, History, Loader2, MonitorPlay, Play, Save } from "lucide-react";
import { listen } from "@tauri-apps/api/event";
import { api, isTauri } from "../lib/tauri";
import { t, intlLocale } from "../lib/i18n";
import { cn } from "../lib/cn";
import { useUnits } from "../lib/units";
import { useEscapeLayer } from "../lib/escapeLayers";
import { useFlightLogStore } from "../stores/useFlightLogStore";
import { useToastStore } from "../stores/useToastStore";
import { useAppStore } from "../stores/useAppStore";
import { useLaunchStore } from "../stores/useLaunchStore";
import type { AutosaveConfig, FlightSave, LaunchStep } from "../lib/types";
import { phaseDisplay } from "./FlyingNowBadge";
import { LaunchRunSteps } from "./LaunchProgressCard";
import { requestSettingsGroup, scrollToSettingsSection } from "./SettingsModal";

/**
 * (#22 stage 3) A flight's autosaves where the pilot needs them: the
 * interrupted-flight notice, «In flight» and the FlightBook. Resuming loads
 * the save in the sim as the same flight (the watcher continues it).
 */

/** A flight's saves, newest first; refreshed when a new one is written. */
export function useFlightSaves(flightId: number | null): {
  saves: FlightSave[];
  loaded: boolean;
} {
  const [saves, setSaves] = useState<FlightSave[]>([]);
  const [loaded, setLoaded] = useState(false);
  useEffect(() => {
    setSaves([]);
    setLoaded(false);
    if (flightId == null || !isTauri) return;
    let alive = true;
    const load = () =>
      api
        .flightSaves(flightId)
        .then((s) => alive && (setSaves(s), setLoaded(true)))
        .catch(() => alive && setLoaded(true));
    load();
    const un = listen<{ flightId: number; ok: boolean }>("autosave://saved", (e) => {
      if (e.payload.flightId === flightId && e.payload.ok) load();
    });
    return () => {
      alive = false;
      void un.then((f) => f());
    };
  }, [flightId]);
  return { saves, loaded };
}

/** The autosave settings (to say when it is off). */
function useAutosaveConfig(): AutosaveConfig | null {
  const [cfg, setCfg] = useState<AutosaveConfig | null>(null);
  useEffect(() => {
    void api
      .autosaveConfig()
      .then(setCfg)
      .catch(() => {});
  }, []);
  return cfg;
}

/** Sends a save to the sim; the outcome arrives as `autosave://loaded`. */
async function resume(save: FlightSave): Promise<boolean> {
  try {
    await api.autosaveLoad(save.path, save.flightId);
    return true;
  } catch (e) {
    const reason = typeof e === "string" ? e : "other";
    const key = `autosave.load.err.${reason}`;
    useToastStore.getState().push({
      kind: "error",
      title: t("autosave.load.failed"),
      message: t(key) === key ? String(e) : t(key),
    });
    return false;
  }
}

function clock(iso: string): string {
  const d = new Date(iso);
  return Number.isNaN(d.getTime())
    ? ""
    : d.toLocaleTimeString(intlLocale(), {
        hour: "2-digit",
        minute: "2-digit",
      });
}

function ago(iso: string, now = Date.now()): string {
  const ms = now - Date.parse(iso);
  if (!Number.isFinite(ms)) return "";
  const rtf = new Intl.RelativeTimeFormat(intlLocale(), { numeric: "auto" });
  const min = Math.round(ms / 60_000);
  if (min < 1) return rtf.format(0, "minute");
  if (min < 60) return rtf.format(-min, "minute");
  const h = Math.round(min / 60);
  if (h < 48) return rtf.format(-h, "hour");
  return rtf.format(-Math.round(h / 24), "day");
}

/** Whether the sim is open (a save can only be loaded then). */
function SimState({ connected, flightId }: { connected: boolean; flightId?: number }) {
  const run = useLaunchStore((s) => s.run);
  return (
    <div className="space-y-2">
      <div
        className={cn(
          "flex items-center gap-2 rounded-lg px-2.5 py-1.5 text-[11px]",
          connected ? "bg-emerald-500/10 text-emerald-200" : "bg-amber-500/10 text-amber-200",
        )}
      >
        <span
          className={cn("h-2 w-2 shrink-0 rounded-full", connected ? "bg-emerald-400" : "animate-pulse bg-amber-400")}
        />
        <span className="min-w-0 flex-1">{connected ? t("autosave.sim.ready") : t("autosave.resume.need_sim")}</span>
        {!connected && flightId != null && <OpenSimButton flightId={flightId} />}
      </div>
      {/* (05/12) The sequence's steps here: its card stays under this dialog. */}
      {flightId != null && run && !run.testAll && (run.state === "running" || !connected) && <LaunchRunSteps />}
    </div>
  );
}

/** The simulator alone (no sequence): what «Test» opens for a sim step. */
const SIM_ONLY: LaunchStep = {
  id: "sim",
  kind: "sim",
  name: "",
  target: "",
  args: "",
  process: [],
  open: "normal",
  wait: "seconds",
  waitSeconds: 0,
  close: "stay",
};

/**
 * (05/12) «Open the simulator» for an interrupted flight: with the startup
 * sequence that opened it for this flight when there was one (its apps and
 * the sim, in order), else the simulator alone.
 */
export function OpenSimButton({ flightId }: { flightId: number }) {
  const sequences = useLaunchStore((s) => s.sequences);
  const loaded = useLaunchStore((s) => s.loaded);
  const run = useLaunchStore((s) => s.run);
  const [seqId, setSeqId] = useState<number | null>(null);
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    if (!loaded) void useLaunchStore.getState().load();
  }, [loaded]);
  useEffect(() => {
    if (!isTauri) return;
    let alive = true;
    void api
      .launchSequenceForFlight(flightId)
      .then((id) => alive && setSeqId(id))
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, [flightId]);
  const seq = seqId != null ? sequences.find((s) => s.id === seqId) : undefined;
  const running = run?.state === "running";
  const done = run ? run.steps.filter((s) => !["pending", "waiting", "opening"].includes(s.status)).length : 0;

  const go = async () => {
    if (busy || running) return;
    setBusy(true);
    try {
      if (seq) {
        await useLaunchStore.getState().launch(seq.id);
      } else {
        await useLaunchStore.getState().testStep({ ...SIM_ONLY, name: t("autosave.open_sim.sim") });
      }
    } finally {
      setBusy(false);
    }
  };

  return (
    <button
      type="button"
      onClick={() => void go()}
      disabled={busy || running}
      title={seq ? t("autosave.open_sim.flow_tooltip", { name: seq.name }) : t("autosave.open_sim.tooltip")}
      className="inline-flex max-w-[60%] shrink-0 items-center gap-1.5 rounded-md bg-amber-400 px-2.5 py-1 text-[11px] font-semibold text-amber-950 transition-colors hover:bg-amber-300 disabled:cursor-wait disabled:opacity-60"
    >
      {busy || running ? (
        <Loader2 className="h-3 w-3 shrink-0 animate-spin" />
      ) : (
        <MonitorPlay className="h-3 w-3 shrink-0" />
      )}
      <span className="truncate">
        {running
          ? t("launch.btn.running", {
              done: String(done),
              total: String(run?.steps.length ?? 0),
            })
          : seq
            ? t("autosave.open_sim.flow", { name: seq.name })
            : t("autosave.open_sim")}
      </span>
    </button>
  );
}

function ResumeButton({
  save,
  connected,
  busy,
  onClick,
  big,
}: {
  save: FlightSave;
  connected: boolean;
  busy: boolean;
  onClick: () => void;
  big?: boolean;
}) {
  return (
    <button
      type="button"
      disabled={!connected || busy}
      title={connected ? t("autosave.resume.tooltip") : t("autosave.load.err.not_connected")}
      onClick={onClick}
      data-save={save.id}
      className={cn(
        "inline-flex shrink-0 items-center justify-center gap-1.5 rounded-lg font-semibold transition-colors disabled:cursor-not-allowed disabled:opacity-45",
        big
          ? "bg-emerald-500 px-3.5 py-2 text-xs text-emerald-950 hover:bg-emerald-400"
          : "px-2 py-1 text-[11px] text-sf-text hover:bg-sf-raised",
      )}
    >
      {busy ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : <Play className={big ? "h-3.5 w-3.5" : "h-3 w-3"} />}
      {big ? t("autosave.resume.here") : t("autosave.resume")}
    </button>
  );
}

/** Altitude, phase and «manual» of a save, as small chips. */
function SaveChips({ save }: { save: FlightSave }) {
  const u = useUnits();
  const chips = [
    save.altFt != null ? u.fmt.altitude(save.altFt) : null,
    save.phase ? phaseDisplay(save.phase.toLowerCase()).short : null,
    save.trigger === "manual" ? t("autosave.list.manual") : null,
  ].filter((x): x is string => !!x);
  return (
    <span className="flex flex-wrap gap-1">
      {chips.map((c) => (
        <span key={c} className="rounded bg-sf-raised px-1.5 py-px font-mono text-[10px] text-sf-text/80">
          {c}
        </span>
      ))}
    </span>
  );
}

/**
 * The saves of one flight: the newest one large with «Resume from here»,
 * the older ones as compact rows. Resuming needs the sim open (its main
 * menu is enough).
 */
export function FlightSavesList({
  flightId,
  onResumed,
  emptyText,
  hideLatest,
}: {
  flightId: number;
  /** A load was sent to the sim. */
  onResumed?: () => void;
  /** Shown when the flight has no saves (nothing is shown if absent). */
  emptyText?: string;
  /** Only the older saves (the caller shows the newest itself). */
  hideLatest?: boolean;
}) {
  const { saves, loaded } = useFlightSaves(flightId);
  const connected = useFlightLogStore((s) => !!s.status?.simconnectConnected);
  const [busy, setBusy] = useState<number | null>(null);
  const go = async (s: FlightSave) => {
    setBusy(s.id);
    const ok = await resume(s);
    setBusy(null);
    if (ok) onResumed?.();
  };

  if (!loaded) return null;
  if (saves.length === 0) {
    return emptyText ? (
      <p className="rounded-lg bg-sf-surface px-3 py-3 text-center text-[11px] leading-relaxed text-sf-muted ring-1 ring-sf-border">
        {emptyText}
      </p>
    ) : null;
  }
  const [latest, ...older] = saves;
  return (
    <div className="space-y-2.5">
      {!hideLatest && (
        <>
          <SimState connected={connected} flightId={flightId} />
          <div className="flex items-center gap-3 rounded-xl bg-sf-surface p-3 ring-1 ring-emerald-500/30">
            <span className="flex h-10 w-10 shrink-0 items-center justify-center rounded-lg bg-emerald-500/15 text-emerald-300 ring-1 ring-emerald-500/30">
              <Save className="h-4 w-4" />
            </span>
            <span className="min-w-0 flex-1">
              <span className="block text-[10px] font-semibold uppercase tracking-wide text-emerald-300">
                {t("autosave.list.latest")}
              </span>
              <span className="flex items-baseline gap-1.5">
                <span className="font-mono text-base font-bold text-sf-text">{clock(latest.createdAt)}</span>
                <span className="text-[11px] text-sf-muted">{ago(latest.createdAt)}</span>
              </span>
              <span className="mt-1 block">
                <SaveChips save={latest} />
              </span>
            </span>
            <ResumeButton
              save={latest}
              connected={connected}
              busy={busy === latest.id}
              onClick={() => void go(latest)}
              big
            />
          </div>
        </>
      )}
      {older.length > 0 && (
        <div>
          {!hideLatest && (
            <div className="mb-1 px-1 text-[10px] font-semibold uppercase tracking-wide text-sf-muted">
              {t("autosave.list.older")}
            </div>
          )}
          <ul className="divide-y divide-sf-border overflow-hidden rounded-xl bg-sf-surface/60 ring-1 ring-sf-border">
            {older.map((s) => (
              <li key={s.id} className="flex items-center gap-2.5 px-3 py-1.5">
                <span className="font-mono text-xs font-semibold text-sf-text">{clock(s.createdAt)}</span>
                <span className="text-[11px] text-sf-muted">{ago(s.createdAt)}</span>
                <span className="min-w-0 flex-1">
                  <SaveChips save={s} />
                </span>
                <ResumeButton save={s} connected={connected} busy={busy === s.id} onClick={() => void go(s)} />
              </li>
            ))}
          </ul>
        </div>
      )}
    </div>
  );
}

/**
 * (05/12) «Save now» while flying. The watcher takes it on its next sample;
 * the outcome arrives as `autosave://saved` (with a timeout in case the sim
 * never answers).
 */
function SaveNowButton({ flightId }: { flightId: number }) {
  const connected = useFlightLogStore((s) => !!s.status?.simconnectConnected);
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    if (!busy || !isTauri) return;
    const stop = window.setTimeout(() => setBusy(false), 15_000);
    const un = listen<{
      flightId: number | null;
      ok: boolean;
      manual?: boolean;
      reason?: string;
    }>("autosave://saved", (e) => {
      if (e.payload.flightId != null && e.payload.flightId !== flightId) return;
      setBusy(false);
      if (!e.payload.ok && e.payload.manual) {
        const key = `autosave.save_now.err.${e.payload.reason ?? "other"}`;
        useToastStore.getState().push({
          kind: "error",
          title: t("autosave.save_now.failed"),
          message: t(key) === key ? undefined : t(key),
        });
      }
    });
    return () => {
      window.clearTimeout(stop);
      void un.then((f) => f());
    };
  }, [busy, flightId]);

  return (
    <button
      type="button"
      disabled={!connected || busy}
      title={connected ? t("autosave.save_now.tooltip") : t("autosave.load.err.not_connected")}
      onClick={async () => {
        setBusy(true);
        try {
          await api.autosaveSaveNow();
        } catch (e) {
          setBusy(false);
          const key = `autosave.load.err.${typeof e === "string" ? e : "other"}`;
          useToastStore.getState().push({
            kind: "error",
            title: t("autosave.save_now.failed"),
            message: t(key) === key ? String(e) : t(key),
          });
        }
      }}
      className="mb-3 inline-flex w-full items-center justify-center gap-2 rounded-lg bg-emerald-500 px-3 py-2 text-xs font-semibold text-emerald-950 transition-colors hover:bg-emerald-400 disabled:cursor-not-allowed disabled:opacity-45"
    >
      {busy ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : <Save className="h-3.5 w-3.5" />}
      {busy ? t("autosave.save_now.busy") : t("autosave.save_now")}
    </button>
  );
}

/** (05/12) The current flight's saves, read only: one line each. */
function SaveTimeline({ saves }: { saves: FlightSave[] }) {
  const u = useUnits();
  if (saves.length === 0) {
    return (
      <p className="rounded-lg bg-sf-surface px-3 py-3 text-center text-[11px] leading-relaxed text-sf-muted ring-1 ring-sf-border">
        {t("autosave.badge.none")}
      </p>
    );
  }
  return (
    <ul className="divide-y divide-sf-border overflow-hidden rounded-xl bg-sf-surface/60 ring-1 ring-sf-border">
      {saves.map((s, i) => {
        const detail = [
          s.altFt != null ? u.fmt.altitude(s.altFt) : null,
          s.phase ? phaseDisplay(s.phase.toLowerCase()).short : null,
        ]
          .filter(Boolean)
          .join(" · ");
        return (
          <li key={s.id} className="flex items-center gap-2.5 whitespace-nowrap px-3 py-2">
            <span className={cn("h-1.5 w-1.5 shrink-0 rounded-full", i === 0 ? "bg-emerald-400" : "bg-sf-muted/50")} />
            <span className="font-mono text-xs font-semibold tabular-nums text-sf-text">{clock(s.createdAt)}</span>
            <span className="text-[11px] text-sf-muted">{ago(s.createdAt)}</span>
            <span className="ml-auto truncate text-[11px] text-sf-text/80">{detail}</span>
            {s.trigger === "manual" && (
              <span className="rounded bg-sky-500/15 px-1.5 py-px text-[10px] font-medium text-sky-300">
                {t("autosave.list.manual")}
              </span>
            )}
          </li>
        );
      })}
    </ul>
  );
}

/**
 * «In flight»: how the current flight's autosave goes (last save, how many
 * kept), with the saves a click away.
 */
export function AutosaveBadge({ flightId }: { flightId: number }) {
  const u = useUnits();
  const cfg = useAutosaveConfig();
  const { saves } = useFlightSaves(flightId);
  const [open, setOpen] = useState(false);
  const [, tick] = useState(0);
  const ref = useRef<HTMLDivElement | null>(null);
  useEscapeLayer(() => setOpen(false), open);
  useEffect(() => {
    const id = window.setInterval(() => tick((n) => n + 1), 30_000);
    return () => window.clearInterval(id);
  }, []);
  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => {
      if (ref.current && !ref.current.contains(e.target as Node)) setOpen(false);
    };
    window.addEventListener("mousedown", onDown);
    return () => window.removeEventListener("mousedown", onDown);
  }, [open]);
  if (!cfg) return null;

  const last = saves[0];
  const label = !cfg.enabled
    ? t("autosave.badge.off")
    : last
      ? t("autosave.badge.last", { ago: ago(last.createdAt) })
      : t("autosave.badge.waiting");

  return (
    <div ref={ref} className="relative">
      <button
        type="button"
        onClick={() => setOpen((v) => !v)}
        aria-expanded={open}
        title={t("autosave.badge.tooltip")}
        className={cn(
          "inline-flex items-center gap-1.5 rounded-md px-2 py-0.5 text-[11px] font-medium ring-1",
          !cfg.enabled
            ? "bg-sf-raised text-sf-muted ring-sf-border"
            : last
              ? "bg-emerald-500/10 text-emerald-300 ring-emerald-500/30"
              : "bg-sky-500/10 text-sky-300 ring-sky-500/30",
        )}
      >
        <History className="h-3 w-3" />
        {label}
        {saves.length > 0 && <span className="tabular-nums opacity-70">· {saves.length}</span>}
      </button>
      {open && (
        <div className="absolute left-0 top-full z-30 mt-2 w-[22rem] rounded-xl border border-sf-border bg-sf-bg p-3 shadow-2xl">
          <div className="mb-2 flex items-center justify-between gap-2">
            <span className="text-xs font-semibold text-sf-text">{t("autosave.badge.title")}</span>
            <button
              type="button"
              onClick={() => {
                setOpen(false);
                requestSettingsGroup("flight");
                useAppStore.getState().setView("settings");
                setTimeout(() => scrollToSettingsSection("autosave"), 250);
              }}
              className="text-[11px] text-brand-300 hover:text-brand-200"
            >
              {t("autosave.badge.settings")}
            </button>
          </div>
          <p className="mb-2.5 text-[11px] leading-relaxed text-sf-muted">
            {cfg.enabled
              ? t("autosave.summary", {
                  min: cfg.intervalMin,
                  height: u.fmt.altitude(cfg.minAglFt),
                })
              : t("autosave.summary.off")}
          </p>
          <SaveNowButton flightId={flightId} />
          <SaveTimeline saves={saves} />
          <p className="mt-2.5 text-[10px] leading-relaxed text-sf-muted">{t("autosave.badge.resume_note")}</p>
        </div>
      )}
    </div>
  );
}

/**
 * FlightBook: an interrupted flight (still open, not flying now) that has
 * autosaves — one slim bar: resume from the newest, or open the older ones.
 */
export function InterruptedFlightBar({
  flightId,
  origin,
  dest,
}: {
  flightId: number;
  origin: string | null;
  dest: string | null;
}) {
  const u = useUnits();
  const { saves } = useFlightSaves(flightId);
  const connected = useFlightLogStore((s) => !!s.status?.simconnectConnected);
  const [open, setOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  if (saves.length === 0) return null;
  const latest = saves[0];
  const older = saves.length - 1;
  return (
    <div className="shrink-0 overflow-hidden rounded-xl border border-amber-500/30 bg-gradient-to-r from-amber-500/10 via-sf-surface to-sf-surface">
      <div className="flex items-center gap-3 px-3 py-2">
        <span className="flex h-9 w-9 shrink-0 items-center justify-center rounded-lg bg-amber-500/15 text-amber-300 ring-1 ring-amber-500/30">
          <History className="h-4 w-4" />
        </span>
        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-2">
            <span className="text-sm font-semibold text-sf-text">{t("autosave.bar.title")}</span>
            <span className="font-mono text-xs font-semibold text-amber-200">
              {origin ?? "····"} → {dest ?? "····"}
            </span>
          </div>
          <div className="flex items-center gap-1.5 truncate text-[11px] text-sf-muted">
            <span className={cn("h-1.5 w-1.5 shrink-0 rounded-full", connected ? "bg-emerald-400" : "bg-amber-400")} />
            {t("autosave.bar.latest", {
              ago: ago(latest.createdAt),
              alt: latest.altFt != null ? u.fmt.altitude(latest.altFt) : "—",
            })}
            {!connected && <span className="text-amber-200/90">· {t("autosave.bar.open_sim")}</span>}
          </div>
        </div>
        {!connected && <OpenSimButton flightId={flightId} />}
        {older > 0 && (
          <button
            type="button"
            onClick={() => setOpen((v) => !v)}
            aria-expanded={open}
            className="inline-flex shrink-0 items-center gap-1 rounded-lg px-2 py-1.5 text-[11px] font-medium text-sf-muted hover:bg-sf-raised hover:text-sf-text"
          >
            {t("autosave.bar.older", { n: older })}
            <ChevronDown className={cn("h-3.5 w-3.5 transition-transform", open && "rotate-180")} />
          </button>
        )}
        <ResumeButton
          save={latest}
          connected={connected}
          busy={busy}
          big
          onClick={async () => {
            setBusy(true);
            await resume(latest);
            setBusy(false);
          }}
        />
      </div>
      {open && (
        <div className="border-t border-amber-500/20 px-3 py-2.5">
          <FlightSavesList flightId={flightId} hideLatest onResumed={() => setOpen(false)} />
        </div>
      )}
    </div>
  );
}

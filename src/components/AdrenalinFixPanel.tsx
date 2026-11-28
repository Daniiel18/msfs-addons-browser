import { useCallback, useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { AlertTriangle, ArrowRight, CheckCircle2, ChevronDown, Info, Loader2, RefreshCw, Save, XCircle } from "lucide-react";
import { api, isTauri } from "../lib/tauri";
import { getActiveLocale, t } from "../lib/i18n";
import { cn } from "../lib/cn";
import type { AdrenalinLine, AdrenalinRun, AdrenalinStatus } from "../lib/types";
import { useToastStore } from "../stores/useToastStore";

/** Date and time in the app's language. Accepts ISO or «2026-11-14 11:31» (local time). */
function when(value: string): string {
  const d = new Date(value.includes("T") ? value : value.replace(" ", "T"));
  if (Number.isNaN(d.getTime())) return value;
  return d.toLocaleString(getActiveLocale(), { day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" });
}

function LineRow({ line }: { line: AdrenalinLine }) {
  if (line.k === "step") {
    return <div className="mt-1.5 text-[11px] font-medium text-sf-text first:mt-0">{line.text}</div>;
  }
  const icon =
    line.k === "ok" ? (
      <CheckCircle2 className="h-3 w-3 text-emerald-400" />
    ) : line.k === "done" ? (
      <CheckCircle2 className="h-3 w-3 text-brand-400" />
    ) : line.k === "would" ? (
      <ArrowRight className="h-3 w-3 text-amber-300" />
    ) : line.k === "warn" ? (
      <AlertTriangle className="h-3 w-3 text-amber-300" />
    ) : line.k === "fail" ? (
      <XCircle className="h-3 w-3 text-red-400" />
    ) : (
      <Info className="h-3 w-3 text-sf-muted" />
    );
  return (
    <div className="flex items-start gap-1.5 pl-2 text-[11px] text-sf-muted">
      <span className="mt-0.5 shrink-0">{icon}</span>
      <span className={cn("min-w-0 break-words", line.k === "done" && "text-sf-text", line.k === "fail" && "text-red-300")}>
        {line.text}
      </span>
    </div>
  );
}

function OutcomeBadge({ run }: { run: AdrenalinRun }) {
  const style =
    run.outcome === "cambios"
      ? "border-brand-500/40 bg-brand-500/15 text-brand-200"
      : run.outcome === "fallo"
        ? "border-red-500/40 bg-red-500/10 text-red-300"
        : run.outcome === "pendiente"
          ? "border-amber-500/40 bg-amber-500/10 text-amber-200"
          : "border-emerald-500/30 bg-emerald-500/10 text-emerald-300";
  return (
    <span className={cn("shrink-0 rounded border px-1.5 py-px text-[10px]", style)}>
      {t(`settings.adrenalin.outcome.${run.outcome}`)}
    </span>
  );
}

/** (16/11) AMD Adrenalin fix for MSFS: what the script
 *  `Arreglar-Adrenalin-MSFS.ps1` did with its scheduled task, now inside
 *  SimFleet, plus (28/11) the GPU's Performance › Tuning. On opening and every hour; it can always be turned off, and after 7 days without
 *  having to fix anything it says so. */
export function AdrenalinFixPanel() {
  const [status, setStatus] = useState<AdrenalinStatus | null>(null);
  const [runs, setRuns] = useState<AdrenalinRun[]>([]);
  const [open, setOpen] = useState<number | null>(null);
  const [busy, setBusy] = useState<"toggle" | "check" | "save" | "task" | "permission" | null>(null);
  const [saved, setSaved] = useState<AdrenalinLine[] | null>(null);
  const pushToast = useToastStore((s) => s.push);

  const load = useCallback(async () => {
    const [s, r] = await Promise.all([api.adrenalinStatus(), api.adrenalinRuns(30)]);
    setStatus(s);
    setRuns(r);
  }, []);

  useEffect(() => {
    let alive = true;
    const reload = () =>
      load().catch(() => {
        if (alive) setStatus(null);
      });
    void reload();
    const off = isTauri ? listen("adrenalin://changed", () => void reload()) : null;
    return () => {
      alive = false;
      void off?.then((f) => f());
    };
  }, [load]);

  const enabled = status?.enabled ?? true;
  const running = status?.running || busy === "check";

  const toggle = async () => {
    if (!status || busy) return;
    setBusy("toggle");
    try {
      await api.adrenalinSetEnabled(!enabled);
      setStatus({ ...status, enabled: !enabled });
    } catch (e) {
      pushToast({ kind: "error", title: t("settings.adrenalin.error"), message: String(e) });
    } finally {
      setBusy(null);
    }
  };

  const checkNow = async () => {
    if (busy || running) return;
    setBusy("check");
    try {
      const run = await api.adrenalinRunNow();
      setOpen(run.id);
      pushToast({
        kind: run.outcome === "fallo" ? "error" : "success",
        title: t("settings.adrenalin.check_done"),
        message: t(`settings.adrenalin.outcome.${run.outcome}`),
      });
    } catch (e) {
      pushToast({ kind: "info", title: t("settings.adrenalin.check_skipped"), message: String(e) });
    } finally {
      setBusy(null);
      void load().catch(() => undefined);
    }
  };

  const saveProfile = async () => {
    if (busy) return;
    setBusy("save");
    try {
      const [ok, lines] = await api.adrenalinSaveProfile();
      setSaved(lines);
      pushToast({
        kind: ok ? "success" : "error",
        title: ok ? t("settings.adrenalin.save_ok") : t("settings.adrenalin.save_failed"),
      });
    } catch (e) {
      pushToast({ kind: "error", title: t("settings.adrenalin.save_failed"), message: String(e) });
    } finally {
      setBusy(null);
      void load().catch(() => undefined);
    }
  };

  const removeTask = async () => {
    if (busy) return;
    setBusy("task");
    try {
      const gone = await api.adrenalinRemoveOldTask();
      pushToast({
        kind: gone ? "success" : "info",
        title: gone ? t("settings.adrenalin.remove_task_done") : t("settings.adrenalin.remove_task_no"),
      });
    } catch (e) {
      pushToast({ kind: "error", title: t("settings.adrenalin.remove_task_no"), message: String(e) });
    } finally {
      setBusy(null);
      void load().catch(() => undefined);
    }
  };

  /** Grant or remove the permission to fix (Windows asks for permission each time). */
  const permission = async (give: boolean) => {
    if (busy) return;
    setBusy("permission");
    try {
      const ok = give ? await api.adrenalinGrantPermission() : await api.adrenalinRevokePermission();
      pushToast({
        kind: ok ? "success" : "info",
        title: ok
          ? t(give ? "settings.adrenalin.permission_given" : "settings.adrenalin.permission_removed")
          : t("settings.adrenalin.permission_denied"),
      });
    } catch (e) {
      pushToast({ kind: "error", title: t("settings.adrenalin.permission_denied"), message: String(e) });
    } finally {
      setBusy(null);
      void load().catch(() => undefined);
    }
  };

  if (!status) {
    return <div className="text-[11px] text-sf-muted">{t("settings.adrenalin.loading")}</div>;
  }

  const notes: { tone: "amber" | "green" | "muted"; text: string }[] = [];
  if (!status.installed) notes.push({ tone: "muted", text: t("settings.adrenalin.not_installed") });
  if (status.mode === "readOnly") notes.push({ tone: "amber", text: t("settings.adrenalin.read_only") });
  if (status.mode === "sandbox") notes.push({ tone: "amber", text: t("settings.adrenalin.sandbox") });
  if (enabled && status.quietDays != null && status.quietDays >= status.idleDays) {
    notes.push({ tone: "green", text: t("settings.adrenalin.quiet", { n: status.quietDays }) });
  }
  if (enabled && status.skipped && status.skippedAt && !status.oldTask) {
    notes.push({ tone: "muted", text: t("settings.adrenalin.skipped", { when: when(status.skippedAt), why: status.skipped }) });
  }

  return (
    <div className="space-y-2">
      <div className="rounded-md border border-sf-border bg-sf-surface px-3 py-2.5">
        <button
          type="button"
          onClick={() => void toggle()}
          disabled={busy === "toggle"}
          className="flex w-full cursor-pointer items-center justify-between gap-3 text-left disabled:opacity-60"
        >
          <div className="min-w-0 flex-1">
            <div className="text-xs text-sf-text">{t("settings.adrenalin.title")}</div>
            <div className="text-[11px] text-sf-muted">{t("settings.adrenalin.hint")}</div>
            {notes.map((n) => (
              <div
                key={n.text}
                className={cn(
                  "mt-1 text-[11px]",
                  n.tone === "amber" && "text-amber-300/90",
                  n.tone === "green" && "text-emerald-300/90",
                  n.tone === "muted" && "text-sf-muted",
                )}
              >
                {n.text}
              </div>
            ))}
          </div>
          <div
            className={cn(
              "relative h-6 w-11 shrink-0 rounded-full border transition-colors",
              enabled ? "border-brand-400 bg-brand-500" : "border-slate-600 bg-sf-border",
            )}
          >
            <span
              className={cn(
                "absolute top-0.5 h-5 w-5 rounded-full bg-white shadow-md transition-transform",
                enabled ? "translate-x-5" : "translate-x-0.5",
              )}
            />
          </div>
        </button>

        {status.oldTask && (
          <div className="mt-2 flex items-center justify-between gap-2 border-t border-sf-border/60 pt-2 text-[11px]">
            <span className="text-amber-300/90">{t("settings.adrenalin.old_task")}</span>
            <button
              type="button"
              onClick={() => void removeTask()}
              disabled={busy !== null}
              className="shrink-0 rounded border border-sf-border px-2 py-0.5 text-sf-text/90 hover:border-brand-500/40 disabled:opacity-60"
            >
              {busy === "task" ? <Loader2 className="h-3 w-3 animate-spin" /> : t("settings.adrenalin.remove_task")}
            </button>
          </div>
        )}

        {/* Permission to fix: AMD only lets its service be closed as administrator. */}
        {status.installed && status.mode === "real" && (
          <div className="mt-2 flex items-center justify-between gap-2 border-t border-sf-border/60 pt-2 text-[11px]">
            <span className={status.canFix ? "text-sf-muted" : "text-amber-300/90"}>
              {status.canFix ? t("settings.adrenalin.permission_ok") : t("settings.adrenalin.permission_missing")}
            </span>
            <button
              type="button"
              onClick={() => void permission(!status.canFix)}
              disabled={busy !== null || running}
              className="shrink-0 rounded border border-sf-border px-2 py-0.5 text-sf-text/90 hover:border-brand-500/40 disabled:opacity-60"
            >
              {busy === "permission" ? (
                <Loader2 className="h-3 w-3 animate-spin" />
              ) : status.canFix ? (
                t("settings.adrenalin.permission_remove")
              ) : (
                t("settings.adrenalin.permission_give")
              )}
            </button>
          </div>
        )}

        {status.installed && (
          <div className="mt-2 border-t border-sf-border/60 pt-2">
            <div className="flex flex-wrap items-center gap-2">
              <button
                type="button"
                onClick={() => void checkNow()}
                disabled={busy !== null || running}
                className="inline-flex items-center gap-1.5 rounded border border-sf-border px-2 py-1 text-[11px] text-sf-text/90 hover:border-brand-500/40 disabled:opacity-60"
              >
                {running ? <Loader2 className="h-3 w-3 animate-spin" /> : <RefreshCw className="h-3 w-3" />}
                {running ? t("settings.adrenalin.checking") : t("settings.adrenalin.check_now")}
              </button>
              <button
                type="button"
                onClick={() => void saveProfile()}
                disabled={busy !== null || running}
                className="inline-flex items-center gap-1.5 rounded border border-sf-border px-2 py-1 text-[11px] text-sf-text/90 hover:border-brand-500/40 disabled:opacity-60"
              >
                {busy === "save" ? <Loader2 className="h-3 w-3 animate-spin" /> : <Save className="h-3 w-3" />}
                {t("settings.adrenalin.save")}
              </button>
            </div>
            <div className="mt-1.5 text-[11px] text-sf-muted" title={status.fixDir ?? undefined}>
              {status.profiles.length > 0
                ? t("settings.adrenalin.saved_list", {
                    list: status.profiles.map((p) => `${p.sim} (${when(p.date)})`).join(", "),
                  })
                : t("settings.adrenalin.saved_none")}
            </div>
            {/* (28/11) Performance › Tuning of the GPU, saved with the same button. */}
            <div
              className={cn("mt-0.5 text-[11px]", status.gpu?.paused ? "text-amber-300/90" : "text-sf-muted")}
              title={status.fixDir ?? undefined}
            >
              {!status.gpu
                ? t("settings.adrenalin.saved_gpu_none")
                : t(status.gpu.preset ? "settings.adrenalin.saved_gpu_preset" : "settings.adrenalin.saved_gpu", {
                    cards: status.gpu.cards.join(", "),
                    when: when(status.gpu.date),
                  })}
              {status.gpu?.paused && ` ${t("settings.adrenalin.saved_gpu_paused")}`}
            </div>
            {saved && saved.length > 0 && (
              <div className="mt-1.5 rounded border border-sf-border/60 bg-sf-bg/40 px-2 py-1.5">
                {saved.map((l, i) => (
                  <LineRow key={i} line={l} />
                ))}
              </div>
            )}
          </div>
        )}
      </div>

      {(runs.length > 0 || status.installed) && (
        <div className="rounded-md border border-sf-border bg-sf-surface px-3 py-2.5">
          <div className="mb-1.5 text-xs text-sf-text">{t("settings.adrenalin.log_title")}</div>
          {runs.length === 0 ? (
            <div className="text-[11px] text-sf-muted">{t("settings.adrenalin.log_empty")}</div>
          ) : (
            <ul className="max-h-72 space-y-1 overflow-y-auto pr-1">
              {runs.map((r) => (
                <li key={r.id} className="rounded border border-sf-border/50">
                  <button
                    type="button"
                    onClick={() => setOpen(open === r.id ? null : r.id)}
                    className="flex w-full items-center gap-2 px-2 py-1 text-left text-[11px]"
                  >
                    <span className="w-28 shrink-0 tabular-nums text-sf-text/90">{when(r.startedAt)}</span>
                    <span className="min-w-0 flex-1 truncate text-sf-muted">{t(`settings.adrenalin.trigger.${r.trigger}`)}</span>
                    <OutcomeBadge run={r} />
                    <ChevronDown className={cn("h-3 w-3 shrink-0 text-sf-muted transition-transform", open === r.id && "rotate-180")} />
                  </button>
                  {open === r.id && (
                    <div className="border-t border-sf-border/50 px-2 py-1.5">
                      {r.lines.map((l, i) => (
                        <LineRow key={i} line={l} />
                      ))}
                    </div>
                  )}
                </li>
              ))}
            </ul>
          )}
        </div>
      )}
    </div>
  );
}

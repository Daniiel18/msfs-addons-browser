import { useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { api, isTauri } from "../lib/tauri";
import { getActiveLocale, t } from "../lib/i18n";
import { cn } from "../lib/cn";
import type { MxFailuresStatus } from "../lib/types";
import { useToastStore } from "../stores/useToastStore";
import { PMDG_EULA_EVENT } from "./PmdgEulaModal";

/** (14/11) Failures on the aircraft from SimFleet's Tech Log: without TechLog, a
 *  failed or degraded part puts its failure on the Fenix and repairing it removes it.
 *  Turning it off removes the ones SimFleet put. */
export function MxFailuresSetting() {
  const [status, setStatus] = useState<MxFailuresStatus | null>(null);
  const [busy, setBusy] = useState(false);
  const pushToast = useToastStore((s) => s.push);
  useEffect(() => {
    let alive = true;
    const load = () =>
      api
        .mxFailuresStatus()
        .then((s) => {
          if (alive) setStatus(s);
        })
        .catch(() => undefined);
    void load();
    // A failure set or removed while Settings is open shows up immediately.
    const off = isTauri ? listen("mx://changed", () => void load()) : null;
    return () => {
      alive = false;
      void off?.then((f) => f());
    };
  }, []);
  const enabled = status?.enabled ?? true;
  const toggle = async () => {
    if (!status || busy) return;
    setBusy(true);
    try {
      await api.mxFailuresSetEnabled(!enabled);
      setStatus({ ...status, enabled: !enabled });
    } catch (e) {
      pushToast({ kind: "error", title: t("settings.mx.failures_error"), message: String(e) });
    } finally {
      setBusy(false);
    }
  };
  const note =
    status?.state === "techlog"
      ? t("settings.mx.failures_techlog")
      : enabled && status?.state === "eula"
        ? t("settings.mx.failures_eula")
        : enabled && status?.state === "unreachable"
          ? t("settings.mx.failures_unreachable", { why: status.detail ?? "—" })
          : enabled && status && status.applied.length > 0
            ? t("settings.mx.failures_applied", {
                list: status.applied.map((a) => a.title ?? a.failureId).join(", "),
              })
            : null;
  return (
    <div className="rounded-md border border-sf-border bg-sf-surface px-3 py-2.5">
      <button
        type="button"
        onClick={() => void toggle()}
        disabled={!status || busy}
        className="flex w-full cursor-pointer items-center justify-between gap-3 text-left disabled:opacity-60"
      >
        <div className="min-w-0 flex-1">
          <div className="text-xs text-sf-text">{t("settings.mx.failures_title")}</div>
          <div className="text-[11px] text-sf-muted">{t("settings.mx.failures_hint")}</div>
          {note && <div className="mt-1 text-[11px] text-amber-300/90">{note}</div>}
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
      {/* (16/11) PMDG EULA: without accepting it PMDG aircraft are not touched. */}
      {status && (
        <div className="mt-2 flex items-center justify-between gap-2 border-t border-sf-border/60 pt-2 text-[11px]">
          <span className="text-sf-muted">
            {status.pmdgEula
              ? t("settings.mx.pmdg_eula_ok", {
                  d: new Date(status.pmdgEula).toLocaleDateString(getActiveLocale(), { day: "numeric", month: "short", year: "numeric" }),
                })
              : t("settings.mx.pmdg_eula_missing")}
          </span>
          <button
            type="button"
            onClick={() => window.dispatchEvent(new Event(PMDG_EULA_EVENT))}
            className="shrink-0 rounded border border-sf-border px-2 py-0.5 text-sf-text/90 hover:border-brand-500/40"
          >
            {status.pmdgEula ? t("settings.mx.pmdg_eula_read") : t("settings.mx.pmdg_eula_open")}
          </button>
        </div>
      )}
    </div>
  );
}

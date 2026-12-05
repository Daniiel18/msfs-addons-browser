import { useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { Loader2 } from "lucide-react";
import { api, isTauri } from "../lib/tauri";
import { t } from "../lib/i18n";
import { cn } from "../lib/cn";
import type { GsxServices } from "../lib/types";

/** Services in turnaround order, with their state field. */
const SERVICES: { key: keyof GsxServices; label: string }[] = [
  { key: "deboarding", label: "inflight.gsx.deboarding" },
  { key: "catering", label: "inflight.gsx.catering" },
  { key: "refueling", label: "inflight.gsx.refueling" },
  { key: "boarding", label: "inflight.gsx.boarding" },
  { key: "departure", label: "inflight.gsx.pushback" },
  { key: "deice", label: "inflight.gsx.deice" },
];

/** GSX state → label and colour (states 1–6 from GSX's manual). */
const STATE: Record<number, { label: string; cls: string }> = {
  1: { label: "inflight.gsx.state.available", cls: "border-sf-border text-sf-muted" },
  3: { label: "inflight.gsx.state.bypassed", cls: "border-sf-border text-sf-muted line-through" },
  4: { label: "inflight.gsx.state.requested", cls: "border-sky-500/40 bg-sky-500/10 text-sky-200" },
  5: { label: "inflight.gsx.state.performing", cls: "border-amber-500/40 bg-amber-500/10 text-amber-200" },
  6: { label: "inflight.gsx.state.completed", cls: "border-emerald-500/40 bg-emerald-500/10 text-emerald-200" },
};

/** The latest GSX states, live: `null` while GSX is not running. */
export function useGsxServices(): GsxServices | null {
  const [g, setG] = useState<GsxServices | null>(null);
  useEffect(() => {
    if (!isTauri) return;
    let alive = true;
    void api
      .gsxServicesNow()
      .then((v) => alive && setG(v))
      .catch(() => {});
    const off = listen<GsxServices | null>("gsx://services", (e) => setG(e.payload));
    return () => {
      alive = false;
      void off.then((f) => f());
    };
  }, []);
  return g;
}

/**
 * (05/12) #7 — the GSX turnaround at a glance: each service as GSX reports
 * it (requested, being performed, completed…), live. Hidden while GSX is
 * not running; services GSX marks as not available are left out.
 */
export function GsxServicesStrip({ className }: { className?: string }) {
  const g = useGsxServices();
  if (!g) return null;
  const shown = SERVICES.filter((s) => STATE[g[s.key] as number]);
  if (shown.length === 0) return null;
  const detail = (key: keyof GsxServices): string | null => {
    if (key === "boarding" && g.boarding === 5) {
      return t("inflight.gsx.detail", { pax: String(g.paxBoarded), cargo: String(g.boardingCargoPct) });
    }
    if (key === "deboarding" && g.deboarding === 5) {
      return t("inflight.gsx.detail", { pax: String(g.paxDeboarded), cargo: String(g.deboardingCargoPct) });
    }
    return null;
  };
  return (
    <div className={cn("border-t border-sf-border px-3 py-2.5", className)}>
      <div className="mb-2 text-[11px] font-semibold uppercase tracking-wide text-sf-muted">{t("inflight.gsx.title")}</div>
      <ul className="flex flex-wrap gap-2">
        {shown.map((s) => {
          const state = g[s.key] as number;
          const st = STATE[state];
          const extra = detail(s.key);
          return (
            <li
              key={s.key}
              className={cn("inline-flex items-center gap-1.5 rounded-lg border px-2.5 py-1 text-[11px]", st.cls)}
            >
              {state === 5 && <Loader2 className="h-3 w-3 animate-spin" />}
              <span className="font-semibold">{t(s.label)}</span>
              <span className="opacity-80">· {t(st.label)}</span>
              {extra && <span className="tabular-nums opacity-80">· {extra}</span>}
            </li>
          );
        })}
      </ul>
    </div>
  );
}

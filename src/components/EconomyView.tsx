import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { motion } from "framer-motion";
import {
  ResponsiveContainer,
  PieChart,
  Pie,
  Cell,
  Tooltip,
  AreaChart,
  Area,
  XAxis,
  YAxis,
  CartesianGrid,
  ReferenceLine,
} from "recharts";
import {
  Loader2,
  ArrowLeft,
  ChevronRight,
  TrendingUp,
  TrendingDown,
  Plane,
  Users,
  Smile,
  Wallet,
  Landmark,
  Wrench,
  ConciergeBell,
  Coffee,
  Utensils,
  Wifi,
  Armchair,
  Luggage,
  CheckCircle2,
  Trophy,
  Percent,
  Radar,
  Package,
} from "lucide-react";
import type { AirlineLedger, BalancePoint } from "../lib/types";
import { api, isTauri } from "../lib/tauri";
import { t } from "../lib/i18n";
import { useAppStore } from "../stores/useAppStore";
import { AirlineLogo } from "./AirlineLogo";
import { DetailModal } from "./DetailModal";
import { MaintenanceModal } from "./AircraftMaintenance";
import { FleetPanel } from "./FleetPanel";
import { useUnits } from "../lib/units";

// ───────────────────────────── formatting helpers ────────────────────────────

const usdCompact = new Intl.NumberFormat("en-US", {
  style: "currency",
  currency: "USD",
  notation: "compact",
  maximumFractionDigits: 1,
});
const usdFull = new Intl.NumberFormat("en-US", {
  style: "currency",
  currency: "USD",
  maximumFractionDigits: 0,
});
const intFmt = new Intl.NumberFormat("en-US");

/** Compact with sign for results (e.g. +$3.2M, -$420.0K). */
function fmtSigned(n: number): string {
  const s = usdCompact.format(Math.abs(n));
  return n < 0 ? `−${s}` : `+${s}`;
}

/** (v8.3) Airline totals: your flights + the real ones (OpenSky);
 *  passengers (from the OFP for yours, estimated for the real ones) and cargo in kg. */
function totals(led: AirlineLedger) {
  return {
    flights: led.flights + (led.autoFlights ?? 0),
    pax: led.passengers + (led.autoPax ?? 0),
    cargoKg: (led.cargoKg ?? 0) + (led.autoCargoKg ?? 0),
  };
}

/** Cargo in tonnes ("1,234 t"). */
function fmtCargo(kg: number): string {
  return `${intFmt.format(Math.round(kg / 1000))} t`;
}

/** Net margin in % (net / revenue). 0 if there was no revenue. */
function marginPct(led: AirlineLedger): number {
  return led.revenue > 0 ? (led.net / led.revenue) * 100 : 0;
}

/** Style of the ranking's position badge (gold/silver/bronze + the rest). */
function rankBadge(rank: number): { background: string; color: string } {
  if (rank === 1) return { background: "#fbbf24", color: "#1c1917" };
  if (rank === 2) return { background: "#c4c4c8", color: "#1c1c1e" };
  if (rank === 3) return { background: "#d97706", color: "#fff7ed" };
  return { background: "#3a3a3c", color: "#c4c4c8" };
}

/** Satisfaction color + label (0-100). It is set by the landing FPM. */
function satTier(sat: number): { color: string; label: string } {
  if (sat >= 90) return { color: "#22c55e", label: t("economy.sat.excellent") };
  if (sat >= 75) return { color: "#84cc16", label: t("economy.sat.good") };
  if (sat >= 55) return { color: "#f59e0b", label: t("economy.sat.fair") };
  return { color: "#ef4444", label: t("economy.sat.poor") };
}

/** Airline type for the badge (cargo / low-cost / traditional). */
function airlineKind(led: AirlineLedger): { label: string; color: string } {
  if (led.cargo) return { label: t("economy.badge.cargo"), color: "#fb923c" };
  if (led.lowcost) return { label: t("economy.badge.lowcost"), color: "#fbbf24" };
  return { label: t("economy.badge.legacy"), color: "#38bdf8" };
}

const REV_COLORS = { tickets: "#0ea5e9", ancillary: "#22c55e" };
const COST_COLORS = {
  fuel: "#ef4444",
  catering: "#f59e0b",
  handling: "#a855f7",
  maintenance: "#14b8a6",
  fees: "#7a7a80",
  // (v8.3) Ferries (positioning flights).
  ferry: "#0ea5e9",
  // (v8.3 · 6.2c) Fixed fleet costs (autonomous operation).
  fixed: "#e11d48",
};

type SortKey = "net" | "balance" | "satisfaction";

// ──────────────────────────────── root view ─────────────────────────────────

/**
 * (v6.2.3) Finance loading state — before it was plain text "Loading…".
 * Now an INDETERMINATE progress bar in the brand color + skeletons of the
 * airline cards, in keeping with the financial dashboard (recompute-on-query
 * can take a moment with many flights).
 */
function EconomyLoading() {
  return (
    <div className="space-y-4">
      {/* Indeterminate bar: a brand beam running along the track. */}
      <div className="relative h-1.5 w-full overflow-hidden rounded-full bg-sf-raised">
        <motion.div
          className="absolute inset-y-0 w-1/3 rounded-full bg-gradient-to-r from-transparent via-brand-400 to-transparent"
          animate={{ x: ["-120%", "360%"] }}
          transition={{ duration: 1.15, repeat: Infinity, ease: "easeInOut" }}
        />
      </div>
      <div className="flex items-center gap-2 text-sm text-sf-muted">
        <Wallet className="h-4 w-4 animate-pulse text-brand-400" />
        {t("economy.loading")}
      </div>
      {/* Skeletons of the airline cards. */}
      <div className="space-y-2.5">
        {[0, 1, 2, 3].map((i) => (
          <div
            key={i}
            className="flex items-center gap-3 rounded-2xl border border-sf-border bg-sf-surface p-4"
            style={{ opacity: 1 - i * 0.18 }}
          >
            <div className="h-9 w-9 shrink-0 animate-pulse rounded-lg bg-sf-raised" />
            <div className="flex-1 space-y-2">
              <div className="h-3 w-1/3 animate-pulse rounded bg-sf-raised" />
              <div className="h-2.5 w-1/5 animate-pulse rounded bg-sf-raised" />
            </div>
            <div className="h-7 w-24 animate-pulse rounded-lg bg-sf-raised" />
          </div>
        ))}
      </div>
    </div>
  );
}

export function EconomyView() {
  const focus = useAppStore((s) => s.economyFocus);
  const openEconomy = useAppStore((s) => s.openEconomy);
  const maintReg = useAppStore((s) => s.economyMaintReg);
  const clearMaintReg = useAppStore((s) => s.clearEconomyMaintReg);

  const [list, setList] = useState<AirlineLedger[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  // (#8) A fresh recompute is running behind figures already on screen.
  const [refreshing, setRefreshing] = useState(false);
  const shownRef = useRef(false);
  const loadSeq = useRef(0);

  const load = useCallback(async () => {
    const seq = ++loadSeq.current;
    setError(null);
    // (#8) The last stored result first, so Finances opens at once; the
    // full recompute then replaces it.
    if (!shownRef.current) {
      try {
        const stored = await api.airlineEconomyStored();
        if (seq === loadSeq.current && stored.length > 0) {
          shownRef.current = true;
          setList(stored);
        }
      } catch {
        /* the recompute below reports errors */
      }
    }
    setRefreshing(true);
    try {
      const fresh = await api.airlineEconomy();
      if (seq !== loadSeq.current) return;
      shownRef.current = true;
      setList(fresh);
    } catch (e) {
      if (seq === loadSeq.current && !shownRef.current) setError(String(e));
    } finally {
      if (seq === loadSeq.current) setRefreshing(false);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  // (v6.2.18) If the flight log changes (e.g. you delete a flight, which now
  // also deletes its charges), we reload the ledger without leaving the view.
  useEffect(() => {
    if (!isTauri) return;
    let un: (() => void) | null = null;
    void import("@tauri-apps/api/event").then(({ listen }) =>
      listen("flightlog://changed", () => void load()).then((f) => {
        un = f;
      }),
    );
    return () => {
      if (un) un();
    };
  }, [load]);

  const focused = useMemo(() => {
    if (!focus || !list) return null;
    const f = focus.toUpperCase();
    return (
      list.find(
        (l) => l.key.toUpperCase() === f || (l.icao && l.icao.toUpperCase() === f),
      ) ?? null
    );
  }, [focus, list]);

  return (
    <div className="flex h-full min-h-0 flex-col">
      <header className="mb-3 shrink-0">
        <h1 className="text-xl font-semibold tracking-tight text-sf-text">
          {t("economy.title")}
        </h1>
        <p className="mt-0.5 flex items-center gap-2 text-sm text-sf-muted">
          {t("economy.subtitle")}
          {refreshing && list && (
            <span className="inline-flex items-center gap-1 text-[11px] text-sf-muted/80">
              <Loader2 className="h-3 w-3 animate-spin" />
              {t("economy.refreshing")}
            </span>
          )}
        </p>
      </header>

      {error && (
        <div className="rounded-xl border border-red-900/50 bg-red-950/30 p-4 text-sm text-red-300">
          {t("economy.error")}: {error}
        </div>
      )}

      {!error && !list && <EconomyLoading />}

      {!error && list && list.length === 0 && (
        <div className="rounded-2xl border border-sf-border bg-sf-surface p-10 text-center">
          <p className="text-base font-semibold text-sf-text">
            {t("economy.empty.title")}
          </p>
          <p className="mt-1 text-sm text-sf-muted">{t("economy.empty.hint")}</p>
        </div>
      )}

      {!error && list && list.length > 0 && focused && (
        <AirlineDetail
          led={focused}
          onBack={() => openEconomy(null)}
          onChanged={load}
          initialMaintReg={maintReg}
          onConsumeMaint={clearMaintReg}
        />
      )}

      {!error && list && list.length > 0 && !focused && (
        <Overview
          list={list}
          notFound={!!focus}
          onSelect={(led) => openEconomy(led.icao ?? led.key)}
        />
      )}
    </div>
  );
}

// ──────────────────────────────── overview ───────────────────────────────────

function Overview({
  list,
  notFound,
  onSelect,
}: {
  list: AirlineLedger[];
  notFound: boolean;
  onSelect: (led: AirlineLedger) => void;
}) {
  const [sort, setSort] = useState<SortKey>("net");

  const sorted = useMemo(() => {
    const arr = [...list];
    arr.sort((a, b) => {
      if (sort === "balance") return b.balance - a.balance;
      if (sort === "satisfaction")
        return (b.satisfaction ?? -1) - (a.satisfaction ?? -1);
      return b.net - a.net;
    });
    return arr;
  }, [list, sort]);

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-3">
      <GlobalSummary list={list} />
      {list.length >= 2 && <RankingStrip list={list} onSelect={onSelect} />}

      {/* (03/11) One row per airline; the list scrolls inside. */}
      <section className="flex min-h-[220px] flex-1 flex-col overflow-hidden rounded-2xl border border-sf-border bg-sf-surface">
      <div className="flex shrink-0 flex-wrap items-center gap-2 border-b border-sf-border px-3 py-2">
        <span className="text-xs font-semibold text-sf-text">
          {t("economy.overview.count", { n: list.length })}
        </span>
        <span className="ml-auto text-[11px] text-sf-muted/70">
          {t("economy.click_hint")}
        </span>
        <div className="flex items-center gap-1 rounded-lg bg-sf-bg/60 p-0.5 ring-1 ring-sf-border">
          {(["net", "balance", "satisfaction"] as SortKey[]).map((k) => (
            <button
              key={k}
              onClick={() => setSort(k)}
              className={`rounded-md px-2.5 py-1 text-[11px] font-medium transition-colors ${
                sort === k
                  ? "bg-brand-500/20 text-brand-200"
                  : "text-sf-muted hover:text-sf-text"
              }`}
            >
              {t(`economy.sort.${k}`)}
            </button>
          ))}
        </div>
      </div>

      {notFound && (
        <div className="shrink-0 border-b border-amber-900/40 bg-amber-950/20 px-3 py-2 text-xs text-amber-300/90">
          {t("economy.not_found")}
        </div>
      )}

      <div className={`${AIRLINE_COLS} shrink-0 border-b border-sf-border bg-sf-raised/40 px-3 py-1.5 text-[10px] font-semibold uppercase tracking-wide text-sf-muted`}>
        <span />
        <span>{t("economy.table.airline")}</span>
        <span className="text-right">{t("economy.sort.balance")}</span>
        <span className="text-right">{t("economy.sort.net")}</span>
        <span className="text-right">{t("economy.sort.satisfaction")}</span>
        <span className="text-right">{t("economy.kpi.flights")}</span>
        <span className="truncate text-right">{t("economy.table.traffic")}</span>
        <span className="text-right">{t("economy.kpi.margin")}</span>
      </div>
      <div className="min-h-0 flex-1 divide-y divide-sf-border/50 overflow-y-auto">
        {sorted.map((led, i) => (
          <AirlineRow key={led.key} led={led} rank={i + 1} onClick={() => onSelect(led)} />
        ))}
      </div>
      </section>
    </div>
  );
}

/** (Redesign F4) Global summary: sum of all your airlines (revenue,
 *  costs, result, balance) + cost breakdown by category. Everything comes
 *  from the same ledger as the cards; there is no new data. */
function GlobalSummary({ list }: { list: AirlineLedger[] }) {
  const [breakdown, setBreakdown] = useState(false);
  const s = useMemo(() => {
    const z = {
      revenue: 0, costs: 0, net: 0, balance: 0,
      fuel: 0, catering: 0, handling: 0, maintenance: 0, fees: 0, ferry: 0, fixed: 0,
    };
    for (const l of list) {
      z.revenue += l.revenue;
      z.costs += l.costs;
      z.net += l.net;
      z.balance += l.balance;
      z.fuel += l.costFuel;
      z.catering += l.costCatering;
      z.handling += l.costHandling;
      z.maintenance += l.costMaintenance;
      z.fees += l.costFees;
      z.ferry += l.costFerry ?? 0;
      z.fixed += l.costFixed ?? 0;
    }
    return z;
  }, [list]);
  const margin = s.revenue > 0 ? (s.net / s.revenue) * 100 : 0;
  const costs = [
    { key: "fuel", name: t("economy.costs.fuel"), value: s.fuel, color: COST_COLORS.fuel },
    { key: "catering", name: t("economy.costs.catering"), value: s.catering, color: COST_COLORS.catering },
    { key: "handling", name: t("economy.costs.handling"), value: s.handling, color: COST_COLORS.handling },
    { key: "maintenance", name: t("economy.costs.maintenance"), value: s.maintenance, color: COST_COLORS.maintenance },
    { key: "fees", name: t("economy.costs.fees"), value: s.fees, color: COST_COLORS.fees },
    { key: "ferry", name: t("economy.costs.ferry"), value: s.ferry, color: COST_COLORS.ferry },
    { key: "fixed", name: t("economy.costs.fixed"), value: s.fixed, color: COST_COLORS.fixed },
  ]
    .filter((c) => c.value > 0)
    .sort((a, b) => b.value - a.value);
  const costTotal = costs.reduce((a, c) => a + c.value, 0);

  return (
    <section className="shrink-0 space-y-3">
      <div className="grid grid-cols-2 gap-3 xl:grid-cols-4">
        <SummaryKpi
          icon={<TrendingUp className="h-5 w-5" />}
          label={t("economy.revenue.heading")}
          value={usdCompact.format(s.revenue)}
          title={usdFull.format(s.revenue)}
        />
        <SummaryKpi
          icon={<TrendingDown className="h-5 w-5" />}
          label={t("economy.costs.heading")}
          value={usdCompact.format(s.costs)}
          title={usdFull.format(s.costs)}
        />
        <SummaryKpi
          icon={<Percent className="h-5 w-5" />}
          label={t("economy.kpi.net")}
          value={fmtSigned(s.net)}
          valueClass={s.net >= 0 ? "text-emerald-300" : "text-rose-300"}
          hint={`${t("economy.kpi.margin")} ${margin >= 0 ? "+" : ""}${margin.toFixed(0)}%`}
        />
        <SummaryKpi
          icon={<Landmark className="h-5 w-5" />}
          label={t("economy.summary.balance")}
          value={usdCompact.format(s.balance)}
          title={usdFull.format(s.balance)}
          hint={t("economy.overview.count", { n: list.length })}
        />
      </div>

      {costTotal > 0 && (
        <button
          onClick={() => setBreakdown(true)}
          className="flex w-full items-center gap-3 rounded-xl border border-sf-border/80 bg-sf-surface px-3 py-2 text-left transition-colors hover:border-brand-500/40 hover:bg-sf-raised"
        >
          <span className="shrink-0 text-xs font-semibold text-sf-text">{t("economy.summary.cost_breakdown")}</span>
          <span className="flex h-2 min-w-0 flex-1 overflow-hidden rounded-full bg-sf-bg">
            {costs.map((c) => (
              <span
                key={c.key}
                style={{ width: `${(c.value / costTotal) * 100}%`, background: c.color }}
                title={`${c.name}: ${usdFull.format(c.value)}`}
              />
            ))}
          </span>
          <span className="shrink-0 text-xs tabular-nums text-sf-muted" title={usdFull.format(costTotal)}>
            {usdCompact.format(costTotal)}
          </span>
          <ChevronRight className="h-3.5 w-3.5 shrink-0 text-sf-muted/70" />
        </button>
      )}
      {breakdown && (
        <DetailModal
          title={t("economy.summary.cost_breakdown")}
          subtitle={usdFull.format(costTotal)}
          icon={<TrendingDown className="h-4 w-4" />}
          onClose={() => setBreakdown(false)}
        >
          <div className="flex h-3 overflow-hidden rounded-full bg-sf-bg">
            {costs.map((c) => (
              <div
                key={c.key}
                style={{ width: `${(c.value / costTotal) * 100}%`, background: c.color }}
                title={`${c.name}: ${usdFull.format(c.value)}`}
              />
            ))}
          </div>
          <ul className="mt-4 grid grid-cols-1 gap-x-8 gap-y-2 sm:grid-cols-2">
            {costs.map((c) => (
              <li key={c.key} className="flex items-center gap-2 text-[13px]">
                <span className="h-2.5 w-2.5 shrink-0 rounded-sm" style={{ background: c.color }} />
                <span className="min-w-0 flex-1 truncate text-sf-text">{c.name}</span>
                <span className="w-10 shrink-0 text-right text-xs tabular-nums text-sf-muted">
                  {((c.value / costTotal) * 100).toFixed(0)}%
                </span>
                <span className="w-28 shrink-0 text-right text-xs tabular-nums text-sf-text">
                  {usdFull.format(c.value)}
                </span>
              </li>
            ))}
          </ul>
        </DetailModal>
      )}
    </section>
  );
}

function SummaryKpi({
  icon,
  label,
  value,
  hint,
  title,
  valueClass = "text-sf-text",
}: {
  icon: React.ReactNode;
  label: string;
  value: string;
  hint?: string;
  /** The exact figure (on mouse hover). */
  title?: string;
  valueClass?: string;
}) {
  return (
    <div title={title} className="flex items-center gap-3 rounded-xl border border-sf-border/80 bg-sf-surface px-3 py-2">
      <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl bg-sf-raised text-brand-300">
        {icon}
      </div>
      <div className="min-w-0">
        <div className="truncate text-xs font-medium text-sf-muted">{label}</div>
        <div className="flex items-baseline gap-2">
          <span className={`shrink-0 text-lg font-semibold tabular-nums ${valueClass}`}>{value}</span>
          {hint && <span className="truncate text-[11px] text-sf-muted">{hint}</span>}
        </div>
      </div>
    </div>
  );
}

/** (v6.1) Ranking among your airlines: leaders by result, margin and
 *  satisfaction. Each card leads to its airline. */
function RankingStrip({
  list,
  onSelect,
}: {
  list: AirlineLedger[];
  onSelect: (led: AirlineLedger) => void;
}) {
  const items = useMemo(() => {
    const byNet = [...list].sort((a, b) => b.net - a.net)[0];
    const byMargin = [...list].sort((a, b) => marginPct(b) - marginPct(a))[0];
    const rated = list.filter((l) => l.satisfaction != null);
    const bySat = rated.length
      ? [...rated].sort((a, b) => b.satisfaction! - a.satisfaction!)[0]
      : null;
    const out: Array<{
      key: string;
      icon: React.ReactNode;
      accent: string;
      label: string;
      led: AirlineLedger;
      value: string;
    }> = [
      {
        key: "net",
        icon: <Trophy className="h-4 w-4" />,
        accent: "#fbbf24",
        label: t("economy.rank.profit"),
        led: byNet,
        value: fmtSigned(byNet.net),
      },
      {
        key: "margin",
        icon: <Percent className="h-4 w-4" />,
        accent: "#34d399",
        label: t("economy.rank.margin"),
        led: byMargin,
        value: `${marginPct(byMargin) >= 0 ? "+" : ""}${marginPct(byMargin).toFixed(0)}%`,
      },
    ];
    if (bySat) {
      out.push({
        key: "sat",
        icon: <Smile className="h-4 w-4" />,
        accent: satTier(bySat.satisfaction!).color,
        label: t("economy.rank.satisfaction"),
        led: bySat,
        value: `${Math.round(bySat.satisfaction!)}%`,
      });
    }
    return out;
  }, [list]);

  return (
    <div className="shrink-0" title={t("economy.rank.heading")}>
      <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-3">
        {items.map((it) => (
          <button
            key={it.key}
            onClick={() => onSelect(it.led)}
            className="flex items-center gap-3 rounded-xl border border-sf-border bg-sf-surface px-3 py-2 text-left transition-colors hover:border-brand-500/50 hover:bg-sf-surface/70"
          >
            <span
              className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl"
              style={{ background: `${it.accent}1f`, color: it.accent }}
            >
              {it.icon}
            </span>
            <div className="min-w-0 flex-1">
              <div className="text-[10px] uppercase tracking-wide text-sf-muted">
                {it.label}
              </div>
              <div className="flex items-center gap-1.5">
                <AirlineLogo icao={it.led.icao} name={it.led.name} size={18} />
                <span className="truncate text-sm font-semibold text-sf-text">
                  {it.led.name}
                </span>
              </div>
            </div>
            <span className="shrink-0 text-sm font-bold" style={{ color: it.accent }}>
              {it.value}
            </span>
          </button>
        ))}
      </div>
    </div>
  );
}

/** Columns of the airlines table (header and rows, aligned). */
const AIRLINE_COLS =
  "grid grid-cols-[1.75rem_minmax(0,1.7fr)_5.5rem_6.5rem_minmax(0,1fr)_4.25rem_5.5rem_3.75rem] items-center gap-3";

/** (03/11) One row per airline: the same as its card had. */
function AirlineRow({
  led,
  rank,
  onClick,
}: {
  led: AirlineLedger;
  rank: number;
  onClick: () => void;
}) {
  const profit = led.net >= 0;
  const margin = marginPct(led);
  const tot = totals(led);
  const sat = led.satisfaction;
  const tier = sat != null ? satTier(sat) : null;
  const kind = airlineKind(led);
  return (
    <button
      onClick={onClick}
      className={`${AIRLINE_COLS} w-full px-3 py-1.5 text-left transition-colors hover:bg-sf-raised/60`}
    >
      <span
        className="flex h-6 w-6 items-center justify-center rounded-full text-[11px] font-bold"
        style={rankBadge(rank)}
      >
        {rank}
      </span>
      <span className="flex min-w-0 items-center gap-2.5">
        <AirlineLogo icao={led.icao} name={led.name} size={28} />
        <span className="min-w-0">
          <span className="block truncate text-[13px] font-semibold text-sf-text">{led.name}</span>
          <span className="block truncate text-[10px] font-medium" style={{ color: kind.color }}>
            {kind.label}
          </span>
        </span>
      </span>
      <span className="truncate text-right text-[13px] font-semibold tabular-nums text-sf-text">
        {usdCompact.format(led.balance)}
      </span>
      <span
        className={`flex items-center justify-end gap-1 truncate text-[13px] font-semibold tabular-nums ${
          profit ? "text-emerald-400" : "text-red-400"
        }`}
        title={t(profit ? "economy.market.profit" : "economy.market.loss")}
      >
        {profit ? <TrendingUp className="h-3 w-3 shrink-0" /> : <TrendingDown className="h-3 w-3 shrink-0" />}
        {fmtSigned(led.net)}
      </span>
      <span className="min-w-0" title={tier ? tier.label : t("economy.sat.nodata")}>
        <span className="mb-1 block text-right text-[11px] font-semibold tabular-nums" style={{ color: tier?.color }}>
          {tier ? `${Math.round(sat!)}%` : "—"}
        </span>
        <span className="block h-1 w-full overflow-hidden rounded-full bg-sf-raised">
          <span
            className="block h-full rounded-full"
            style={{ width: `${sat ?? 0}%`, background: tier?.color ?? "#5a5a5f" }}
          />
        </span>
      </span>
      {/* (v8.3) Totals: your flights + real ones; cargo for the cargo ones. */}
      <span className="truncate text-right text-xs tabular-nums text-sf-muted" title={t("economy.card.flights_hint")}>
        {intFmt.format(tot.flights)}
      </span>
      <span
        className="truncate text-right text-xs tabular-nums text-sf-muted"
        title={t(led.cargo ? "economy.card.cargo_hint" : "economy.card.pax_hint")}
      >
        {led.cargo ? fmtCargo(tot.cargoKg) : intFmt.format(tot.pax)}
      </span>
      <span className="truncate text-right text-xs font-medium tabular-nums text-sf-muted">
        {margin >= 0 ? "+" : ""}
        {margin.toFixed(0)}%
      </span>
    </button>
  );
}

// ──────────────────────────────── detalle ────────────────────────────────────

function AirlineDetail({
  led,
  onBack,
  onChanged,
  initialMaintReg,
  onConsumeMaint,
}: {
  led: AirlineLedger;
  onBack: () => void;
  onChanged: () => void | Promise<void>;
  initialMaintReg?: string | null;
  onConsumeMaint?: () => void;
}) {
  const [modal, setModal] = useState<"maintenance" | "services" | null>(null);
  const [maintReg, setMaintReg] = useState<string | null>(null);
  const u = useUnits();
  const [curveVer, setCurveVer] = useState(0);
  // (v8.3 · Stage 6.2b) Detail tabs: economic summary / real fleet.
  // (03/11) Accounts: the curve, revenue and costs, separate.
  const [tab, setTab] = useState<"summary" | "accounts" | "fleet">("summary");

  // If we come from the Hangar with a registration, open maintenance directly.
  useEffect(() => {
    if (initialMaintReg) {
      setMaintReg(initialMaintReg);
      setModal("maintenance");
      onConsumeMaint?.();
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [initialMaintReg]);
  const profit = led.net >= 0;
  const margin = led.revenue > 0 ? (led.net / led.revenue) * 100 : 0;
  const tot = totals(led);
  const sat = led.satisfaction;
  const tier = sat != null ? satTier(sat) : null;

  const revData = [
    {
      name: led.cargo
        ? t("economy.revenue.freight")
        : tot.cargoKg > 0
          ? t("economy.revenue.tickets_freight")
          : t("economy.revenue.tickets"),
      value: led.revenueTickets,
      color: REV_COLORS.tickets,
    },
    { name: t("economy.revenue.ancillary"), value: led.revenueAncillary, color: REV_COLORS.ancillary },
  ].filter((d) => d.value > 0);

  const costData = [
    { name: t("economy.costs.fuel"), value: led.costFuel, color: COST_COLORS.fuel },
    { name: t("economy.costs.catering"), value: led.costCatering, color: COST_COLORS.catering },
    { name: t("economy.costs.handling"), value: led.costHandling, color: COST_COLORS.handling },
    { name: t("economy.costs.maintenance"), value: led.costMaintenance, color: COST_COLORS.maintenance },
    { name: t("economy.costs.fees"), value: led.costFees, color: COST_COLORS.fees },
    {
      name: t("economy.costs.ferry_n", { n: String(led.ferries ?? 0) }),
      value: led.costFerry ?? 0,
      color: COST_COLORS.ferry,
    },
    { name: t("economy.costs.fixed"), value: led.costFixed ?? 0, color: COST_COLORS.fixed },
  ].filter((d) => d.value > 0);

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-3">
      {/* Header */}
      <div className="flex shrink-0 flex-wrap items-center gap-3 rounded-2xl border border-sf-border bg-sf-surface px-3 py-2">
        <button
          onClick={onBack}
          title={t("economy.back")}
          className="flex items-center gap-1.5 rounded-lg px-1.5 py-1 text-xs font-medium text-sf-muted hover:bg-sf-raised hover:text-sf-text"
        >
          <ArrowLeft className="h-3.5 w-3.5" />
          {t("economy.back")}
        </button>
        <AirlineLogo icao={led.icao} name={led.name} size={36} />
        <div className="min-w-0">
          <h2 className="text-sm font-bold text-sf-text">{led.name}</h2>
          <div className="mt-0.5 flex items-center gap-2 text-[11px]">
            <span
              className="rounded-full px-2 py-0.5 font-medium"
              style={{
                color: airlineKind(led).color,
                background: `${airlineKind(led).color}22`,
              }}
            >
              {airlineKind(led).label}
            </span>
            {led.icao && <span className="text-sf-muted">{led.icao}</span>}
          </div>
        </div>
        <span
          className={`ml-auto flex items-center gap-1.5 rounded-full px-3 py-1 text-xs font-semibold ${
            profit
              ? "bg-emerald-500/15 text-emerald-300"
              : "bg-red-500/15 text-red-300"
          }`}
        >
          {profit ? <TrendingUp className="h-4 w-4" /> : <TrendingDown className="h-4 w-4" />}
          {profit ? t("economy.market.profit") : t("economy.market.loss")}
        </span>
      </div>

      {/* (v8.3) Tabs: Summary | Fleet */}
      <div className="flex shrink-0 gap-1 rounded-xl border border-sf-border bg-sf-surface p-1">
        {(["summary", "accounts", "fleet"] as const).map((k) => (
          <button
            key={k}
            onClick={() => setTab(k)}
            className={`flex-1 rounded-lg px-3 py-1.5 text-xs font-semibold transition-colors ${
              tab === k
                ? "bg-brand-500/20 text-brand-200"
                : "text-sf-muted hover:bg-sf-raised hover:text-sf-text"
            }`}
          >
            {t(`economy.tab.${k}`)}
          </button>
        ))}
      </div>

      <div className="min-h-0 flex-1 space-y-3 overflow-y-auto pr-1">
      {tab === "fleet" && <FleetPanel icao={led.icao} />}
      {tab === "summary" && (
      <>
      {/* (v6.1) Airline management — the ecosystem */}
      <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
        <button
          onClick={() => setModal("maintenance")}
          className={`flex items-center gap-3 rounded-2xl border border-sf-border bg-sf-surface p-3 text-left transition-colors hover:border-brand-500/50 hover:bg-sf-surface/70 ${
            led.cargo ? "sm:col-span-2" : ""
          }`}
        >
          <span className="flex h-10 w-10 shrink-0 items-center justify-center rounded-xl bg-amber-500/15 text-amber-300">
            <Wrench className="h-5 w-5" />
          </span>
          <div className="min-w-0">
            <div className="text-sm font-semibold text-sf-text">
              {t("economy.manage.maintenance")}
            </div>
            <div className="text-xs text-sf-muted">
              {t("economy.manage.maintenance.hint")}
            </div>
          </div>
        </button>
        {!led.cargo && (
          <div className="rounded-2xl border border-sf-border bg-sf-surface p-3">
            <div className="flex items-center gap-3">
              <span className="flex h-10 w-10 shrink-0 items-center justify-center rounded-xl bg-sky-500/15 text-sky-300">
                <ConciergeBell className="h-5 w-5" />
              </span>
              <div className="min-w-0 flex-1">
                <div className="flex items-center gap-2">
                  <span className="text-sm font-semibold text-sf-text">
                    {t("economy.manage.services")}
                  </span>
                  <span className="rounded-full bg-emerald-500/15 px-1.5 py-0.5 text-[10px] font-semibold uppercase tracking-wide text-emerald-300">
                    {t("economy.svc.auto.badge")}
                  </span>
                </div>
                <div className="text-xs text-sf-muted">
                  {t("economy.svc.auto.hint", { kind: airlineKind(led).label.toLowerCase() })}
                </div>
              </div>
            </div>
            <div className="mt-2 flex flex-wrap gap-1.5">
              {SERVICES.filter((s) => autoServiceKeys(led).includes(s.key)).map((s) => (
                <span
                  key={s.key}
                  className="flex items-center gap-1 rounded-md bg-sf-bg/50 px-2 py-1 text-[11px] text-sf-text/90 ring-1 ring-sf-border"
                >
                  {s.icon}
                  {t(s.labelKey)}
                </span>
              ))}
            </div>
          </div>
        )}
      </div>

      {/* KPIs */}
      <div className="grid grid-cols-2 gap-3 lg:grid-cols-4">
        <Kpi
          icon={<Landmark className="h-4 w-4" />}
          label={t("economy.kpi.valuation")}
          value={usdCompact.format(led.valuation)}
          hint={t("economy.kpi.valuation.hint")}
        />
        <Kpi
          icon={<Wallet className="h-4 w-4" />}
          label={t("economy.kpi.balance")}
          value={usdCompact.format(led.balance)}
        />
        <Kpi
          label={t("economy.kpi.net")}
          value={fmtSigned(led.net)}
          valueClass={profit ? "text-emerald-400" : "text-red-400"}
        />
        <Kpi
          label={t("economy.kpi.margin")}
          value={`${margin >= 0 ? "+" : ""}${margin.toFixed(1)}%`}
          valueClass={profit ? "text-emerald-400" : "text-red-400"}
        />
        <Kpi
          icon={<Plane className="h-4 w-4" />}
          label={t("economy.kpi.flights")}
          value={intFmt.format(tot.flights)}
          hint={t("economy.kpi.flights_split", {
            mine: intFmt.format(led.flights),
            real: intFmt.format(led.autoFlights ?? 0),
          })}
        />
        {led.cargo ? (
          <Kpi
            icon={<Package className="h-4 w-4" />}
            label={t("economy.kpi.cargo")}
            value={fmtCargo(tot.cargoKg)}
            hint={t("economy.kpi.cargo_hint")}
          />
        ) : (
          <Kpi
            icon={<Users className="h-4 w-4" />}
            label={t("economy.kpi.passengers")}
            value={intFmt.format(tot.pax)}
            hint={
              tot.cargoKg > 0
                ? t("economy.kpi.pax_cargo_hint", { cargo: fmtCargo(tot.cargoKg) })
                : t("economy.kpi.pax_hint")
            }
          />
        )}
        <Kpi
          icon={<Plane className="h-4 w-4" />}
          label={t("economy.kpi.fleet")}
          value={usdCompact.format(led.fleetValue)}
          hint={t("economy.kpi.fleet.hint", { n: String(led.fleetSize) })}
        />
        {/* Passenger satisfaction: the eighth figure. */}
        <Kpi
          icon={<Smile className="h-4 w-4" />}
          label={t("economy.kpi.satisfaction")}
          value={tier ? `${Math.round(sat!)}% · ${tier.label}` : "—"}
          valueStyle={tier ? { color: tier.color } : undefined}
          hint={
            tier
              ? led.avgLandingFpm != null
                ? t("economy.satisfaction.avgfpm", { fpm: u.fmt.vs(led.avgLandingFpm) })
                : undefined
              : t("economy.satisfaction.nodata")
          }
          title={t("economy.satisfaction.hint")}
        />
      </div>

      {/* (v8.3 · 6.2c) Autonomous operation with real flights (OpenSky). */}
      {led.icao && <AutoOpsCard led={led} />}
      </>
      )}
      {tab === "accounts" && (
      <>
      {/* Balance history (bank over time) */}
      <BalanceHistoryCard led={led} version={curveVer} />

      {/* Revenue vs Costs */}
      <div className="grid grid-cols-1 gap-3 lg:grid-cols-2">
        <BreakdownCard
          title={t("economy.revenue.heading")}
          total={led.revenue}
          totalClass="text-emerald-400"
          data={revData}
        />
        <BreakdownCard
          title={t("economy.costs.heading")}
          total={led.costs}
          totalClass="text-red-400"
          data={costData}
        />
      </div>
      </>
      )}
      </div>

      {modal === "maintenance" && (
        <MaintenanceModal
          led={led}
          initialReg={maintReg}
          onClose={() => {
            setModal(null);
            setMaintReg(null);
            setCurveVer((v) => v + 1);
          }}
          onChanged={onChanged}
        />
      )}
      {/* (v6.1) In-flight services are now AUTOMATIC by airline type
          (see auto_services in the backend) — no manual management. */}
    </div>
  );
}

/** (v8.3 · Stage 6.2c) Summary of the autonomous operation: real flights that
 *  OpenSky saw for the airline (full UTC days), their net and the fleet's
 *  fixed costs. They are already added into the balance and the breakdown. */
function AutoOpsCard({ led }: { led: AirlineLedger }) {
  const days = led.autoDays ?? 0;
  const net = (led.autoRevenue ?? 0) - (led.autoCosts ?? 0);
  return (
    <div className="rounded-2xl border border-sf-border bg-sf-surface p-4">
      <h3 className="mb-1 flex items-center gap-1.5 text-sm font-semibold text-sf-text">
        <Radar className="h-4 w-4 text-brand-400" />
        {t("economy.auto.title")}
      </h3>
      {days > 0 ? (
        <>
          <div className="mt-2 grid grid-cols-2 gap-3 sm:grid-cols-4">
            <div>
              <div className="text-[11px] text-sf-muted">{t("economy.auto.flights")}</div>
              <div className="text-lg font-bold text-sf-text">{(led.autoFlights ?? 0).toLocaleString("en-US")}</div>
              <div className="text-[11px] text-sf-muted">{t("economy.auto.days", { n: String(days) })}</div>
            </div>
            <div>
              <div className="text-[11px] text-sf-muted">{t("economy.auto.net")}</div>
              <div className={`text-lg font-bold ${net >= 0 ? "text-emerald-400" : "text-red-400"}`}>
                {fmtSigned(net)}
              </div>
              <div className="text-[11px] text-sf-muted">
                {t("economy.auto.per_day", { v: fmtSigned(net / days) })}
              </div>
            </div>
            <div>
              <div className="text-[11px] text-sf-muted">{t("economy.auto.fixed")}</div>
              <div className="text-lg font-bold text-sf-text">{usdCompact.format(led.costFixed ?? 0)}</div>
              <div className="text-[11px] text-sf-muted">
                {t("economy.auto.per_day", { v: usdCompact.format((led.costFixed ?? 0) / days) })}
              </div>
            </div>
            <div>
              <div className="text-[11px] text-sf-muted">{t("economy.auto.fleet")}</div>
              <div className="text-lg font-bold text-sf-text">{led.autoFleet ?? 0}</div>
              <div className="text-[11px] text-sf-muted">{t("economy.auto.fleet_hint")}</div>
            </div>
          </div>
          <p className="mt-2 text-[11px] text-sf-muted">{t("economy.auto.hint")}</p>
        </>
      ) : (
        <p className="text-xs text-sf-muted">{t("economy.auto.none")}</p>
      )}
    </div>
  );
}

/** (v6.1) Balance ("bank") curve over time, flight by flight. */
function BalanceHistoryCard({ led, version = 0 }: { led: AirlineLedger; version?: number }) {
  const [pts, setPts] = useState<BalancePoint[] | null>(null);
  const [loading, setLoading] = useState(true);

  useEffect(() => {
    let alive = true;
    setLoading(true);
    api
      .airlineBalanceHistory(led.key)
      .then((p) => alive && setPts(p))
      .catch(() => alive && setPts([]))
      .finally(() => alive && setLoading(false));
    return () => {
      alive = false;
    };
  }, [led.key, version]);

  const data = useMemo(
    () =>
      (pts ?? []).map((p) => ({
        ...p,
        dateLabel: new Date(p.t).toLocaleDateString(undefined, {
          month: "short",
          day: "numeric",
        }),
        // (v8.3) With the real operation by hour, the tooltip carries the hour.
        timeLabel: new Date(p.t).toLocaleString(undefined, {
          month: "short",
          day: "numeric",
          hour: "2-digit",
          minute: "2-digit",
        }),
      })),
    [pts],
  );

  const positive = led.balance >= 0;
  const stroke = positive ? "#34d399" : "#f87171";
  const gradId = `bal-${led.key.replace(/[^a-z0-9]/gi, "")}`;

  // The base value (billions) overshadows the per-flight variations: zoom
  // to the real range of the data. (v8.3) The curve is the balance WITHOUT aircraft purchases
  // (`operating`): each flight moves it; purchases go as red dots.
  const domain = useMemo<[number, number]>(() => {
    if (data.length < 2) return [0, 1];
    const vals = data.map((d) => d.operating).concat(led.valuation);
    const lo = Math.min(...vals);
    const hi = Math.max(...vals);
    // Margin proportional to the REAL range (not to the balance, which would flatten it).
    const pad = Math.max((hi - lo) * 0.15, 1_000);
    return [lo - pad, hi + pad];
  }, [data, led.valuation]);
  // (v8.3) If the range is small compared to the balance, the axis shows the difference
  // from the initial value ("+$2.1M") instead of a repeated "$32B".
  const relativeAxis = domain[1] - domain[0] < Math.abs(led.valuation) * 0.05;
  const tickFmt = (v: number) =>
    relativeAxis ? fmtSigned(v - led.valuation) : usdCompact.format(v);

  return (
    <div className="rounded-2xl border border-sf-border bg-sf-surface p-4">
      <div className="mb-2 flex items-center justify-between">
        <h3 className="flex items-center gap-1.5 text-sm font-semibold text-sf-text">
          <Wallet className="h-4 w-4 text-brand-400" />
          {t("economy.history.heading")}
        </h3>
        <span className="text-xs text-sf-muted">{t("economy.history.hint")}</span>
      </div>
      {loading ? (
        <div className="flex h-44 items-center justify-center text-sm text-sf-muted">
          {t("economy.history.loading")}
        </div>
      ) : data.length < 2 ? (
        <div className="flex h-44 items-center justify-center px-6 text-center text-sm text-sf-muted">
          {t("economy.history.nodata")}
        </div>
      ) : (
        <div className="h-44 w-full">
          <ResponsiveContainer width="100%" height="100%">
            <AreaChart data={data} margin={{ top: 8, right: 8, left: 0, bottom: 0 }}>
              <defs>
                <linearGradient id={gradId} x1="0" y1="0" x2="0" y2="1">
                  <stop offset="0%" stopColor={stroke} stopOpacity={0.35} />
                  <stop offset="100%" stopColor={stroke} stopOpacity={0} />
                </linearGradient>
              </defs>
              <CartesianGrid strokeDasharray="3 3" stroke="#2c2c2e" vertical={false} />
              <XAxis
                dataKey="dateLabel"
                tick={{ fill: "#7a7a80", fontSize: 11 }}
                axisLine={{ stroke: "#2c2c2e" }}
                tickLine={false}
                minTickGap={28}
              />
              <YAxis
                domain={domain}
                tick={{ fill: "#7a7a80", fontSize: 11 }}
                axisLine={false}
                tickLine={false}
                width={64}
                tickFormatter={tickFmt}
              />
              <ReferenceLine
                y={led.valuation}
                stroke="#5a5a5f"
                strokeDasharray="4 4"
              />
              <Tooltip content={<BalanceTooltip />} />
              <Area
                type="linear"
                dataKey="operating"
                stroke={stroke}
                strokeWidth={2}
                fill={`url(#${gradId})`}
                dot={PurchaseDot}
                activeDot={{ r: 3, fill: stroke }}
                isAnimationActive={false}
              />
            </AreaChart>
          </ResponsiveContainer>
        </div>
      )}
      {data.some((d) => d.kind === "purchase") && (
        <p className="mt-1 flex items-center gap-1.5 text-[11px] text-sf-muted">
          <span className="inline-block h-2 w-2 rounded-full bg-red-400" />
          {t("economy.history.purchases_hint")}
        </p>
      )}
    </div>
  );
}

// eslint-disable-next-line @typescript-eslint/no-explicit-any
function BalanceTooltip({ active, payload }: any) {
  if (!active || !payload?.length) return null;
  const p = payload[0].payload as BalancePoint & { dateLabel: string; timeLabel: string };
  const up = p.delta >= 0;
  return (
    <div className="rounded-lg border border-sf-border bg-sf-surface/95 px-3 py-2 text-xs shadow-xl">
      <div className={`font-semibold ${p.kind === "purchase" ? "text-red-300" : "text-sf-text"}`}>{p.label}</div>
      <div className="text-sf-muted">{p.kind === "flight" || p.kind === "purchase" ? p.dateLabel : p.timeLabel}</div>
      <div className="mt-1 flex items-center justify-between gap-4">
        <span className="text-sf-muted">{t("economy.history.balance")}</span>
        <span className="font-semibold text-sf-text">{usdFull.format(p.balance)}</span>
      </div>
      {p.kind !== "start" && (
        <div className="flex items-center justify-between gap-4">
          <span className="text-sf-muted">{t("economy.history.change")}</span>
          <span className={up ? "text-emerald-400" : "text-red-400"}>
            {up ? "+" : ""}
            {usdFull.format(p.delta)}
          </span>
        </div>
      )}
    </div>
  );
}

/** (v8.3) Red mark on the curve for aircraft purchases (the rest without a dot). */
// eslint-disable-next-line @typescript-eslint/no-explicit-any
function PurchaseDot(props: any) {
  const { cx, cy, payload, index } = props;
  if (payload?.kind !== "purchase" || cx == null || cy == null) return <g key={index} />;
  return <circle key={index} cx={cx} cy={cy} r={4} fill="#f87171" stroke="#1c1c1e" strokeWidth={1.5} />;
}

function Kpi({
  icon,
  label,
  value,
  hint,
  title,
  valueClass = "text-sf-text",
  valueStyle,
}: {
  icon?: React.ReactNode;
  label: string;
  value: string;
  hint?: string;
  title?: string;
  valueClass?: string;
  valueStyle?: React.CSSProperties;
}) {
  return (
    <div title={title} className="min-w-0 rounded-xl border border-sf-border bg-sf-bg/40 px-3 py-2">
      <div className="flex items-center gap-1 text-[10px] uppercase tracking-wide text-sf-muted">
        <span className="shrink-0">{icon}</span>
        <span className="truncate">{label}</span>
      </div>
      <div className={`mt-0.5 truncate text-base font-bold ${valueClass}`} style={valueStyle}>
        {value}
      </div>
      <div className="min-h-[14px] truncate text-[10px] text-sf-muted/70" title={hint}>
        {hint}
      </div>
    </div>
  );
}

function BreakdownCard({
  title,
  total,
  totalClass,
  data,
}: {
  title: string;
  total: number;
  totalClass: string;
  data: Array<{ name: string; value: number; color: string }>;
}) {
  return (
    <div className="rounded-2xl border border-sf-border bg-sf-surface p-4">
      <div className="mb-2 flex items-baseline justify-between">
        <h3 className="text-sm font-semibold text-sf-text">{title}</h3>
        <span className={`text-base font-bold ${totalClass}`}>
          {usdFull.format(total)}
        </span>
      </div>
      {data.length === 0 ? (
        <p className="py-10 text-center text-xs text-sf-muted/70">
          {t("economy.no_data")}
        </p>
      ) : (
        <div className="flex items-center gap-3">
          <div className="h-36 w-36 shrink-0">
            <ResponsiveContainer width="100%" height="100%">
              <PieChart>
                <Pie
                  data={data}
                  dataKey="value"
                  nameKey="name"
                  innerRadius={38}
                  outerRadius={64}
                  paddingAngle={2}
                  stroke="none"
                  isAnimationActive={false}
                >
                  {data.map((d) => (
                    <Cell key={d.name} fill={d.color} />
                  ))}
                </Pie>
                <Tooltip
                  formatter={(v) => usdFull.format(Number(v))}
                  contentStyle={{
                    background: "#0e0e10",
                    border: "1px solid #3a3a3c",
                    borderRadius: 8,
                    fontSize: 12,
                  }}
                />
              </PieChart>
            </ResponsiveContainer>
          </div>
          <ul className="min-w-0 flex-1 space-y-1.5">
            {data.map((d) => {
              const pct = total > 0 ? (d.value / total) * 100 : 0;
              return (
                <li key={d.name} className="flex items-center gap-2 text-xs">
                  <span
                    className="h-2.5 w-2.5 shrink-0 rounded-sm"
                    style={{ background: d.color }}
                  />
                  <span className="min-w-0 flex-1 truncate text-sf-muted">
                    {d.name}
                  </span>
                  <span className="font-medium text-sf-text/90">
                    {usdCompact.format(d.value)}
                  </span>
                  <span className="w-9 text-right text-sf-muted/70">
                    {pct.toFixed(0)}%
                  </span>
                </li>
              );
            })}
          </ul>
        </div>
      )}
    </div>
  );
}

// ──────────────────────── Management modal (ecosystem) ──────────────────────

type ServiceKey =
  | "snacks"
  | "meals"
  | "wifi"
  | "seatUpgrades"
  | "priorityBoarding"
  | "extraBaggage";

const SERVICES: Array<{
  key: ServiceKey;
  icon: React.ReactNode;
  labelKey: string;
  perPax: string;
}> = [
  { key: "snacks", icon: <Coffee className="h-4 w-4" />, labelKey: "economy.svc.snacks", perPax: "+$3" },
  { key: "meals", icon: <Utensils className="h-4 w-4" />, labelKey: "economy.svc.meals", perPax: "+$4" },
  { key: "wifi", icon: <Wifi className="h-4 w-4" />, labelKey: "economy.svc.wifi", perPax: "+$2.5" },
  { key: "seatUpgrades", icon: <Armchair className="h-4 w-4" />, labelKey: "economy.svc.seat", perPax: "+$3" },
  { key: "priorityBoarding", icon: <CheckCircle2 className="h-4 w-4" />, labelKey: "economy.svc.priority", perPax: "+$2" },
  { key: "extraBaggage", icon: <Luggage className="h-4 w-4" />, labelKey: "economy.svc.baggage", perPax: "+$5" },
];

/** (v6.1) Services the airline offers AUTOMATICALLY according to its type —
 *  mirror of `auto_services` in the backend. Read-only (no longer managed). */
function autoServiceKeys(led: AirlineLedger): string[] {
  if (led.cargo) return [];
  if (led.lowcost)
    return ["snacks", "wifi", "seatUpgrades", "priorityBoarding", "extraBaggage"];
  return ["snacks", "meals", "wifi", "seatUpgrades"];
}

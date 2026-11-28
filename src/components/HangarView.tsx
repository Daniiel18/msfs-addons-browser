import { Fragment, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import {
  LineChart,
  Line,
  XAxis,
  YAxis,
  CartesianGrid,
  ResponsiveContainer,
  LabelList,
  Treemap,
  RadarChart,
  PolarGrid,
  PolarAngleAxis,
  PolarRadiusAxis,
  Radar,
  Tooltip,
  AreaChart,
  Area,
} from "recharts";
import {
  Plane,
  Route,
  PlaneLanding,
  Gauge,
  Search,
  Download,
  ChevronDown,
  Info,
  Film,
  Loader2,
  Play,
  Star,
  Trash2,
  MapPin,
  Building2,
  Globe2,
  Wrench,
  FileText,
  Printer,
  X,
  Flame,
  Thermometer,
  ChevronRight,
} from "lucide-react";
import type {
  HangarAnalytics,
  HangarAircraft,
  HangarLanding,
  HangarCount,
  LandingClip,
  FlightLogEntry,
  MaintRecord,
  TechLogAircraft,
} from "../lib/types";
import { deriveTelemetry, type FlightTelemetry } from "../lib/flightTelemetry";
import worldLand from "../lib/worldLand.json";
import { api } from "../lib/tauri";
import { t, intlLocale } from "../lib/i18n";
import { TechLogBadge, TechLogSummaryCard, useTechLogAircraft } from "./TechLogPanel";
import { TechLogTabs } from "./TechLogTabs";
import { useChartInk } from "./TechLogFlights";
import { normalizeTechLogReg, useTechLogStore } from "../stores/useTechLogStore";
import { isRefundComponent, maintComponentLabel } from "../lib/maintLabels";
import { useAppStore, type HangarFocusTarget } from "../stores/useAppStore";
import { AirlineLogo } from "./AirlineLogo";
import { ClipPlayerModal } from "./ClipPlayerModal";
import { cleanAtcType } from "../lib/aircraft";
import { airportRegion } from "../lib/oaciRegion";
import { resolveIata } from "../lib/airlineCodes";
import { deriveMaintenance, type MaintenanceReport } from "../lib/hangarMaintenance";
import { useAircraftPhoto } from "./FlightBookView";
import { useFlightLogStore } from "../stores/useFlightLogStore";
import { useToastStore } from "../stores/useToastStore";
import { DetailModal } from "./DetailModal";
import { FerryCountdown } from "./FerryCountdown";
import { HangarInsightModal, type InsightTarget } from "./HangarInsightModal";
import { useEscapeLayer } from "../lib/escapeLayers";
import { useUnits } from "../lib/units";

/**
 * (v6 #2a) "Hangar & Fleet Analytics" view — master/detail redesign.
 *
 * Header: title + global KPIs (miles, landings, average FPM) + pilot
 * profile with level/XP. Left: the fleet (top 10) with search and
 * selection. Right: detail of the selected aircraft — banner, tabs,
 * gear health (derived from FPM) and FPM trend of the last 10
 * landings (recharts), plus the "Best Landings" strip.
 */

const GRADE_COLOR: Record<string, string> = {
  butter: "#3fbf78",
  acceptable: "#f59e0b",
  hard: "#f43f5e",
};

/** (v6.1 #27) Does the clip belong to this aircraft? By registration if there is one; otherwise,
 *  by model. */
function clipMatchesAircraft(c: LandingClip, ac: HangarAircraft): boolean {
  const reg = ac.registration?.trim().toUpperCase();
  if (reg && c.registration) {
    return c.registration.trim().toUpperCase() === reg;
  }
  const model = ac.model?.trim().toUpperCase();
  if (model && c.model) return c.model.trim().toUpperCase() === model;
  return false;
}

/** (16/11) Clip thumbnails (the image Windows provides), once per session. */
const thumbCache = new Map<string, string | null>();

function useClipThumb(id: string): string | null | undefined {
  const [thumb, setThumb] = useState<string | null | undefined>(() => thumbCache.get(id));
  useEffect(() => {
    if (thumbCache.has(id)) {
      setThumb(thumbCache.get(id));
      return;
    }
    let alive = true;
    api
      .landingClipThumbnail(id)
      .then((url) => {
        thumbCache.set(id, url);
        if (alive) setThumb(url);
      })
      .catch(() => {
        if (alive) setThumb(null);
      });
    return () => {
      alive = false;
    };
  }, [id]);
  return thumb;
}

export function HangarView() {
  const u = useUnits();
  const [data, setData] = useState<HangarAnalytics | null>(null);
  const [clips, setClips] = useState<LandingClip[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [selectedKey, setSelectedKey] = useState<string | null>(null);
  const [search, setSearch] = useState("");
  const [page, setPage] = useState(0); // (v6.1) fleet pagination (10/page)

  const reloadClips = () => {
    api
      .listLandingClips()
      .then(setClips)
      .catch(() => {});
  };

  useEffect(() => {
    let cancelled = false;
    setLoading(true);
    Promise.all([
      api.hangarAnalytics(),
      api.listLandingClips().catch(() => [] as LandingClip[]),
    ])
      .then(([d, c]) => {
        if (cancelled) return;
        setData(d);
        setClips(c);
        // (v6.1 #29) We do NOT auto-select: by default the fleet
        // summary is shown (destinations/airlines/types/regions).
      })
      .catch((e) => {
        if (!cancelled) setError(String(e));
      })
      .finally(() => {
        if (!cancelled) setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, []);

  // (v6.1 #33) Searching → filters the WHOLE fleet; otherwise, one page.
  // A page holds as many rows as fit in the panel: a fixed 10 left a large
  // empty space in a maximized window.
  const [listEl, setListEl] = useState<HTMLDivElement | null>(null);
  const PER_PAGE = useRowsThatFit(listEl, setPage);
  const searching = search.trim() !== "";
  const pageCount = data ? Math.max(1, Math.ceil(data.aircraft.length / PER_PAGE)) : 1;
  const fleet = useMemo(() => {
    if (!data) return [];
    const q = search.trim().toLowerCase();
    if (q) {
      return data.aircraft.filter((a) =>
        [a.registration, a.model, a.airlineName]
          .filter(Boolean)
          .some((s) => s!.toLowerCase().includes(q)),
      );
    }
    return data.aircraft.slice(page * PER_PAGE, page * PER_PAGE + PER_PAGE);
  }, [data, search, page, PER_PAGE]);
  // When searching, we reset to the first page when the search is cleared.
  useEffect(() => {
    if (searching) setPage(0);
  }, [searching]);

  // (v6.1 #29) null = fleet summary view (no aircraft selected).
  const selected = data?.aircraft.find((a) => a.key === selectedKey) ?? null;
  // (19/10) Preflight / notices ask to open a registration's maintenance.
  const hangarFocusRequest = useAppStore((s) => s.hangarFocusRequest);
  const [tabRequest, setTabRequest] = useState<MaintTabRequest | null>(null);
  useEffect(() => {
    if (!hangarFocusRequest || !data) return;
    const want = normalizeTechLogReg(hangarFocusRequest);
    const ac = data.aircraft.find((a) => a.registration && normalizeTechLogReg(a.registration) === want);
    // (01/11) Stage 5a: requested sub-tab (and TechLog flight).
    const target = useAppStore.getState().hangarFocusTarget;
    useAppStore.getState().clearHangarFocusRequest();
    if (!ac) return;
    // So it shows highlighted in the list: its page, without a search.
    setSearch("");
    setPage(Math.floor(data.aircraft.indexOf(ac) / PER_PAGE));
    setSelectedKey(ac.key);
    setTabRequest({ tab: "maintenance", n: Date.now(), target });
  }, [hangarFocusRequest, data]);

  if (loading) {
    return (
      <div className="flex h-full items-center justify-center text-sm text-sf-muted">
        {t("common.loading")}
      </div>
    );
  }
  if (error) {
    return (
      <div className="flex h-full items-center justify-center text-sm text-rose-400">
        {error}
      </div>
    );
  }
  if (!data || data.totalFlights === 0) {
    return (
      <div className="flex h-full flex-col items-center justify-center gap-2 text-sf-muted">
        <Plane className="h-8 w-8" />
        <p className="text-sm">{t("hangar.empty")}</p>
      </div>
    );
  }

  return (
    <div className="flex h-full min-h-0 flex-col pb-1">
      {/* ── Header ─────────────────────────────────────────────── */}
      <div className="flex shrink-0 flex-wrap items-center justify-between gap-4">
        <div>
          <h1 className="text-xl font-semibold tracking-tight text-sf-text">
            {t("hangar.heading")}
          </h1>
          <p className="mt-0.5 text-sm text-sf-muted">{t("hangar.subheading")}</p>
        </div>
        <div className="flex flex-wrap items-center gap-3">
          <HeaderKpi
            icon={<Route className="h-4 w-4" />}
            label={t("hangar.kpi.miles")}
            value={u.fmt.distance(data.totalNm)}
          />
          <HeaderKpi
            icon={<PlaneLanding className="h-4 w-4" />}
            label={t("hangar.kpi.landings")}
            value={data.totalLandings.toLocaleString("en-US")}
          />
          <HeaderKpi
            icon={<Gauge className="h-4 w-4" />}
            label={t("hangar.kpi.global_fpm")}
            value={
              data.globalAvgFpm != null
                ? u.fmt.vs(data.globalAvgFpm)
                : "—"
            }
          />
        </div>
      </div>

      {/* ── Master/detail body ─────────────────────────────────── */}
      <div className="mt-3 grid min-h-0 flex-1 grid-cols-1 grid-rows-[minmax(0,1fr)] gap-3 md:grid-cols-[280px_minmax(0,1fr)] lg:grid-cols-[300px_minmax(0,1fr)]">
        {/* Fleet: the list scrolls inside its panel. */}
        <section className="flex min-h-0 flex-col rounded-2xl border border-sf-border bg-sf-surface p-3">
          <h2 className="mb-2 flex items-center gap-1.5 px-1 text-sm font-semibold text-sf-text">
            {t("hangar.fleet")}
            <Info className="h-3.5 w-3.5 text-sf-muted/70" />
          </h2>
          <div className="mb-3 flex items-center gap-2">
            <div className="relative flex-1">
              <Search className="absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-sf-muted" />
              <input
                value={search}
                onChange={(e) => setSearch(e.target.value)}
                placeholder={t("hangar.search")}
                className="w-full rounded-lg border border-sf-border bg-sf-bg/60 py-1.5 pl-8 pr-2 text-xs text-sf-text placeholder:text-sf-muted/70 focus:border-brand-500/50 focus:outline-none"
              />
            </div>
          </div>
          <div ref={setListEl} className="min-h-0 flex-1 space-y-1 overflow-y-auto">
            {fleet.map((ac, i) => (
              <FleetRow
                key={ac.key}
                rank={searching ? 0 : page * PER_PAGE + i + 1}
                ac={ac}
                active={ac.key === selected?.key}
                // (v6.1) Re-click on the active aircraft → closes and returns to the summary.
                onClick={() =>
                  setSelectedKey((k) => (k === ac.key ? null : ac.key))
                }
              />
            ))}
            {fleet.length === 0 && (
              <p className="px-1 py-3 text-center text-[11px] text-sf-muted/70">
                {t("hangar.search_empty")}
              </p>
            )}
          </div>

          {/* (v6.1) Fleet pagination (when there are more than 10 and no search is active) */}
          {!searching && pageCount > 1 && (
            <div className="mt-3 flex items-center justify-between border-t border-sf-border pt-2.5">
              <button
                onClick={() => setPage((p) => Math.max(0, p - 1))}
                disabled={page === 0}
                className="inline-flex items-center gap-1 rounded-lg border border-sf-border bg-sf-bg/60 px-2 py-1 text-[11px] text-sf-text/90 hover:border-brand-500/40 disabled:opacity-40"
              >
                <ChevronRight className="h-3.5 w-3.5 rotate-180" />
                {t("hangar.page.prev")}
              </button>
              <span className="text-[11px] text-sf-muted">
                {t("hangar.page.of", { a: String(page + 1), b: String(pageCount) })}
              </span>
              <button
                onClick={() => setPage((p) => Math.min(pageCount - 1, p + 1))}
                disabled={page >= pageCount - 1}
                className="inline-flex items-center gap-1 rounded-lg border border-sf-border bg-sf-bg/60 px-2 py-1 text-[11px] text-sf-text/90 hover:border-brand-500/40 disabled:opacity-40"
              >
                {t("hangar.page.next")}
                <ChevronRight className="h-3.5 w-3.5" />
              </button>
            </div>
          )}
        </section>

        {/* Aircraft detail, or fleet summary if there is no selection. */}
        {selected ? (
          <AircraftDetail
            ac={selected}
            recorded={clips}
            onReloadClips={reloadClips}
            tabRequest={tabRequest}
          />
        ) : (
          <FleetOverview
            data={data}
            clips={clips}
            onReloadClips={reloadClips}
            onSelectAircraft={(key) => {
              // (26/10) From a card: its page in the fleet, without a search.
              const i = data.aircraft.findIndex((a) => a.key === key);
              if (i < 0) return;
              setSearch("");
              setPage(Math.floor(i / PER_PAGE));
              setSelectedKey(key);
            }}
          />
        )}
      </div>
    </div>
  );
}

function HeaderKpi({
  icon,
  label,
  value,
}: {
  icon: React.ReactNode;
  label: string;
  value: string;
}) {
  return (
    <div
      title={t("hangar.all_aircraft")}
      className="flex items-center gap-2.5 rounded-xl border border-sf-border bg-sf-surface px-3 py-1.5"
    >
      <div className="flex h-8 w-8 items-center justify-center rounded-lg bg-brand-500/15 text-brand-300">
        {icon}
      </div>
      <div>
        <div className="text-[11px] uppercase tracking-wide text-sf-muted">
          {label}
        </div>
        <div className="text-sm font-semibold text-sf-text">{value}</div>
      </div>
    </div>
  );
}

// ── (v6.1 #29) Fleet summary — default view with no aircraft selected ──

function FleetOverview({
  data,
  clips,
  onReloadClips,
  onSelectAircraft,
}: {
  data: HangarAnalytics;
  clips: LandingClip[];
  onReloadClips: () => void;
  /** (26/10) Opens an aircraft's card (from a panel's card). */
  onSelectAircraft: (key: string) => void;
}) {
  // (26/10) Stage 8: tapping a type, an airline, a destination or a country opens
  // its card (figures, breakdown and latest flights).
  const [insight, setInsight] = useState<InsightTarget | null>(null);
  // (v6.1 #27) Top 10 best landings of the WHOLE fleet: real clips
  // sorted by smoothest FPM; if there are no clips, the backend's synthetic ones.
  const topClips = useMemo(
    () =>
      [...clips]
        .sort((a, b) => (b.fpm ?? -9999) - (a.fpm ?? -9999))
        .slice(0, 10),
    [clips],
  );
  // Most flown regions: derived from ALL flights (store) by destination,
  // grouping the ICAO by its ICAO zone (same criterion as the badges).
  const entries = useFlightLogStore((s) => s.entries);
  // (26/10) With each country's destinations (for its card) and its continent.
  const topRegions = useMemo(() => {
    const byLabel = new Map<string, { count: number; icaos: Set<string>; code: string; continent: string }>();
    for (const e of entries) {
      const icao = e.destinationIcao?.toUpperCase() ?? null;
      if (!icao) continue;
      const r = airportRegion(icao);
      const g = byLabel.get(r.label) ?? { count: 0, icaos: new Set<string>(), code: r.code, continent: r.continent };
      g.count += 1;
      g.icaos.add(icao);
      byLabel.set(r.label, g);
    }
    return [...byLabel.entries()]
      .map(([label, g]) => ({ label, ...g }))
      .sort((a, b) => b.count - a.count)
      .slice(0, 8);
  }, [entries]);
  const regionTotal = topRegions.reduce((s, r) => s + r.count, 0);

  const aircraftData = data.topAircraftTypes.map((a: HangarCount) => ({
    name: cleanAtcType(a.label) ?? a.label,
    size: a.count,
    ikey: a.key ?? null,
  }));
  const airlineData = data.topAirlines.map((a) => ({
    name: a.label,
    size: a.count,
    img: airlineLogoUrl(a.code, a.label),
    code: a.code,
    ikey: a.key ?? null,
  }));
  const destData = data.topDestinations.map((d) => ({
    name: d.icao,
    size: d.visits,
    img: flagUrl(d.icao),
    code: d.icao,
  }));
  const regionData = topRegions.map((r) => ({
    label: r.label,
    count: r.count,
    airports: r.icaos.size,
    share: regionTotal ? Math.round((r.count / regionTotal) * 100) : 0,
    continent: r.continent,
  }));
  const openRegion = (label: string) => {
    const r = topRegions.find((x) => x.label === label);
    if (!r) return;
    const anyIcao = [...r.icaos][0];
    setInsight({
      kind: "region",
      filter: { kind: "airports", icaos: [...r.icaos] },
      title: label,
      img: anyIcao ? flagUrl(anyIcao) : null,
    });
  };

  return (
    <section className="flex min-h-0 flex-col overflow-y-auto rounded-2xl border border-sf-border bg-sf-surface p-3">
      <div className="mb-2 flex items-baseline justify-between gap-3 px-1">
        <h2 className="shrink-0 text-sm font-semibold text-sf-text">{t("hangar.overview.heading")}</h2>
        <p className="min-w-0 truncate text-xs text-sf-muted" title={t("hangar.overview.hint")}>
          {t("hangar.overview.hint")}
        </p>
      </div>
      <div className="grid min-h-[300px] flex-1 grid-cols-1 gap-3 md:grid-cols-2 md:grid-rows-2">
        <TreemapCard
          icon={<Plane className="h-4 w-4 text-brand-400" />}
          title={t("hangar.overview.aircraft")}
          data={aircraftData}
          onSelect={(item) =>
            item.ikey &&
            setInsight({ kind: "type", filter: { kind: "type", key: item.ikey }, title: item.name })
          }
        />
        <TreemapCard
          icon={<Building2 className="h-4 w-4 text-brand-400" />}
          title={t("hangar.overview.airlines")}
          data={airlineData}
          onSelect={(item) =>
            item.ikey
              ? setInsight({
                  kind: "airline",
                  filter: { kind: "airline", key: item.ikey },
                  title: item.name,
                  code: item.code,
                })
              : useAppStore.getState().openEconomy(item.code ?? item.name)
          }
        />
        <TreemapCard
          icon={<MapPin className="h-4 w-4 text-brand-400" />}
          title={t("hangar.overview.destinations")}
          data={destData}
          onSelect={(item) =>
            setInsight({
              kind: "destination",
              filter: { kind: "airports", icaos: [item.name] },
              title: item.name,
              code: item.name,
              img: flagUrl(item.name),
            })
          }
        />
        <RadarCard
          icon={<Globe2 className="h-4 w-4 text-brand-400" />}
          title={t("hangar.overview.regions")}
          data={regionData}
          onSelect={openRegion}
        />
      </div>
      <HangarInsightModal
        target={insight}
        onClose={() => setInsight(null)}
        onTarget={setInsight}
        onSelectAircraft={onSelectAircraft}
      />

      {/* (v6.1 #27) Top 10 best landings of the whole fleet. */}
      <BestLandings recorded={topClips} synthetic={data.bestLandings} onReload={onReloadClips} />
    </section>
  );
}

const TREE_COLORS = [
  "#0ea5e9", "#22c55e", "#f59e0b", "#a855f7", "#ef4444", "#14b8a6",
  "#eab308", "#6366f1", "#ec4899", "#84cc16", "#fb7185", "#7a7a80",
];

function CardShell({
  icon,
  title,
  empty,
  children,
}: {
  icon: React.ReactNode;
  title: string;
  empty: boolean;
  children: React.ReactNode;
}) {
  return (
    <div className="flex min-h-[132px] flex-col rounded-xl border border-sf-border bg-sf-bg/40 p-2.5">
      <h3 className="mb-1.5 flex shrink-0 items-center gap-1.5 text-xs font-semibold text-sf-text">
        {icon}
        <span className="truncate">{title}</span>
      </h3>
      {empty ? (
        <div className="py-10 text-center text-xs text-sf-muted/70">
          {t("hangar.overview.no_data")}
        </div>
      ) : (
        children
      )}
    </div>
  );
}

/** Airline logo (avs.io) from ICAO/name, or null if there is no IATA. */
function airlineLogoUrl(code: string | null, name: string): string | null {
  const iata = resolveIata((code ?? "").toUpperCase(), name);
  return iata ? `https://pics.avs.io/al_square/120/120/${iata}.png` : null;
}
/** Country flag (flagcdn) from the airport's ICAO, or null. */
function flagUrl(icao: string): string | null {
  const code = airportRegion(icao).code;
  const iso = code === "USA" ? "us" : /^[A-Z]{2}$/.test(code) ? code.toLowerCase() : null;
  return iso ? `https://flagcdn.com/120x90/${iso}.png` : null;
}

/**
 * (v6.1) Treemap cell: SQUARE (the dashboard's 4 corners are rounded
 * by the container). LARGE, CENTERED logo/flag, scaled to the size of the
 * cell (responsive), with the name below, also centered.
 */
type TreeItem = { name: string; code: string | null; ikey: string | null };

function TreeLabel(props: {
  x?: number; y?: number; width?: number; height?: number; index?: number;
  name?: string; img?: string | null; code?: string | null; ikey?: string | null;
  onSelect?: (item: TreeItem) => void;
}) {
  const { x = 0, y = 0, width = 0, height = 0, index = 0, name = "", img, code, ikey, onSelect } = props;
  const c = TREE_COLORS[index % TREE_COLORS.length];
  const cx = x + width / 2;
  const cy = y + height / 2;
  const hasImg = !!img && width > 44 && height > 44;
  // Responsive image: up to ~52% of the cell's shorter side.
  const isz = hasImg ? Math.min(width, height) * 0.52 : 0;
  const fontSize = Math.max(10, Math.min(14, Math.min(width, height) * 0.13));
  const maxChars = Math.max(3, Math.floor((width - 10) / (fontSize * 0.6)));
  const label = name.length > maxChars ? name.slice(0, maxChars - 1) + "…" : name;
  const textY = hasImg ? cy + isz / 2 + fontSize : cy + fontSize * 0.36;
  const clickable = !!onSelect && !!name;
  return (
    <g
      onClick={clickable ? () => onSelect!({ name, code: code ?? null, ikey: ikey ?? null }) : undefined}
      style={clickable ? { cursor: "pointer" } : undefined}
      className={clickable ? "transition-opacity hover:opacity-85" : undefined}
    >
      {/* Square: the "gap" between cells is given by the stroke; no rx. */}
      <rect x={x} y={y} width={width} height={height} fill={c} stroke="#141416" strokeWidth={2.5} />
      {hasImg && (
        <image
          href={img!}
          x={cx - isz / 2}
          y={cy - isz / 2 - fontSize * 0.6}
          width={isz}
          height={isz * 0.78}
          preserveAspectRatio="xMidYMid meet"
        />
      )}
      {width > 40 && height > 22 && (
        <text x={cx} y={textY} textAnchor="middle" fill="#141416" fontSize={fontSize} fontWeight={500}>
          {label}
        </text>
      )}
    </g>
  );
}

function TreeTip({
  active,
  payload,
  total,
}: {
  active?: boolean;
  payload?: Array<{ payload: { name: string; size: number } }>;
  total?: number;
}) {
  if (!active || !payload?.length) return null;
  const p = payload[0].payload;
  return (
    <div className="rounded-lg border border-sf-border bg-sf-bg/95 px-2.5 py-1.5 text-xs shadow-xl">
      <div className="font-semibold text-sf-text">{p.name}</div>
      <div className="text-sf-muted">
        {p.size} {t("hangar.flights_short")}
        {total ? ` · ${Math.round((p.size / total) * 100)}%` : ""}
      </div>
      <div className="mt-0.5 text-[10px] text-brand-300">{t("hangar.overview.tap_detail")}</div>
    </div>
  );
}

function TreemapCard({
  icon, title, data, onSelect,
}: {
  icon: React.ReactNode;
  title: string;
  data: Array<{ name: string; size: number; code?: string | null; ikey?: string | null }>;
  /** If passed, each cell is clickable and fires this with its item. */
  onSelect?: (item: TreeItem) => void;
}) {
  const total = data.reduce((s, d) => s + d.size, 0);
  return (
    <CardShell icon={icon} title={title} empty={data.length === 0}>
      <div className="min-h-0 w-full flex-1 overflow-hidden rounded-lg">
        <ResponsiveContainer width="100%" height="100%">
          <Treemap
            data={data}
            dataKey="size"
            stroke="#141416"
            isAnimationActive={false}
            content={<TreeLabel onSelect={onSelect} />}
          >
            <Tooltip content={<TreeTip total={total} />} />
          </Treemap>
        </ResponsiveContainer>
      </div>
    </CardShell>
  );
}

type RegionDatum = { label: string; count: number; airports: number; share: number; continent: string };

/** (26/10) Radar label: the country, clickable. */
function RadarTick(props: {
  x?: number;
  y?: number;
  textAnchor?: "start" | "middle" | "end" | "inherit";
  payload?: { value: string };
  onSelect?: (label: string) => void;
}) {
  const { x = 0, y = 0, textAnchor = "middle", payload, onSelect } = props;
  const label = payload?.value ?? "";
  return (
    <text
      x={x}
      y={y}
      dy={4}
      textAnchor={textAnchor}
      fill="#c4c4c8"
      fontSize={11}
      className="cursor-pointer hover:fill-brand-300 hover:underline"
      onClick={() => onSelect?.(label)}
    >
      {label}
    </text>
  );
}

function RadarTip({ active, payload }: { active?: boolean; payload?: Array<{ payload: RegionDatum }> }) {
  if (!active || !payload?.length) return null;
  const p = payload[0].payload;
  return (
    <div className="rounded-lg border border-sf-border bg-sf-bg/95 px-2.5 py-1.5 text-xs shadow-xl">
      <div className="font-semibold text-sf-text">{p.label}</div>
      <div className="text-sf-muted">
        {p.count} {t("hangar.flights_short")} · {p.share}%
      </div>
      <div className="text-sf-muted">{t("hangar.overview.region_airports", { n: String(p.airports) })}</div>
      <div className="mt-0.5 text-[10px] text-brand-300">{t("hangar.overview.tap_detail")}</div>
    </div>
  );
}

function RadarCard({
  icon, title, data, onSelect,
}: {
  icon: React.ReactNode;
  title: string;
  data: RegionDatum[];
  /** (26/10) Tapping a country (label or dot) opens its card. */
  onSelect: (label: string) => void;
}) {
  // The radar needs 3 axes; with 1 or 2 countries, a list with bars.
  const max = Math.max(1, ...data.map((d) => d.count));
  return (
    <CardShell icon={icon} title={title} empty={data.length === 0}>
      {data.length < 3 ? (
        <ul className="flex min-h-0 flex-1 flex-col justify-center gap-2">
          {data.map((d) => (
            <li key={d.label}>
              <button
                onClick={() => onSelect(d.label)}
                className="w-full rounded-lg px-2 py-1.5 text-left hover:bg-sf-raised/60"
              >
                <div className="flex items-baseline justify-between gap-2 text-xs">
                  <span className="text-sf-text">{d.label}</span>
                  <span className="tabular-nums text-sf-muted">
                    {d.count} {t("hangar.flights_short")} · {d.share}%
                  </span>
                </div>
                <div className="mt-1 h-1.5 overflow-hidden rounded-full bg-sf-raised">
                  <div className="h-full rounded-full bg-sky-400/80" style={{ width: `${(d.count / max) * 100}%` }} />
                </div>
              </button>
            </li>
          ))}
        </ul>
      ) : (
        <div className="min-h-0 w-full flex-1">
          <ResponsiveContainer width="100%" height="100%">
            <RadarChart data={data} outerRadius="70%">
              <PolarGrid stroke="#3a3a3c" />
              <PolarAngleAxis dataKey="label" tick={<RadarTick onSelect={onSelect} />} />
              <PolarRadiusAxis tick={{ fill: "#7a7a80", fontSize: 9 }} stroke="#3a3a3c" angle={45} />
              <Radar
                dataKey="count"
                stroke="#38bdf8"
                fill="#38bdf8"
                fillOpacity={0.45}
                isAnimationActive={false}
                dot={(p: { cx?: number; cy?: number; payload?: RegionDatum; index?: number }) => (
                  <circle
                    key={p.index}
                    cx={p.cx}
                    cy={p.cy}
                    r={4}
                    fill="#38bdf8"
                    stroke="#141416"
                    strokeWidth={1}
                    className="cursor-pointer hover:fill-sky-200"
                    onClick={() => p.payload && onSelect(p.payload.label)}
                  />
                )}
              />
              <Tooltip content={<RadarTip />} />
            </RadarChart>
          </ResponsiveContainer>
        </div>
      )}
    </CardShell>
  );
}

const MIN_ROWS = 5;
const ROW_GAP_PX = 4; // `space-y-1`

/**
 * How many fleet rows fit in the list without scrolling, kept up to date as
 * the window resizes. The page shown keeps its first aircraft in view.
 */
function useRowsThatFit(
  el: HTMLDivElement | null,
  setPage: React.Dispatch<React.SetStateAction<number>>,
): number {
  const [rows, setRows] = useState(10);
  const rowsRef = useRef(rows);
  useLayoutEffect(() => {
    if (!el) return;
    const measure = () => {
      // Hidden (another view in front): nothing to measure.
      if (el.clientHeight === 0) return;
      const row = el.firstElementChild as HTMLElement | null;
      const rowH = row?.getBoundingClientRect().height || 46;
      const fit = Math.max(MIN_ROWS, Math.floor((el.clientHeight + ROW_GAP_PX) / (rowH + ROW_GAP_PX)));
      const old = rowsRef.current;
      if (fit === old) return;
      rowsRef.current = fit;
      setPage((p) => Math.floor((p * old) / fit));
      setRows(fit);
    };
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    measure();
    return () => ro.disconnect();
  }, [el, setPage]);
  return rows;
}

function FleetRow({
  rank,
  ac,
  active,
  onClick,
}: {
  rank: number;
  ac: HangarAircraft;
  active: boolean;
  onClick: () => void;
}) {
  const u = useUnits();
  const model = ac.model ? cleanAtcType(ac.model) ?? ac.model : null;
  return (
    <button
      onClick={onClick}
      className={`flex w-full items-center gap-2.5 rounded-xl border px-2 py-1.5 text-left transition-colors ${
        active
          ? "border-brand-500/60 bg-brand-500/10 ring-1 ring-brand-500/30"
          : "border-transparent bg-sf-bg/40 hover:bg-sf-raised/70"
      }`}
    >
      <span className="w-4 shrink-0 text-center text-xs font-semibold text-sf-muted">
        {rank > 0 ? rank : ""}
      </span>
      <AirlineLogo icao={ac.airlineIcao} name={ac.airlineName} size={32} />
      <div className="min-w-0 flex-1">
        <div className="truncate text-xs font-semibold text-sf-text">
          {ac.airlineName ?? model ?? t("hangar.unknown_model")}
        </div>
        <div className="truncate text-[11px] text-sf-muted">
          {[ac.registration, model].filter(Boolean).join(" · ") || "—"}
        </div>
      </div>
      {ac.flights === 0 ? (
        // (21/10) Aircraft that only exists in Fenix/PMDG TechLog (no flights here).
        <span className="shrink-0 rounded-full bg-sf-raised px-2 py-0.5 text-[10px] font-medium text-sf-muted ring-1 ring-sf-border">
          {t("hangar.techlog_only")}
        </span>
      ) : (
        <div className="shrink-0 text-right">
          <div className="text-xs font-semibold text-sf-text">
            {u.fmt.distance(ac.totalNm)}
          </div>
          <div className="text-[10px] text-sf-muted">
            {ac.flights} {t("hangar.flights_short")}
          </div>
        </div>
      )}
    </button>
  );
}

/** (19/10) Request to open Maintenance; (01/11) with its sub-tab. */
type MaintTabRequest = { tab: "maintenance"; n: number; target?: HangarFocusTarget | null };

const TABS = [
  "overview",
  "performance",
  "maintenance",
  "flights",
  "history",
  "documents",
] as const;

function AircraftDetail({
  ac,
  recorded,
  onReloadClips,
  tabRequest,
}: {
  ac: HangarAircraft;
  recorded: LandingClip[];
  onReloadClips: () => void;
  tabRequest?: MaintTabRequest | null;
}) {
  const u = useUnits();
  const [tab, setTab] = useState<(typeof TABS)[number]>("overview");
  useEffect(() => {
    if (tabRequest) setTab(tabRequest.tab);
  }, [tabRequest]);
  // (v6.1 #26) Aircraft photo (planespotters by registration) as the banner background.
  const photo = useAircraftPhoto(ac.registration ?? null);
  // (v6.1) REAL services charged (maintenance_log, the same ones as
  // Finances): History and Documents. (20/10) Stage 4: the invented
  // maintenance (deriveMaintenance) and the old system's components are no longer
  // used here: everything comes from the Tech Log (Fenix/PMDG TechLog or SimFleet's).
  const tlEpoch = useTechLogStore((s) => s.epoch);
  const [realHistory, setRealHistory] = useState<MaintRecord[]>([]);
  useEffect(() => {
    let alive = true;
    if (ac.registration) {
      api
        .aircraftMaintenanceHistory(ac.registration)
        .then((h) => alive && setRealHistory(h))
        .catch(() => {});
    } else {
      setRealHistory([]);
    }
    return () => {
      alive = false;
    };
  }, [ac.registration, tlEpoch]);
  const [reportOpen, setReportOpen] = useState(false);
  // (19/10) Stage 2: if this aircraft has Fenix/PMDG TechLog, TechLog rules
  // (summary, Maintenance tab and banner chip come from TechLog).
  const tlManaged = useTechLogStore((s) => s.isManaged(ac.registration));
  // (19/10) Stage 3: the rest of the aircraft use SimFleet's Tech Log.
  const techlog = useTechLogAircraft(ac.registration, tlManaged, ac.model);
  const tl = techlog.data;
  // (20/10) Overall state = average life of the parts; color according to dispatch.
  const health = tl ? tl.condition.avgRemainingPct : null;
  const healthBar = !tl
    ? "bg-slate-500"
    : tl.dispatch.status === "NO_GO"
      ? "bg-rose-400"
      : tl.dispatch.status === "GO_MEL"
        ? "bg-amber-400"
        : "bg-emerald-400";
  const model = ac.model ? cleanAtcType(ac.model) ?? ac.model : null;
  // (v8.3 · 24/10) Location with transfers: in progress → "In transit to X ·
  // arrives in 4:32" (countdown); already arrived → its destination.
  const [, setArrived] = useState(0);
  const ferryEnroute =
    !!ac.ferryToIcao && !!ac.ferryArrivesAt && Date.parse(ac.ferryArrivesAt) > Date.now();
  const ferryArrived = !!ac.ferryToIcao && !!ac.ferryArrivesAt && !ferryEnroute;
  const location = ferryEnroute
    ? t("hangar.ferry_enroute", { to: ac.ferryToIcao as string })
    : ferryArrived
      ? ac.ferryToIcao
      : ac.lastAirportName && ac.lastIcao
      ? `${ac.lastAirportName} (${ac.lastIcao})`
      : ac.lastIcao ?? null;

  return (
    <section className="flex min-h-0 flex-col overflow-hidden rounded-2xl border border-sf-border bg-sf-surface">
      {/* Banner */}
      <div className="relative shrink-0 overflow-hidden">
        <div className="absolute right-3 top-2.5 z-10 flex">
          <button
            onClick={() => setReportOpen(true)}
            className="inline-flex items-center gap-1.5 rounded-lg border border-sf-border bg-sf-bg/80 px-3 py-1.5 text-xs text-sf-text backdrop-blur hover:border-brand-500/40"
          >
            <Download className="h-3.5 w-3.5" />
            {t("hangar.export")}
            <ChevronDown className="h-3 w-3" />
          </button>
        </div>
        {/* (v6.1 #26) Real aircraft photo as the background (if there is a registration with a
            photo on planespotters); dark overlay for legibility. */}
        {photo && (
          <>
            <img
              src={photo}
              alt={ac.registration ?? ""}
              className="absolute inset-0 h-full w-full object-cover"
            />
            <div className="absolute inset-0 bg-gradient-to-r from-sf-bg via-sf-bg/80 to-sf-bg/10" />
            <span className="pointer-events-none absolute bottom-1.5 right-2 z-10 rounded bg-sf-bg/60 px-1.5 py-0.5 text-[8px] font-medium uppercase tracking-wider text-sf-text/90/80 backdrop-blur-sm">
              planespotters.net
            </span>
          </>
        )}
        <div
          className={`relative flex items-center gap-4 px-4 py-2.5 ${
            photo
              ? ""
              : "bg-gradient-to-br from-sf-surface via-sf-surface to-brand-500/15"
          }`}
        >
          <div className="min-w-0 flex-1 pr-32">
            <div className="flex items-center gap-2">
              <h2 className="text-xl font-bold tracking-tight text-sf-text">
                {ac.registration ?? t("hangar.unknown_model")}
              </h2>
              <span className="inline-flex items-center gap-1 rounded-full bg-brand-500/20 px-2 py-0.5 text-[10px] font-medium text-brand-300 ring-1 ring-brand-500/30">
                <span className="h-1.5 w-1.5 rounded-full bg-brand-400" />
                {t("hangar.active")}
              </span>
              {tl && <TechLogBadge data={tl} />}
            </div>
            <div className="mt-1 flex min-w-0 items-center gap-2">
              <AirlineLogo icao={ac.airlineIcao} name={ac.airlineName} size={18} />
              <span className="shrink-0 text-xs font-medium text-sf-text">
                {ac.airlineName ?? "—"}
              </span>
              <span className="min-w-0 truncate text-xs text-sf-muted">
                {[model, location].filter(Boolean).join(" · ") || "—"}
                {ferryEnroute && (
                  <>
                    {" "}
                    <FerryCountdown to={ac.ferryArrivesAt as string} onArrived={() => setArrived((n) => n + 1)} />
                  </>
                )}
              </span>
            </div>
          </div>
        </div>
      </div>

      {/* (Redesign F4) Aircraft KPIs under the photo + overall state. */}
      <div className="grid shrink-0 grid-cols-2 gap-px border-b border-sf-border/70 bg-sf-border/50 sm:grid-cols-4">
        <AcKpi label={t("hangar.kpi.flights")} value={ac.flights.toLocaleString("en-US")} />
        <AcKpi label={t("hangar.kpi.miles")} value={u.fmt.distance(ac.totalNm)} />
        <AcKpi label={t("hangar.kpi.hours")} value={hours(ac.totalTimeS)} />
        <AcKpi
          label={t("hangar.kpi.avg_fpm")}
          value={u.fmt.vs(ac.avgLandingFpm)}
        />
      </div>
      <div className="flex shrink-0 items-center gap-3 border-b border-sf-border/70 px-4 py-1.5">
        <span className="shrink-0 text-xs text-sf-muted" title={t("hangar.health_hint")}>
          {t("hangar.health_general")}
        </span>
        <div className="h-1.5 flex-1 overflow-hidden rounded-full bg-sf-raised">
          <div
            className={`h-full rounded-full ${healthBar}`}
            style={{ width: `${Math.max(0, Math.min(100, health ?? 0))}%` }}
          />
        </div>
        <span className="shrink-0 text-xs font-semibold tabular-nums text-sf-text">
          {health != null ? `${Math.round(health)}%` : "—"}
          {tl && (
            <span className="ml-1.5 font-mono text-[10px] text-sf-muted">
              {tl.dispatch.status === "NO_GO" ? "NO-GO" : tl.dispatch.status === "GO_MEL" ? "GO · MEL" : "GO"}
            </span>
          )}
        </span>
      </div>

      {/* Tabs */}
      <div className="flex shrink-0 gap-1 border-b border-sf-border px-4">
        {TABS.map((tb) => (
          <button
            key={tb}
            onClick={() => setTab(tb)}
            className={`relative px-3 py-2.5 text-xs font-medium transition-colors ${
              tab === tb
                ? "text-brand-300"
                : "text-sf-muted hover:text-sf-text/90"
            }`}
          >
            {t(`hangar.tab.${tb}`)}
            {tab === tb && (
              <span className="absolute inset-x-2 -bottom-px h-0.5 rounded-full bg-brand-400" />
            )}
          </button>
        ))}
      </div>

      <div className="min-h-0 flex-1 overflow-y-auto p-3">
        {tab === "overview" && (
          <>
            <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
              {tl ? (
                <TechLogSummaryCard data={tl} onOpen={() => setTab("maintenance")} />
              ) : (
                <TechLogPending loading={techlog.loading} />
              )}
              <FpmTrendCard ac={ac} />
            </div>
            <BestLandings
              recorded={recorded.filter((c) => clipMatchesAircraft(c, ac))}
              synthetic={ac.recentLandings}
              onReload={onReloadClips}
            />
          </>
        )}
        {tab === "performance" && <PerformanceTab ac={ac} tl={tl} />}
        {tab === "maintenance" &&
          (tl ? (
            // (01/11) Stage 5a: sub-tabs like TechLog's rail;
            // (02/11) 5b: also with the own Tech Log.
            <TechLogTabs
              data={tl}
              onReload={() => void techlog.reload()}
              loading={techlog.loading}
              model={ac.model}
              request={tabRequest ? { ...(tabRequest.target ?? { sub: "status" }), n: tabRequest.n } : null}
            />
          ) : (
            <TechLogPending loading={techlog.loading} />
          ))}
        {tab === "flights" && <FlightsTab ac={ac} />}
        {tab === "history" && <HistoryTab realHistory={realHistory} />}
        {tab === "documents" && <DocumentsTab ac={ac} tl={tl} realHistory={realHistory} />}
      </div>

      {reportOpen && (
        <AircraftReportModal ac={ac} tl={tl} onClose={() => setReportOpen(false)} />
      )}
    </section>
  );
}

// ── (v6.1 #31 #32) Tabs: Performance / Maintenance / Flights / Documents ─

function hours(s: number): string {
  return `${Math.round(s / 3600).toLocaleString("en-US")} h`;
}
function money(n: number): string {
  return `$${Math.round(n).toLocaleString("en-US")}`;
}
/** (Redesign F4) Cell of the KPI row under the aircraft photo. */
function AcKpi({ label, value }: { label: string; value: string }) {
  return (
    <div className="bg-sf-surface px-4 py-1.5">
      <div className="truncate text-[10px] uppercase tracking-wide text-sf-muted">{label}</div>
      <div className="truncate text-sm font-semibold tabular-nums text-sf-text">{value}</div>
    </div>
  );
}

function StatTile({ label, value, sub }: { label: string; value: string; sub?: string }) {
  return (
    <div className="rounded-xl border border-sf-border bg-sf-bg/40 p-3">
      <div className="text-[10px] uppercase tracking-wide text-sf-muted">{label}</div>
      <div className="mt-1 text-xl font-bold text-sf-text">{value}</div>
      {sub && <div className="text-[11px] text-sf-muted">{sub}</div>}
    </div>
  );
}

function PerformanceTab({ ac, tl }: { ac: HangarAircraft; tl: TechLogAircraft | null }) {
  const u = useUnits();
  const butter = ac.recentLandings.filter((l) => l.grade === "butter").length;
  const rate =
    ac.recentLandings.length > 0
      ? Math.round((butter / ac.recentLandings.length) * 100)
      : 0;
  const avgLeg =
    ac.flights > 0 ? Math.round(ac.totalNm / ac.flights) : 0;
  return (
    <div className="grid grid-cols-2 gap-3 md:grid-cols-4">
      <StatTile label={t("hangar.kpi.miles")} value={u.fmt.distance(ac.totalNm)} />
      <StatTile label={t("hangar.perf.hours")} value={hours(ac.totalTimeS)} />
      <StatTile label={t("hangar.perf.cycles")} value={tl ? Math.round(tl.cycles).toLocaleString("en-US") : "—"} />
      <StatTile label={t("hangar.perf.avg_leg")} value={u.fmt.distance(avgLeg)} />
      <StatTile label={t("hangar.fpm.avg")} value={u.fmt.vs(ac.avgLandingFpm)} />
      <StatTile label={t("hangar.perf.worst")} value={u.fmt.vs(ac.worstLandingFpm)} />
      <StatTile label={t("hangar.perf.butter_rate")} value={`${rate}%`} sub={`${butter}/${ac.recentLandings.length}`} />
      <StatTile label={t("hangar.perf.hard")} value={String(ac.hardLandings)} />
    </div>
  );
}

/** (20/10) While the aircraft's Tech Log arrives (or if it fails): no invented data. */
function TechLogPending({ loading }: { loading: boolean }) {
  return (
    <div className="flex min-h-[8rem] items-center justify-center gap-2 rounded-xl border border-sf-border bg-sf-bg/40 p-4 text-xs text-sf-muted">
      {loading ? <Loader2 className="h-4 w-4 animate-spin" /> : <Wrench className="h-4 w-4" />}
      {t(loading ? "hangar.techlog_loading" : "hangar.techlog_unavailable")}
    </div>
  );
}
function fpmGrade(fpm: number | null): string {
  if (fpm == null) return "acceptable";
  return fpm > -150 ? "butter" : fpm >= -300 ? "acceptable" : "hard";
}

function FlightsTab({ ac }: { ac: HangarAircraft }) {
  const entries = useFlightLogStore((s) => s.entries);
  const mx = useMemo(() => deriveMaintenance(ac), [ac]);
  const engineHealth = mx.components.find((c) => c.key === "engine")?.healthPct ?? 100;
  const reg = ac.registration?.toUpperCase() ?? null;
  const model = ac.model?.toUpperCase() ?? null;
  const flights = useMemo(
    () =>
      entries
        .filter((e) =>
          reg
            ? e.aircraftRegistration?.toUpperCase() === reg
            : model
              ? (e.aircraftModel ?? e.aircraftAtcType ?? e.aircraftTitle ?? "").toUpperCase() === model
              : false,
        )
        .slice(0, 40),
    [entries, reg, model],
  );
  const [open, setOpen] = useState<number | null>(null);

  if (flights.length === 0) {
    return <div className="py-10 text-center text-sm text-sf-muted">{t("hangar.flights.empty")}</div>;
  }
  return (
    <div className="overflow-hidden rounded-xl border border-sf-border">
      <table className="w-full text-left text-xs">
        <thead className="bg-sf-surface text-[10px] uppercase tracking-wide text-sf-muted">
          <tr>
            <th className="w-6 px-2 py-2"></th>
            <th className="px-2 py-2">{t("hangar.flights.date")}</th>
            <th className="px-2 py-2">{t("hangar.flights.dest")}</th>
            <th className="px-2 py-2 text-right">{t("hangar.flights.time")}</th>
            <th className="px-3 py-2 text-right">FPM</th>
          </tr>
        </thead>
        <tbody>
          {flights.map((f) => {
            const isOpen = open === f.id;
            return (
              <Fragment key={f.id}>
                <tr
                  onClick={() => setOpen(isOpen ? null : f.id)}
                  className={`cursor-pointer border-t border-sf-border/60 transition-colors hover:bg-sf-raised/70 ${isOpen ? "bg-sf-raised/70" : ""}`}
                >
                  <td className="px-2 py-2 text-sf-muted">
                    <ChevronRight className={`h-3.5 w-3.5 transition-transform ${isOpen ? "rotate-90" : ""}`} />
                  </td>
                  <td className="px-2 py-2 text-sf-text/90">{fmtDate(f.startedAt)}</td>
                  <td className="px-2 py-2 text-sf-text">
                    {f.originIcao ?? "—"} → {f.destinationIcao ?? f.destinationName ?? "—"}
                  </td>
                  <td className="px-2 py-2 text-right text-sf-muted">
                    {f.flightTimeS ? hours(f.flightTimeS) : "—"}
                  </td>
                  <td className="px-3 py-2 text-right font-semibold" style={{ color: GRADE_COLOR[fpmGrade(f.landingFpm)] ?? "#a1a1a6" }}>
                    {f.landingFpm ?? "—"}
                  </td>
                </tr>
                {isOpen && (
                  <tr className="border-t border-sf-border/60 bg-sf-bg/50">
                    <td colSpan={5} className="p-0">
                      <FlightDetail flight={f} engineHealth={engineHealth} />
                    </td>
                  </tr>
                )}
              </Fragment>
            );
          })}
        </tbody>
      </table>
    </div>
  );
}

function FlightDetail({ flight, engineHealth }: { flight: FlightLogEntry; engineHealth: number }) {
  const u = useUnits();
  const tel = useMemo(() => deriveTelemetry(flight, engineHealth), [flight, engineHealth]);
  const chartData = tel.series.map((p) => ({
    t: `${p.t}%`,
    EGT1: p.egt1,
    EGT2: p.egt2 || null,
    N1: p.n1,
  }));
  return (
    <div className="grid grid-cols-1 gap-4 p-4 lg:grid-cols-2">
      {/* Metrics + EGT chart */}
      <div>
        <div className="grid grid-cols-3 gap-2">
          <StatTile label={t("hangar.fd.cruise_alt")} value={u.fmt.altitude(tel.cruiseAltFt)} />
          <StatTile label={t("hangar.fd.cruise_spd")} value={u.fmt.speed(tel.cruiseSpeedKt)} />
          <StatTile label={t("hangar.fd.max_spd")} value={u.fmt.speed(tel.maxSpeedKt)} />
          <StatTile label={t("hangar.fd.avg_n1")} value={`${tel.avgN1}%`} />
          <StatTile label={t("hangar.fd.max_egt")} value={`${tel.maxEgtC}°C`} />
          <StatTile label={t("hangar.fd.fuel")} value={u.fmt.weight(tel.fuelKg)} />
        </div>
        <div className="mt-3">
          <h4 className="mb-1 flex items-center gap-1.5 text-xs font-semibold text-sf-text/90">
            <Thermometer className="h-3.5 w-3.5 text-rose-400" />
            {t("hangar.fd.egt_title")}
          </h4>
          <div className="h-40 w-full">
            <ResponsiveContainer width="100%" height="100%">
              <AreaChart data={chartData} margin={{ top: 6, right: 8, left: -10, bottom: 0 }}>
                <defs>
                  <linearGradient id="egtFill" x1="0" y1="0" x2="0" y2="1">
                    <stop offset="0" stopColor="#f43f5e" stopOpacity={0.5} />
                    <stop offset="1" stopColor="#f43f5e" stopOpacity={0.04} />
                  </linearGradient>
                </defs>
                <CartesianGrid stroke="#2c2c2e" vertical={false} />
                <XAxis dataKey="t" tick={{ fill: "#7a7a80", fontSize: 10 }} axisLine={{ stroke: "#2c2c2e" }} tickLine={false} />
                <YAxis tick={{ fill: "#7a7a80", fontSize: 10 }} axisLine={false} tickLine={false} width={36} unit="°" />
                <Tooltip contentStyle={{ background: "#0e0e10", border: "1px solid #3a3a3c", borderRadius: 8, fontSize: 11 }} />
                <Area type="monotone" dataKey="EGT1" stroke="#f43f5e" strokeWidth={2} fill="url(#egtFill)" isAnimationActive={false} />
                {tel.engines > 1 && (
                  <Area type="monotone" dataKey="EGT2" stroke="#fb923c" strokeWidth={2} fill="none" isAnimationActive={false} />
                )}
              </AreaChart>
            </ResponsiveContainer>
          </div>
        </div>
      </div>

      {/* Drawing of the engines with heat zones */}
      <div>
        <h4 className="mb-1 flex items-center gap-1.5 text-xs font-semibold text-sf-text/90">
          <Flame className="h-3.5 w-3.5 text-orange-400" />
          {t("hangar.fd.engine_title", { n: String(tel.engines) })}
        </h4>
        <EngineDiagram tel={tel} />
        <p className="mt-1 text-[10px] text-sf-muted">{t("hangar.fd.engine_hint")}</p>
      </div>
    </div>
  );
}

/**
 * (v6.1) High-bypass turbofan in CUTAWAY, slightly tilted (sky→
 * ground) under the SEMI-TRANSPARENT wing. The components (fan, compressor,
 * combustion chamber, turbine, nozzle) are visible and the HOT ZONE (chamber+turbine)
 * is marked in red/orange. The fan size and the engine name change with
 * the aircraft type. For turboprops it draws the propeller.
 */
function EngineDiagram({ tel }: { tel: FlightTelemetry }) {
  const heat = tel.heat / 100;
  const hotColor = heat > 0.75 ? "#dc2626" : heat > 0.5 ? "#ef4444" : "#f97316";
  const cy = 130;
  const fanR = Math.max(20, Math.min(52, 36 * tel.fan));
  const coreR = fanR * 0.4;
  const turboprop = tel.turboprop;

  return (
    <svg viewBox="0 0 380 220" width="100%" className="select-none" aria-hidden>
      <defs>
        <linearGradient id="engMetal" x1="0" y1="0" x2="0" y2="1">
          <stop offset="0" stopColor="#c4c4c8" />
          <stop offset="0.5" stopColor="#8a9bad" />
          <stop offset="1" stopColor="#5a5a5f" />
        </linearGradient>
        <linearGradient id="engCore" x1="0" y1="0" x2="0" y2="1">
          <stop offset="0" stopColor="#a1a1a6" />
          <stop offset="1" stopColor="#3a3a3c" />
        </linearGradient>
        <radialGradient id="engHot" cx="0.5" cy="0.5" r="0.55">
          <stop offset="0" stopColor="#fde68a" />
          <stop offset="0.35" stopColor={hotColor} stopOpacity="0.95" />
          <stop offset="1" stopColor={hotColor} stopOpacity="0" />
        </radialGradient>
      </defs>

      {/* Semi-transparent wing (angled) + pylon */}
      <path d="M24 34 L356 16 L362 50 L40 80 Z" fill="#a1a1a6" fillOpacity="0.16" stroke="#a1a1a6" strokeOpacity="0.45" strokeWidth="1" />
      <path d={`M150 66 L182 66 L176 ${cy - fanR * 0.95} L156 ${cy - fanR * 0.95} Z`} fill="#7a7a80" stroke="#3a3a3c" strokeWidth="1" />

      {turboprop ? (
        <g>
          {/* Propeller */}
          <g stroke="#2c2c2e" strokeWidth="1.5" fill="#3a3a3c">
            {Array.from({ length: 5 }, (_, i) => {
              const a = (i / 5) * Math.PI * 2 - Math.PI / 2;
              return <ellipse key={i} cx={70 + Math.cos(a) * 4} cy={cy + Math.sin(a) * 44} rx="5" ry="22" transform={`rotate(${(a * 180) / Math.PI + 90} ${70} ${cy})`} />;
            })}
          </g>
          <circle cx="70" cy={cy} r="10" fill="url(#engMetal)" stroke="#2c2c2e" strokeWidth="1.5" />
          {/* Turboprop nacelle */}
          <path d={`M86 ${cy - 22} L300 ${cy - 16} Q316 ${cy - 14} 316 ${cy} Q316 ${cy + 14} 300 ${cy + 16} L86 ${cy + 22} Z`} fill="url(#engMetal)" stroke="#2c2c2e" strokeWidth="1.5" />
          <rect x="250" y={cy - 9} width="56" height="18" rx="9" fill="url(#engHot)" />
        </g>
      ) : (
        <g>
          {/* Translucent nacelle (we see the inside) */}
          <path
            d={`M60 ${cy - fanR * 1.12}
                Q56 ${cy} 60 ${cy + fanR * 1.12}
                L210 ${cy + fanR * 1.05}
                Q300 ${cy + fanR * 0.96} 300 ${cy + fanR * 0.6}
                L300 ${cy - fanR * 0.6}
                Q300 ${cy - fanR * 0.96} 210 ${cy - fanR * 1.05} Z`}
            fill="#a1a1a6" fillOpacity="0.16" stroke="#a1a1a6" strokeOpacity="0.55" strokeWidth="1.5"
          />
          {/* Inlet lip */}
          <path d={`M60 ${cy - fanR * 1.12} Q44 ${cy} 60 ${cy + fanR * 1.12}`} fill="none" stroke="url(#engMetal)" strokeWidth="6" strokeLinecap="round" />

          {/* Spinner + Fan (disco de canto) */}
          <path d={`M50 ${cy} L70 ${cy - fanR} L70 ${cy + fanR} Z`} fill="url(#engMetal)" stroke="#2c2c2e" strokeWidth="1" />
          <ellipse cx="72" cy={cy} rx="9" ry={fanR} fill="url(#engCore)" stroke="#141416" strokeWidth="1.5" />
          {Array.from({ length: 13 }, (_, i) => {
            const yy = cy - fanR + ((2 * fanR) / 12) * i;
            return <line key={i} x1="66" y1={yy} x2="78" y2={yy - 3} stroke="#c4c4c8" strokeWidth="1" opacity="0.8" />;
          })}

          {/* Core: casing + shafts */}
          <path d={`M100 ${cy - coreR} L255 ${cy - coreR * 0.78} L288 ${cy - coreR * 0.5} L288 ${cy + coreR * 0.5} L255 ${cy + coreR * 0.78} L100 ${cy + coreR} Z`} fill="url(#engCore)" stroke="#2c2c2e" strokeWidth="1" />
          {/* Compressor (decreasing stages) */}
          {Array.from({ length: 7 }, (_, i) => {
            const x = 108 + i * 10;
            const h = coreR * (0.95 - i * 0.07);
            return <line key={i} x1={x} y1={cy - h} x2={x} y2={cy + h} stroke="#e0e0e4" strokeWidth="1.6" opacity="0.85" />;
          })}
          {/* Combustion chamber (hot) */}
          <rect x="186" y={cy - coreR * 0.82} width="26" height={coreR * 1.64} rx="5" fill="url(#engHot)" stroke={hotColor} strokeWidth="1" />
          {/* Turbine (hot stages) */}
          {Array.from({ length: 4 }, (_, i) => {
            const x = 218 + i * 9;
            const h = coreR * (0.6 + i * 0.06);
            return <line key={i} x1={x} y1={cy - h} x2={x} y2={cy + h} stroke={hotColor} strokeWidth="2.4" opacity="0.95" />;
          })}
          {/* Glow of the hot zone */}
          <ellipse cx="206" cy={cy} rx="58" ry={coreR * 1.5} fill="url(#engHot)" opacity="0.55" />
          {/* Exhaust cone + nozzle */}
          <path d={`M288 ${cy - coreR * 0.5} L320 ${cy} L288 ${cy + coreR * 0.5} Z`} fill="url(#engCore)" stroke="#2c2c2e" strokeWidth="1" />
        </g>
      )}

      {/* Engine label */}
      <g transform="translate(20,18)">
        <rect x="0" y="0" width={tel.engineName.length * 6.6 + 16} height="18" rx="9" fill="#141416" fillOpacity="0.7" stroke="#3a3a3c" />
        <text x="8" y="13" fill="#e0e0e4" fontSize="11" fontWeight="600">{tel.engines}× {tel.engineName}</text>
      </g>
      {/* Hot section label */}
      {!turboprop && (
        <g transform={`translate(160,${cy + fanR * 1.12 + 8})`}>
          <rect x="0" y="0" width="118" height="17" rx="8" fill={hotColor} fillOpacity="0.2" stroke={hotColor} strokeOpacity="0.6" />
          <text x="59" y="12" textAnchor="middle" fill={hotColor} fontSize="10" fontWeight="600">{t("hangar.fd.hot")} · {tel.maxEgtC}°C</text>
        </g>
      )}
    </svg>
  );
}

/** Maintenance shops (to give the services a name/identity). */
const MAINT_SHOPS = [
  { code: "CAC", name: "Continental AeroCare", color: "#ef4444" },
  { code: "JTS", name: "Jet Technic Services", color: "#0ea5e9" },
  { code: "AMS", name: "AeroMaint Solutions", color: "#22c55e" },
  { code: "GLT", name: "Global Line Technics", color: "#a855f7" },
  { code: "SKM", name: "SkyMech Industries", color: "#f59e0b" },
];
/** Stable shop from a seed (same service → same shop). */
function maintShopFor(seed: string) {
  let h = 0;
  for (let i = 0; i < seed.length; i++) h = (h * 31 + seed.charCodeAt(i)) >>> 0;
  return MAINT_SHOPS[h % MAINT_SHOPS.length];
}

function HistoryTab({ realHistory }: { realHistory: MaintRecord[] }) {
  if (realHistory.length === 0) {
    return <p className="py-6 text-center text-xs text-sf-muted">{t("hangar.history.empty")}</p>;
  }
  return (
    <div className="space-y-2">
      {/* (v6.1) REAL services — same shop style as the reports
          (without "done in finance"); the shop is assigned stably. */}
      {realHistory.map((r, i) => {
        // (8.4.x) Refund: GSX charged it on the same scale (it is not a shop).
        if (isRefundComponent(r.component)) {
          return (
            <div key={`real-${i}`} className="flex items-start gap-3 rounded-xl border border-emerald-500/25 bg-emerald-500/5 p-3">
              <span className="mt-0.5 flex h-8 w-8 shrink-0 items-center justify-center rounded-lg bg-emerald-500/15 text-[10px] font-bold text-emerald-300 ring-1 ring-emerald-500/25">
                GSX
              </span>
              <div className="min-w-0 flex-1">
                <div className="flex items-center justify-between gap-2">
                  <span className="text-xs font-semibold text-sf-text">{maintComponentLabel(r.component)}</span>
                  <span className="shrink-0 text-[11px] text-sf-muted">{fmtDate(r.servicedAt)}</span>
                </div>
                <p className="mt-0.5 truncate text-[11px] text-sf-muted">{t("hangar.history.refund_note")}</p>
                <div className="mt-1 flex items-center gap-3 text-[10px]">
                  <span className="font-semibold text-emerald-300">+{money(-r.cost)}</span>
                </div>
              </div>
            </div>
          );
        }
        const shop = maintShopFor(`${r.component}-${r.servicedAt}`);
        return (
          <div key={`real-${i}`} className="flex items-start gap-3 rounded-xl border border-sf-border bg-sf-bg/40 p-3">
            <span className="mt-0.5 flex h-8 w-8 shrink-0 items-center justify-center rounded-lg text-xs font-bold text-white" style={{ backgroundColor: shop.color }}>
              {shop.code}
            </span>
            <div className="min-w-0 flex-1">
              <div className="flex items-center justify-between gap-2">
                <span className="text-xs font-semibold text-sf-text">
                  {maintComponentLabel(r.component)} · {shop.name}
                </span>
                <span className="shrink-0 text-[11px] text-sf-muted">{fmtDate(r.servicedAt)}</span>
              </div>
              <p className="mt-0.5 truncate text-[11px] text-sf-muted">{t("hangar.history.work")}</p>
              <div className="mt-1 flex items-center gap-3 text-[10px] text-sf-muted">
                <span className="font-semibold text-sf-text/90">{money(r.cost)}</span>
              </div>
            </div>
          </div>
        );
      })}
    </div>
  );
}

/** A daily close = all the real services of a single day. */
interface DailyClose {
  day: string; // YYYY-MM-DD
  records: MaintRecord[];
  total: number;
}

/** Builds a report (Continental AeroCare style) from ALL the
 *  real services of a day — if there was more than one, they come out as lines/parts. */
function buildDailyReport(d: DailyClose, tl: TechLogAircraft | null): MaintenanceReport {
  // (20/10) Real hours, cycles and next check from the Tech Log.
  const nextCheckH = tl?.checks
    .map((c) => c.hoursLeft)
    .filter((h): h is number => h != null && h > 0)
    .sort((a, b) => a - b)[0];
  const shop = maintShopFor(d.day);
  const parts = d.records.map((r, i) => ({
    name: maintComponentLabel(r.component),
    partNumber: `${r.component.slice(0, 3).toUpperCase()}-${1000 + i}`,
    qty: 1,
    reason: t("hangar.history.work"),
    cost: Math.round(r.cost),
  }));
  const partsCost = Math.round(d.total * 0.7);
  return {
    id: `daily-${d.day}`,
    date: d.day,
    shop,
    mechanic: "Line Maintenance Crew",
    hoursAtService: Math.round(tl?.flightHours ?? 0),
    cyclesAtService: Math.round(tl?.cycles ?? 0),
    type: d.records.length > 1 ? "Line Check" : maintComponentLabel(d.records[0].component),
    parts,
    laborCost: Math.round(d.total - partsCost),
    partsCost,
    totalCost: Math.round(d.total),
    summary: t("hangar.docs.daily_summary", { n: String(d.records.length) }),
    nextDueHours: Math.round(nextCheckH ?? 0),
    nextDueDate: d.day,
  };
}

function DocumentsTab({ ac, tl, realHistory }: { ac: HangarAircraft; tl: TechLogAircraft | null; realHistory: MaintRecord[] }) {
  const [report, setReport] = useState<MaintenanceReport | null>(null);
  // (v6.1) Groups the real services by DAY → a single report/PDF per day.
  const dailyCloses = useMemo<DailyClose[]>(() => {
    const byDay = new Map<string, MaintRecord[]>();
    for (const r of realHistory) {
      const day = (r.servicedAt ?? "").slice(0, 10);
      if (!byDay.has(day)) byDay.set(day, []);
      byDay.get(day)!.push(r);
    }
    return [...byDay.entries()]
      .map(([day, records]) => ({ day, records, total: records.reduce((s, x) => s + x.cost, 0) }))
      .sort((a, b) => b.day.localeCompare(a.day));
  }, [realHistory]);

  return (
    <div>
      <p className="mb-3 text-[11px] text-sf-muted">{t("hangar.docs.hint")}</p>
      {/* (v6.1) DAILY close: one PDF per day with all the services done. */}
      {dailyCloses.length > 0 && (
        <div className="mb-3 grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-3">
          {dailyCloses.map((d) => (
            <button
              key={d.day}
              onClick={() => setReport(buildDailyReport(d, tl))}
              className="group flex items-center gap-3 rounded-xl border border-emerald-700/40 bg-emerald-950/20 p-3 text-left hover:border-emerald-500/60"
            >
              <span className="flex h-10 w-10 shrink-0 items-center justify-center rounded-lg bg-emerald-500/15 text-emerald-300 ring-1 ring-emerald-700/40">
                <FileText className="h-5 w-5" />
              </span>
              <div className="min-w-0 flex-1">
                <div className="truncate text-xs font-semibold text-sf-text">
                  {t("hangar.docs.daily_close")}
                </div>
                <div className="truncate text-[11px] text-sf-muted">
                  {fmtDate(d.day)} · {t("hangar.docs.n_services", { n: String(d.records.length) })}
                </div>
                <div className="text-[11px] font-semibold text-emerald-300">{money(d.total)}</div>
              </div>
            </button>
          ))}
        </div>
      )}
      {dailyCloses.length === 0 && (
        <p className="py-6 text-center text-xs text-sf-muted">{t("hangar.history.empty")}</p>
      )}
      {report && (
        <ReportModal
          ac={ac}
          report={report}
          hoursTotal={Math.round(tl?.flightHours ?? 0)}
          onClose={() => setReport(null)}
        />
      )}
    </div>
  );
}

/** Printable maintenance report (→ PDF with the system dialog). */
function ReportModal({ ac, report, hoursTotal, onClose }: {
  ac: HangarAircraft; report: MaintenanceReport; hoursTotal: number; onClose: () => void;
}) {
  useEscapeLayer(() => onClose());
  const r = report;
  const push = useToastStore((s) => s.push);
  const model = ac.model ? cleanAtcType(ac.model) ?? ac.model : "—";
  const doPrint = () => {
    const onAfter = () => {
      push({
        kind: "success",
        title: t("hangar.report.saved"),
        message: t("hangar.report.saved_hint"),
        ttlMs: 6000,
      });
      window.removeEventListener("afterprint", onAfter);
    };
    window.addEventListener("afterprint", onAfter);
    window.print();
  };
  return (
    <div role="dialog" aria-modal="true" className="hangar-print-overlay fixed inset-0 z-[120] flex items-start justify-center overflow-y-auto bg-slate-950/80 p-6 backdrop-blur-sm" onClick={onClose}>
      <div
        onClick={(e) => e.stopPropagation()}
        className="hangar-print-area w-full max-w-3xl rounded-2xl bg-white p-8 text-slate-900 shadow-2xl"
      >
        {/* Workshop header */}
        <div className="flex items-start justify-between border-b-2 pb-4" style={{ borderColor: r.shop.color }}>
          <div className="flex items-center gap-3">
            <span className="flex h-12 w-12 items-center justify-center rounded-lg text-lg font-black text-white" style={{ backgroundColor: r.shop.color }}>
              {r.shop.code}
            </span>
            <div>
              <div className="text-lg font-bold">{r.shop.name}</div>
              <div className="text-xs text-sf-muted">{t("hangar.docs.work_order")} #{r.id.slice(-6).toUpperCase()}</div>
            </div>
          </div>
          <div className="text-right text-xs text-sf-muted">
            <div className="font-semibold text-sf-muted/70">{t("hangar.docs.report")}</div>
            <div>{fmtDate(r.date)}</div>
          </div>
        </div>

        {/* Aircraft data */}
        <div className="mt-4 grid grid-cols-2 gap-x-8 gap-y-1 text-sm sm:grid-cols-4">
          <Field2 k={t("hangar.docs.reg")} v={ac.registration ?? "—"} />
          <Field2 k={t("hangar.docs.model")} v={model} />
          <Field2 k={t("hangar.docs.airframe_hours")} v={`${r.hoursAtService.toLocaleString("en-US")} h`} />
          <Field2 k={t("hangar.perf.cycles")} v={r.cyclesAtService.toLocaleString("en-US")} />
          <Field2 k={t("hangar.docs.check_type")} v={r.type} />
          <Field2 k={t("hangar.docs.mechanic")} v={r.mechanic} />
          <Field2 k={t("hangar.docs.total_hours")} v={`${hoursTotal.toLocaleString("en-US")} h`} />
          <Field2 k={t("hangar.docs.next_due")} v={`${fmtDate(r.nextDueDate)} (${r.nextDueHours} h)`} />
        </div>

        {/* Summary */}
        <div className="mt-4">
          <div className="text-xs font-semibold uppercase tracking-wide text-sf-muted">{t("hangar.docs.summary")}</div>
          <p className="mt-1 text-sm">{r.summary}</p>
        </div>

        {/* Parts table */}
        <table className="mt-4 w-full text-left text-sm">
          <thead>
            <tr className="border-b border-slate-300 text-xs uppercase tracking-wide text-sf-muted">
              <th className="py-1.5">{t("hangar.docs.part")}</th>
              <th className="py-1.5">{t("hangar.docs.pn")}</th>
              <th className="py-1.5 text-center">{t("hangar.docs.qty")}</th>
              <th className="py-1.5">{t("hangar.docs.reason")}</th>
              <th className="py-1.5 text-right">{t("hangar.docs.cost")}</th>
            </tr>
          </thead>
          <tbody>
            {r.parts.map((p, i) => (
              <tr key={i} className="border-b border-slate-200">
                <td className="py-1.5 font-medium">{p.name}</td>
                <td className="py-1.5 font-mono text-xs text-sf-muted/70">{p.partNumber}</td>
                <td className="py-1.5 text-center">{p.qty}</td>
                <td className="py-1.5 text-xs text-sf-muted/70">{p.reason}</td>
                <td className="py-1.5 text-right">{money(p.cost * p.qty)}</td>
              </tr>
            ))}
          </tbody>
        </table>

        {/* Totals */}
        <div className="mt-4 ml-auto w-56 space-y-1 text-sm">
          <Row k={t("hangar.docs.parts")} v={money(r.partsCost)} />
          <Row k={t("hangar.docs.labor")} v={money(r.laborCost)} />
          <div className="flex justify-between border-t border-slate-300 pt-1 font-bold">
            <span>{t("hangar.docs.total")}</span>
            <span>{money(r.totalCost)}</span>
          </div>
        </div>

        <p className="mt-6 text-[10px] text-sf-muted">{t("hangar.docs.disclaimer")}</p>

        {/* Actions (not printed) */}
        <div className="mt-6 flex justify-end gap-2 print:hidden">
          <button onClick={onClose} className="inline-flex items-center gap-1.5 rounded-lg border border-slate-300 px-3 py-2 text-sm text-sf-muted/70 hover:bg-slate-100">
            <X className="h-4 w-4" />
            {t("common.close")}
          </button>
          <button onClick={doPrint} className="inline-flex items-center gap-1.5 rounded-lg bg-brand-500 px-3 py-2 text-sm font-medium text-slate-950 hover:bg-brand-400">
            <Printer className="h-4 w-4" />
            {t("hangar.docs.print")}
          </button>
        </div>
      </div>
    </div>
  );
}

function Field2({ k, v }: { k: string; v: string }) {
  return (
    <div>
      <div className="text-[10px] uppercase tracking-wide text-sf-muted">{k}</div>
      <div className="font-medium">{v}</div>
    </div>
  );
}
function Row({ k, v }: { k: string; v: string }) {
  return (
    <div className="flex justify-between text-sf-muted/70">
      <span>{k}</span>
      <span className="font-medium text-slate-800">{v}</span>
    </div>
  );
}

// ── (v6.1) Full aircraft report (printable PDF) + 2D route map ─────

/** 2D map (equirectangular) with the registration's routes. It fits the framing
 *  to the bounding box of the flights. To print in the report. */
function FlightMapSvg({ flights }: { flights: FlightLogEntry[] }) {
  const pts = flights.flatMap((f) => {
    const a: Array<[number, number]> = [];
    if (f.originLat != null && f.originLon != null) a.push([f.originLat, f.originLon]);
    if (f.destinationLat != null && f.destinationLon != null) a.push([f.destinationLat, f.destinationLon]);
    return a;
  });
  const W = 640;
  const H = 300;
  if (pts.length === 0) {
    return <div className="py-8 text-center text-xs text-sf-muted">—</div>;
  }
  const lats = pts.map((p) => p[0]);
  const lons = pts.map((p) => p[1]);
  let minLat = Math.min(...lats), maxLat = Math.max(...lats);
  let minLon = Math.min(...lons), maxLon = Math.max(...lons);
  const padLat = Math.max(3, (maxLat - minLat) * 0.18);
  const padLon = Math.max(3, (maxLon - minLon) * 0.18);
  minLat -= padLat; maxLat += padLat; minLon -= padLon; maxLon += padLon;
  const px = (lon: number) => ((lon - minLon) / (maxLon - minLon || 1)) * W;
  const py = (lat: number) => ((maxLat - lat) / (maxLat - minLat || 1)) * H;

  const airports = new Map<string, [number, number]>();
  for (const f of flights) {
    if (f.originIcao && f.originLat != null) airports.set(f.originIcao, [f.originLat, f.originLon]);
    if (f.destinationIcao && f.destinationLat != null && f.destinationLon != null)
      airports.set(f.destinationIcao, [f.destinationLat, f.destinationLon]);
  }

  // (v6.1) Background continents (ne_110m_land) projected equirectangularly and
  // clipped to the framing. It gives a real map behind the routes (app + PDF).
  const landPaths: string[] = [];
  for (const ft of (worldLand as { features: Array<{ geometry: { type: string; coordinates: number[][][] | number[][][][] } }> }).features) {
    const g = ft.geometry;
    const polys: number[][][][] =
      g.type === "Polygon"
        ? [g.coordinates as number[][][]]
        : g.type === "MultiPolygon"
          ? (g.coordinates as number[][][][])
          : [];
    for (const poly of polys) {
      const outer = poly[0];
      let mnx = 999, mxx = -999, mny = 999, mxy = -999;
      for (const c of outer) {
        if (c[0] < mnx) mnx = c[0];
        if (c[0] > mxx) mxx = c[0];
        if (c[1] < mny) mny = c[1];
        if (c[1] > mxy) mxy = c[1];
      }
      if (mxx < minLon || mnx > maxLon || mxy < minLat || mny > maxLat) continue;
      let d = "";
      for (const ring of poly) {
        d += "M" + ring.map((c) => `${px(c[0]).toFixed(1)} ${py(c[1]).toFixed(1)}`).join("L") + "Z";
      }
      landPaths.push(d);
    }
  }

  return (
    <svg viewBox={`0 0 ${W} ${H}`} width="100%" style={{ display: "block" }}>
      <defs>
        <clipPath id="mapClip">
          <rect x="0" y="0" width={W} height={H} rx="8" />
        </clipPath>
      </defs>
      <rect x="0" y="0" width={W} height={H} rx="8" fill="#cfe2f3" />
      {/* Continents */}
      <g clipPath="url(#mapClip)">
        {landPaths.map((d, i) => (
          <path key={i} d={d} fill="#e7ecd6" stroke="#bcc8a2" strokeWidth="0.6" fillRule="evenodd" />
        ))}
      </g>
      {/* Graticule */}
      {Array.from({ length: 7 }, (_, i) => {
        const x = (W / 6) * i;
        const y = (H / 6) * i;
        return (
          <g key={i} stroke="#bcd2f0" strokeWidth="0.6">
            <line x1={x} y1="0" x2={x} y2={H} />
            <line x1="0" y1={y} x2={W} y2={y} />
          </g>
        );
      })}
      {/* Routes */}
      {flights.map((f, i) => {
        if (f.originLat == null || f.destinationLat == null || f.destinationLon == null) return null;
        const x1 = px(f.originLon), y1 = py(f.originLat);
        const x2 = px(f.destinationLon), y2 = py(f.destinationLat);
        const mx2 = (x1 + x2) / 2, my2 = (y1 + y2) / 2 - Math.abs(x2 - x1) * 0.12;
        return (
          <path key={i} d={`M${x1} ${y1} Q${mx2} ${my2} ${x2} ${y2}`} fill="none" stroke="#1d4ed8" strokeOpacity="0.55" strokeWidth="1.4" />
        );
      })}
      {/* Airports */}
      {[...airports.entries()].map(([icao, [lat, lon]], i) => (
        <g key={i}>
          <circle cx={px(lon)} cy={py(lat)} r="3.4" fill="#dc2626" stroke="#fff" strokeWidth="1" />
          <text x={px(lon) + 5} y={py(lat) + 3} fontSize="9" fill="#1c1c1e" fontWeight="600">{icao}</text>
        </g>
      ))}
    </svg>
  );
}

function AircraftReportModal({
  ac, tl, onClose,
}: {
  ac: HangarAircraft; tl: TechLogAircraft | null; onClose: () => void;
}) {
  const u = useUnits();
  useEscapeLayer(() => onClose());
  const entries = useFlightLogStore((s) => s.entries);
  const push = useToastStore((s) => s.push);
  const photo = useAircraftPhoto(ac.registration ?? null);
  const model = ac.model ? cleanAtcType(ac.model) ?? ac.model : "—";
  const reg = ac.registration?.toUpperCase() ?? null;
  const flights = useMemo(
    () =>
      entries.filter((e) =>
        reg
          ? e.aircraftRegistration?.toUpperCase() === reg
          : (e.aircraftModel ?? "").toUpperCase() === (ac.model ?? "").toUpperCase(),
      ),
    [entries, reg, ac.model],
  );
  const recent = flights.slice(0, 12);

  const doPrint = () => {
    const onAfter = () => {
      push({
        kind: "success",
        title: t("hangar.report.saved"),
        message: t("hangar.report.saved_hint"),
        ttlMs: 6000,
      });
      window.removeEventListener("afterprint", onAfter);
    };
    window.addEventListener("afterprint", onAfter);
    window.print();
  };

  return (
    <div role="dialog" aria-modal="true" className="hangar-print-overlay fixed inset-0 z-[120] flex items-start justify-center overflow-y-auto bg-slate-950/80 p-6 backdrop-blur-sm" onClick={onClose}>
      <div
        onClick={(e) => e.stopPropagation()}
        className="hangar-print-area w-full max-w-3xl rounded-2xl bg-white p-8 text-slate-900 shadow-2xl"
      >
        {/* Header */}
        <div className="flex items-center justify-between border-b-2 border-sf-border pb-4">
          <div className="flex items-center gap-3">
            <AirlineLogo icao={ac.airlineIcao} name={ac.airlineName} size={40} />
            <div>
              <div className="text-xl font-bold">{ac.registration ?? model}</div>
              <div className="text-xs text-sf-muted">
                {[ac.airlineName, model].filter(Boolean).join(" · ")}
              </div>
            </div>
          </div>
          <div className="text-right text-xs text-sf-muted">
            <div className="font-semibold text-sf-muted/70">{t("hangar.report.title")}</div>
            <div>{fmtDate(new Date().toISOString())}</div>
          </div>
        </div>

        {photo && (
          <img src={photo} alt="" className="mt-4 h-40 w-full rounded-lg object-cover" />
        )}

        {/* KPIs */}
        <div className="mt-4 grid grid-cols-3 gap-3 sm:grid-cols-6">
          <RKpi k={t("hangar.kpi.miles")} v={u.fmt.distance(ac.totalNm)} />
          <RKpi k={t("hangar.mx.total_hours")} v={tl ? `${Math.round(tl.flightHours).toLocaleString("en-US")} h` : "—"} />
          <RKpi k={t("hangar.perf.cycles")} v={tl ? Math.round(tl.cycles).toLocaleString("en-US") : "—"} />
          <RKpi k={t("hangar.flights_short")} v={String(flights.length)} />
          <RKpi k={t("hangar.fpm.avg")} v={u.fmt.vs(ac.avgLandingFpm)} />
          <RKpi k={t("hangar.health_general")} v={tl ? `${Math.round(tl.condition.avgRemainingPct)}%` : "—"} />
        </div>

        {/* Route map */}
        <div className="mt-5">
          <h3 className="mb-2 text-xs font-semibold uppercase tracking-wide text-sf-muted">{t("hangar.report.routes")}</h3>
          <FlightMapSvg flights={flights} />
        </div>

        {/* (20/10) Maintenance: real status from the Tech Log. */}
        {tl && (
          <div className="mt-5">
            <h3 className="mb-2 text-xs font-semibold uppercase tracking-wide text-sf-muted">
              {t("hangar.report.maintenance", { app: tl.appName })}
            </h3>
            <div className="mb-2 flex flex-wrap gap-x-6 gap-y-1 text-sm">
              <span>
                {t("hangar.report.dispatch")}:{" "}
                <span className="font-semibold">
                  {tl.dispatch.status === "NO_GO" ? "NO-GO" : tl.dispatch.status === "GO_MEL" ? "GO · MEL" : "GO"}
                </span>
              </span>
              <span>
                {t("techlog.summary.open")}: <span className="font-semibold">{tl.defects.filter((d) => d.status === "Open").length}</span>
              </span>
              <span>
                {t("techlog.summary.deferred")}: <span className="font-semibold">{tl.defects.filter((d) => d.status === "Deferred").length}</span>
              </span>
              <span>
                {t("techlog.parts.condition", { good: tl.condition.good, low: tl.condition.low, failed: tl.condition.failed })}
              </span>
            </div>
            {tl.parts.length > 0 && (
              <div className="grid grid-cols-2 gap-x-6 gap-y-1 text-sm sm:grid-cols-3">
                {tl.parts.slice(0, 9).map((p) => (
                  <div key={p.id} className="flex justify-between gap-2 border-b border-slate-200 py-0.5">
                    <span className="truncate text-sf-muted/70">{p.name}</span>
                    <span className="font-semibold">{Math.round(p.remainingPct)}%</span>
                  </div>
                ))}
              </div>
            )}
          </div>
        )}

        {/* Recent flights */}
        <div className="mt-5">
          <h3 className="mb-2 text-xs font-semibold uppercase tracking-wide text-sf-muted">{t("hangar.report.recent")}</h3>
          <table className="w-full text-left text-sm">
            <thead>
              <tr className="border-b border-slate-300 text-xs uppercase tracking-wide text-sf-muted">
                <th className="py-1">{t("hangar.flights.date")}</th>
                <th className="py-1">{t("hangar.flights.dest")}</th>
                <th className="py-1 text-right">{t("hangar.flights.time")}</th>
                <th className="py-1 text-right">FPM</th>
              </tr>
            </thead>
            <tbody>
              {recent.map((f) => (
                <tr key={f.id} className="border-b border-slate-200">
                  <td className="py-1">{fmtDate(f.startedAt)}</td>
                  <td className="py-1">{f.originIcao ?? "—"} → {f.destinationIcao ?? "—"}</td>
                  <td className="py-1 text-right">{f.flightTimeS ? hours(f.flightTimeS) : "—"}</td>
                  <td className="py-1 text-right">{f.landingFpm ?? "—"}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>

        <p className="mt-6 text-[10px] text-sf-muted">{t("hangar.report.disclaimer")}</p>

        <div className="mt-6 flex justify-end gap-2 print:hidden">
          <button onClick={onClose} className="inline-flex items-center gap-1.5 rounded-lg border border-slate-300 px-3 py-2 text-sm text-sf-muted/70 hover:bg-slate-100">
            <X className="h-4 w-4" /> {t("common.close")}
          </button>
          <button onClick={doPrint} className="inline-flex items-center gap-1.5 rounded-lg bg-brand-500 px-3 py-2 text-sm font-medium text-slate-950 hover:bg-brand-400">
            <Printer className="h-4 w-4" /> {t("hangar.docs.print")}
          </button>
        </div>
      </div>
    </div>
  );
}

function RKpi({ k, v }: { k: string; v: string }) {
  return (
    <div className="rounded-lg bg-slate-100 p-2 text-center">
      <div className="text-base font-bold text-slate-900">{v}</div>
      <div className="text-[10px] uppercase tracking-wide text-sf-muted">{k}</div>
    </div>
  );
}

function FpmTrendCard({ ac }: { ac: HangarAircraft }) {
  const u = useUnits();
  const ink = useChartInk();
  const landings = ac.recentLandings;
  const n = landings.length;
  const chartData = landings.map((l, i) => ({
    label: i === n - 1 ? t("hangar.fpm.now") : String(n - i),
    fpm: l.fpm,
    grade: l.grade,
  }));
  const counts = landings.reduce(
    (acc, l) => {
      acc[l.grade] = (acc[l.grade] ?? 0) + 1;
      return acc;
    },
    {} as Record<string, number>,
  );
  const avg = u.fmt.vs(ac.avgLandingFpm);

  return (
    <div className="rounded-xl border border-sf-border bg-sf-bg/40 p-3">
      <h3 className="mb-1 flex items-center gap-1.5 text-xs font-semibold text-sf-text">
        <Gauge className="h-4 w-4 shrink-0 text-brand-400" />
        <span className="truncate">{t("hangar.fpm.title", { n: String(n) })}</span>
        <Info className="h-3 w-3 shrink-0 text-sf-muted/70" />
        <span className="ml-auto shrink-0 font-semibold tabular-nums text-sf-text" title={t("hangar.fpm.avg")}>
          {avg}
        </span>
      </h3>
      {n === 0 ? (
        <div className="flex h-28 items-center justify-center text-sm text-sf-muted/70">
          {t("hangar.fpm.no_data")}
        </div>
      ) : (
        <div className="h-28 w-full">
          <ResponsiveContainer width="100%" height="100%">
            <LineChart
              data={chartData}
              margin={{ top: 14, right: 10, left: -8, bottom: 0 }}
            >
              <CartesianGrid stroke={ink.grid} vertical={false} />
              <XAxis
                dataKey="label"
                tick={{ fill: ink.axis, fontSize: 11 }}
                axisLine={{ stroke: ink.grid }}
                tickLine={false}
              />
              <YAxis
                tick={{ fill: ink.axis, fontSize: 11 }}
                axisLine={false}
                tickLine={false}
                width={38}
                domain={["dataMin - 50", 50]}
              />
              <Line
                type="monotone"
                dataKey="fpm"
                stroke="#38bdf8"
                strokeWidth={2.5}
                dot={<FpmDot />}
                isAnimationActive={false}
              >
                <LabelList
                  dataKey="fpm"
                  position="top"
                  fontSize={10}
                  fontWeight={600}
                  fill={ink.text}
                />
              </Line>
            </LineChart>
          </ResponsiveContainer>
        </div>
      )}
      {/* Legend */}
      <div className="mt-1.5 flex flex-wrap gap-x-3 gap-y-0.5 border-t border-sf-border pt-1.5 text-[11px]">
        <Legend color={GRADE_COLOR.butter} label={t("hangar.fpm.butter")} n={counts.butter ?? 0} />
        <Legend color={GRADE_COLOR.acceptable} label={t("hangar.fpm.acceptable")} n={counts.acceptable ?? 0} />
        <Legend color={GRADE_COLOR.hard} label={t("hangar.fpm.hard")} n={counts.hard ?? 0} />
      </div>
    </div>
  );
}

function FpmDot(props: {
  cx?: number;
  cy?: number;
  payload?: { grade: string };
}) {
  const { cx, cy, payload } = props;
  if (cx == null || cy == null) return <></>;
  const color = GRADE_COLOR[payload?.grade ?? ""] ?? "#38bdf8";
  return (
    <circle cx={cx} cy={cy} r={4} fill={color} stroke="#1c1c1e" strokeWidth={1.5} />
  );
}

function Legend({ color, label, n }: { color: string; label: string; n: number }) {
  return (
    <span className="inline-flex items-center gap-1 text-sf-muted">
      <span className="h-2 w-2 rounded-full" style={{ backgroundColor: color }} />
      {label} <span className="font-semibold text-sf-text">{n}</span>
    </span>
  );
}

/** Best Landings that fit in one row. */
const LANDINGS_ROW = 6;

function BestLandings({
  recorded,
  synthetic,
  onReload,
}: {
  recorded: LandingClip[];
  synthetic: HangarLanding[];
  onReload: () => void;
}) {
  const hasClips = recorded.length > 0;
  const total = hasClips ? recorded.length : synthetic.length;
  // (03/11) View cleanup: one row; the rest, in a modal.
  const [all, setAll] = useState(false);

  return (
    <div className="mt-3 shrink-0">
      <div className="mb-1.5 flex items-center justify-between px-1">
        <h3 className="flex items-center gap-1.5 text-xs font-semibold text-sf-text">
          <Film className="h-4 w-4 text-brand-400" />
          {t("hangar.best_landings.title")}
          <span title={t("hangar.best_landings.enable_hint")}>
            <Info className="h-3 w-3 text-sf-muted/70" />
          </span>
        </h3>
        {total > LANDINGS_ROW ? (
          <button
            onClick={() => setAll(true)}
            className="inline-flex items-center gap-0.5 text-xs font-medium text-brand-300 hover:text-brand-200"
          >
            {t("hangar.best_landings.see_all", { n: String(total) })}
            <ChevronRight className="h-3.5 w-3.5" />
          </button>
        ) : (
          hasClips && (
            <span className="text-[11px] text-sf-muted">
              {recorded.length} {t("hangar.flights_short")}
            </span>
          )
        )}
      </div>

      {hasClips ? (
        <div className="grid grid-cols-3 gap-2 lg:grid-cols-6">
          {recorded.slice(0, LANDINGS_ROW).map((c) => (
            <ClipCard key={c.id} clip={c} onReload={onReload} />
          ))}
        </div>
      ) : synthetic.length > 0 ? (
        <div className="grid grid-cols-3 gap-2 lg:grid-cols-6">
          {synthetic.slice(0, LANDINGS_ROW).map((l, i) => (
            <LandingCard key={i} l={l} compact />
          ))}
        </div>
      ) : (
        <div className="flex flex-col items-center justify-center gap-1 rounded-xl border border-dashed border-sf-border bg-sf-surface/60 py-4 text-sf-muted">
          <Film className="h-5 w-5" />
          <p className="text-sm">{t("hangar.best_landings.empty")}</p>
          <p className="text-[11px]">{t("hangar.best_landings.enable_hint")}</p>
        </div>
      )}

      {all && (
        <DetailModal
          title={t("hangar.best_landings.title")}
          subtitle={hasClips ? undefined : t("hangar.best_landings.enable_hint")}
          icon={<Film className="h-4 w-4" />}
          onClose={() => setAll(false)}
        >
          <div className="grid grid-cols-2 gap-3 sm:grid-cols-3 lg:grid-cols-4">
            {hasClips
              ? recorded.map((c) => <ClipCard key={c.id} clip={c} onReload={onReload} />)
              : synthetic.map((l, i) => <LandingCard key={i} l={l} />)}
          </div>
        </DetailModal>
      )}
    </div>
  );
}

/** Card of a REAL recorded clip (play / favorite / delete). */
function ClipCard({ clip, onReload }: { clip: LandingClip; onReload: () => void }) {
  const u = useUnits();
  const push = useToastStore((s) => s.push);
  const grade = clip.grade ?? "";
  const color = GRADE_COLOR[grade] ?? "#38bdf8";

  // (16/11) It plays inside SimFleet; the player offers to open it in Windows'.
  const [playing, setPlaying] = useState(false);
  const play = () => setPlaying(true);
  const toggleFav = async () => {
    try {
      await api.setLandingFavorite(clip.id, !clip.favorite);
      onReload();
    } catch (e) {
      push({ kind: "error", title: String(e) });
    }
  };
  // Deleting erases the video file from disk: the first click only asks, and
  // a confirmation sooner than 400 ms (the second click of a double-click) is ignored.
  const [armedAt, setArmedAt] = useState<number | null>(null);
  const confirming = armedAt != null;
  useEffect(() => {
    if (armedAt == null) return;
    const timer = window.setTimeout(() => setArmedAt(null), 4000);
    return () => window.clearTimeout(timer);
  }, [armedAt]);
  const remove = async () => {
    if (armedAt == null) {
      setArmedAt(Date.now());
      return;
    }
    if (Date.now() - armedAt < 400) return;
    setArmedAt(null);
    try {
      await api.deleteLandingClip(clip.id);
      onReload();
    } catch (e) {
      push({ kind: "error", title: String(e) });
    }
  };

  const thumb = useClipThumb(clip.id);
  const where = [clip.airportIcao, clip.airportName].filter(Boolean).join(" · ");
  return (
    <div className="group w-full overflow-hidden rounded-xl border border-sf-border bg-sf-bg/40">
      {playing && (
        <ClipPlayerModal
          clip={clip}
          title={`${where || t("hangar.clip.test")} · ${fmtDate(clip.recordedAt)}`}
          onClose={() => setPlaying(false)}
        />
      )}
      <button
        onClick={play}
        className="relative flex aspect-video w-full items-center justify-center overflow-hidden bg-gradient-to-br from-sf-raised via-sf-surface to-sf-bg"
      >
        {/* (16/11) Thumbnail: the image Windows provides (the <video> painted
            no frame). While it arrives, or without it, the ICAO. */}
        {thumb ? (
          <img src={thumb} alt="" className="absolute inset-0 h-full w-full object-cover" />
        ) : (
          <span className="font-mono text-2xl font-bold text-sf-text">
            {thumb === undefined ? <Loader2 className="h-5 w-5 animate-spin text-sf-muted" /> : clip.airportIcao ?? "✈"}
          </span>
        )}
        <span className="absolute inset-0 flex items-center justify-center bg-slate-950/0 transition-colors group-hover:bg-sf-bg/40">
          <Play className="h-7 w-7 text-white opacity-0 transition-opacity group-hover:opacity-90" />
        </span>
        {clip.fpm != null && (
          <span
            className="absolute right-2 top-2 rounded-md px-1.5 py-0.5 text-[10px] font-semibold text-slate-950"
            style={{ backgroundColor: color }}
          >
            {u.fmt.vs(clip.fpm)}
          </span>
        )}
        {clip.isTest && (
          <span className="absolute left-2 top-2 rounded bg-slate-950/70 px-1.5 py-0.5 text-[10px] text-sf-muted">
            {t("hangar.clip.test")}
          </span>
        )}
      </button>
      <div className="flex items-center justify-between gap-1 p-2.5">
        <div className="min-w-0">
          <div className="truncate text-xs font-medium text-sf-text">
            {clip.airportName ?? clip.airportIcao ?? t("hangar.clip.test")}
          </div>
          <div className="truncate text-[10px] text-sf-muted">
            {fmtDate(clip.recordedAt)}
          </div>
        </div>
        <div className="flex shrink-0 items-center gap-0.5">
          <button
            onClick={toggleFav}
            title={t("hangar.clip.favorite")}
            className={`rounded p-1 hover:bg-sf-raised ${
              clip.favorite ? "text-amber-400" : "text-sf-muted"
            }`}
          >
            <Star
              className="h-3.5 w-3.5"
              fill={clip.favorite ? "currentColor" : "none"}
            />
          </button>
          {confirming ? (
            <button
              onClick={remove}
              title={t("hangar.clip.delete")}
              className="flex items-center gap-1 rounded bg-rose-500/15 px-1.5 py-1 text-[10px] font-medium text-rose-300 hover:bg-rose-500/25"
            >
              <Trash2 className="h-3 w-3" />
              {t("hangar.clip.deleteConfirm")}
            </button>
          ) : (
            <button
              onClick={remove}
              title={t("hangar.clip.delete")}
              className="rounded p-1 text-sf-muted hover:bg-sf-raised hover:text-rose-400"
            >
              <Trash2 className="h-3.5 w-3.5" />
            </button>
          )}
        </div>
      </div>
    </div>
  );
}

function LandingCard({ l, compact }: { l: HangarLanding; compact?: boolean }) {
  const u = useUnits();
  const color = GRADE_COLOR[l.grade] ?? "#38bdf8";
  const gradeLabel =
    l.grade === "butter"
      ? t("hangar.fpm.butter")
      : l.grade === "acceptable"
        ? t("hangar.fpm.acceptable")
        : t("hangar.fpm.hard");
  return (
    <div
      className="w-full overflow-hidden rounded-xl border border-sf-border bg-sf-bg/40"
      title={compact ? `${u.fmt.vs(l.fpm)} · ${gradeLabel}` : undefined}
    >
      <div
        className={`relative flex items-center justify-center bg-gradient-to-br from-sf-raised via-sf-surface to-sf-bg ${
          compact ? "h-12" : "aspect-video"
        }`}
      >
        <span className={`font-mono font-bold text-sf-text ${compact ? "text-sm" : "text-2xl"}`}>
          {l.icao ?? "—"}
        </span>
        <span
          className={`absolute rounded-md px-1.5 py-0.5 text-[10px] font-semibold text-slate-950 ${
            compact ? "right-1 top-1" : "right-2 top-2"
          }`}
          style={{ backgroundColor: color }}
        >
          {compact
            ? u.unit.vs === "m/s"
              ? u.conv.vs(l.fpm).toFixed(1)
              : Math.round(l.fpm)
            : `${u.fmt.vs(l.fpm)} · ${gradeLabel}`}
        </span>
      </div>
      <div className={compact ? "px-2 py-1.5" : "p-2.5"}>
        <div className="truncate text-xs font-medium text-sf-text">
          {l.airportName ?? l.icao ?? "—"}
        </div>
        <div className="mt-0.5 flex items-center justify-between gap-2 text-[10px] text-sf-muted">
          <span className="truncate">{fmtDate(l.date)}</span>
          {!compact && <span className="truncate">{l.model ? cleanAtcType(l.model) ?? l.model : ""}</span>}
        </div>
      </div>
    </div>
  );
}

function fmtDate(iso: string | null): string {
  if (!iso) return "—";
  const d = new Date(iso);
  if (isNaN(d.getTime())) return "—";
  // (16/11) In the app's language, not Windows' («16 Nov 2026», not «Nov 16, 2026»).
  return d.toLocaleDateString(intlLocale(), {
    year: "numeric",
    month: "short",
    day: "numeric",
  });
}

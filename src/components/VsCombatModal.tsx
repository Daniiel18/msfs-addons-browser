import { useEffect, useMemo, useState } from "react";
import { motion } from "framer-motion";
import { Swords, X, Plane, Gauge, ArrowUp, Flag, Trophy, Route } from "lucide-react";
import { t } from "../lib/i18n";
import {
  findVsSnapshotEntry,
  fetchVsRivalMetrics,
  saveVsRivalMetrics,
  type VsPilot,
  type VsLanding,
  type VsAircraft,
  type VsMetrics,
} from "../stores/useLiveVsStore";
import type { FlightLogEntry } from "../lib/types";
import { AirlineLogo } from "./AirlineLogo";
import { icaoToName } from "../lib/airlineCodes";
import { useAircraftPhoto } from "./FlightBookView";

/** Airline ICAO from the callsign (first 3 letters). */
function airlineIcao(callsign: string | null | undefined): string | null {
  if (!callsign) return null;
  const m = callsign.toUpperCase().match(/^[A-Z]{3}/);
  return m ? m[0] : null;
}

/**
 * (v6 #3) Live VS combat modal — comparison of Daniel vs Héctor on the SAME
 * flight (same route+day). It shows for each pilot: aircraft photo
 * (planespotters by registration), airline (logo + name), model, registration,
 * captain; and (v8.3) the metrics of the finished flight (maximum altitude and
 * speed, distance). The rival is already drawn on the existing routemap — this
 * is the duel's card.
 */
export function VsCombatModal({
  entry,
  onClose,
}: {
  /** (v6.2.7) Flight SELECTED in the FlightBook. If it is the live duel, it is
   *  shown in real time; if it is a past flight, its saved duel is loaded. */
  entry?: FlightLogEntry | null;
  onClose: () => void;
}) {
  // (v6.2.11) Crew VS = HISTORY per flight. The live duel is NOT shown:
  // each flight shows ITS own saved duel, loaded through the channel of the selected
  // flight (start date + route). The snapshot only exists if Héctor
  // also flew that flight (it saves both pilots), so the modal only
  // opens for real, complete duels.
  const found = useMemo(() => {
    if (!entry?.originIcao || !entry?.destinationIcao || !entry?.startedAt) {
      return null;
    }
    return findVsSnapshotEntry(
      entry.startedAt.slice(0, 10),
      entry.originIcao,
      entry.destinationIcao,
    );
  }, [entry?.originIcao, entry?.destinationIcao, entry?.startedAt]);
  const snapshot = found?.snapshot ?? null;

  // (v8.3) Metrics of the finished flight: mine come from the FlightBook's
  // flight; the rival's, from their row in `vs_results` (their SimFleet uploads them
  // when closing the flight). The cache is shown instantly and refreshed.
  const [rivalMetrics, setRivalMetrics] = useState<VsMetrics | null>(
    snapshot?.rivalMetrics ?? null,
  );
  useEffect(() => {
    setRivalMetrics(found?.snapshot.rivalMetrics ?? null);
    if (!found) return;
    let alive = true;
    void fetchVsRivalMetrics(
      found.channel,
      found.snapshot.self?.identity ?? null,
      found.snapshot.rival?.identity ?? null,
    ).then((m) => {
      if (!alive || !m) return;
      setRivalMetrics(m);
      saveVsRivalMetrics(found.channel, m);
    });
    return () => {
      alive = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [found?.channel]);
  const selfMetrics: VsMetrics | null = entry
    ? {
        maxAltFt: entry.maxAltitudeFt ?? null,
        maxGsKt: entry.maxGroundSpeedKt ?? null,
        distanceNm: entry.distanceNm ?? null,
      }
    : null;

  const self = snapshot?.self ?? null;
  const rival = snapshot?.rival ?? null;
  const selfLanding = snapshot?.selfLanding ?? null;
  const rivalLanding = snapshot?.rivalLanding ?? null;
  const selfAircraft = snapshot?.selfAircraft ?? null;
  const rivalAircraft = snapshot?.rivalAircraft ?? null;
  // History: no live race (the flight already ended) → nobody is "leading".
  const leader: "self" | "rival" | null = null;

  // (v6.2.13) Data from ONE side is enough to show the duel: if the
  // rival did not fly (or their result has not arrived yet), their card shows as "waiting".
  if (!self && !rival) return null;

  return (
    <motion.div
      initial={{ opacity: 0 }}
      animate={{ opacity: 1 }}
      exit={{ opacity: 0 }}
      className="absolute inset-0 z-30 flex items-center justify-center bg-slate-950/70 p-4 backdrop-blur-sm"
      onClick={onClose}
    >
      <motion.div
        initial={{ scale: 0.94, y: 12 }}
        animate={{ scale: 1, y: 0 }}
        exit={{ scale: 0.94, y: 12 }}
        onClick={(e) => e.stopPropagation()}
        className="relative flex max-h-[90vh] w-full max-w-2xl flex-col overflow-y-auto rounded-2xl border border-fuchsia-500/30 bg-sf-bg/95 shadow-2xl ring-1 ring-fuchsia-500/20"
      >
        {/* Header */}
        <div className="flex items-center justify-between border-b border-sf-border bg-gradient-to-r from-sky-500/10 via-fuchsia-500/10 to-rose-500/10 px-4 py-3">
          <div className="flex items-center gap-2">
            <Swords className="h-4 w-4 text-fuchsia-300" />
            <span className="text-sm font-semibold text-sf-text">
              {t("vs.title")}
            </span>
          </div>
          <button aria-label={t("common.close")}
            onClick={onClose}
            className="rounded-lg p-1 text-sf-muted transition-colors hover:bg-sf-raised hover:text-sf-text"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        {/* Body: two cards + central VS */}
        <div className="grid grid-cols-[1fr_auto_1fr] items-stretch gap-0">
          <PilotCard
            pilot={self}
            metrics={selfMetrics}
            isLeader={leader === "self"}
            live={selfAircraft}
            isYou
            accent="sky"
          />
          <div className="flex flex-col items-center justify-center gap-1 bg-sf-surface px-2">
            <span className="text-lg font-black tracking-tighter text-fuchsia-300">
              VS
            </span>
          </div>
          <PilotCard
            pilot={rival}
            metrics={rivalMetrics}
            isLeader={leader === "rival"}
            live={rivalAircraft}
            accent="rose"
          />
        </div>

        {/* (v6.2.11) Historical Crew VS: no live progress bar (the flight
            already ended). Only cards + landing result. */}

        {/* (v6.1 #34) Landing result — appears when either one lands. */}
        {(selfLanding || rivalLanding) && (
          <LandingResult
            selfName={self?.name ?? t("vs.you")}
            rivalName={rival?.name ?? "—"}
            self={selfLanding}
            rival={rivalLanding}
          />
        )}
      </motion.div>
    </motion.div>
  );
}

const GRADE_META: Record<string, { color: string; key: string }> = {
  butter: { color: "#3fbf78", key: "osd.butter" },
  acceptable: { color: "#f59e0b", key: "osd.acceptable" },
  hard: { color: "#f43f5e", key: "osd.hard" },
};

function LandingResult({
  selfName,
  rivalName,
  self,
  rival,
}: {
  selfName: string;
  rivalName: string;
  self: VsLanding | null;
  rival: VsLanding | null;
}) {
  // Best landing = FPM closest to 0 (less negative).
  let winner: "self" | "rival" | "tie" | null = null;
  if (self && rival) {
    winner = self.fpm > rival.fpm ? "self" : rival.fpm > self.fpm ? "rival" : "tie";
  }
  return (
    <div className="border-t border-sf-border bg-sf-surface px-4 py-3">
      <div className="mb-2 flex items-center justify-center gap-1.5 text-[11px] font-semibold uppercase tracking-wider text-fuchsia-300">
        <Trophy className="h-3.5 w-3.5" />
        {t("vs.touchdown")}
      </div>
      <div className="grid grid-cols-[1fr_auto_1fr] items-center gap-2">
        <LandingCell name={selfName} r={self} win={winner === "self"} accent="sky" />
        <span className="text-xs font-black text-sf-muted">—</span>
        <LandingCell name={rivalName} r={rival} win={winner === "rival"} accent="rose" />
      </div>
      {winner === "tie" && (
        <p className="mt-2 text-center text-[11px] text-sf-muted">{t("vs.tie")}</p>
      )}
    </div>
  );
}

function LandingCell({
  name,
  r,
  win,
  accent,
}: {
  name: string;
  r: VsLanding | null;
  win: boolean;
  accent: "sky" | "rose";
}) {
  const text = accent === "sky" ? "text-sky-300" : "text-rose-300";
  const g = r ? (GRADE_META[r.grade] ?? GRADE_META.acceptable) : null;
  return (
    <div
      className={`rounded-xl border p-2 text-center ${
        win
          ? "border-amber-500/50 bg-amber-500/10"
          : "border-sf-border bg-sf-bg/40"
      }`}
    >
      <div className={`flex items-center justify-center gap-1 truncate text-[11px] font-semibold ${text}`}>
        {win && <Trophy className="h-3 w-3 text-amber-400" />}
        {name}
      </div>
      {r ? (
        <>
          <div className="text-xl font-extrabold" style={{ color: g!.color }}>
            {Math.round(r.fpm)}
            <span className="ml-1 text-xs font-semibold text-sf-muted">fpm</span>
          </div>
          <div className="text-[11px] font-bold uppercase tracking-wide" style={{ color: g!.color }}>
            {t(g!.key)}
          </div>
        </>
      ) : (
        <div className="py-1.5 text-[11px] text-sf-muted">{t("vs.waiting_landing")}</div>
      )}
    </div>
  );
}

function PilotCard({
  pilot,
  metrics,
  isLeader,
  live,
  isYou = false,
  accent,
}: {
  pilot: VsPilot | null;
  /** (v8.3) Metrics of the finished flight (null → "—"). */
  metrics: VsMetrics | null;
  isLeader: boolean;
  /** (v6.2.2) REAL aircraft in flight (from the sim). It rules over the OFP's. */
  live?: VsAircraft | null;
  isYou?: boolean;
  accent: "sky" | "rose";
}) {
  // (v6.2.2) We prefer the REAL aircraft the pilot flies (the sim's registration)
  // over the SimBrief OFP's, which may not match.
  const reg = live?.registration || pilot?.ofp.registration || null;
  const acType = live?.aircraftType || pilot?.ofp.aircraft || null;
  const photo = useAircraftPhoto(reg);
  const alIcao = airlineIcao(pilot?.ofp.callsign);
  const alName = live?.airlineName || icaoToName(alIcao);
  const ring = accent === "sky" ? "ring-sky-500/30" : "ring-rose-500/30";
  const text = accent === "sky" ? "text-sky-300" : "text-rose-300";

  // (v6.2.13) No data for this pilot (did not fly / their result has not arrived yet).
  if (!pilot) {
    return (
      <div className="flex flex-col items-center justify-center gap-2 p-4 text-center">
        <div
          className={`flex aspect-[3/2] w-full items-center justify-center rounded-xl border border-dashed border-sf-border bg-sf-bg/40 ring-1 ${ring}`}
        >
          <Plane className="h-10 w-10 text-sf-muted/70" />
        </div>
        <span className={`text-sm font-bold ${text}`}>
          {isYou ? t("vs.you") : "—"}
        </span>
        <span className="text-[11px] text-sf-muted">
          {t("vs.waiting_landing")}
        </span>
      </div>
    );
  }

  return (
    <div className="flex flex-col gap-2 p-4">
      {/* Photo / silhouette */}
      <div
        className={`relative flex aspect-[3/2] w-full items-center justify-center overflow-hidden rounded-xl border border-sf-border bg-gradient-to-br from-slate-900 to-slate-950 ring-1 ${ring}`}
      >
        {photo ? (
          <img
            src={photo}
            alt={acType ?? ""}
            className="h-full w-full object-cover"
          />
        ) : (
          <Plane className="h-10 w-10 text-sf-muted/70" />
        )}
        {isLeader && (
          <span className="absolute left-1.5 top-1.5 inline-flex items-center gap-1 rounded-full bg-amber-500/90 px-2 py-0.5 text-[11px] font-bold uppercase tracking-wider text-amber-950">
            <Flag className="h-2.5 w-2.5" /> {t("vs.leading")}
          </span>
        )}
        {isYou && (
          <span className="absolute right-1.5 top-1.5 rounded-full bg-slate-950/80 px-2 py-0.5 text-[11px] font-bold uppercase tracking-wider text-sf-text">
            {t("vs.you")}
          </span>
        )}
      </div>

      {/* Captain */}
      <div className="flex items-center justify-between">
        <span className={`truncate text-sm font-bold ${text}`}>{pilot.name}</span>
      </div>

      {/* Airline */}
      <div className="flex items-center gap-2">
        <AirlineLogo icao={alIcao} name={alName} size={18} />
        <span className="truncate text-xs text-sf-text/90">
          {alName ?? pilot.ofp.callsign ?? "—"}
        </span>
      </div>

      {/* Model + registration */}
      <div className="flex items-center justify-between text-[11px] text-sf-muted">
        <span className="font-mono text-sf-text">{acType ?? "—"}</span>
        <span className="font-mono uppercase">{reg ?? "—"}</span>
      </div>

      {/* (v8.3) Metrics of the finished flight */}
      <div className="mt-1 grid grid-cols-3 gap-1 rounded-lg bg-sf-surface p-2 text-center">
        <Stat
          icon={<ArrowUp className="h-3 w-3" />}
          value={fmtMetric(metrics?.maxAltFt)}
          unit={t("vs.stat.max_alt")}
          title={t("vs.stat.max_alt_title")}
        />
        <Stat
          icon={<Gauge className="h-3 w-3" />}
          value={fmtMetric(metrics?.maxGsKt)}
          unit={t("vs.stat.max_gs")}
          title={t("vs.stat.max_gs_title")}
        />
        <Stat
          icon={<Route className="h-3 w-3" />}
          value={fmtMetric(metrics?.distanceNm)}
          unit={t("vs.stat.distance")}
          title={t("vs.stat.distance_title")}
        />
      </div>
    </div>
  );
}

function fmtMetric(v: number | null | undefined): string {
  return v != null ? Math.round(v).toLocaleString("en-US") : "—";
}

function Stat({
  icon,
  value,
  unit,
  title,
}: {
  icon: React.ReactNode;
  value: string;
  unit: string;
  title?: string;
}) {
  return (
    <div className="flex flex-col items-center gap-0.5" title={title}>
      <span className="text-sf-muted">{icon}</span>
      <span className="font-mono text-sm font-semibold text-sf-text">
        {value}
      </span>
      <span className="text-[11px] uppercase tracking-wider text-sf-muted">
        {unit}
      </span>
    </div>
  );
}


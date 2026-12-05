import { useEffect, useRef, useState } from "react";
import { motion } from "framer-motion";
import maplibregl from "maplibre-gl";
import "maplibre-gl/dist/maplibre-gl.css";
import { AlertTriangle, Check, Loader2, RotateCcw, Trash2 } from "lucide-react";
import type { FlightLogEntry, FlightTrackPoint } from "../lib/types";
import { api } from "../lib/tauri";
import { t } from "../lib/i18n";
import { segmentTrackCoords, smoothCatmullRom } from "../lib/smooth";
import { cleanAtcType } from "../lib/aircraft";
import { useEscapeLayer } from "../lib/escapeLayers";
import { useUnits } from "../lib/units";
import { FlightSavesList, useFlightSaves } from "./FlightSaves";

/**
 * (v4.23.0) INCOMPLETE FLIGHT modal — appears on opening the app when
 * there are closed flights as 'partial' not yet reviewed (the PC turned off / the
 * sim died mid-flight and the tracking was cut off). Shows the
 * routemap with the real track flown + the metrics (route, flight
 * number, callsign, max altitude, etc.) and asks:
 *   · **Keep** → the flight becomes `completed` and appears in the
 *     FlightBook with its partial track.
 *   · **Delete** → it is deleted from the DB.
 * If there are several, they are reviewed one by one ("1 / N" counter).
 */
export function IncompleteFlightModal() {
  const [queue, setQueue] = useState<FlightLogEntry[]>([]);
  const [busy, setBusy] = useState(false);
  // The pilot has to decide: Escape only keeps the dialogs under it open.
  useEscapeLayer(() => {}, queue.length > 0);

  // Initial load + reload when the watcher detects another orphan.
  useEffect(() => {
    let cancelled = false;
    const load = () => {
      api
        .listIncompleteFlights()
        .then((rows) => {
          if (!cancelled) setQueue(rows);
        })
        .catch(() => {});
    };
    load();
    let unlisten: (() => void) | null = null;
    import("@tauri-apps/api/event")
      .then(({ listen }) =>
        listen("flightlog://incomplete", () => load()).then((fn) => {
          unlisten = fn;
        }),
      )
      .catch(() => {});
    return () => {
      cancelled = true;
      if (unlisten) unlisten();
    };
  }, []);

  const entry = queue[0] ?? null;

  const resolve = async (keep: boolean) => {
    if (!entry || busy) return;
    setBusy(true);
    try {
      if (keep) {
        await api.keepPartialFlight(entry.id);
      } else {
        await api.deleteFlightLogEntry(entry.id);
      }
    } catch (e) {
      console.error("[IncompleteFlightModal] resolve failed:", e);
    } finally {
      setBusy(false);
      setQueue((q) => q.slice(1));
    }
  };

  if (!entry) return null;
  return (
    <IncompleteFlightCard
      key={entry.id}
      entry={entry}
      total={queue.length}
      busy={busy}
      onResolve={resolve}
      onLater={() => setQueue((q) => q.slice(1))}
    />
  );
}

function IncompleteFlightCard({
  entry,
  total,
  busy,
  onResolve,
  onLater,
}: {
  entry: FlightLogEntry;
  total: number;
  busy: boolean;
  onResolve: (keep: boolean) => void;
  /** (#22) Interrupted flights: decide later (resumed from a save, or after opening the sim). */
  onLater: () => void;
}) {
  const interrupted = !entry.endedAt;
  const { saves } = useFlightSaves(interrupted ? entry.id : null);
  // (05/12) Interrupted with saves: resuming is the main answer.
  const canResume = interrupted && saves.length > 0;
  const u = useUnits();
  const mapContainerRef = useRef<HTMLDivElement | null>(null);

  // Mini-map with the real track flown (same routemap pipeline).
  useEffect(() => {
    const container = mapContainerRef.current;
    if (!container) return;
    const map = new maplibregl.Map({
      container,
      style: {
        version: 8,
        sources: {
          // (v7.4.2) Previously CARTO `dark_all` (it now requires an API key).
          "esri-dark": {
            type: "raster",
            tiles: [
              "https://server.arcgisonline.com/ArcGIS/rest/services/Canvas/World_Dark_Gray_Base/MapServer/tile/{z}/{y}/{x}",
            ],
            tileSize: 256,
            attribution: "Tiles © Esri — Esri, HERE, Garmin, © OpenStreetMap",
            maxzoom: 16,
          },
        },
        layers: [
          { id: "esri-dark-layer", type: "raster", source: "esri-dark" },
        ],
      },
      center: [entry.originLon ?? 0, entry.originLat ?? 20],
      zoom: 3,
      attributionControl: false,
      interactive: false,
      renderWorldCopies: false,
    });
    // The modal often opens while the window is still hidden or minimized
    // (SimFleet starts with the sim): the first framing is then computed
    // on a tiny canvas and the map ends up zoomed out with the world
    // repeated. Re-frame whenever the container gets its real size.
    let bounds: maplibregl.LngLatBoundsLike | null = null;
    const frame = () => {
      if (!bounds) return;
      const w = container.clientWidth;
      const h = container.clientHeight;
      if (w < 100 || h < 80) return;
      map.fitBounds(bounds, { padding: 30, duration: 0, maxZoom: 9 });
    };
    let raf = 0;
    const ro =
      typeof ResizeObserver === "undefined"
        ? null
        : new ResizeObserver(() => {
            cancelAnimationFrame(raf);
            raf = requestAnimationFrame(() => {
              map.resize();
              frame();
            });
          });
    ro?.observe(container);
    map.on("load", () => {
      api
        .getFlightTrack(entry.id)
        .then((pts: FlightTrackPoint[]) => {
          const lines = segmentTrackCoords(
            pts.map((p) => ({ lon: p.lon, lat: p.lat, ts: p.ts })),
            "unwrap",
          )
            .filter((s) => s.length >= 2)
            .map((s) => smoothCatmullRom(s, 8));
          if (lines.length === 0) return;
          map.addSource("inc-track", {
            type: "geojson",
            data: {
              type: "Feature",
              properties: {},
              geometry: { type: "MultiLineString", coordinates: lines },
            },
          });
          map.addLayer({
            id: "inc-track-line",
            type: "line",
            source: "inc-track",
            layout: { "line-cap": "round", "line-join": "round" },
            paint: { "line-color": "#fbbf24", "line-width": 2.4 },
          });
          const all = lines.flat();
          const lons = all.map((c) => c[0]);
          const lats = all.map((c) => c[1]);
          bounds = [
            [Math.min(...lons), Math.min(...lats)],
            [Math.max(...lons), Math.max(...lats)],
          ];
          frame();
        })
        .catch(() => {});
    });
    return () => {
      cancelAnimationFrame(raf);
      ro?.disconnect();
      map.remove();
    };
  }, [entry.id, entry.originLat, entry.originLon]);

  const startedLocal = (() => {
    try {
      return new Date(entry.startedAt).toLocaleString([], {
        day: "2-digit",
        month: "short",
        hour: "2-digit",
        minute: "2-digit",
      });
    } catch {
      return entry.startedAt;
    }
  })();

  return (
    <motion.div role="dialog" aria-modal="true"
      initial={{ opacity: 0 }}
      animate={{ opacity: 1 }}
      className="fixed inset-0 z-[70] flex items-center justify-center bg-slate-950/80 px-4 backdrop-blur-sm"
    >
      <motion.div
        initial={{ opacity: 0, y: 10, scale: 0.97 }}
        animate={{ opacity: 1, y: 0, scale: 1 }}
        className={`max-h-[calc(100vh-2rem)] w-full max-w-lg overflow-y-auto rounded-2xl border bg-sf-bg shadow-2xl ring-1 ${
          canResume ? "border-emerald-500/30 ring-emerald-500/20" : "border-amber-500/30 ring-amber-500/20"
        }`}
      >
        {/* Header */}
        <div className="flex items-center justify-between gap-2 border-b border-sf-border px-4 py-3">
          <div className="flex items-center gap-2">
            {canResume ? (
              <RotateCcw className="h-4 w-4 text-emerald-300" />
            ) : (
              <AlertTriangle className="h-4 w-4 text-amber-300" />
            )}
            <h2 className="text-sm font-semibold text-sf-text">
              {t(canResume ? "fb.incomplete.title_resume" : "fb.incomplete.title")}
            </h2>
          </div>
          {total > 1 && (
            <span className="rounded bg-sf-raised px-1.5 py-0.5 text-[11px] text-sf-muted">
              1 / {total}
            </span>
          )}
        </div>

        {/* Mini routemap with the track flown */}
        {/* The map's own div keeps a fixed class: MapLibre adds classes to it
            that a React className change would wipe. */}
        <div className={`${canResume ? "h-32" : "h-48"} w-full bg-sf-surface`}>
          <div ref={mapContainerRef} className="h-full w-full" />
        </div>

        {/* Detalle */}
        <div className="space-y-3 p-4">
          <p className="text-xs leading-relaxed text-sf-muted">
            {t(canResume ? "fb.incomplete.body_resume" : "fb.incomplete.body")}
          </p>
          {interrupted && saves.length === 0 && (
            <p className="text-xs leading-relaxed text-amber-200/90">
              {t("fb.incomplete.resume_hint")}
            </p>
          )}
          <div className="flex items-baseline gap-3 font-mono">
            <span className="text-lg font-bold text-sf-text">
              {entry.originIcao ?? "?"}
            </span>
            <span className="text-amber-400">→</span>
            <span className="text-lg font-bold text-sf-text">
              {entry.destinationIcao ?? "?"}
            </span>
            {(entry.callsign || entry.flightNumber) && (
              <span className="text-sm font-semibold text-sky-300">
                {entry.callsign ?? entry.flightNumber}
              </span>
            )}
          </div>
          {/* (#22) Resume from one of its autosaves: first, it is the main answer. */}
          {canResume && <FlightSavesList flightId={entry.id} onResumed={onLater} />}
          <div className="grid grid-cols-3 gap-1.5 text-center">
            <div className="rounded-lg bg-sf-surface/70 px-2 py-1.5">
              <div className="text-[11px] uppercase tracking-wide text-sf-muted">
                {t("fb.incomplete.started")}
              </div>
              <div className="font-mono text-[11px] text-sf-text">
                {startedLocal}
              </div>
            </div>
            <div className="rounded-lg bg-sf-surface/70 px-2 py-1.5">
              <div className="text-[11px] uppercase tracking-wide text-sf-muted">
                {t("fb.incomplete.max_alt")}
              </div>
              <div className="font-mono text-[11px] text-sf-text">
                {u.fmt.altitude(entry.maxAltitudeFt)}
              </div>
            </div>
            <div className="rounded-lg bg-sf-surface/70 px-2 py-1.5">
              <div className="text-[11px] uppercase tracking-wide text-sf-muted">
                {t("fb.incomplete.aircraft")}
              </div>
              <div className="truncate font-mono text-[11px] text-sf-text">
                {cleanAtcType(entry.aircraftAtcType) ??
                  entry.aircraftModel ??
                  entry.aircraftTitle ??
                  "—"}
              </div>
            </div>
          </div>

          {/* Actions */}
          <div className="flex items-center justify-end gap-2 pt-1">
            {interrupted && (
              <button
                onClick={onLater}
                disabled={busy}
                className="mr-auto rounded-md px-2 py-1.5 text-xs text-sf-muted hover:bg-sf-raised hover:text-sf-text disabled:opacity-50"
              >
                {t("fb.incomplete.later")}
              </button>
            )}
            <button
              onClick={() => onResolve(false)}
              disabled={busy}
              className="inline-flex items-center gap-1.5 rounded-md border border-rose-500/40 bg-rose-500/10 px-3 py-1.5 text-xs font-medium text-rose-200 hover:bg-rose-500/20 disabled:opacity-50"
            >
              <Trash2 className="h-3.5 w-3.5" />
              {t("fb.incomplete.delete")}
            </button>
            <button
              onClick={() => onResolve(true)}
              disabled={busy}
              className={
                canResume
                  ? "inline-flex items-center gap-1.5 rounded-md border border-sf-border bg-sf-raised px-3 py-1.5 text-xs font-medium text-sf-text hover:bg-sf-surface disabled:opacity-50"
                  : "inline-flex items-center gap-1.5 rounded-md bg-emerald-500 px-3 py-1.5 text-xs font-semibold text-emerald-950 hover:bg-emerald-400 disabled:opacity-50"
              }
            >
              {busy ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : (
                <Check className="h-3.5 w-3.5" />
              )}
              {t("fb.incomplete.keep")}
            </button>
          </div>
        </div>
      </motion.div>
    </motion.div>
  );
}

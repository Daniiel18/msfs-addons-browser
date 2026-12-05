import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import maplibregl, { type GeoJSONSource } from "maplibre-gl";
import { phaseDisplay } from "./FlyingNowBadge";
import {
  Crosshair,
  ChevronUp,
  ChevronDown,
  Pause,
  Play,
  PlayCircle,
  Undo2,
  X,
} from "lucide-react";

const tracingLog = (msg: string) =>
  console.info(`[RoutesMapView] ${msg}`);
import "maplibre-gl/dist/maplibre-gl.css";
import { useSimBriefStore } from "../stores/useSimBriefStore";
import { useFlightLogStore } from "../stores/useFlightLogStore";
import { useAppStore } from "../stores/useAppStore";
import { useSettingsStore } from "../stores/useSettingsStore";
import { useLiveVsStore } from "../stores/useLiveVsStore";
import { greatCircleLine } from "../lib/greatCircle";
import { canonicalAirlineKey, icaoToName } from "../lib/airlineCodes";
import { t } from "../lib/i18n";
import type { RouteFix } from "../lib/types";
import {
  smoothCatmullRom,
  segmentTrackCoords,
  lerpLon,
} from "../lib/smooth";
import { api } from "../lib/tauri";
import type { FlightTrackPoint } from "../lib/types";
import { buildTerminatorPolygon } from "../lib/terminator";
import {
  AirportCard,
  prefetchAirportPhotos,
  type AirportCardAirline,
  type AirportFocus,
} from "./AirportCard";
import { useUnits } from "../lib/units";

/** (v4.18.1 → v4.21.0) Day/night terminator bands. Each band is the
 *  polygon where the sun is below `altitudeDeg`; stacked together
 *  the darkness grows towards full night (-18°, astronomical
 *  twilight). v4.21.0: MORE pronounced opacities — with 0.15 the geometric
 *  edge (0°) was invisible over the satellite basemap and the first
 *  perceptible darkening sat ~1500 km inside the night, so
 *  the planet "looked" 2-3 hours earlier (reported bug).
 *  Now the division starts visible RIGHT at the real sunset
 *  (synced with UTC via SunCalc) and deepens to ≈0.57. */
// (v5.0.0 N5) SMOOTH FlightRadar24-style gradient: many thin
// bands (every 1.5° of solar altitude) with low opacity each, instead
// of 4 pronounced bands. Stacked they give a continuous day→night
// transition without the steps/hard edges seen before. The polygon
// step is also refined (1°) so the edge is not faceted.
// Accumulated darkness ≈0.55 in full night.
const TERMINATOR_BANDS = [
  { source: "rt-term-00", altitudeDeg: 0, opacity: 0.07 },
  { source: "rt-term-01", altitudeDeg: -1.5, opacity: 0.07 },
  { source: "rt-term-03", altitudeDeg: -3, opacity: 0.08 },
  { source: "rt-term-045", altitudeDeg: -4.5, opacity: 0.09 },
  { source: "rt-term-06", altitudeDeg: -6, opacity: 0.1 },
  { source: "rt-term-075", altitudeDeg: -7.5, opacity: 0.11 },
  { source: "rt-term-09", altitudeDeg: -9, opacity: 0.12 },
  { source: "rt-term-105", altitudeDeg: -10.5, opacity: 0.13 },
  { source: "rt-term-12", altitudeDeg: -12, opacity: 0.14 },
  { source: "rt-term-15", altitudeDeg: -15, opacity: 0.15 },
  { source: "rt-term-18", altitudeDeg: -18, opacity: 0.17 },
] as const;

/** Step (in degrees) of the terminator polygon outline: finer
 *  = smoother edge (no facets). */
const TERMINATOR_STEP = 1;

/** (v2.0.0) Aircraft icon — TOP-VIEW silhouette, as an
 *  aircraft looks from above on aviation maps. The tip
 *  is at y=2 (north, heading 0°) and the viewBox is centered at
 *  (12, 12), so MapLibre `setRotation(heading)` rotates it
 *  exactly around the centroid.
 *
 *  Path taken from the Material Icons set (`flight` / `airplanemode_active`),
 *  an industry-standard icon — not invented. */
const PLANE_SVG = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="36" height="36"><path fill="#fbbf24" stroke="#1c1c1e" stroke-width="0.7" stroke-linejoin="round" d="M21 16v-2l-8-5V3.5C13 2.67 12.33 2 11.5 2S10 2.67 10 3.5V9l-8 5v2l8-2.5V19l-2 1.5V22l3.5-1 3.5 1v-1.5L13 19v-5.5z"/></svg>`;

/** (v6 #3) RIVAL's aircraft in Live VS — same top-view silhouette but in
 *  fuchsia to tell it apart from your own aircraft (amber). It is drawn on the
 *  existing ROUTEMAP, not on a new map. */
const RIVAL_PLANE_SVG = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="36" height="36"><path fill="#e879f9" stroke="#1c1c1e" stroke-width="0.7" stroke-linejoin="round" d="M21 16v-2l-8-5V3.5C13 2.67 12.33 2 11.5 2S10 2.67 10 3.5V9l-8 5v2l8-2.5V19l-2 1.5V22l3.5-1 3.5 1v-1.5L13 19v-5.5z"/></svg>`;

/** (v6.2.28 / R5) REPLAY aircraft — cyan to tell it apart from the amber
 *  track and from the live flight. It follows the flight's recorded track. */
const REPLAY_PLANE_SVG = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="36" height="36"><path fill="#22d3ee" stroke="#1c1c1e" stroke-width="0.7" stroke-linejoin="round" d="M21 16v-2l-8-5V3.5C13 2.67 12.33 2 11.5 2S10 2.67 10 3.5V9l-8 5v2l8-2.5V19l-2 1.5V22l3.5-1 3.5 1v-1.5L13 19v-5.5z"/></svg>`;

/** Heading (0..360°) of segment A→B to orient the replay aircraft. */
function segBearing(aLat: number, aLon: number, bLat: number, bLon: number): number {
  const toRad = (d: number) => (d * Math.PI) / 180;
  const φ1 = toRad(aLat);
  const φ2 = toRad(bLat);
  const Δλ = toRad(bLon - aLon);
  const y = Math.sin(Δλ) * Math.cos(φ2);
  const x =
    Math.cos(φ1) * Math.sin(φ2) -
    Math.sin(φ1) * Math.cos(φ2) * Math.cos(Δλ);
  return (Math.atan2(y, x) * 180) / Math.PI;
}

/** Playback speeds (× real time). */
const REPLAY_SPEEDS = [30, 120, 300] as const;

/** ms → "M:SS" or "H:MM:SS" for the replay readout. */
function fmtClock(ms: number): string {
  const total = Math.max(0, Math.round(ms / 1000));
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  const pad = (n: number) => String(n).padStart(2, "0");
  return h > 0 ? `${h}:${pad(m)}:${pad(s)}` : `${m}:${pad(s)}`;
}

// (v4.33.0) Persistence of the routemap CAMERA. FlightBook is
// unmounted when switching tabs and MapLibre re-creates the map in the
// default view (globe) — the user lost the zoom/framing they
// had left. We store center/zoom/pitch/bearing in localStorage
// and restore on remount. Same synchronous pattern as the rest of the
// FlightBook state.
const MAP_CAMERA_KEY = "simfleet.fb.mapCamera";

interface MapCamera {
  lng: number;
  lat: number;
  zoom: number;
  pitch: number;
  bearing: number;
}

/**
 * (26/10) Framing of some `[lng, lat]` points that crosses the antimeridian by
 * the short side: a KSEA→RJTT route no longer makes the framing span the
 * whole world (centered on Africa). It also tries the negative longitudes
 * shifted +360° and keeps the narrower one.
 */
function boundsAcrossAntimeridian(points: [number, number][]): maplibregl.LngLatBounds | null {
  if (points.length === 0) return null;
  const box = (shift: boolean) => {
    let w = Infinity;
    let e = -Infinity;
    let s = Infinity;
    let n = -Infinity;
    for (const [lng0, lat] of points) {
      const lng = shift && lng0 < 0 ? lng0 + 360 : lng0;
      w = Math.min(w, lng);
      e = Math.max(e, lng);
      s = Math.min(s, lat);
      n = Math.max(n, lat);
    }
    return { w, e, s, n };
  };
  const plain = box(false);
  const shifted = box(true);
  const b = shifted.e - shifted.w < plain.e - plain.w ? shifted : plain;
  return new maplibregl.LngLatBounds([b.w, b.s], [b.e, b.n]);
}

/**
 * (26/10) How far to shift to the left what is focused so it does not end up
 * behind the airport card (≈332 px on the right): to the center of what
 * remains visible. On a very narrow map the card covers almost everything and
 * no shift is applied.
 */
function cardShift(map: maplibregl.Map): number {
  return map.getContainer().clientWidth > 420 ? 166 : 0;
}

function readMapCamera(): MapCamera | null {
  try {
    const raw = localStorage.getItem(MAP_CAMERA_KEY);
    if (!raw) return null;
    const c = JSON.parse(raw);
    if (
      typeof c?.lng === "number" &&
      typeof c?.lat === "number" &&
      typeof c?.zoom === "number"
    ) {
      return {
        lng: c.lng,
        lat: c.lat,
        zoom: c.zoom,
        pitch: c.pitch ?? 0,
        bearing: c.bearing ?? 0,
      };
    }
  } catch {
    // localStorage unavailable or corrupt JSON — default view.
  }
  return null;
}

function saveMapCamera(map: maplibregl.Map): void {
  try {
    const c = map.getCenter();
    localStorage.setItem(
      MAP_CAMERA_KEY,
      JSON.stringify({
        lng: c.lng,
        lat: c.lat,
        zoom: map.getZoom(),
        pitch: map.getPitch(),
        bearing: map.getBearing(),
      }),
    );
  } catch {
    // best-effort.
  }
}

/**
 * **Routes-only** map — lives inside the FlightBook.
 *
 * Unlike `MapView` (which draws the catalog's airports
 * with clusters), this map shows exclusively:
 *   · SimConnect lines (real flights from the flight_log) — emerald green
 *     with a white halo to stand out.
 *   · Compact markers at the origin and destination of each flight.
 *
 * Design:
 *   · **Dark** basemap style (CARTO Dark Matter) — fits the app's
 *     theme. The scenery map uses OSM's light one.
 *   · Auto-fitBounds on mount so ALL the routes fit in
 *     the viewport without the user having to pan/zoom.
 *   · No clusters, no complex popups — the flight list lives
 *     in the FlightBook table; the map is a visualization.
 */
/** (8.4.x) Stable empty track (to avoid re-rendering with a new `[]`). */
const NO_TRACK: { lat: number; lon: number }[] = [];

export function RoutesMapView({
  className,
  height = 360,
  selectedFlightId,
  showLive = true,
}: {
  className?: string;
  /** Canvas height. Accepts a number (px) or a CSS string (`"60vh"`,
   *  `"calc(100vh - 11rem)"`). Default 360 — fits above
   *  the FlightBook table without stealing its prominence. */
  height?: number | string;
  /** When set, the map switches to "single flight detail" mode:
   *  hides the rest, draws the real polyline (track points every 10s)
   *  of that flight and does fitBounds on it. When it is `null` or
   *  `undefined`, it goes back to "globe with all flights" mode. */
  selectedFlightId?: number | null;
  /** (8.4.x) `false` = nothing "live" (your aircraft, its track, the plan of the
   *  flight in progress, the «Flying now» panel or the other pilot's aircraft): the
   *  FlightBook is history; what is live is on the «In flight» screen. */
  showLive?: boolean;
}) {
  const u = useUnits();
  const containerRef = useRef<HTMLDivElement | null>(null);
  const mapRef = useRef<maplibregl.Map | null>(null);
  const didAutoFitRef = useRef(false);
  // (v4.33.0) Last flight framed in detailMode. Avoids re-framing
  // (and overriding the camera the user left) when remounting with the same
  // selection; it only frames when the selected flight CHANGES.
  // (v7.4.2) Key `${flight}|track` or `${flight}|gc` (which geometry was used).
  const lastFittedRef = useRef<string | null>(null);
  // (v7.4.2) Flight whose camera was restored on remount: it is not re-framed.
  const restoredForRef = useRef<number | null | undefined>(undefined);
  // (v7.4.2) Last detail framing, to repeat it if the container
  // resizes right afterwards (see ResizeObserver below).
  const lastFitRef = useRef<{ bounds: maplibregl.LngLatBounds; at: number } | null>(null);
  // (v1.1.4) DOM marker of the live aircraft. We keep it in a ref so we can
  // do setLngLat + rotation without rebuilding the element on every
  // tick — React's rerender does not touch the map, only this effect.
  const planeMarkerRef = useRef<maplibregl.Marker | null>(null);
  // (v6 #3) DOM marker of the RIVAL aircraft (Live VS). Kept in a ref for
  // the same reasons as your own: setLngLat/rotation without rebuilding.
  const rivalMarkerRef = useRef<maplibregl.Marker | null>(null);
  const rivalElementRef = useRef<HTMLDivElement | null>(null);
  // (v4.18.0) Detail panel of the LIVE flight (VATSIM-Radar style):
  // X closes it, ^ minimizes it, ⌖ centers the map on the aircraft, and a click
  // on the aircraft icon on the map reopens it.
  const [livePanelOpen, setLivePanelOpen] = useState(true);
  const [livePanelMin, setLivePanelMin] = useState(false);
  const liveReopenRef = useRef<() => void>(() => {});
  liveReopenRef.current = () => {
    setLivePanelOpen(true);
    setLivePanelMin(false);
  };
  // (v6.2.7) RIVAL's "Flying now" panel — opens when clicking their aircraft on the
  // map. Closed by default; the click shows/reopens it.
  const [rivalPanelOpen, setRivalPanelOpen] = useState(false);
  const [rivalPanelMin, setRivalPanelMin] = useState(false);
  const rivalReopenRef = useRef<() => void>(() => {});
  rivalReopenRef.current = () => {
    setRivalPanelOpen(true);
    setRivalPanelMin(false);
  };
  const planeElementRef = useRef<HTMLDivElement | null>(null);
  // (v1.1.3) Flag to know whether the sources/layers are already
  // initialized on the map. Fixes the intermittent redraw bug:
  // before, the "addSource if it does not exist" logic could
  // fire in multiple parallel effects during the initial load,
  // leaving the state inconsistent. Now init happens ONCE
  // in on("load"), and all the updates are pure `setData`.
  const [mapReady, setMapReady] = useState(false);
  // (24/10) Map airports: name + ICAO on mouse hover; card
  // with their data on click.
  // (26/10) `dim`: with an airline filter, an airport where you did not fly with it.
  const [airportHover, setAirportHover] = useState<{
    x: number;
    y: number;
    icao: string;
    name: string | null;
    dim?: boolean;
  } | null>(null);
  const [airportCard, setAirportCard] = useState<{ icao: string; name: string | null } | null>(null);
  // (26/10) What the card focuses on in the satellite view (runway, gate, helipad
  // or the airport) and the camera that «Back to routes» returns to.
  // While there is a focus the camera is not saved: when returning to the FlightBook the map
  // opens on the routes, not stuck on a gate.
  const [focus, setFocus] = useState<AirportFocus | null>(null);
  const [focusing, setFocusing] = useState(false);
  const returnCamRef = useRef<MapCamera | null>(null);
  const focusingRef = useRef(false);

  const simbriefFlights = useSimBriefStore((s) => s.flights);
  // (19/10) The RIVAL's plan (Crew VS) is not in `flights` (only mine).
  const allSimbriefFlights = useSimBriefStore((s) => s.allFlights);
  const flightLogEntries = useFlightLogStore((s) => s.entries);
  // (v1.1.4) Live state of the SimConnect watcher — used to
  // draw the aircraft on the map when there is a flight in progress.
  const flightStatusRaw = useFlightLogStore((s) => s.status);
  const flightStatus = showLive ? flightStatusRaw : null;
  // (v6 #3) Live position of the rival (Live VS). Arrives via broadcast on the
  // Supabase channel; we draw it on THIS map (not on a new one).
  const rivalPosRaw = useLiveVsStore((s) => s.rivalPos);
  const rivalPos = showLive ? rivalPosRaw : null;
  const rivalNameRaw = useLiveVsStore((s) => s.rival?.name ?? null);
  const rivalName = showLive ? rivalNameRaw : null;
  const rivalPosAt = useLiveVsStore((s) => s.rivalPosAt);
  // (v6.2.7) Rival's data for their "Flying now" panel (when clicking their aircraft).
  const rivalRaw = useLiveVsStore((s) => s.rival);
  const rival = showLive ? rivalRaw : null;
  const rivalAircraft = useLiveVsStore((s) => s.rivalAircraft);
  const rivalPhase = useLiveVsStore((s) => s.rivalPhase);
  // (v4.27.0) Sticky following of the live aircraft. When the user
  // presses "Center on aircraft" we turn it on; each new watcher
  // position re-centers the map automatically. Only a map DRAG
  // turns it off — zoom must NOT lose the focus (explicit request).
  // The ref is synchronous because the 'dragstart' handler, which
  // is registered only once on map mount, reads it.
  const followAircraftRef = useRef(false);
  const [followAircraft, setFollowAircraft] = useState(false);
  useEffect(() => {
    followAircraftRef.current = followAircraft;
  }, [followAircraft]);
  // Re-centers on the aircraft every time a new watcher position
  // arrives, while following is active. Preserves the user's current
  // zoom — it only moves the center.
  const followLat = flightStatus?.currentLat ?? null;
  const followLon = flightStatus?.currentLon ?? null;
  useEffect(() => {
    if (!followAircraft) return;
    const map = mapRef.current;
    if (!map || followLat == null || followLon == null) return;
    map.easeTo({ center: [followLon, followLat], duration: 400 });
  }, [followAircraft, followLat, followLon]);

  // (v6.2.11) STICKY following of the RIVAL's aircraft — same as your own: when
  // "focus" is pressed in their panel it turns on and re-centers on EVERY new position
  // (broadcast), not just once. The 'dragstart' handler reads the ref.
  const followRivalRef = useRef(false);
  const [followRival, setFollowRival] = useState(false);
  useEffect(() => {
    followRivalRef.current = followRival;
  }, [followRival]);
  useEffect(() => {
    if (!followRival || rivalPos == null) return;
    const map = mapRef.current;
    if (!map) return;
    map.easeTo({ center: [rivalPos.lon, rivalPos.lat], duration: 400 });
  }, [followRival, rivalPos]);

  // (v6.2.36) Rival's track: now the STORE (useLiveVsStore) accumulates it
  // on every broadcast, so it is complete even if you were not on the
  // FlightBook when the rival took off. Before, it accumulated locally here and
  // only from when you mounted the map → "it only appeared after clicking".
  const rivalTrackRaw = useLiveVsStore((s) => s.rivalTrack);
  const rivalTrackPoints = showLive ? rivalTrackRaw : NO_TRACK;
  useEffect(() => {
    const map = mapRef.current;
    if (!map || !mapReady) return;
    const src = map.getSource("rt-rival-track") as GeoJSONSource | undefined;
    if (!src) return;
    // Cut at jumps and on the 180° meridian, like the own track.
    const lines = segmentTrackCoords(
      rivalTrackPoints.map((p) => ({ lon: p.lon, lat: p.lat })),
    ).filter((s) => s.length >= 2);
    src.setData(
      lines.length > 0
        ? {
            type: "Feature",
            properties: {},
            geometry: { type: "MultiLineString", coordinates: lines },
          }
        : { type: "FeatureCollection", features: [] },
    );
  }, [mapReady, rivalTrackPoints]);
  // Local cache of the selected flight's real track — we
  // request it from the backend with `getFlightTrack` and convert it into a
  // GeoJSON LineString. When `selectedFlightId` is null/undefined,
  // this state stays empty and the map goes back to great-circles.
  const [trackPoints, setTrackPoints] = useState<FlightTrackPoint[]>([]);
  const [loadingTrack, setLoadingTrack] = useState(false);
  // (v7.4.2) Flight that `trackPoints` belongs to. On the click render,
  // `trackPoints` is still that of the PREVIOUS flight (it is emptied in an effect) —
  // the framing expected that and ended up with the wrong route.
  const [trackFor, setTrackFor] = useState<number | null>(null);

  // (v6.2.28 / R5) State of the selected flight's replay. The marker
  // and the trail are handled imperatively (rAF) to avoid re-rendering the
  // map at 60fps; `replayClock` (ms of elapsed sim time) is only
  // updated in React in a throttled way to move the slider/readout.
  const [replayOn, setReplayOn] = useState(false);
  const [replayPlaying, setReplayPlaying] = useState(false);
  const [replayClock, setReplayClock] = useState(0);
  const [replaySpeed, setReplaySpeed] = useState<number>(120);
  const replayMarkerRef = useRef<maplibregl.Marker | null>(null);
  const replayRafRef = useRef<number | null>(null);
  const replayClockRef = useRef(0);
  const replayUiRef = useRef(0);
  const showSimconnectLines = useSettingsStore(
    (s) => s.settings.showSimconnectLines,
  );

  // Map initialization — SATELLITE globe.
  // We use a minimal raster style with ESRI World Imagery tiles
  // (free, attribution required). Combined with `setProjection(
  // 'globe')` it gives a 3D globe with real textures — quite a bit
  // nicer than the empty dark vector.
  useEffect(() => {
    if (mapRef.current || !containerRef.current) return;

    const satelliteStyle: maplibregl.StyleSpecification = {
      version: 8,
      sources: {
        "esri-imagery": {
          type: "raster",
          tiles: [
            "https://server.arcgisonline.com/ArcGIS/rest/services/World_Imagery/MapServer/tile/{z}/{y}/{x}",
          ],
          tileSize: 256,
          attribution:
            "Tiles © Esri — World Imagery (Esri, Maxar, Earthstar Geographics)",
          maxzoom: 19,
        },
        // Labels on top for legibility. (v7.4.2) They used to be CARTO's
        // `dark_only_labels`, which now requires an API key and returned
        // "API KEY REQUIRED" over the WHOLE globe. Esri Boundaries & Places
        // is made precisely to go over its World Imagery (white names
        // with halo + borders) and needs no key.
        "esri-places": {
          type: "raster",
          tiles: [
            "https://server.arcgisonline.com/ArcGIS/rest/services/Reference/World_Boundaries_and_Places/MapServer/tile/{z}/{y}/{x}",
          ],
          tileSize: 256,
          attribution: "Labels © Esri",
          maxzoom: 19,
        },
      },
      layers: [
        {
          id: "esri-imagery-layer",
          type: "raster",
          source: "esri-imagery",
        },
        {
          id: "esri-places-layer",
          type: "raster",
          source: "esri-places",
          paint: { "raster-opacity": 0.8 },
        },
      ],
      // (v7.4.2) Without `glyphs` the text layers (idents of the plan's
      // fixes, `rt-plan-fixes-labels`) could not be drawn.
      glyphs: "https://demotiles.maplibre.org/font/{fontstack}/{range}.pbf",
    };

    // (v4.33.0) Restores the camera the user left (if any),
    // otherwise the default globe view.
    const savedCam = readMapCamera();
    const map = new maplibregl.Map({
      container: containerRef.current,
      style: satelliteStyle,
      center: savedCam ? [savedCam.lng, savedCam.lat] : [0, 25],
      zoom: savedCam ? savedCam.zoom : 1.2,
      pitch: savedCam ? savedCam.pitch : 0,
      bearing: savedCam ? savedCam.bearing : 0,
      attributionControl: false,
    });
    // With a restored camera we do NOT fire the initial auto-fit — the
    // user's view rules. We also mark the current flight as
    // "already framed" so detailMode does not re-frame it on remount.
    if (savedCam) {
      didAutoFitRef.current = true;
      restoredForRef.current = selectedFlightId ?? null;
    }
    // Persists the camera on every user movement (pan/zoom/
    // rotate). moveend covers drag, scroll-zoom and programmatic easeTo.
    map.on("moveend", () => {
      if (!focusingRef.current) saveMapCamera(map);
    });
    // (v3.5.0) NavigationControl removed — the user reported that
    // the zoom squares interfered visually with the FlightBook's
    // detail card. Zoom via scroll-wheel + pan via drag
    // still work natively without the control.
    map.addControl(new maplibregl.AttributionControl({ compact: true }), "bottom-right");

    // Apply the globe projection on every style.load. MapLibre 5 supports it
    // natively but `setProjection` must be called **after**
    // the style has loaded — passing it in the constructor is not
    // in MapOptions yet.
    const ensureGlobe = () => {
      try {
        map.setProjection({ type: "globe" });
        tracingLog("globe projection applied OK");
      } catch (e) {
        console.warn("globe projection failed:", e);
      }
    };

    // (v1.1.3) Initializes ALL the sources + layers ONCE when the
    // style loads. After this, the effects only do setData —
    // no race conditions from the "addSource if it does not exist" pattern.
    const empty: GeoJSON.FeatureCollection = {
      type: "FeatureCollection",
      features: [],
    };
    const initSources = () => {
      // FlightLog — emerald green with halo (real flights).
      // (v3.6.3 fix J4) Back to a fixed opacity — the airline filter
      // now EXCLUDES non-matching features instead of dimming them.
      map.addSource("rt-flightlog", { type: "geojson", data: empty });
      map.addLayer({
        id: "rt-flightlog-line-glow",
        type: "line",
        source: "rt-flightlog",
        layout: { "line-cap": "round", "line-join": "round" },
        paint: { "line-color": "#34d399", "line-width": 5, "line-opacity": 0.35 },
      });
      map.addLayer({
        id: "rt-flightlog-line",
        type: "line",
        source: "rt-flightlog",
        layout: { "line-cap": "round", "line-join": "round" },
        paint: { "line-color": "#34d399", "line-width": 2.4 },
      });
      // Endpoints — circles at origin/destination.
      map.addSource("rt-endpoints", { type: "geojson", data: empty });
      // (26/10) With an airline filter, the airports where you did not fly with
      // it (`dim`) are gray, smaller and below the others.
      map.addLayer({
        id: "rt-endpoints-circle",
        type: "circle",
        source: "rt-endpoints",
        layout: { "circle-sort-key": ["case", ["==", ["get", "dim"], true], 0, 1] },
        paint: {
          "circle-radius": ["case", ["==", ["get", "dim"], true], 3, 4],
          "circle-color": [
            "case",
            ["==", ["get", "dim"], true],
            "#7a7a80",
            ["==", ["get", "kind"], "real"],
            "#34d399",
            "#7dd3fc",
          ],
          "circle-stroke-width": 1.5,
          "circle-stroke-color": "#1c1c1e",
          "circle-opacity": ["case", ["==", ["get", "dim"], true], 0.55, 0.95],
          "circle-stroke-opacity": ["case", ["==", ["get", "dim"], true], 0.55, 1],
        },
      });
      // (24/10) Clickable airports: a ring on hover and an invisible
      // area larger than the dot to hit it easily.
      map.addLayer({
        id: "rt-endpoints-hover",
        type: "circle",
        source: "rt-endpoints",
        filter: ["==", ["get", "icao"], ""],
        paint: {
          "circle-radius": 8,
          "circle-color": "rgba(0,0,0,0)",
          "circle-stroke-width": 2,
          "circle-stroke-color": "#34d399",
        },
      });
      map.addLayer({
        id: "rt-endpoints-hit",
        type: "circle",
        source: "rt-endpoints",
        paint: { "circle-radius": 11, "circle-color": "#000000", "circle-opacity": 0 },
      });
      // If there are several under the mouse, one that can be opened wins.
      const airportOf = (e: maplibregl.MapLayerMouseEvent) => {
        const fs = e.features ?? [];
        const p = (fs.find((f) => f.properties?.dim !== true) ?? fs[0])?.properties;
        const icao = typeof p?.icao === "string" ? p.icao : "";
        const name = typeof p?.name === "string" && p.name ? p.name : null;
        return icao ? { icao, name, dim: p?.dim === true } : null;
      };
      // Flights with no stored airport name: looked up in the database.
      const airportNames = new Map<string, string | null>();
      map.on("mousemove", "rt-endpoints-hit", (e) => {
        const a = airportOf(e);
        if (!a) return;
        // (26/10) A dimmed one does not open: it only says why.
        map.getCanvas().style.cursor = a.dim ? "not-allowed" : "pointer";
        map.setFilter("rt-endpoints-hover", ["==", ["get", "icao"], a.dim ? "" : a.icao]);
        const name = a.name ?? airportNames.get(a.icao) ?? null;
        setAirportHover({ x: e.point.x, y: e.point.y, icao: a.icao, name, dim: a.dim });
        if (!name && !airportNames.has(a.icao)) {
          airportNames.set(a.icao, null);
          void api
            .lookupAirports([a.icao])
            .then((rows) => {
              const found = rows[0]?.name ?? null;
              airportNames.set(a.icao, found);
              if (found) setAirportHover((h) => (h && h.icao === a.icao ? { ...h, name: found } : h));
            })
            .catch(() => {});
        }
      });
      map.on("mouseleave", "rt-endpoints-hit", () => {
        map.getCanvas().style.cursor = "";
        map.setFilter("rt-endpoints-hover", ["==", ["get", "icao"], ""]);
        setAirportHover(null);
      });
      map.on("click", "rt-endpoints-hit", (e) => {
        const a = airportOf(e);
        if (a && !a.dim) setAirportCard({ icao: a.icao, name: a.name });
      });
      // Real track — amber (detail mode). On top of everything so
      // it is clearly visible over the satellite globe.
      map.addSource("rt-track", { type: "geojson", data: empty });
      map.addLayer({
        id: "rt-track-line-glow",
        type: "line",
        source: "rt-track",
        layout: { "line-cap": "round", "line-join": "round" },
        paint: { "line-color": "#fbbf24", "line-width": 6, "line-opacity": 0.35 },
      });
      map.addLayer({
        id: "rt-track-line",
        type: "line",
        source: "rt-track",
        layout: { "line-cap": "round", "line-join": "round" },
        paint: { "line-color": "#fbbf24", "line-width": 2.8 },
      });
      // (v6.2.28 / R5) REPLAY trail — bright cyan that grows over the
      // amber track as playback advances. Empty when it is not
      // playing.
      map.addSource("rt-replay", { type: "geojson", data: empty });
      map.addLayer({
        id: "rt-replay-glow",
        type: "line",
        source: "rt-replay",
        layout: { "line-cap": "round", "line-join": "round" },
        paint: { "line-color": "#22d3ee", "line-width": 7, "line-opacity": 0.4 },
      });
      map.addLayer({
        id: "rt-replay-line",
        type: "line",
        source: "rt-replay",
        layout: { "line-cap": "round", "line-join": "round" },
        paint: { "line-color": "#67e8f9", "line-width": 3 },
      });
      // (v3.5.0 F2) Great-circle of the SELECTED flight when there is NO
      // real track (typical of VAS-ACARS / MSFS logbook imports that
      // carry no position sampling). We draw the great-circle line
      // origin→destination in dashed amber so the user can "see" the
      // approximate route of the flight even though there is no real track. It is rendered
      // above the flightlog great-circles (green) so it
      // stands out visually when selected.
      map.addSource("rt-selected-gc", { type: "geojson", data: empty });
      map.addLayer({
        id: "rt-selected-gc-glow",
        type: "line",
        source: "rt-selected-gc",
        layout: { "line-cap": "round", "line-join": "round" },
        paint: {
          "line-color": "#fbbf24",
          "line-width": 7,
          "line-opacity": 0.25,
        },
      });
      map.addLayer({
        id: "rt-selected-gc-line",
        type: "line",
        source: "rt-selected-gc",
        layout: { "line-cap": "round", "line-join": "round" },
        paint: {
          "line-color": "#fbbf24",
          "line-width": 2.4,
          "line-dasharray": [3, 1.5],
          "line-opacity": 0.95,
        },
      });
      // (v1.1.4) Live track — dashed orange/red for the flight
      // IN PROGRESS. A different color from the flightlog (green) and from the real track
      // of a closed flight (amber). The user asked for it:
      // "let's implement that when there is a flight in progress a different
      // line is shown and with the aircraft marking where it is".
      map.addSource("rt-live", { type: "geojson", data: empty });
      map.addLayer({
        id: "rt-live-line-glow",
        type: "line",
        source: "rt-live",
        layout: { "line-cap": "round", "line-join": "round" },
        paint: {
          "line-color": "#f97316",
          "line-width": 6,
          "line-opacity": 0.35,
        },
      });
      map.addLayer({
        id: "rt-live-line",
        type: "line",
        source: "rt-live",
        layout: { "line-cap": "round", "line-join": "round" },
        paint: {
          "line-color": "#fb923c",
          "line-width": 2.6,
          "line-dasharray": [2, 1.5],
        },
      });
      // (v6.2.11) RIVAL's LIVE track (Live VS) — fuchsia, same idea as your
      // own but fed by the positions that arrive via broadcast.
      map.addSource("rt-rival-track", { type: "geojson", data: empty });
      map.addLayer({
        id: "rt-rival-line-glow",
        type: "line",
        source: "rt-rival-track",
        layout: { "line-cap": "round", "line-join": "round" },
        paint: {
          "line-color": "#e879f9",
          "line-width": 6,
          "line-opacity": 0.3,
        },
      });
      map.addLayer({
        id: "rt-rival-line",
        type: "line",
        source: "rt-rival-track",
        layout: { "line-cap": "round", "line-join": "round" },
        paint: {
          "line-color": "#f0abfc",
          "line-width": 2.4,
          "line-dasharray": [2, 1.5],
        },
      });
      // (v4.13.0) The projected great-circle line (rt-projection,
      // cyan) was removed: it was redundant with the navlog's real route and was confusing
      // (two lines at once). Now only the planned route is drawn.

      // (v4.10.0) PLANNED ROUTE from SimBrief (navlog): violet line
      // through the waypoints + points + labels. The labels use
      // automatic collision (text-allow-overlap:false) and minzoom to
      // declutter: at low zoom only the names that fit are visible.
      map.addSource("rt-plan", { type: "geojson", data: empty });
      map.addLayer({
        id: "rt-plan-line",
        type: "line",
        source: "rt-plan",
        layout: { "line-cap": "round", "line-join": "round" },
        paint: {
          "line-color": "#a78bfa",
          "line-width": 1.6,
          "line-opacity": 0.7,
        },
      });
      map.addSource("rt-plan-fixes", { type: "geojson", data: empty });
      map.addLayer({
        id: "rt-plan-fixes-dots",
        type: "circle",
        source: "rt-plan-fixes",
        minzoom: 4,
        paint: {
          "circle-radius": 2.4,
          "circle-color": "#c4b5fd",
          "circle-stroke-width": 1,
          "circle-stroke-color": "#4c1d95",
          "circle-opacity": 0.9,
        },
      });
      map.addLayer({
        id: "rt-plan-fixes-labels",
        type: "symbol",
        source: "rt-plan-fixes",
        minzoom: 5,
        layout: {
          "text-field": ["get", "ident"],
          "text-size": 10,
          "text-offset": [0, -0.9],
          "text-allow-overlap": false,
          "text-optional": true,
          "text-padding": 2,
          "symbol-sort-key": ["get", "sort"],
        },
        paint: {
          "text-color": "#ddd6fe",
          "text-halo-color": "#1e1b4b",
          "text-halo-width": 1.2,
        },
      });

      // (v4.0.0 — P6 → v4.18.1) Day/night terminator with a REAL
      // 4-band gradient (sun at 0° / -6° / -12° / -18°, the standard
      // astronomical twilights). The previous version painted the geometric
      // terminator polygon (0°) with opacity 0.62 — a hard edge
      // exactly on the sunrise line, which made areas where the sun had just
      // risen look like "night" and visually shifted the division by several degrees
      // (user feedback: in DR at 6 am it looked like it was already 8-9).
      // Correct geometry: the -18° polygon (full night) is the SMALLEST and is contained in
      // the 0° one — stacking the 4 with opacities increasing inwards
      // gives the smooth Windy-style transition: dawn/dusk
      // barely shaded, deep night dark.
      //
      // **City lights removed** (user feedback): the point dataset
      // with amber dots looked artificial. It stays for v4.x
      // if the user insists.
      const now0 = new Date();
      for (const band of TERMINATOR_BANDS) {
        map.addSource(band.source, {
          type: "geojson",
          data: buildTerminatorPolygon(now0, TERMINATOR_STEP, band.altitudeDeg),
        });
        map.addLayer({
          id: `${band.source}-fill`,
          type: "fill",
          source: band.source,
          paint: {
            "fill-color": "#0e0e10",
            "fill-opacity": band.opacity,
            // No outline: the night polygon closes along the 180° meridian and
            // its antialiased edge showed as a thin line on the globe.
            "fill-antialias": false,
          },
        });
      }

      // (26/10) Focus of the airport card, on top of everything: the highlighted
      // runway (line between thresholds, with its numbers) or a named mark
      // on the gate, parking or helipad.
      map.addSource("rt-focus", { type: "geojson", data: empty });
      map.addLayer({
        id: "rt-focus-line-glow",
        type: "line",
        source: "rt-focus",
        filter: ["==", ["geometry-type"], "LineString"],
        layout: { "line-cap": "round" },
        paint: { "line-color": "#fde047", "line-width": 16, "line-opacity": 0.3 },
      });
      map.addLayer({
        id: "rt-focus-line",
        type: "line",
        source: "rt-focus",
        filter: ["==", ["geometry-type"], "LineString"],
        layout: { "line-cap": "round" },
        paint: { "line-color": "#fde047", "line-width": 3 },
      });
      map.addLayer({
        id: "rt-focus-pin",
        type: "circle",
        source: "rt-focus",
        filter: ["==", ["geometry-type"], "Point"],
        paint: {
          "circle-radius": ["case", ["get", "end"], 4, 7],
          "circle-color": ["get", "color"],
          "circle-stroke-width": 2.5,
          "circle-stroke-color": "#ffffff",
        },
      });
      map.addLayer({
        id: "rt-focus-label",
        type: "symbol",
        source: "rt-focus",
        filter: ["==", ["geometry-type"], "Point"],
        layout: {
          "text-field": ["get", "label"],
          "text-font": ["Open Sans Semibold"],
          "text-size": 13,
          "text-offset": [0, 1.2],
          "text-anchor": "top",
          "text-allow-overlap": true,
          "text-ignore-placement": true,
        },
        paint: { "text-color": "#ffffff", "text-halo-color": "#1c1c1e", "text-halo-width": 1.6 },
      });

      setMapReady(true);
    };

    if (map.isStyleLoaded()) {
      ensureGlobe();
      initSources();
    }
    map.on("style.load", ensureGlobe);
    // Only init sources the FIRST time. Style reloads (rare, e.g.
    // theme toggle) should not reinitialize everything — besides, the
    // sources survive the style swap in maplibre.
    map.once("load", initSources);
    // (v4.27.0) Only a user drag turns off the sticky following
    // of the aircraft. Zoom does NOT touch the flag — the user wants to be able to
    // zoom in without losing the centering. `originalEvent` distinguishes the
    // user's drag from a programmatic `easeTo()` (the latter
    // carries no OriginalEvent).
    map.on("dragstart", (e) => {
      if (e.originalEvent && followAircraftRef.current) {
        setFollowAircraft(false);
      }
      // (v6.2.11) A user drag also drops the rival following.
      if (e.originalEvent && followRivalRef.current) {
        setFollowRival(false);
      }
    });

    mapRef.current = map;
    return () => {
      map.off("style.load", ensureGlobe);
      map.remove();
      mapRef.current = null;
      setMapReady(false);
    };
  }, []);

  // (v4.0.0 — P6) Refreshes the 4 terminator bands every 60s so
  // they move with the Earth's rotation (0.25°/min). All of them are
  // recomputed from the same `Date` to stay in sync.
  useEffect(() => {
    if (!mapReady) return;
    const map = mapRef.current;
    if (!map) return;
    const refresh = () => {
      try {
        const now = new Date();
        for (const band of TERMINATOR_BANDS) {
          const src = map.getSource(band.source) as GeoJSONSource | undefined;
          if (src)
            src.setData(buildTerminatorPolygon(now, TERMINATOR_STEP, band.altitudeDeg));
        }
      } catch (e) {
        console.warn("[RoutesMapView] terminator refresh failed:", e);
      }
    };
    refresh();
    // (v4.21.0) 30s (before 60s) — the Earth rotates 0.25°/min; with 30s the
    // terminator is always within <0.13° of its real UTC position.
    const id = window.setInterval(refresh, 30_000);
    // (v7.4.2) With the window hidden (tray/minimized) the WebView freezes
    // or throttles timers: on return, the terminator was still at the time
    // it was hidden until the next tick. We resync instantly.
    const onVisible = () => {
      if (document.visibilityState === "visible") refresh();
    };
    document.addEventListener("visibilitychange", onVisible);
    window.addEventListener("focus", refresh);
    return () => {
      window.clearInterval(id);
      document.removeEventListener("visibilitychange", onVisible);
      window.removeEventListener("focus", refresh);
    };
  }, [mapReady]);

  // (26/10) Focus of the airport card. On the first focus the
  // camera (the routes' one) is saved and the aircraft following is dropped.
  const focusOnMap = useCallback((f: AirportFocus | null) => {
    const map = mapRef.current;
    if (f && map && !focusingRef.current) {
      const c = map.getCenter();
      returnCamRef.current = {
        lng: c.lng,
        lat: c.lat,
        zoom: map.getZoom(),
        pitch: map.getPitch(),
        bearing: map.getBearing(),
      };
      focusingRef.current = true;
      setFocusing(true);
      setFollowAircraft(false);
      setFollowRival(false);
    }
    setFocus(f);
  }, []);

  const backToRoutes = useCallback(() => {
    const map = mapRef.current;
    const cam = returnCamRef.current;
    returnCamRef.current = null;
    setFocus(null);
    setFocusing(false);
    if (!map || !cam) {
      focusingRef.current = false;
      return;
    }
    map.once("moveend", () => {
      focusingRef.current = false;
    });
    map.flyTo({
      center: [cam.lng, cam.lat],
      zoom: cam.zoom,
      pitch: cam.pitch,
      bearing: cam.bearing,
      duration: 1500,
    });
  }, []);

  // Draws the focus and brings the camera to it. The card covers ~340 px on the
  // right: the framing is shifted so the focus ends up in the visible area.
  useEffect(() => {
    const map = mapRef.current;
    if (!map || !mapReady) return;
    const ll = (p: [number, number]): [number, number] => [p[1], p[0]];
    const point = (at: [number, number], label: string, color: string, end = false): GeoJSON.Feature => ({
      type: "Feature",
      properties: { label, color, end },
      geometry: { type: "Point", coordinates: ll(at) },
    });
    const features: GeoJSON.Feature[] = [];
    if (focus?.kind === "runway") {
      features.push(
        {
          type: "Feature",
          properties: {},
          geometry: { type: "LineString", coordinates: [ll(focus.from), ll(focus.to)] },
        },
        point(focus.from, focus.ends[0], "#fde047", true),
        point(focus.to, focus.ends[1], "#fde047", true),
      );
    } else if (focus) {
      features.push(point(focus.at, focus.label, focus.kind === "spot" ? focus.color : "#34d399"));
    }
    (map.getSource("rt-focus") as GeoJSONSource | undefined)?.setData({
      type: "FeatureCollection",
      features,
    });
    if (!focus) return;
    const shift = cardShift(map);
    if (focus.kind === "runway") {
      const bounds = new maplibregl.LngLatBounds(ll(focus.from), ll(focus.from)).extend(ll(focus.to));
      const w = map.getContainer().clientWidth;
      map.fitBounds(bounds, {
        padding: { top: 90, bottom: 60, left: 40, right: Math.min(40 + shift * 2, Math.max(40, w - 160)) },
        maxZoom: 16,
        duration: 1800,
      });
    } else {
      map.flyTo({
        center: ll(focus.at),
        zoom: focus.kind === "airport" ? 13.5 : 17.5,
        pitch: 0,
        bearing: 0,
        offset: [-shift, 0],
        duration: 1800,
      });
    }
  }, [focus, mapReady]);

  // Up close the night shadow over the satellite makes no sense.
  useEffect(() => {
    const map = mapRef.current;
    if (!map || !mapReady) return;
    for (const band of TERMINATOR_BANDS) {
      const id = `${band.source}-fill`;
      if (map.getLayer(id)) map.setLayoutProperty(id, "visibility", focusing ? "none" : "visible");
    }
  }, [focusing, mapReady]);

  // Another selected flight: its framing rules and the focus is dropped without flying.
  useEffect(() => {
    returnCamRef.current = null;
    focusingRef.current = false;
    setFocus(null);
    setFocusing(false);
  }, [selectedFlightId]);

  // Another card: the previous airport's mark is removed (the return to the
  // routes is still available).
  const cardIcao = airportCard?.icao ?? null;
  useEffect(() => {
    setFocus((f) => (f && f.icao !== cardIcao ? null : f));
  }, [cardIcao]);

  // When the selected flight changes, we fetch its real track.
  // (v1.1.2) We clear trackPoints IMMEDIATELY to avoid showing
  // the previous flight's track during the fetch — a bug the user
  // reported: click on FMMI→FIMP, but the map kept showing
  // HKJK→FMMI until a second click.
  useEffect(() => {
    let cancelled = false;
    setTrackPoints([]);
    setTrackFor(null);
    if (selectedFlightId == null) {
      setLoadingTrack(false);
      return;
    }
    setLoadingTrack(true);
    api
      .getFlightTrack(selectedFlightId)
      .then((pts) => {
        if (!cancelled) setTrackPoints(pts);
      })
      .catch((e) => {
        console.warn("getFlightTrack failed:", e);
        if (!cancelled) setTrackPoints([]);
      })
      .finally(() => {
        if (!cancelled) {
          setLoadingTrack(false);
          setTrackFor(selectedFlightId);
        }
      });
    return () => {
      cancelled = true;
    };
  }, [selectedFlightId]);

  // (v1.1.4) Track of the FLIGHT IN PROGRESS (endedAt = null). Loaded
  // from the backend every time the active flight id changes. While
  // a flight is open, polling every 10s in sync with the
  // backend's sample (which writes a point every 10s).
  const inFlightEntry = useMemo(
    () => (showLive ? flightLogEntries.find((e) => e.endedAt === null) : undefined),
    [flightLogEntries, showLive],
  );
  const inFlightId = inFlightEntry?.id ?? null;
  const [liveTrackPoints, setLiveTrackPoints] = useState<FlightTrackPoint[]>([]);

  useEffect(() => {
    if (inFlightId == null) {
      setLiveTrackPoints([]);
      return;
    }
    let cancelled = false;
    const tick = () => {
      api
        .getFlightTrack(inFlightId)
        .then((pts) => {
          if (!cancelled) setLiveTrackPoints(pts);
        })
        .catch((e) => console.warn("getFlightTrack (live) failed:", e));
    };
    tick();
    // (v4.19.1) 5s (before 10s): with ground sampling every 2s the
    // taxi looks almost live and the live↔polled chord stays short.
    const t = setInterval(tick, 5_000);
    return () => {
      cancelled = true;
      clearInterval(t);
    };
  }, [inFlightId]);

  // GeoJSON of the live track — we add SimConnect's current
  // position (fresher than the 10s polling) as the last point.
  const liveTrackGeojson = useMemo<
    GeoJSON.FeatureCollection<GeoJSON.MultiLineString>
  >(() => {
    if (inFlightId == null) {
      return { type: "FeatureCollection", features: [] };
    }
    // (v4.13.0 → v4.19.1) Draw NOTHING during pushback NOR in the
    // earlier phases (preflight/engine_running): with GSX the tow
    // starts before the phase machine says "pushback" and the
    // line appeared anyway (bug reported for the second time).
    const ph = flightStatus?.phaseLabel;
    if (ph === "pushback" || ph === "preflight" || ph === "engine_running") {
      return { type: "FeatureCollection", features: [] };
    }
    // (v4.19.1) The live track STARTS AT THE TAXI: we discard the initial
    // low-speed stretch (spawn cluster at the gate, tow and
    // pushback, gs < 8 kt). That stretch drew straight lines/diagonals from the
    // gate as soon as taxi began. The COMPLETE track (incl. the
    // pushback curve) is still visible when opening the finished flight.
    let firstTaxi = 0;
    while (
      firstTaxi < liveTrackPoints.length &&
      (liveTrackPoints[firstTaxi].gsKt ?? 0) < 8
    ) {
      firstTaxi++;
    }
    // (v3.4.0) We carry the timestamp to the sanitizer to detect real
    // time gaps (paused sim, reconnection) in addition to geometric jumps.
    // This fixes the "ugly straight line" the user
    // reported when the flight log had a segment after
    // a pause of several minutes.
    const rawPoints = liveTrackPoints.slice(firstTaxi).map((p) => ({
      lon: p.lon,
      lat: p.lat,
      ts: p.ts,
    }));
    // Append the live position if the watcher reports coords — BUT only if
    // it is reasonably close to the last polled point (≤ ~0.06° ≈
    // 3.5 NM, covers the 10 s polling gap even in cruise).
    // (v4.19.1) Before it was ALWAYS appended: with a stale polled track the straight
    // chord "rotated" from the gate following the aircraft.
    if (
      flightStatus?.simconnectConnected &&
      flightStatus.currentLat != null &&
      flightStatus.currentLon != null
    ) {
      const last = rawPoints[rawPoints.length - 1];
      const closeEnough =
        last != null &&
        Math.abs(last.lon - flightStatus.currentLon) < 0.06 &&
        Math.abs(last.lat - flightStatus.currentLat) < 0.06;
      if (closeEnough) {
        rawPoints.push({
          lon: flightStatus.currentLon,
          lat: flightStatus.currentLat,
          ts: new Date().toISOString(),
        });
      }
    }
    // (v3.23.0) We segment at jumps/gaps → MultiLineString (each
    // stretch smoothed separately). Avoids the long straight line when there is a
    // pause/reconnection or a teleported point.
    const lines = segmentTrackCoords(rawPoints)
      .filter((seg) => seg.length >= 2)
      .map((seg) => smoothCatmullRom(seg, 8));
    if (lines.length === 0) {
      return { type: "FeatureCollection", features: [] };
    }
    return {
      type: "FeatureCollection",
      features: [
        {
          type: "Feature",
          properties: { flightId: inFlightId, live: true },
          geometry: { type: "MultiLineString", coordinates: lines },
        },
      ],
    };
  }, [inFlightId, liveTrackPoints, flightStatus]);

  // (v4.13.0) PLANNED ROUTE (SimBrief navlog). ONLY drawn during
  // an ACTIVE flight (FLYING NOW: no flight selected + SimConnect
  // alive). Completed/selected flights show only the
  // real track (amber) — before, TWO lines appeared. In addition the route is
  // "consumed": we only draw the stretch AHEAD of the aircraft and
  // connect from its current position.
  const planData = useMemo<{
    line: GeoJSON.FeatureCollection<GeoJSON.MultiLineString>;
    fixes: GeoJSON.FeatureCollection<GeoJSON.Point>;
  }>(() => {
    const emptyLine = {
      type: "FeatureCollection",
      features: [],
    } as GeoJSON.FeatureCollection<GeoJSON.MultiLineString>;
    const emptyFix = {
      type: "FeatureCollection",
      features: [],
    } as GeoJSON.FeatureCollection<GeoJSON.Point>;

    if (selectedFlightId != null) return { line: emptyLine, fixes: emptyFix };
    if (!flightStatus?.simconnectConnected) {
      return { line: emptyLine, fixes: emptyFix };
    }
    const origin = flightStatus.originIcao;
    if (!origin) return { line: emptyLine, fixes: emptyFix };
    const ofp = simbriefFlights.find((f) => f.originIcao === origin);
    const allFixes: RouteFix[] = ofp?.routeFixes ?? [];
    if (allFixes.length < 2) return { line: emptyLine, fixes: emptyFix };

    // Equirectangular distance² — enough to sort/pick the closest
    // fix (we do not need exact km).
    const dist2 = (aLat: number, aLon: number, bLat: number, bLon: number) => {
      const dLat = aLat - bLat;
      const dLon =
        (aLon - bLon) * Math.cos(((aLat + bLat) / 2) * (Math.PI / 180));
      return dLat * dLat + dLon * dLon;
    };

    const curLat = flightStatus.currentLat;
    const curLon = flightStatus.currentLon;
    // (v4.18.1) ON THE GROUND the route is NOT anchored to the aircraft: during pushback/taxi
    // the head drew a gate→fix diagonal that crossed the airport
    // (reported artifact). On the ground the route starts at the navlog's first
    // fix (the runway); only in the air do we connect from the aircraft.
    const airborne = flightStatus.onGround === false;
    let remaining: RouteFix[] = allFixes;
    let head: [number, number] | null = null;
    if (curLat != null && curLon != null) {
      let bestIdx = 0;
      let best = Infinity;
      for (let i = 0; i < allFixes.length; i++) {
        const d = dist2(curLat, curLon, allFixes[i].lat, allFixes[i].lon);
        if (d < best) {
          best = d;
          bestIdx = i;
        }
      }
      if (airborne) {
        // If the aircraft has already passed the closest fix (it is closer to the
        // next one than the length of the leg), we advance one so as not to
        // draw backwards.
        let startIdx = bestIdx;
        if (bestIdx < allFixes.length - 1) {
          const a = allFixes[bestIdx];
          const b = allFixes[bestIdx + 1];
          if (dist2(curLat, curLon, b.lat, b.lon) < dist2(a.lat, a.lon, b.lat, b.lon)) {
            startIdx = bestIdx + 1;
          }
        }
        remaining = allFixes.slice(startIdx);
        head = [curLon, curLat];
      } else {
        // On the ground: from the closest fix forward, with no
        // aircraft→fix segment. At the departure gate that is the complete
        // route from the runway; after landing, the final stretch.
        remaining = allFixes.slice(bestIdx);
      }
    }
    if (remaining.length < 1) return { line: emptyLine, fixes: emptyFix };

    const pts: Array<[number, number]> = [];
    if (head) pts.push(head);
    for (const fx of remaining) pts.push([fx.lon, fx.lat]);
    const coords: number[][][] = [];
    for (let i = 0; i < pts.length - 1; i++) {
      const segs = greatCircleLine(pts[i][0], pts[i][1], pts[i + 1][0], pts[i + 1][1]);
      for (const s of segs) coords.push(s);
    }
    if (coords.length === 0) return { line: emptyLine, fixes: emptyFix };
    const line: GeoJSON.FeatureCollection<GeoJSON.MultiLineString> = {
      type: "FeatureCollection",
      features: [
        {
          type: "Feature",
          properties: {},
          geometry: { type: "MultiLineString", coordinates: coords },
        },
      ],
    };
    const fixFeatures: GeoJSON.Feature<GeoJSON.Point>[] = remaining.map(
      (fx, i) => ({
        type: "Feature",
        properties: { ident: fx.ident, sidStar: fx.isSidStar, sort: i },
        geometry: { type: "Point", coordinates: [fx.lon, fx.lat] },
      }),
    );
    return {
      line,
      fixes: { type: "FeatureCollection", features: fixFeatures },
    };
  }, [
    selectedFlightId,
    flightStatus?.simconnectConnected,
    flightStatus?.originIcao,
    flightStatus?.currentLat,
    flightStatus?.currentLon,
    flightStatus?.onGround,
    simbriefFlights,
  ]);

  // Geometry of the selected flight's real track.
  const trackGeojson = useMemo<
    GeoJSON.FeatureCollection<GeoJSON.MultiLineString>
  >(() => {
    if (selectedFlightId == null || trackPoints.length < 2) {
      return { type: "FeatureCollection", features: [] };
    }
    // (v3.23.0) We segment at geometric jumps (>3°) and time
    // gaps → MultiLineString. It used to be a single LineString and corrupt/duplicated
    // tracks (several sessions concatenated or a teleported
    // point) drew a long straight line across the map /
    // ocean. Now each stretch is drawn separately (they overlap =
    // clean route) and isolated outliers end up in 1-point
    // segments that are not rendered. Each stretch is smoothed with Catmull-Rom.
    const lines = segmentTrackCoords(
      trackPoints.map((p) => ({ lon: p.lon, lat: p.lat, ts: p.ts })),
    )
      .filter((seg) => seg.length >= 2)
      .map((seg) => smoothCatmullRom(seg, 8));
    if (lines.length === 0) {
      return { type: "FeatureCollection", features: [] };
    }
    return {
      type: "FeatureCollection",
      features: [
        {
          type: "Feature",
          properties: { flightId: selectedFlightId, segments: lines.length },
          geometry: { type: "MultiLineString", coordinates: lines },
        },
      ],
    };
  }, [selectedFlightId, trackPoints]);

  // (v3.5.0 F2) Great-circle of the selected flight when there is NO
  // real track (MSFS logbook imports without position sampling, or
  // old flights pre-v0.1.23 without flight_log_track).
  //
  // (v3.5.0 F2 v4) Additional guard: NOT rendered while the track is
  // loading — it avoided the straight-line "flash" during the
  // fetch that the user reported as a bug ("straight line that passes
  // over the real route").
  const selectedGreatCircleGeojson = useMemo<
    GeoJSON.FeatureCollection<GeoJSON.MultiLineString>
  >(() => {
    if (selectedFlightId == null || trackPoints.length >= 2 || loadingTrack) {
      // There is a real track (≥2 pts) or it is still loading → do not draw the
      // approximation; the real track will replace it within milliseconds.
      return { type: "FeatureCollection", features: [] };
    }
    const sel = flightLogEntries.find((e) => e.id === selectedFlightId);
    if (
      !sel ||
      sel.destinationLat == null ||
      sel.destinationLon == null ||
      sel.originLat == null ||
      sel.originLon == null
    ) {
      return { type: "FeatureCollection", features: [] };
    }
    // Skip if the coords are artifacts (0,0) at origin OR destination.
    // A real flight at the equator has lat≈0 but a different lon, or
    // vice versa; a literal (0,0) is just the "no coords" placeholder.
    const isZero = (la: number, lo: number) =>
      Math.abs(la) < 0.01 && Math.abs(lo) < 0.01;
    if (
      isZero(sel.originLat, sel.originLon) ||
      isZero(sel.destinationLat, sel.destinationLon)
    ) {
      return { type: "FeatureCollection", features: [] };
    }
    const segments = greatCircleLine(
      sel.originLon,
      sel.originLat,
      sel.destinationLon,
      sel.destinationLat,
    );
    if (segments.length === 0) {
      return { type: "FeatureCollection", features: [] };
    }
    return {
      type: "FeatureCollection",
      features: [
        {
          type: "Feature",
          properties: { id: sel.id, fallback: true },
          geometry: { type: "MultiLineString", coordinates: segments },
        },
      ],
    };
  }, [selectedFlightId, trackPoints, flightLogEntries, loadingTrack]);

  // Detail mode: there is a selection — whether with a real track, with a fallback
  // great-circle, or loading the track. In any case we hide the
  // great-circles of the other flights so the focus is the selected
  // flight.
  //
  // (v3.5.0 F2 v4) We include `loadingTrack` so detail-mode
  // activates IMMEDIATELY on selection — without waiting for the fetch.
  // Before it waited to have trackPoints or a great-circle, which left
  // the flightLog great-circles visible during the load → with
  // 78 flights that was a mess of piled-up lines.
  const detailMode =
    selectedFlightId != null &&
    (trackPoints.length >= 2 ||
      selectedGreatCircleGeojson.features.length > 0 ||
      loadingTrack);

  // SimConnect: emerald green with halo.
  // (v3.6.3 fix J4) EXCLUSIVE focus: when there is an active airline, the
  // flights that do NOT match are simply EXCLUDED from the GeoJSON (before they
  // were dimmed with opacity — the user did not like it). The map shows
  // only the filtered routes, without the visual noise of the others.
  const selectedAirline = useFlightLogStore((s) => s.selectedAirline);
  const flightLogGeojson = useMemo<
    GeoJSON.FeatureCollection<GeoJSON.MultiLineString>
  >(
    () => ({
      type: "FeatureCollection",
      features: !showSimconnectLines || detailMode
        ? []
        : flightLogEntries
            .filter(
              (e) =>
                e.endedAt !== null &&
                e.destinationLat !== null &&
                e.destinationLon !== null,
            )
            .filter((e) => {
              if (!selectedAirline) return true;
              return (
                canonicalAirlineKey(e.airlineIcao, e.aircraftAirline) ===
                canonicalAirlineKey(selectedAirline.icao, selectedAirline.name)
              );
            })
            .map((e) => {
              return {
                type: "Feature" as const,
                properties: {
                  id: e.id,
                  label: `${e.originIcao ?? "?"} → ${e.destinationIcao ?? "?"}`,
                  distanceNm: e.distanceNm,
                },
                geometry: {
                  type: "MultiLineString" as const,
                  coordinates: greatCircleLine(
                    e.originLon,
                    e.originLat,
                    e.destinationLon as number,
                    e.destinationLat as number,
                  ),
                },
              };
            }),
    }),
    [flightLogEntries, showSimconnectLines, detailMode, selectedAirline],
  );

  // (26/10) With an airline filter: its flights (the airport card
  // counts only those) and the airports where you flew with it (the rest is
  // dimmed and opens no card). Same canonical key as the flight list.
  const airlineScope = useMemo(() => {
    if (!selectedAirline) return null;
    const key = canonicalAirlineKey(selectedAirline.icao, selectedAirline.name);
    const flights = flightLogEntries.filter(
      (e) =>
        (e.endedAt !== null || e.landingFpm != null) &&
        canonicalAirlineKey(e.airlineIcao, e.aircraftAirline) === key,
    );
    const icaos = new Set<string>();
    for (const e of flights) {
      if (e.originIcao) icaos.add(e.originIcao.toUpperCase());
      if (e.destinationIcao) icaos.add(e.destinationIcao.toUpperCase());
    }
    const airline: AirportCardAirline = {
      key,
      icao: selectedAirline.icao,
      // The clean name ("Delta Air Lines", not "DAL (N374DA)").
      name: icaoToName(selectedAirline.icao) ?? selectedAirline.name,
      flightIds: flights.map((e) => e.id),
      registrations: [
        ...new Set(flights.map((e) => e.aircraftRegistration).filter((r): r is string => !!r)),
      ],
    };
    return { airline, icaos };
  }, [selectedAirline, flightLogEntries]);

  // Markers at the origin + destination of each flight. Small green
  // dot (real flights) or cyan (plans). In detail mode we only
  // show the endpoints of the selected flight.
  const endpointsGeojson = useMemo<
    GeoJSON.FeatureCollection<GeoJSON.Point>
  >(() => {
    const features: GeoJSON.Feature<GeoJSON.Point>[] = [];
    if (detailMode && selectedFlightId != null) {
      const selected = flightLogEntries.find((e) => e.id === selectedFlightId);
      if (selected) {
        features.push({
          type: "Feature",
          properties: { kind: "real", role: "origin", icao: selected.originIcao, name: selected.originName },
          geometry: {
            type: "Point",
            coordinates: [selected.originLon, selected.originLat],
          },
        });
        if (
          selected.destinationLat !== null &&
          selected.destinationLon !== null
        ) {
          features.push({
            type: "Feature",
            properties: {
              kind: "real",
              role: "dest",
              icao: selected.destinationIcao,
              name: selected.destinationName,
            },
            geometry: {
              type: "Point",
              coordinates: [selected.destinationLon, selected.destinationLat],
            },
          });
        }
      }
      return { type: "FeatureCollection", features };
    }
    if (showSimconnectLines) {
      const dim = (icao: string | null) =>
        !!airlineScope && !(icao && airlineScope.icaos.has(icao.toUpperCase()));
      for (const e of flightLogEntries) {
        if (e.endedAt === null) continue;
        if (e.destinationLat === null || e.destinationLon === null) continue;
        features.push({
          type: "Feature",
          properties: {
            kind: "real",
            role: "origin",
            icao: e.originIcao,
            name: e.originName,
            dim: dim(e.originIcao),
          },
          geometry: { type: "Point", coordinates: [e.originLon, e.originLat] },
        });
        features.push({
          type: "Feature",
          properties: {
            kind: "real",
            role: "dest",
            icao: e.destinationIcao,
            name: e.destinationName,
            dim: dim(e.destinationIcao),
          },
          geometry: {
            type: "Point",
            coordinates: [e.destinationLon, e.destinationLat],
          },
        });
      }
    }
    return { type: "FeatureCollection", features };
  }, [
    flightLogEntries,
    showSimconnectLines,
    detailMode,
    selectedFlightId,
    airlineScope,
  ]);

  // (26/10) When changing the airline filter with a card open: it
  // stays (and is recalculated) if you flew there with the new one; otherwise it closes. An
  // active focus is dropped: the map is re-framed on the filtered routes (or,
  // with no filter, goes back to the camera from before the focus).
  const cardIcaoRef = useRef<string | null>(null);
  cardIcaoRef.current = airportCard?.icao ?? null;
  const airlineKey = selectedAirline ? `${selectedAirline.icao ?? ""}|${selectedAirline.name}` : "";
  const prevAirlineKeyRef = useRef(airlineKey);
  useEffect(() => {
    if (prevAirlineKeyRef.current === airlineKey) return;
    prevAirlineKeyRef.current = airlineKey;
    if (focusingRef.current) {
      if (airlineKey) {
        returnCamRef.current = null;
        focusingRef.current = false;
        setFocus(null);
        setFocusing(false);
      } else {
        backToRoutes();
      }
    }
    const icao = cardIcaoRef.current;
    if (icao && airlineScope && !airlineScope.icaos.has(icao.toUpperCase())) {
      setAirportCard(null);
    }
  }, [airlineKey, airlineScope, backToRoutes]);

  // (26/10) Hangar cards → "View on map": opens the airport's
  // card and FOCUSES it (satellite up close, with its mark and "Back to
  // routes"), like the card's crosshair. Before it only centered the region and, with
  // a flight selected, the airport was not even drawn.
  const airportCardRequest = useAppStore((s) => s.airportCardRequest);
  useEffect(() => {
    const map = mapRef.current;
    if (!airportCardRequest || !map || !mapReady) return;
    useAppStore.getState().clearAirportCardRequest();
    const icao = airportCardRequest.icao.toUpperCase();
    const e = flightLogEntries.find(
      (x) => x.originIcao?.toUpperCase() === icao || x.destinationIcao?.toUpperCase() === icao,
    );
    const isOrigin = e?.originIcao?.toUpperCase() === icao;
    const lon = e ? (isOrigin ? e.originLon : e.destinationLon) : null;
    const lat = e ? (isOrigin ? e.originLat : e.destinationLat) : null;
    setAirportCard({
      icao,
      name: airportCardRequest.name ?? (e ? (isOrigin ? e.originName : e.destinationName) : null) ?? null,
    });
    if (lon != null && lat != null) {
      focusOnMap({ kind: "airport", icao, id: `apt:${icao}`, label: icao, at: [lat, lon] });
    }
  }, [airportCardRequest, mapReady, flightLogEntries, focusOnMap]);

  // (26/10) Preloads the map airports' photos (two at a time,
  // a moment after the map is ready): the card opens with the
  // photo already decoded.
  useEffect(() => {
    if (!mapReady) return;
    const id = window.setTimeout(() => {
      prefetchAirportPhotos(
        endpointsGeojson.features
          .map((f) => ({
            icao: typeof f.properties?.icao === "string" ? f.properties.icao : "",
            name: typeof f.properties?.name === "string" && f.properties.name ? f.properties.name : null,
          }))
          .filter((a) => a.icao),
      );
    }, 1500);
    return () => window.clearTimeout(id);
  }, [mapReady, endpointsGeojson]);

  // (v1.1.3) Data update — pure `setData` on the sources that
  // were already initialized in the `on("load")` callback. Zero
  // "exists/addSource" checks because we guarantee they exist
  // when `mapReady=true`. We force `triggerRepaint()` at the end
  // so the change is applied immediately without waiting for the
  // next animation frame (important when there are rapid clicks
  // between selected flights).
  useEffect(() => {
    const map = mapRef.current;
    if (!map || !mapReady) return;
    const flightSrc = map.getSource("rt-flightlog") as GeoJSONSource | undefined;
    flightSrc?.setData(flightLogGeojson);
    const epSrc = map.getSource("rt-endpoints") as GeoJSONSource | undefined;
    epSrc?.setData(endpointsGeojson);
    const trackSrc = map.getSource("rt-track") as GeoJSONSource | undefined;
    trackSrc?.setData(trackGeojson);
    const selGcSrc = map.getSource("rt-selected-gc") as GeoJSONSource | undefined;
    selGcSrc?.setData(selectedGreatCircleGeojson);
    const liveSrc = map.getSource("rt-live") as GeoJSONSource | undefined;
    liveSrc?.setData(liveTrackGeojson);
    const planSrc = map.getSource("rt-plan") as GeoJSONSource | undefined;
    planSrc?.setData(planData.line);
    const planFixSrc = map.getSource("rt-plan-fixes") as
      | GeoJSONSource
      | undefined;
    planFixSrc?.setData(planData.fixes);
    map.triggerRepaint();
  }, [
    mapReady,
    flightLogGeojson,
    endpointsGeojson,
    trackGeojson,
    selectedGreatCircleGeojson,
    liveTrackGeojson,
    planData,
  ]);

  // (v1.1.4) Live aircraft marker. Only visible when SimConnect
  // is connected and reports real coords. Rotated by heading.
  useEffect(() => {
    const map = mapRef.current;
    if (!map || !mapReady) return;
    const live =
      flightStatus?.simconnectConnected &&
      flightStatus.currentLat != null &&
      flightStatus.currentLon != null;
    if (!live) {
      if (planeMarkerRef.current) {
        planeMarkerRef.current.remove();
        planeMarkerRef.current = null;
        planeElementRef.current = null;
      }
      return;
    }
    const lat = flightStatus.currentLat as number;
    const lon = flightStatus.currentLon as number;
    const heading = flightStatus.currentHeadingDeg ?? 0;

    if (!planeMarkerRef.current) {
      const el = document.createElement("div");
      el.style.width = "32px";
      el.style.height = "32px";
      el.style.display = "flex";
      el.style.alignItems = "center";
      el.style.justifyContent = "center";
      el.style.filter = "drop-shadow(0 0 6px rgba(251, 191, 36, 0.55))";
      el.style.transition = "transform 250ms linear";
      // (v4.18.0) Click on the aircraft → reopens the live detail panel.
      el.style.cursor = "pointer";
      el.addEventListener("click", (ev) => {
        ev.stopPropagation();
        liveReopenRef.current();
      });
      el.innerHTML = PLANE_SVG;
      planeElementRef.current = el;
      planeMarkerRef.current = new maplibregl.Marker({
        element: el,
        rotationAlignment: "map",
        pitchAlignment: "map",
      })
        .setLngLat([lon, lat])
        .addTo(map);
    } else {
      planeMarkerRef.current.setLngLat([lon, lat]);
    }
    if (planeMarkerRef.current) {
      planeMarkerRef.current.setRotation(heading);
    }
  }, [
    mapReady,
    flightStatus?.simconnectConnected,
    flightStatus?.currentLat,
    flightStatus?.currentLon,
    flightStatus?.currentHeadingDeg,
  ]);

  // ───────────────────────── (v6.2.28 / R5) Replay ─────────────────────
  // Track timestamps in ms + total duration (sim time).
  const replayTsMs = useMemo(
    () =>
      trackPoints
        .map((p) => Date.parse(p.ts))
        .filter((n) => Number.isFinite(n)),
    [trackPoints],
  );
  const replayTotalMs =
    replayTsMs.length >= 2 ? replayTsMs[replayTsMs.length - 1] - replayTsMs[0] : 0;

  // Current index (for the alt/GS readout) derived from the clock.
  const replayIdx = useMemo(() => {
    if (replayTsMs.length < 2) return 0;
    const target = replayTsMs[0] + replayClock;
    let i = 0;
    while (i < replayTsMs.length - 2 && replayTsMs[i + 1] <= target) i++;
    return i;
  }, [replayClock, replayTsMs]);

  // Places the marker + trail at an instant `clockMs` (imperative).
  const positionReplayAt = useCallback(
    (clockMs: number) => {
      const map = mapRef.current;
      if (!map || trackPoints.length < 2 || replayTsMs.length < 2) return;
      const t0 = replayTsMs[0];
      const target = t0 + Math.max(0, Math.min(clockMs, replayTotalMs));
      let idx = 0;
      while (idx < replayTsMs.length - 2 && replayTsMs[idx + 1] <= target) idx++;
      const a = trackPoints[idx];
      const b = trackPoints[idx + 1] ?? a;
      const span = replayTsMs[idx + 1] - replayTsMs[idx];
      const frac =
        span > 0 ? Math.max(0, Math.min(1, (target - replayTsMs[idx]) / span)) : 0;
      const lon = lerpLon(a.lon, b.lon, frac);
      const lat = a.lat + (b.lat - a.lat) * frac;
      const heading = segBearing(a.lat, a.lon, b.lat, b.lon);
      // Cut like the track (also on the 180° meridian).
      const trail = segmentTrackCoords([
        ...trackPoints.slice(0, idx + 1).map((p) => ({ lon: p.lon, lat: p.lat, ts: p.ts })),
        { lon, lat },
      ]).filter((s) => s.length >= 2);
      const src = map.getSource("rt-replay") as GeoJSONSource | undefined;
      src?.setData({
        type: "Feature",
        properties: {},
        geometry: { type: "MultiLineString", coordinates: trail },
      });
      if (!replayMarkerRef.current) {
        const el = document.createElement("div");
        el.style.cssText =
          "width:34px;height:34px;display:flex;align-items:center;justify-content:center;filter:drop-shadow(0 0 6px rgba(34,211,238,0.75));";
        el.innerHTML = REPLAY_PLANE_SVG;
        replayMarkerRef.current = new maplibregl.Marker({
          element: el,
          rotationAlignment: "map",
          pitchAlignment: "map",
        })
          .setLngLat([lon, lat])
          .addTo(map);
      } else {
        replayMarkerRef.current.setLngLat([lon, lat]);
      }
      replayMarkerRef.current.setRotation(heading);
    },
    [trackPoints, replayTsMs, replayTotalMs],
  );

  const clearReplayVisuals = useCallback(() => {
    replayMarkerRef.current?.remove();
    replayMarkerRef.current = null;
    const src = mapRef.current?.getSource("rt-replay") as
      | GeoJSONSource
      | undefined;
    src?.setData({ type: "FeatureCollection", features: [] });
  }, []);

  // When the selected flight changes, we reset the replay.
  useEffect(() => {
    setReplayOn(false);
    setReplayPlaying(false);
    setReplayClock(0);
    replayClockRef.current = 0;
  }, [selectedFlightId]);

  // Turn the replay on/off: draws or clears the marker + trail.
  useEffect(() => {
    if (!mapReady) return;
    if (replayOn && trackPoints.length >= 2) {
      positionReplayAt(replayClockRef.current);
    } else {
      clearReplayVisuals();
    }
  }, [replayOn, mapReady, trackPoints, positionReplayAt, clearReplayVisuals]);

  // Playback loop (rAF). Advances the clock by dt_real × speed.
  useEffect(() => {
    if (!replayOn || !replayPlaying) return;
    let last = performance.now();
    const step = (now: number) => {
      const dt = now - last;
      last = now;
      let clock = replayClockRef.current + dt * replaySpeed;
      let ended = false;
      if (clock >= replayTotalMs) {
        clock = replayTotalMs;
        ended = true;
      }
      replayClockRef.current = clock;
      positionReplayAt(clock);
      // Throttled React state (~8fps) for the slider/readout.
      if (ended || now - replayUiRef.current > 120) {
        replayUiRef.current = now;
        setReplayClock(clock);
      }
      if (ended) {
        setReplayPlaying(false);
        return;
      }
      replayRafRef.current = requestAnimationFrame(step);
    };
    replayRafRef.current = requestAnimationFrame(step);
    return () => {
      if (replayRafRef.current) cancelAnimationFrame(replayRafRef.current);
    };
  }, [replayOn, replayPlaying, replaySpeed, replayTotalMs, positionReplayAt]);

  const toggleReplay = () => {
    if (replayOn) {
      setReplayOn(false);
      setReplayPlaying(false);
    } else {
      replayClockRef.current = 0;
      setReplayClock(0);
      setReplayOn(true);
      setReplayPlaying(true);
    }
  };
  const toggleReplayPlay = () => {
    // If it finished, restart from the beginning.
    if (replayClockRef.current >= replayTotalMs) {
      replayClockRef.current = 0;
      setReplayClock(0);
    }
    setReplayPlaying((v) => !v);
  };
  const scrubReplay = (ms: number) => {
    setReplayPlaying(false);
    replayClockRef.current = ms;
    setReplayClock(ms);
    positionReplayAt(ms);
  };

  // (v6 #3) RIVAL aircraft marker in Live VS. Same mechanics as your
  // own but fed by `rivalPos` (Supabase broadcast). Hidden
  // if the position is "stale" (>15s without an update) — the rival closed the sim
  // or lost connection. Drawn on the existing routemap.
  useEffect(() => {
    const map = mapRef.current;
    if (!map || !mapReady) return;
    const fresh = rivalPos != null && Date.now() - rivalPosAt < 15000;
    if (!fresh) {
      if (rivalMarkerRef.current) {
        rivalMarkerRef.current.remove();
        rivalMarkerRef.current = null;
        rivalElementRef.current = null;
      }
      return;
    }
    const { lat, lon, heading } = rivalPos;
    if (!rivalMarkerRef.current) {
      const el = document.createElement("div");
      el.style.width = "32px";
      el.style.height = "32px";
      el.style.display = "flex";
      el.style.alignItems = "center";
      el.style.justifyContent = "center";
      el.style.filter = "drop-shadow(0 0 6px rgba(232, 121, 249, 0.6))";
      el.style.transition = "transform 250ms linear";
      // (v6.2.7) Click on the rival's aircraft → opens their "Flying now" panel.
      el.style.cursor = "pointer";
      el.addEventListener("click", (ev) => {
        ev.stopPropagation();
        rivalReopenRef.current();
      });
      el.innerHTML = RIVAL_PLANE_SVG;
      if (rivalName) el.title = rivalName;
      rivalElementRef.current = el;
      rivalMarkerRef.current = new maplibregl.Marker({
        element: el,
        rotationAlignment: "map",
        pitchAlignment: "map",
      })
        .setLngLat([lon, lat])
        .addTo(map);
    } else {
      rivalMarkerRef.current.setLngLat([lon, lat]);
      if (rivalName && rivalElementRef.current) {
        rivalElementRef.current.title = rivalName;
      }
    }
    rivalMarkerRef.current.setRotation(heading);
  }, [mapReady, rivalPos, rivalPosAt, rivalName]);

  // Auto-fit bounds. Double logic:
  //   1. Globe mode (no selection): fit on the first load of
  //      routes, afterwards we leave the user free to pan/zoom.
  //   2. Detail mode: fit to the track EVERY time the
  //      selection changes — the user expects to see the chosen flight,
  //      not the previous view.
  //
  // (v1.1.3) Depends on `mapReady` so as not to attempt fitBounds before
  // the style is ready. fitBounds uses `easeTo` with an 800ms
  // animation; rapid switching between flights cancels the previous animation
  // naturally in MapLibre.
  useEffect(() => {
    const map = mapRef.current;
    if (!map || !mapReady) return;
    const bounds = new maplibregl.LngLatBounds();
    if (detailMode) {
      const id = selectedFlightId ?? null;
      // (v4.33.0) Only frames when the flight CHANGES; if it is the same one we
      // already framed (or the one restored on remount), it respects the camera
      // the user left.
      if (restoredForRef.current !== undefined) {
        if (restoredForRef.current === id) return;
        restoredForRef.current = undefined;
      }
      // (v7.4.2) Bug "sometimes it does not focus the route": it framed in the SAME
      // render as the click, with the PREVIOUS flight's track (or the approximate
      // straight line) and marked it as framed → when the real track arrived it was
      // no longer re-framed. Now we wait for THIS flight's track
      // to finish loading.
      if (loadingTrack || trackFor !== id) return;
      const fitKey = `${id}|${trackPoints.length >= 2 ? "track" : "gc"}`;
      if (lastFittedRef.current === fitKey) return;
      // Fit to the real track if there is one, otherwise to the fallback great-circle.
      // (v3.23.0) trackGeojson is now a MultiLineString → we iterate
      // line→point (one more level of nesting).
      for (const feat of trackGeojson.features) {
        for (const line of feat.geometry.coordinates) {
          for (const [lng, lat] of line) {
            bounds.extend([lng, lat]);
          }
        }
      }
      if (bounds.isEmpty()) {
        for (const feat of selectedGreatCircleGeojson.features) {
          for (const segment of feat.geometry.coordinates) {
            for (const [lng, lat] of segment) {
              bounds.extend([lng, lat]);
            }
          }
        }
      }
      if (!bounds.isEmpty()) {
        lastFittedRef.current = fitKey;
        lastFitRef.current = { bounds, at: Date.now() };
        map.resize();
        map.fitBounds(bounds, {
          padding: 80,
          maxZoom: 8,
          duration: 800,
        });
      }
      return;
    }
    // No selection: the next chosen flight (even if it is the same) is
    // framed again.
    lastFittedRef.current = null;
    lastFitRef.current = null;
    // Globe: respects the original "once".
    if (didAutoFitRef.current) return;
    const allFeatures = [...flightLogGeojson.features];
    if (allFeatures.length === 0) return;
    for (const feat of allFeatures) {
      for (const segment of feat.geometry.coordinates) {
        for (const [lng, lat] of segment) {
          bounds.extend([lng, lat]);
        }
      }
    }
    if (!bounds.isEmpty()) {
      map.fitBounds(bounds, {
        padding: 60,
        maxZoom: 6,
        duration: 800,
      });
      didAutoFitRef.current = true;
    }
  }, [
    mapReady,
    flightLogGeojson,
    trackGeojson,
    selectedGreatCircleGeojson,
    detailMode,
    selectedFlightId,
    loadingTrack,
    trackFor,
    trackPoints.length,
  ]);

  // (v7.4.2) When selecting a flight, the action bar and the damage badge
  // appear above the map → the container SHRINKS right after the
  // fitBounds and the route ended up cut off or off-center. If the size changes
  // shortly after a detail framing, we repeat it with the real size.
  useEffect(() => {
    const el = containerRef.current;
    const map = mapRef.current;
    if (!el || !map || !mapReady || typeof ResizeObserver === "undefined") return;
    let raf = 0;
    const ro = new ResizeObserver(() => {
      cancelAnimationFrame(raf);
      raf = requestAnimationFrame(() => {
        map.resize();
        const last = lastFitRef.current;
        if (last && Date.now() - last.at < 2500) {
          map.fitBounds(last.bounds, { padding: 80, maxZoom: 8, duration: 300 });
        }
      });
    });
    ro.observe(el);
    return () => {
      cancelAnimationFrame(raf);
      ro.disconnect();
    };
  }, [mapReady]);

  // (v3.6.6 fix M2) Map re-fit when the airline filter changes.
  // Without this, the filter was applied but the camera did not move, which gave the
  // impression that "nothing happens" — the change was only seen after switching
  // screens and coming back. Now it does a smooth zoom to the filtered routes.
  useEffect(() => {
    const map = mapRef.current;
    if (!map || !mapReady || detailMode) return;
    // Only re-fit if there is an ACTIVE filter. If selectedAirline = null,
    // we leave the current view.
    if (!selectedAirline) return;
    // (26/10) With a runway or a gate focused, the camera belongs to the card.
    if (focusingRef.current) return;
    const bounds = boundsAcrossAntimeridian(
      flightLogGeojson.features.flatMap((f) => f.geometry.coordinates.flat() as [number, number][]),
    );
    if (bounds) {
      map.fitBounds(bounds, {
        padding: 80,
        maxZoom: 7,
        duration: 600,
      });
    }
  }, [mapReady, selectedAirline, flightLogGeojson, detailMode]);

  const totalReal = flightLogGeojson.features.length;
  const empty = !detailMode && totalReal === 0;

  return (
    <div
      className={`relative overflow-hidden rounded-xl border border-sf-border bg-sf-bg ${
        className ?? ""
      }`}
      style={{ height }}
    >
      <div ref={containerRef} className="absolute inset-0" />
      {/* (24/10) Airport under the mouse: name + ICAO. */}
      {airportHover && (
        <div
          className="pointer-events-none absolute z-10 whitespace-nowrap rounded-lg border border-sf-border bg-sf-surface/95 px-2.5 py-1 text-xs text-sf-text shadow-lg"
          style={{ left: airportHover.x + 14, top: airportHover.y - (airportHover.dim ? 50 : 34) }}
        >
          {airportHover.name && <>{airportHover.name} · </>}
          <span className={`font-mono ${airportHover.dim ? "text-sf-muted" : "text-emerald-300"}`}>
            {airportHover.icao}
          </span>
          {/* (26/10) Outside the airline filter: it opens no card. */}
          {airportHover.dim && selectedAirline && (
            <div className="text-[11px] text-sf-muted">
              {t("fb.map.not_flown_with", { name: airlineScope?.airline.name ?? selectedAirline.name })}
            </div>
          )}
        </div>
      )}
      {/* (24/10) Airport card, inside the map. */}
      {airportCard && (
        <AirportCard
          key={airportCard.icao}
          icao={airportCard.icao}
          name={airportCard.name}
          airline={airlineScope?.airline ?? null}
          focusedId={focus?.id ?? null}
          onFocus={focusOnMap}
          onClose={() => {
            if (focusing) backToRoutes();
            setAirportCard(null);
          }}
        />
      )}
      {/* (26/10) Return to the routes view after focusing a runway or a gate. */}
      {focusing && (
        <button
          onClick={backToRoutes}
          className="absolute left-1/2 top-3 z-20 inline-flex -translate-x-1/2 items-center gap-1.5 rounded-full border border-brand-500/40 bg-sf-surface/95 px-3.5 py-1.5 text-xs font-medium text-sf-text shadow-lg backdrop-blur hover:border-brand-400 hover:bg-sf-raised"
        >
          <Undo2 className="h-3.5 w-3.5 text-brand-300" />
          {t("fb.map.back_to_routes")}
          {focus && <span className="font-mono text-sf-muted">· {focus.label}</span>}
        </button>
      )}
      {/* Floating legend. In globe mode it shows the counts; in
          detail mode, only the amber badge of the real track.
          (v3.5.0) Moved to top-RIGHT — the detail card lives at
          the top-left, so the chips used to end up covered. */}
      <div className="pointer-events-none absolute right-3 top-3 flex flex-wrap justify-end gap-2 text-[10px] font-medium uppercase tracking-wide text-sf-text/90">
        {detailMode ? (
          <span className="rounded-md bg-sf-bg/85 px-2 py-1 ring-1 ring-amber-500/30">
            <span className="mr-1 inline-block h-1.5 w-3 rounded-full bg-amber-400 align-middle" />
            {t("fb.map.real_track")}{" "}
            <span className="text-amber-300">({trackPoints.length} pts)</span>
          </span>
        ) : (
          <>
            <span className="rounded-md bg-sf-bg/85 px-2 py-1 ring-1 ring-emerald-500/30">
              <span className="mr-1 inline-block h-1.5 w-3 rounded-full bg-emerald-400 align-middle" />
              {t("fb.map.real_count")} <span className="text-emerald-300">({totalReal})</span>
            </span>
          </>
        )}
      </div>
      {loadingTrack && detailMode && (
        <div className="pointer-events-none absolute inset-x-0 bottom-3 flex justify-center text-[10px] text-amber-300">
          {t("fb.map.loading_track")}
        </div>
      )}
      {detailMode && !loadingTrack && trackPoints.length < 2 && (
        <div className="pointer-events-none absolute inset-0 flex items-center justify-center text-center text-xs text-sf-muted">
          {t("fb.map.no_track")}
        </div>
      )}

      {/* (v6.2.28 / R5) REPLAY controls for the selected flight. */}
      {detailMode && !loadingTrack && trackPoints.length >= 2 && (
        <div className="absolute inset-x-0 bottom-3 flex justify-center px-3">
          {!replayOn ? (
            <button
              onClick={toggleReplay}
              className="pointer-events-auto inline-flex items-center gap-2 rounded-full border border-cyan-500/40 bg-sf-bg/85 px-4 py-2 text-xs font-semibold text-cyan-200 backdrop-blur hover:bg-cyan-500/15"
            >
              <PlayCircle className="h-4 w-4" />
              {t("replay.start")}
            </button>
          ) : (
            <div className="pointer-events-auto flex w-[min(560px,100%)] flex-col gap-2 rounded-xl border border-sf-border bg-sf-bg/90 px-3 py-2.5 backdrop-blur">
              <div className="flex items-center gap-3">
                <button
                  onClick={toggleReplayPlay}
                  className="flex h-8 w-8 shrink-0 items-center justify-center rounded-full bg-cyan-500 text-slate-950 hover:bg-cyan-400"
                >
                  {replayPlaying ? (
                    <Pause className="h-4 w-4" />
                  ) : (
                    <Play className="h-4 w-4" />
                  )}
                </button>
                <input
                  type="range"
                  min={0}
                  max={Math.max(1, replayTotalMs)}
                  value={Math.min(replayClock, replayTotalMs)}
                  onChange={(e) => scrubReplay(Number(e.target.value))}
                  className="h-1.5 flex-1 cursor-pointer appearance-none rounded-full bg-sf-border accent-cyan-400"
                />
                <span className="shrink-0 font-mono text-[11px] tabular-nums text-sf-text/90">
                  {fmtClock(replayClock)} / {fmtClock(replayTotalMs)}
                </span>
                <button
                  onClick={toggleReplay}
                  title={t("replay.exit")}
                  className="shrink-0 rounded-md p-1 text-sf-muted hover:bg-sf-raised hover:text-sf-text"
                >
                  <X className="h-4 w-4" />
                </button>
              </div>
              <div className="flex items-center justify-between gap-2">
                <div className="flex items-center gap-1.5 text-[10px] text-sf-muted">
                  {trackPoints[replayIdx]?.altFt != null && (
                    <span className="rounded bg-sf-raised px-1.5 py-0.5">
                      {u.fmt.altitude(trackPoints[replayIdx].altFt as number)}
                    </span>
                  )}
                  {trackPoints[replayIdx]?.gsKt != null && (
                    <span className="rounded bg-sf-raised px-1.5 py-0.5">
                      {u.fmt.speed(trackPoints[replayIdx].gsKt as number)}
                    </span>
                  )}
                </div>
                <div className="flex items-center gap-1">
                  <span className="mr-0.5 text-[10px] text-sf-muted">
                    {t("replay.speed")}
                  </span>
                  {REPLAY_SPEEDS.map((sp) => (
                    <button
                      key={sp}
                      onClick={() => setReplaySpeed(sp)}
                      className={`rounded px-1.5 py-0.5 text-[10px] font-semibold ${
                        replaySpeed === sp
                          ? "bg-cyan-500/30 text-cyan-100"
                          : "bg-sf-raised text-sf-muted hover:text-sf-text"
                      }`}
                    >
                      {sp}×
                    </button>
                  ))}
                </div>
              </div>
            </div>
          )}
        </div>
      )}

      {empty && (
        <div className="pointer-events-none absolute inset-0 flex items-center justify-center text-center text-xs text-sf-muted">
          {t("fb.map.empty_title")}
          <br />
          {t("fb.map.empty_hint")}
        </div>
      )}
      {/* (v4.18.0) Detail panel of the LIVE flight (VATSIM-Radar style).
          Visible only with an active flight (SimConnect + no flight selected).
          X closes · ^ minimizes · ⌖ centers on the aircraft · click on the aircraft
          on the map reopens it. */}
      {selectedFlightId == null &&
        flightStatus?.simconnectConnected &&
        flightStatus.originIcao &&
        livePanelOpen && (
          <LiveFlightPanel
            status={flightStatus}
            ofp={simbriefFlights.find(
              (f) => f.originIcao === flightStatus.originIcao,
            )}
            onNotMine={(ofpId) => void useSimBriefStore.getState().excludeOfp(ofpId)}
            minimized={livePanelMin}
            onToggleMin={() => setLivePanelMin((v) => !v)}
            onClose={() => setLivePanelOpen(false)}
            onCenter={() => {
              const map = mapRef.current;
              if (
                map &&
                flightStatus.currentLat != null &&
                flightStatus.currentLon != null
              ) {
                map.easeTo({
                  center: [flightStatus.currentLon, flightStatus.currentLat],
                  zoom: Math.max(map.getZoom(), 8),
                  duration: 600,
                });
                // (v4.27.0) Activates sticky following: the next
                // positions re-center on their own; zoom does NOT turn it off.
                setFollowAircraft(true);
                // (v6.2.11) Only one aircraft is followed at a time.
                setFollowRival(false);
              }
            }}
          />
        )}

      {/* (v6.2.7) RIVAL's "Flying now" panel (Live VS) — opens when clicking their
          aircraft on the map. Same data as your own but from the broadcast of
          Héctor/Daniel. Bottom-left + fuchsia accent to tell it apart. */}
      {rival && rivalPos && rivalPanelOpen && (
        <LiveFlightPanel
          pilotName={rival.name}
          accent="fuchsia"
          positionClass="bottom-3 left-3"
          status={{
            currentLat: rivalPos.lat,
            currentLon: rivalPos.lon,
            currentAltFt: rivalPos.alt,
            currentGroundSpeedKt: rivalPos.gs,
            currentHeadingDeg: rivalPos.heading,
            phaseLabel: rivalPhase,
            originIcao: rival.ofp.origin,
            destinationIcao: rival.ofp.dest,
            originName: null,
            destinationName: null,
            aircraftIcao:
              rivalAircraft?.aircraftType ?? rival.ofp.aircraft ?? null,
          }}
          ofp={allSimbriefFlights.find((f) => f.originIcao === rival.ofp.origin)}
          minimized={rivalPanelMin}
          onToggleMin={() => setRivalPanelMin((v) => !v)}
          onClose={() => setRivalPanelOpen(false)}
          onCenter={() => {
            const map = mapRef.current;
            if (map) {
              map.easeTo({
                center: [rivalPos.lon, rivalPos.lat],
                zoom: Math.max(map.getZoom(), 8),
                duration: 600,
              });
              // (v6.2.11) Same as your own: sticky following of the rival
              // — the next positions re-center on their own. We turn off your
              // own so they do not fight over the map center.
              setFollowRival(true);
              setFollowAircraft(false);
            }
          }}
        />
      )}
    </div>
  );
}

/** (v4.18.0) Great-circle distance in NM (haversine). */
function gcNm(lat1: number, lon1: number, lat2: number, lon2: number): number {
  const R_NM = 3440.065;
  const toRad = (d: number) => (d * Math.PI) / 180;
  const dLat = toRad(lat2 - lat1);
  const dLon = toRad(lon2 - lon1);
  const a =
    Math.sin(dLat / 2) ** 2 +
    Math.cos(toRad(lat1)) * Math.cos(toRad(lat2)) * Math.sin(dLon / 2) ** 2;
  return 2 * R_NM * Math.asin(Math.min(1, Math.sqrt(a)));
}

/** (v4.18.0) Floating detail panel of the live flight — VATSIM-Radar
 *  style: origin→destination progress with NM flown/remaining and
 *  ETA in the PC's LOCAL TIME (app rule: never UTC), plus cards for
 *  GS / altitude / heading and the airport names. */
/** (v6.2.7) Fields the panel needs — structural so it can be fed
 *  with your OWN flight (FlightStatus) or the RIVAL's (synthesized from the
 *  Live VS broadcast). */
interface LivePanelStatus {
  currentLat?: number | null;
  currentLon?: number | null;
  currentAltFt?: number | null;
  currentGroundSpeedKt?: number | null;
  currentHeadingDeg?: number | null;
  phaseLabel?: string | null;
  originIcao?: string | null;
  destinationIcao?: string | null;
  originName?: string | null;
  destinationName?: string | null;
  aircraftIcao?: string | null;
}

function LiveFlightPanel({
  status,
  ofp,
  onNotMine,
  minimized,
  onToggleMin,
  onClose,
  onCenter,
  pilotName,
  positionClass = "bottom-3 right-3",
  accent = "sky",
}: {
  status: LivePanelStatus;
  ofp: import("../lib/types").SimBriefFlight | undefined;
  /** (19/10) "This plan is not mine" — only on your own panel. */
  onNotMine?: (ofpId: string) => void;
  minimized: boolean;
  onToggleMin: () => void;
  onClose: () => void;
  onCenter: () => void;
  /** (v6.2.7) Pilot name (for the rival's panel: "Héctor"). */
  pilotName?: string | null;
  /** (v6.2.7) Panel position — your own goes bottom-right, the rival
   *  bottom-left so they do not overlap. */
  positionClass?: string;
  accent?: "sky" | "fuchsia";
}) {
  const u = useUnits();
  const lat = status.currentLat;
  const lon = status.currentLon;
  // Great-circle progress against the OFP coords (if any). The %
  // uses flown/(flown+remaining) — robust even if the aircraft deviates.
  let doneNm: number | null = null;
  let remainNm: number | null = null;
  if (ofp && lat != null && lon != null) {
    doneNm = gcNm(ofp.originLat, ofp.originLon, lat, lon);
    remainNm = gcNm(lat, lon, ofp.destinationLat, ofp.destinationLon);
  }
  const pct =
    doneNm != null && remainNm != null && doneNm + remainNm > 0
      ? Math.min(100, (doneNm / (doneNm + remainNm)) * 100)
      : null;
  // ETA in the PC's LOCAL TIME: remaining / GS.
  const gs = status.currentGroundSpeedKt;
  let etaLocal: string | null = null;
  if (remainNm != null && gs != null && gs > 30) {
    const ms = (remainNm / gs) * 3600 * 1000;
    etaLocal = new Date(Date.now() + ms).toLocaleTimeString([], {
      hour: "2-digit",
      minute: "2-digit",
    });
  }
  const phase = status.phaseLabel ? phaseDisplay(status.phaseLabel).short : "";

  const accentText = accent === "fuchsia" ? "text-fuchsia-300" : "text-sky-300";
  return (
    <div
      className={`absolute ${positionClass} z-10 w-[300px] rounded-xl border border-sf-border/80 bg-sf-bg/90 p-3 shadow-2xl ring-1 ring-sf-border/70 backdrop-blur`}
    >
      {/* Button bar ⌖ ^ X */}
      <div className="absolute right-2 top-2 flex items-center gap-1">
        <button
          onClick={onCenter}
          title={t("fb.live.center")}
          className="rounded p-1 text-sf-muted hover:bg-sf-raised hover:text-sf-text"
        >
          <Crosshair className="h-3.5 w-3.5" />
        </button>
        <button
          onClick={onToggleMin}
          title={minimized ? t("fb.live.expand") : t("fb.live.minimize")}
          className="rounded p-1 text-sf-muted hover:bg-sf-raised hover:text-sf-text"
        >
          {minimized ? (
            <ChevronDown className="h-3.5 w-3.5" />
          ) : (
            <ChevronUp className="h-3.5 w-3.5" />
          )}
        </button>
        <button
          onClick={onClose}
          title={t("common.close")}
          className="rounded p-1 text-sf-muted hover:bg-sf-raised hover:text-sf-text"
        >
          <X className="h-3.5 w-3.5" />
        </button>
      </div>

      {/* (v4.18.1) Header: ICAO - ICAO status (user feedback; before,
          the phase went between the two ICAOs). */}
      <div className="flex items-center gap-2 pr-20">
        {pilotName && (
          <span className={`text-xs font-bold ${accentText}`}>{pilotName}</span>
        )}
        <span className="font-mono text-sm font-bold text-sf-text">
          {status.originIcao ?? "—"} - {status.destinationIcao ?? "—"}
        </span>
        <span
          className={`text-[10px] font-semibold uppercase tracking-wide ${accentText}`}
        >
          {phase || "—"}
        </span>
      </div>

      {/* (19/10) Shared SimBrief account: if the plan shown belongs to another
          pilot, it is discarded and neither reappears nor gets linked again. */}
      {ofp && onNotMine && !minimized && (
        <button
          onClick={() => onNotMine(ofp.ofpId)}
          title={t("simbrief.not_mine.tooltip")}
          className="mt-1 text-[11px] font-medium text-sf-muted underline-offset-2 hover:text-sf-text hover:underline"
        >
          {t("simbrief.not_mine")}
        </button>
      )}
      {!minimized && (
        <>
          {/* Progress bar with aircraft */}
          {pct != null && (
            <div className="relative mt-2 h-1.5 w-full rounded-full bg-sf-raised">
              <div
                className="h-full rounded-full bg-sky-400"
                style={{ width: `${pct}%` }}
              />
              <span
                className="absolute -top-[5px] text-[11px] leading-none text-sky-200"
                style={{ left: `calc(${pct}% - 6px)` }}
              >
                ✈
              </span>
            </div>
          )}
          {(doneNm != null || remainNm != null) && (
            <div className="mt-1.5 flex items-center justify-between font-mono text-[10px] text-sf-muted">
              <span>
                {u.fmt.distance(doneNm)}
              </span>
              <span>
                {u.fmt.distance(remainNm)}
                {etaLocal ? ` · ETA ${etaLocal}` : ""}
              </span>
            </div>
          )}

          {/* Cards GS / Alt / HDG */}
          <div className="mt-2 grid grid-cols-3 gap-1.5">
            <div className="rounded-lg bg-sf-surface/70 px-2 py-1.5 text-center">
              <div className="text-[10px] uppercase tracking-wide text-sf-muted">
                GS
              </div>
              <div className="font-mono text-xs text-sf-text">
                {u.fmt.speed(gs)}
              </div>
            </div>
            <div className="rounded-lg bg-sf-surface/70 px-2 py-1.5 text-center">
              <div className="text-[10px] uppercase tracking-wide text-sf-muted">
                {t("fb.live.altitude")}
              </div>
              <div className="font-mono text-xs text-sf-text">
                {u.fmt.altitude(status.currentAltFt)}
              </div>
            </div>
            <div className="rounded-lg bg-sf-surface/70 px-2 py-1.5 text-center">
              <div className="text-[10px] uppercase tracking-wide text-sf-muted">
                {t("fb.live.heading")}
              </div>
              <div className="font-mono text-xs text-sf-text">
                {status.currentHeadingDeg != null
                  ? `${Math.round(status.currentHeadingDeg)}°`
                  : "—"}
              </div>
            </div>
          </div>

          {/* Airports + aircraft */}
          <div className="mt-2 grid grid-cols-2 gap-1.5 text-[10px]">
            <div className="rounded-lg bg-sf-surface/70 px-2 py-1.5">
              <div className="font-mono font-semibold text-sf-text">
                {status.originIcao ?? "—"}
              </div>
              <div className="truncate text-sf-muted">
                {status.originName ?? ""}
              </div>
            </div>
            <div className="rounded-lg bg-sf-surface/70 px-2 py-1.5">
              <div className="font-mono font-semibold text-sf-text">
                {status.destinationIcao ?? "—"}
              </div>
              <div className="truncate text-sf-muted">
                {status.destinationName ?? ""}
              </div>
            </div>
          </div>
          {status.aircraftIcao && (
            <div className="mt-1.5 text-center font-mono text-[10px] text-sf-muted">
              {t("fb.live.aircraft")}: {status.aircraftIcao}
            </div>
          )}
        </>
      )}
    </div>
  );
}

import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import maplibregl, { type GeoJSONSource } from "maplibre-gl";
import "maplibre-gl/dist/maplibre-gl.css";
import { AnimatePresence } from "framer-motion";
import {
  AlertCircle,
  BoxSelect,
  MapPin,
  Plane,
  Search,
  Sparkles,
  X,
} from "lucide-react";
import type {
  AvailableUpdate,
  CommunityPackage,
  GsxAirportParkings,
} from "../lib/types";
import { GSX_KIND_COLORS } from "../lib/gsxKinds";
import { isAirport } from "../lib/packageType";
import { duplicateSceneries } from "../lib/dispatch";
import { useDispatchStore } from "../stores/useDispatchStore";
import { useToastStore } from "../stores/useToastStore";
import { useSimContentStore } from "../stores/useSimContentStore";
import { gsxStatusFor } from "../lib/gsxStatus";
import { distanceToRoute, planRoute, unwrap } from "../lib/geo";
import { bindWeatherPopup, pinTitle, simPinContent, type PlanEnd } from "../lib/mapPopups";
import { useLatestOfp } from "../lib/useLatestOfp";
import { countryName } from "../lib/countryName";
import {
  creatorOptions,
  groupByCreator,
  groupByMonth,
  groupItems,
  matchesCreator,
  readChoice,
  saveChoice,
  type PackageGroup,
} from "../lib/addonGroups";
import { MapZoneModal, MapZoneOverlay } from "./MapZone";
import { useCommunityStore } from "../stores/useCommunityStore";
import { useGsxLocalStore } from "../stores/useGsxLocalStore";
import { useSettingsStore } from "../stores/useSettingsStore";
import { api } from "../lib/tauri";
import { MapAirportCard } from "./MapAirportCard";
import { t } from "../lib/i18n";
import { gsxSearchUrl, openInFlightsimTab } from "../lib/flightsimTab";
import { AddonSortSelect, LabeledSelect, StarsShown, fmtUpdate } from "./AddonStars";
import { compareAddons, readSort, saveSort, type AddonSort } from "../lib/addonSort";

// (v4.28.0) Persistence of the GSX FILTER and the sidebar's search
// text. The user reported: "the GSX and non-GSX filtering
// is lost when switching screens". It lives in localStorage like everything
// else in this view.
const GSX_FILTER_KEY = "simfleet.map.gsxFilter";
const SEARCH_FILTER_KEY = "simfleet.map.filter";
const SORT_KEY = "simfleet.map.sort";

function readGsxFilter(): "all" | "gsx" | "no-gsx" {
  try {
    const v = localStorage.getItem(GSX_FILTER_KEY);
    return v === "gsx" || v === "no-gsx" ? v : "all";
  } catch {
    return "all";
  }
}

function readSearchFilter(): string {
  try {
    return localStorage.getItem(SEARCH_FILTER_KEY) ?? "";
  } catch {
    return "";
  }
}

/**
 * World map view with a side sidebar.
 *
 * Layout:
 *   ┌──────────────────────────────────────┬──────────────┐
 *   │                                      │  Sidebar:    │
 *   │            MapLibre canvas           │  - list      │
 *   │  (green clusters, popup on click)    │  - search    │
 *   │                                      │  - updates   │
 *   └──────────────────────────────────────┴──────────────┘
 *
 * Data source: `useCommunityStore` (fed by the backend's
 * scanner). The component does not touch the network; it only listens to
 * `packages` and `updates` changes to repaint.
 */
export function MapView() {
  const containerRef = useRef<HTMLDivElement | null>(null);
  const mapRef = useRef<maplibregl.Map | null>(null);
  // Flag to do a single automatic `fitBounds` when the
  // data arrives for the first time. Without it, the markers ended up
  // outside the initial viewport and the user had to zoom out
  // manually to see them.
  const didAutoFitRef = useRef(false);
  // The style finished its first load (framings are redone then).
  const [mapLoaded, setMapLoaded] = useState(false);

  const allPackages = useCommunityStore((s) => s.packages);
  const updates = useCommunityStore((s) => s.updates);
  const focused = useCommunityStore((s) => s.focused);
  const setFocused = useCommunityStore((s) => s.setFocused);
  const lastScanError = useCommunityStore((s) => s.lastScanError);
  // (v4.26.0) App theme: the basemap follows it (dark/light).
  const theme = useSettingsStore((s) => s.settings.theme);
  // (Settings 19/10) The airport list is no longer hidden (the
  // "Hide list" button was removed at the user's request).
  // (v4.26.0) After a map.setStyle() the marker source and
  // layer must be re-added (setStyle deletes them). This counter forces the
  // geojson effect to re-run when the new style loads.
  const [styleEpoch, setStyleEpoch] = useState(0);
  const handlersBoundRef = useRef(false);
  // (v4.27.0) Filters and search LIFTED to the parent so they also affect
  // the map's GeoJSON (before they only filtered the sidebar) and
  // so the search matches by airport NAME, not only
  // by ICAO/folder.
  // (v4.28.0) Persisted in localStorage: they survive the remount when
  // switching tabs (explicit user request).
  const [filter, setFilterState] = useState(readSearchFilter);
  // (04/11) Stage 9: order of the side list.
  const [sort, setSortState] = useState<AddonSort>(() => readSort(SORT_KEY));
  const setSort = (s: AddonSort) => {
    setSortState(s);
    saveSort(SORT_KEY, s);
  };
  const setFilter = (v: string) => {
    setFilterState(v);
    try {
      if (v) localStorage.setItem(SEARCH_FILTER_KEY, v);
      else localStorage.removeItem(SEARCH_FILTER_KEY);
    } catch {
      // localStorage unavailable — the in-memory state is still fine.
    }
  };
  const [gsxFilter, setGsxFilterState] = useState<"all" | "gsx" | "no-gsx">(
    readGsxFilter,
  );
  const setGsxFilter = (v: "all" | "gsx" | "no-gsx") => {
    setGsxFilterState(v);
    try {
      if (v === "all") localStorage.removeItem(GSX_FILTER_KEY);
      else localStorage.setItem(GSX_FILTER_KEY, v);
    } catch {
      // localStorage unavailable — the in-memory state is still fine.
    }
  };
  // (v4.0.0 — P3.1) We need the set of ICAOs with GSX at the parent
  // level to feed the GeoJSON with the `hasGsx` prop. The map layer
  // then paints points without GSX red (same pattern as the amber of
  // updates).
  const gsxInstalledIcaos = useGsxLocalStore((s) => s.installedIcaos);

  // Only real airports live here: SCENERY + ICAO resolved
  // in the `airports` table (OurAirports). That excludes liveries,
  // sound packs, GSX profile mods, replacements, etc., which the
  // user reports as "not airports". Those move to the
  // "Addons" tab automatically via `isAddon`.
  const packages = useMemo(
    () => allPackages.filter(isAirport),
    [allPackages],
  );

  // (06/11) Country, creator, groups and route of the last OFP.
  const countries = useDispatchStore((s) => s.countries);
  const [country, setCountry] = useState("");
  const [creator, setCreator] = useState("");
  const [group, setGroup] = useState<MapGroup>(() => readChoice(GROUP_KEY, MAP_GROUPS, "none"));
  const [nearOn, setNearOn] = useState(false);
  const [nearNm, setNearNm] = useState(50);
  const latestOfp = useLatestOfp();
  const route = useMemo(() => (latestOfp ? planRoute(latestOfp) : null), [latestOfp]);
  const nearRoute = useMemo(
    () =>
      new Set(
        route
          ? packages
              .filter((p) => distanceToRoute([p.longitude as number, p.latitude as number], route) <= nearNm)
              .map((p) => p.folderName)
          : [],
      ),
    [packages, route, nearNm],
  );
  const countryOf = (p: CommunityPackage) => countries[p.icao?.toUpperCase() ?? ""] ?? "";
  useEffect(() => {
    void useDispatchStore
      .getState()
      .ensureCountries([...new Set(packages.map((p) => p.icao?.toUpperCase() ?? ""))].filter(Boolean));
  }, [packages]);

  // (06/11) Fly from or to here: it finishes in SimBrief.
  const [planDraft, setPlanDraft] = useState<Record<PlanEnd, string | null>>({ orig: null, dest: null });
  const setPlanEnd = (end: PlanEnd, icao: string) => setPlanDraft((d) => ({ ...d, [end]: icao }));
  const planReady = !!planDraft.orig && !!planDraft.dest;
  const openPlan = () => {
    if (!planDraft.orig || !planDraft.dest) return;
    void api.openExternal(simbriefDispatchUrl(planDraft.orig, planDraft.dest, latestOfp?.aircraftIcao));
    setPlanDraft({ orig: null, dest: null });
  };

  // (06/11) Selection by zone.
  const [zoneOn, setZoneOn] = useState(false);
  const [zonePicked, setZonePicked] = useState<string[] | null>(null);
  const zonePackages = useMemo(
    () => (zonePicked ? allPackages.filter((p) => zonePicked.includes(p.folderName)) : []),
    [zonePicked, allPackages],
  );

  // (v4.27.0) Filter application: same pool for sidebar and map.
  // Before the GeoJSON used `packages` (unfiltered) and the sidebar the
  // filtered pool; that caused "No GSX" not to hide the map's
  // markers.
  const visible = useMemo(() => {
    const q = filter.trim().toLowerCase();
    let pool = packages;
    if (q) {
      // (v5.0.0 N3) Filters + RANKS by relevance: exact ICAO/name
      // first, then prefixes, and lastly partial matches
      // (folder/creator). Before "eham" could list SIKK on top just
      // because of an includes on the folder.
      const score = (p: CommunityPackage): number => {
        const icao = (p.icao ?? "").toLowerCase();
        const name = (p.airportName ?? "").toLowerCase();
        const title = (p.title ?? "").toLowerCase();
        const folder = (p.folderName ?? "").toLowerCase();
        const creator = (p.creator ?? "").toLowerCase();
        if (icao === q) return 0;
        if (icao.startsWith(q)) return 1;
        if (name === q || title === q) return 1;
        if (name.startsWith(q) || title.startsWith(q)) return 2;
        if (name.includes(q) || title.includes(q)) return 3;
        if (folder.includes(q) || creator.includes(q)) return 4;
        return 9;
      };
      pool = pool
        .filter((p) => score(p) < 9)
        .sort((a, b) => score(a) - score(b));
    }
    if (gsxFilter !== "all") {
      pool = pool.filter((p) => {
        const has = !!p.icao && gsxInstalledIcaos.has(p.icao.toUpperCase());
        return gsxFilter === "gsx" ? has : !has;
      });
    }
    if (country) pool = pool.filter((p) => countryOf(p) === country);
    if (creator) pool = pool.filter((p) => matchesCreator(p, creator));
    if (nearOn) pool = pool.filter((p) => nearRoute.has(p.folderName));
    // By name the usual order is kept (and the search ranking).
    return sort === "name" ? pool : [...pool].sort(compareAddons(sort));
  }, [packages, filter, gsxFilter, gsxInstalledIcaos, sort, country, creator, nearOn, nearRoute, countries]);

  const countryChoices = useMemo(() => {
    const seen = new Map<string, number>();
    for (const p of packages) {
      const code = countryOf(p);
      if (code) seen.set(code, (seen.get(code) ?? 0) + 1);
    }
    return [...seen]
      .map(([value, n]) => ({ value, label: `${countryName(value) ?? value} (${n})` }))
      .sort((a, b) => a.label.localeCompare(b.label));
  }, [packages, countries]);
  const creatorChoices = useMemo(() => creatorOptions(packages), [packages]);
  const sections = useMemo(() => {
    const own = (p: CommunityPackage) => p;
    if (group === "creator") return groupByCreator(visible, own);
    if (group === "date") return groupByMonth(visible, own);
    if (group === "country") {
      return groupItems(visible, countryOf, (code) => countryName(code) ?? code, t("addons.group.no_country"));
    }
    return null;
  }, [group, visible, countries]);
  // Map markers = exactly what is visible in the sidebar.
  const geolocated = visible;
  // (v4.24.1) The chip's COUNT counts AIRPORTS (distinct ICAOs),
  // not packages: two sceneries of the same airport (LEBL ×2) = 1.
  // Same as the dashboard KPI (DISTINCT icao in the backend).
  // The chip in the map's corner counts DISTINCT ICAOs, now from the
  // visible pool (it reflects "X airports match the filter").
  const distinctAirports = useMemo(
    () => new Set(visible.map((p) => p.icao!.toUpperCase())).size,
    [visible],
  );
  // Raw counts per GSX bucket: they feed the sidebar chips.
  // (v4.31.0) GSX/No-GSX counts per DISTINCT ICAO (not per package),
  // so that GSX + No-GSX == number of airports of the chip/dashboard.
  // Before it counted packages: LEBL ×2 added 2 and gave 135+24=159 vs 155.
  const { gsxCount, noGsxCount } = useMemo(() => {
    const withGsx = new Set<string>();
    const withoutGsx = new Set<string>();
    for (const p of packages) {
      if (!p.icao) continue;
      const icao = p.icao.toUpperCase();
      if (gsxInstalledIcaos.has(icao)) withGsx.add(icao);
      else withoutGsx.add(icao);
    }
    // An ICAO with AT LEAST one scenery with GSX counts as GSX (not in both).
    for (const icao of withGsx) withoutGsx.delete(icao);
    return { gsxCount: withGsx.size, noGsxCount: withoutGsx.size };
  }, [packages, gsxInstalledIcaos]);

  // Focused package to center the camera, highlight the sidebar and
  // show the floating contextual card (v4.25.0: replaces the
  // popup modal in this view).
  const focusedPkg = useMemo(
    () => allPackages.find((p) => p.folderName === focused) ?? null,
    [allPackages, focused],
  );
  const focusedUpdate = useMemo(
    () =>
      focused ? updates.find((u) => u.folderName === focused) ?? null : null,
    [updates, focused],
  );

  // Only the updates of packages that are on the map (SCENERY +
  // ICAO + coords). Those of AIRCRAFT/MISC live in the Addons
  // tab and should not count in the map's indicator.
  const updatesByFolder = useMemo(() => {
    const folderSet = new Set(packages.map((p) => p.folderName));
    const m = new Map<string, AvailableUpdate>();
    for (const u of updates) {
      if (folderSet.has(u.folderName)) m.set(u.folderName, u);
    }
    return m;
  }, [updates, packages]);

  // Initializes MapLibre once. Auto-fit to the whole world on
  // mount and on every container resize, so the user always
  // sees the full world map no matter whether the window is
  // fullscreen or reduced.
  useEffect(() => {
    if (!containerRef.current || mapRef.current) return;
    const map = new maplibregl.Map({
      container: containerRef.current,
      // The initial style respects the current theme at mount; later
      // changes are handled by the theme effect (setStyle).
      style: styleFor(useSettingsStore.getState().settings.theme),
      center: [0, 20],
      zoom: 1,
      minZoom: 1,
      attributionControl: { compact: true },
      renderWorldCopies: true,
    });
    bindWeatherPopup(map);
    map.addControl(
      new maplibregl.NavigationControl({ showCompass: false }),
      "top-right",
    );
    map.dragRotate.disable();
    map.touchZoomRotate.disableRotation();
    mapRef.current = map;

    // Function to fit the world inside the current viewport.
    // We call it on load and when the container changes
    // size (window resize, fullscreen toggle, etc.).
    const fitWorld = () => {
      const b = new maplibregl.LngLatBounds([-170, -55], [170, 75]);
      map.fitBounds(b, { padding: 30, duration: 0, animate: false });
    };
    // Opened on an airport (from In flight, the bell, the palette…): the
    // world view must not undo its framing, which is redone once loaded.
    const hasFocus = () => !!useCommunityStore.getState().focused;
    map.on("load", () => {
      if (!hasFocus()) fitWorld();
      setMapLoaded(true);
    });

    // ResizeObserver: when the container changes size,
    // we recenter. Using `map.resize()` and `fitWorld` keeps the
    // canvas and the viewport in sync.
    const ro = new ResizeObserver(() => {
      map.resize();
      // Only re-fit if the user has not zoomed in (zoom < 3
      // means world view). This way we don't break their navigation.
      if (map.getZoom() < 3 && !hasFocus()) fitWorld();
    });
    ro.observe(containerRef.current);

    return () => {
      ro.disconnect();
      map.remove();
      mapRef.current = null;
    };
  }, []);

  // (v4.26.0) The basemap follows the app's theme: CARTO dark_all in
  // dark mode, standard OSM in light. setStyle deletes custom
  // sources/layers; when the new style finishes loading we bump
  // styleEpoch so the geojson effect re-adds the markers.
  const themeAppliedRef = useRef(theme);
  useEffect(() => {
    const map = mapRef.current;
    // The mount already created the map with the current theme's style; we only
    // react to later CHANGES.
    if (!map || themeAppliedRef.current === theme) return;
    themeAppliedRef.current = theme;
    handlersBoundRef.current = false; // setStyle deletes ALL the listeners
    map.setStyle(styleFor(theme));
    // (v4.27.0) `style.load` is the event for the COMPLETE load of the new
    // style (not `styledata`, which fires during loading and left the
    // airports unpainted until the next remount).
    map.once("style.load", () => setStyleEpoch((e) => e + 1));
  }, [theme]);

  // (05/11) Sceneries that compete with another one turned on at the same airport.
  const sceneryChoices = useDispatchStore((s) => s.sceneryChoices);
  const duplicated = useMemo(
    () =>
      new Set(
        [...duplicateSceneries(allPackages, sceneryChoices).values()].flat().map((p) => p.folderName),
      ),
    [allPackages, sceneryChoices],
  );

  const geojson = useMemo(
    () => buildGeoJSON(geolocated, updatesByFolder, gsxInstalledIcaos, duplicated),
    [geolocated, updatesByFolder, gsxInstalledIcaos, duplicated],
  );

  useEffect(() => {
    const map = mapRef.current;
    if (!map) return;

    // Before we auto-fit to the data; now we prefer to always
    // keep the world view (we fit it in the mount effect).
    // If the user wants to go to a specific airport they use the
    // sidebar (which calls `easeTo` with a high zoom).
    const fitToData = () => {
      didAutoFitRef.current = true;
    };

    const apply = () => {
      const existing = map.getSource("packages") as GeoJSONSource | undefined;
      if (existing) {
        existing.setData(geojson);
        fitToData();
        return;
      }
      // Clustering disabled: the user wants to see ALL the
      // markers from the first zoom without having to zoom in. With ~100
      // points spread around the world the overlap is minimal;
      // the few cases with 2-3 airports close together (Madrid +
      // Cuatro Vientos, Tokyo Haneda + Narita) we leave as
      // individual discs that the user can separate by
      // zooming.
      map.addSource("packages", {
        type: "geojson",
        data: geojson,
      });

      // (v4.0.0 — P3.1) Marker color by priority:
      //   1. **Amber** (`#f59e0b`): there is an update available (the most
      //      actionable signal, overrides any other state).
      //   2. **Red** (`#ef4444`): it has no local GSX profile
      //      (a clear opportunity: the user can go to flightsim.to
      //      to download it). Same visual style as the red GSX badge
      //      that already exists in the MapView sidebar.
      //   3. **Green** (`#10b981`): up to date and with GSX (nominal state).
      // White stroke to guarantee contrast against the blue of the
      // basemap's ocean.
      map.addLayer({
        id: "package-point",
        type: "circle",
        source: "packages",
        paint: {
          "circle-color": [
            "case",
            ["==", ["get", "hasUpdate"], true],
            "#f59e0b", // amber: update available (max priority)
            ["==", ["get", "hasGsx"], false],
            "#ef4444", // red — no GSX profile
            "#10b981", // green: up to date and with GSX
          ],
          "circle-radius": 6,
          // (05/11) Amber ring: another scenery turned on at the same airport.
          "circle-stroke-width": ["case", ["==", ["get", "duplicate"], true], 3, 1.5],
          "circle-stroke-color": [
            "case",
            ["==", ["get", "duplicate"], true],
            "#f59e0b",
            "rgba(255, 255, 255, 0.9)",
          ],
        },
      });

      // (v4.26.0) The handlers are registered ONLY once: after a
      // setStyle (theme change) the layer is re-added with the same
      // id and the existing handlers keep working; without this
      // guard they would be duplicated on every theme change.
      if (!handlersBoundRef.current) {
        handlersBoundRef.current = true;
        // Click on a point: focuses the airport. (v4.25.0) The modal is NO longer
        // opened; the floating contextual card with accordion +
        // actions appears on its own when focusing.
        map.on("click", "package-point", (e) => {
          const feat = e.features?.[0];
          if (!feat) return;
          const props = feat.properties as Record<string, string> | null;
          if (!props || !props.folderName) return;
          setFocused(props.folderName);
        });

        map.on("mouseenter", "package-point", () => {
          map.getCanvas().style.cursor = "pointer";
        });
        map.on("mouseleave", "package-point", () => {
          map.getCanvas().style.cursor = "";
        });
      }

      // First time with layers: fit to the data.
      fitToData();
    };

    // (v4.26.0) After a setStyle (theme) we have to wait for the NEW
    // style to load to re-add the source (styleEpoch re-runs this).
    // (19/10 fix) Do NOT use `isStyleLoaded()`: it is false while tiles
    // load (when moving the map) and `style.load` does not fire again, so
    // the update was lost. `apply` does setData if the source
    // exists; if the style does not yet admit layers, we retry on `idle`.
    const run = () => {
      try {
        apply();
      } catch {
        map.once("idle", run);
      }
    };
    run();
    // A newer run replaces this one: its pending retry would write old data
    // (it emptied the GSX gates when the map opened on a focused airport).
    return () => {
      map.off("idle", run);
    };
  }, [geojson, setFocused, styleEpoch]);

  // (05/11) Simulator airports: gray pins, only if you ask for them and only
  // where you have no scenery of your own.
  const simAirports = useSimContentStore((s) => s.airports);
  const simHandlersRef = useRef(false);
  const [showSim, setShowSim] = useState(() => {
    try {
      return localStorage.getItem(SHOW_SIM_KEY) === "1";
    } catch {
      return false;
    }
  });
  const toggleSim = () => {
    setShowSim((on) => {
      try {
        localStorage.setItem(SHOW_SIM_KEY, on ? "0" : "1");
      } catch {
        // Without storage, it is valid for this session.
      }
      return !on;
    });
  };
  const simPoints = useMemo(() => {
    const own = new Set(allPackages.map((p) => p.icao?.toUpperCase()));
    return simAirports.filter((a) => a.latitude !== null && a.longitude !== null && !own.has(a.icao));
  }, [simAirports, allPackages]);

  useEffect(() => {
    const map = mapRef.current;
    if (!map) return;
    const data: GeoJSON.FeatureCollection<GeoJSON.Point> = {
      type: "FeatureCollection",
      features: (showSim ? simPoints : []).map((a) => ({
        type: "Feature",
        geometry: { type: "Point", coordinates: [a.longitude as number, a.latitude as number] },
        properties: { icao: a.icao, name: a.name, sim: true },
      })),
    };
    const apply = () => {
      const src = map.getSource("sim-airports") as GeoJSONSource | undefined;
      if (src) {
        src.setData(data);
        return;
      }
      map.addSource("sim-airports", { type: "geojson", data });
      map.addLayer(
        {
          id: "sim-airport-point",
          type: "circle",
          source: "sim-airports",
          paint: {
            "circle-color": "#94a3b8",
            "circle-radius": 4,
            "circle-stroke-width": 1,
            "circle-stroke-color": "rgba(15, 23, 42, 0.9)",
          },
        },
        map.getLayer("package-point") ? "package-point" : undefined,
      );
      if (simHandlersRef.current) return;
      simHandlersRef.current = true;
      map.on("click", "sim-airport-point", (e) => {
        const props = e.features?.[0]?.properties as { icao?: string; name?: string; sim?: boolean } | null;
        const icao = props?.icao;
        if (!props || !icao) return;
        const popup = new maplibregl.Popup({ closeButton: false, offset: 10, className: "sf-map-popup" });
        const content = simPinContent(pinTitle(props), (end) => {
          setPlanEnd(end, icao);
          popup.remove();
        });
        popup.setLngLat(e.lngLat).setDOMContent(content).addTo(map);
      });
      map.on("mouseenter", "sim-airport-point", () => {
        map.getCanvas().style.cursor = "pointer";
      });
      map.on("mouseleave", "sim-airport-point", () => {
        map.getCanvas().style.cursor = "";
      });
    };
    const run = () => {
      try {
        apply();
      } catch {
        map.once("idle", run);
      }
    };
    run();
    // A newer run replaces this one: its pending retry would write old data
    // (it emptied the GSX gates when the map opened on a focused airport).
    return () => {
      map.off("idle", run);
    };
  }, [showSim, simPoints, styleEpoch]);

  // (06/11) The route of the last OFP, while looking at nearby sceneries.
  useEffect(() => {
    const map = mapRef.current;
    if (!map) return;
    const data: GeoJSON.FeatureCollection = {
      type: "FeatureCollection",
      features:
        nearOn && route
          ? [{ type: "Feature", properties: {}, geometry: { type: "LineString", coordinates: unwrap(route) } }]
          : [],
    };
    const apply = () => {
      const src = map.getSource("near-route") as GeoJSONSource | undefined;
      if (src) {
        src.setData(data);
        return;
      }
      map.addSource("near-route", { type: "geojson", data });
      map.addLayer(
        {
          id: "near-route-line",
          type: "line",
          source: "near-route",
          paint: { "line-color": "#35cdb2", "line-width": 2, "line-opacity": 0.85 },
        },
        map.getLayer("sim-airport-point") ? "sim-airport-point" : undefined,
      );
    };
    const run = () => {
      try {
        apply();
      } catch {
        map.once("idle", run);
      }
    };
    run();
    if (nearOn && route) {
      const line = unwrap(route);
      const bounds = line.reduce(
        (b, p) => b.extend(p),
        new maplibregl.LngLatBounds(line[0], line[0]),
      );
      map.fitBounds(bounds, { padding: 80, maxZoom: 6, duration: 700 });
    }
    // A newer run replaces this one: its pending retry would write old data
    // (it emptied the GSX gates when the map opened on a focused airport).
    return () => {
      map.off("idle", run);
    };
  }, [nearOn, route, styleEpoch]);

  // When the focused package changes (by click on the sidebar or
  // marker), we center the camera. The modal is rendered separately.
  useEffect(() => {
    const map = mapRef.current;
    if (!map || !focusedPkg) return;
    if (focusedPkg.latitude === null || focusedPkg.longitude === null) return;
    const coords: [number, number] = [focusedPkg.longitude, focusedPkg.latitude];
    map.easeTo({ center: coords, zoom: Math.max(map.getZoom(), 9), duration: 600 });
  }, [focusedPkg, mapLoaded]);

  // (19/10) GATES AND PARKING SPOTS OF THE GSX PROFILE. When focusing an airport with an
  // installed GSX profile we load its positions (GSX INI on disk), the
  // map zooms to the airport and each gate/parking spot appears as a pin with
  // its name. At that zoom the satellite comes in to recognize the apron.
  const [gsxParkings, setGsxParkings] = useState<GsxAirportParkings | null>(null);
  const [pickedParking, setPickedParking] = useState<string | null>(null);
  // (26/10) Gates of the card's airline chip (`null` = all).
  const [gsxVisible, setGsxVisible] = useState<Set<string> | null>(null);
  const focusedIcao = focusedPkg?.icao?.toUpperCase() ?? null;
  const focusedHasGsx = !!focusedIcao && gsxInstalledIcaos.has(focusedIcao);
  useEffect(() => {
    setGsxParkings(null);
    setPickedParking(null);
    setGsxVisible(null);
    if (!focusedIcao || !focusedHasGsx) return;
    let cancelled = false;
    api
      .gsxAirportParkings(focusedIcao)
      .then((r) => {
        if (!cancelled) setGsxParkings(r && r.parkings.length > 0 ? r : null);
      })
      .catch(() => {
        if (!cancelled) setGsxParkings(null);
      });
    return () => {
      cancelled = true;
    };
  }, [focusedIcao, focusedHasGsx]);

  // Layers: satellite (only at airport zoom) + pins + labels.
  useEffect(() => {
    const map = mapRef.current;
    if (!map) return;
    const data: GeoJSON.FeatureCollection = {
      type: "FeatureCollection",
      features: (gsxParkings?.parkings ?? []).map((p) => ({
        type: "Feature",
        geometry: { type: "Point", coordinates: [p.lon, p.lat] },
        properties: { name: p.name, kind: p.kind },
      })),
    };
    const apply = () => {
      const src = map.getSource("gsx-parkings") as GeoJSONSource | undefined;
      if (src) {
        src.setData(data);
        return;
      }
      map.addSource("gsx-sat", {
        type: "raster",
        tiles: [
          "https://server.arcgisonline.com/ArcGIS/rest/services/World_Imagery/MapServer/tile/{z}/{y}/{x}",
        ],
        tileSize: 256,
        maxzoom: 19,
        attribution: "Imagery © Esri",
      });
      // Below the airports and pins; appears from zoom 12.5.
      map.addLayer(
        {
          id: "gsx-sat",
          type: "raster",
          source: "gsx-sat",
          minzoom: 12,
          paint: {
            "raster-opacity": ["interpolate", ["linear"], ["zoom"], 12, 0, 13.5, 1],
          },
        },
        map.getLayer("package-point") ? "package-point" : undefined,
      );
      map.addSource("gsx-parkings", { type: "geojson", data });
      map.addLayer({
        id: "gsx-parking-point",
        type: "circle",
        source: "gsx-parkings",
        minzoom: 12,
        paint: {
          "circle-color": GSX_KIND_COLOR_EXPR,
          "circle-radius": ["interpolate", ["linear"], ["zoom"], 12, 3, 15, 5, 18, 8],
          "circle-stroke-width": 1.5,
          "circle-stroke-color": "rgba(11, 26, 28, 0.9)",
        },
      });
      map.addLayer({
        id: "gsx-parking-label",
        type: "symbol",
        source: "gsx-parkings",
        minzoom: 14.5,
        layout: {
          "text-field": ["get", "name"],
          "text-font": ["Open Sans Semibold"],
          "text-size": 11,
          "text-offset": [0, 1.1],
          "text-anchor": "top",
          "text-allow-overlap": false,
        },
        paint: {
          "text-color": "#ffffff",
          "text-halo-color": "rgba(11, 26, 28, 0.95)",
          "text-halo-width": 1.4,
        },
      });
      map.addLayer({
        id: "gsx-parking-picked",
        type: "circle",
        source: "gsx-parkings",
        filter: ["==", ["get", "name"], ""],
        paint: {
          "circle-color": "rgba(0,0,0,0)",
          "circle-radius": 13,
          "circle-stroke-width": 2.5,
          "circle-stroke-color": "#35cdb2",
        },
      });
      map.on("click", "gsx-parking-point", (e) => {
        const name = e.features?.[0]?.properties?.name;
        if (typeof name === "string") setPickedParking(name);
      });
      map.on("mouseenter", "gsx-parking-point", () => {
        map.getCanvas().style.cursor = "pointer";
      });
      map.on("mouseleave", "gsx-parking-point", () => {
        map.getCanvas().style.cursor = "";
      });
    };
    // (19/10 fix) When going from one airport to another the map is loading
    // tiles: `isStyleLoaded()` gave false and we waited for a `style.load`
    // that never arrives → the previous airport's gates stayed.
    const run = () => {
      try {
        apply();
      } catch {
        map.once("idle", run);
      }
    };
    run();
    // A newer run replaces this one: its pending retry would write old data
    // (it emptied the GSX gates when the map opened on a focused airport).
    return () => {
      map.off("idle", run);
    };
  }, [gsxParkings, styleEpoch]);

  // Framing: when the positions arrive, the map zooms to the airport
  // (leaving room for the card on the right).
  useEffect(() => {
    const map = mapRef.current;
    if (!map || !gsxParkings) return;
    const b = new maplibregl.LngLatBounds();
    for (const p of gsxParkings.parkings) b.extend([p.lon, p.lat]);
    map.fitBounds(b, {
      padding: { top: 60, bottom: 60, left: 60, right: 380 },
      maxZoom: 16.5,
      duration: 900,
    });
  }, [gsxParkings, mapLoaded]);

  // (26/10) The card's airline chip: only its pins (and labels).
  useEffect(() => {
    const map = mapRef.current;
    if (!map) return;
    const filter: maplibregl.FilterSpecification | null = gsxVisible
      ? ["in", ["get", "name"], ["literal", [...gsxVisible]]]
      : null;
    for (const id of ["gsx-parking-point", "gsx-parking-label"]) {
      if (map.getLayer(id)) map.setFilter(id, filter);
    }
  }, [gsxVisible, gsxParkings, styleEpoch]);

  // Chosen gate (card list or click on the pin): highlight and center.
  useEffect(() => {
    const map = mapRef.current;
    if (!map || !map.getLayer("gsx-parking-picked")) return;
    map.setFilter("gsx-parking-picked", ["==", ["get", "name"], pickedParking ?? ""]);
    const p = gsxParkings?.parkings.find((x) => x.name === pickedParking);
    if (p) {
      map.easeTo({
        center: [p.lon, p.lat],
        zoom: Math.max(map.getZoom(), 17),
        padding: { top: 0, bottom: 0, left: 0, right: 340 },
        duration: 600,
      });
    }
  }, [pickedParking, gsxParkings]);

  // NOTE: the SimBrief + SimConnect route lines lived here
  // before; we migrated them to the `RoutesMapView` component mounted
  // inside `FlightBookView`. The user asked for this view
  // to show only sceneries (catalog airports) and for the
  // routes to have their own elegant map in the FlightBook.

  return (
    // (v4.26.0) Layout: collapse HANDLE glued to the app's left edge
    // + airport list on the LEFT + map on the
    // right (before the list was on the right). The handle is a thin
    // full-height column, the same pattern as the FlightBook.
    /* (v4.29.0) `h-full`: the app shell is a flex column and main
       has flex-1 overflow-hidden, so this view fills the
       exact available space of main. `overflow-hidden` avoids
       any residual scroll; the wheel stays on the map. */
    <div
      className="grid h-full min-h-[520px] grid-cols-[360px_1fr] gap-3 overflow-hidden xl:grid-cols-[400px_1fr]"
    >
        <Sidebar
          visible={visible}
          totalPackages={new Set(packages.map((p) => p.icao!.toUpperCase())).size}
          updatesByFolder={updatesByFolder}
          duplicated={duplicated}
          updatesCount={updatesByFolder.size}
          onUpdateAll={() => useCommunityStore.getState().startUpdateAll()}
          focused={focused}
          onFocus={setFocused}
          filter={filter}
          setFilter={setFilter}
          gsxFilter={gsxFilter}
          setGsxFilter={setGsxFilter}
          gsxCount={gsxCount}
          noGsxCount={noGsxCount}
          sections={sections}
          extraFilters={
            <>
              <div className="grid grid-cols-2 gap-x-3 gap-y-1.5">
                <LabeledSelect
                  label={t("addons.filter.country")}
                  value={country}
                  onChange={setCountry}
                  options={[{ value: "", label: t("addons.filter.all") }, ...countryChoices]}
                />
                <LabeledSelect
                  label={t("addons.filter.creator")}
                  value={creator}
                  onChange={setCreator}
                  options={[{ value: "", label: t("addons.filter.all") }, ...creatorChoices]}
                />
                <LabeledSelect
                  label={t("addons.group.label")}
                  value={group}
                  onChange={(value) => {
                    setGroup(value as MapGroup);
                    saveChoice(GROUP_KEY, value);
                  }}
                  options={MAP_GROUPS.map((g) => ({ value: g, label: t(`addons.group.${g}`) }))}
                />
                <AddonSortSelect value={sort} onChange={setSort} />
              </div>
              {route && (
                <div className="flex items-center gap-1.5" title={t("map.near.tooltip")}>
                  <GsxFilterChip
                    active={nearOn}
                    tone="violet"
                    onClick={() => setNearOn((on) => !on)}
                    label={t("map.near.chip")}
                    count={nearRoute.size}
                  />
                  {nearOn && (
                    <select
                      value={nearNm}
                      onChange={(e) => setNearNm(Number(e.target.value))}
                      aria-label={t("map.near.distance")}
                      className="rounded-lg border border-sf-border bg-sf-surface px-2 py-1 text-xs text-sf-text"
                    >
                      {NEAR_DISTANCES.map((nm) => (
                        <option key={nm} value={nm}>
                          {nm} NM
                        </option>
                      ))}
                    </select>
                  )}
                </div>
              )}
            </>
          }
        />

      <div className="relative overflow-hidden rounded-2xl border border-sf-border bg-sf-surface">
        <div ref={containerRef} className="absolute inset-0" />
        {zoneOn && mapRef.current && (
          <MapZoneOverlay
            map={mapRef.current}
            onCancel={() => setZoneOn(false)}
            onPick={(folders) => {
              setZoneOn(false);
              if (folders.length > 0) setZonePicked(folders);
              else useToastStore.getState().push({ kind: "info", title: t("map.zone.empty"), ttlMs: 2600 });
            }}
          />
        )}

        <div className="pointer-events-none absolute left-4 top-4 flex flex-col items-start gap-2">
          {(planDraft.orig || planDraft.dest) && (
            <div className="pointer-events-auto order-last inline-flex items-center gap-2 rounded-md bg-slate-950/85 px-3 py-1.5 text-xs font-medium text-white shadow">
              <Plane className="h-3.5 w-3.5 text-brand-300" />
              <span className="font-mono">
                {planDraft.orig ?? "····"} → {planDraft.dest ?? "····"}
              </span>
              <button
                onClick={openPlan}
                disabled={!planReady}
                title={t("map.plan.open_hint")}
                className="rounded bg-brand-500 px-2 py-0.5 font-semibold text-slate-950 hover:bg-brand-400 disabled:opacity-50"
              >
                {t("map.plan.open")}
              </button>
              <button
                onClick={() => setPlanDraft({ orig: null, dest: null })}
                aria-label={t("map.plan.clear")}
                title={t("map.plan.clear")}
                className="rounded p-0.5 text-slate-300 hover:text-white"
              >
                <X className="h-3.5 w-3.5" />
              </button>
            </div>
          )}
          <button
            onClick={() => setZoneOn((on) => !on)}
            aria-pressed={zoneOn}
            title={t("map.zone.tooltip")}
            className={`pointer-events-auto order-last inline-flex items-center gap-1.5 rounded-md px-3 py-1.5 text-xs font-medium shadow ${
              zoneOn ? "bg-brand-400 text-slate-950" : "bg-slate-950/80 text-slate-200 hover:bg-slate-900"
            }`}
          >
            <BoxSelect className="h-3.5 w-3.5" />
            {t("map.zone.button")}
          </button>
          {simPoints.length > 0 && (
            <button
              onClick={toggleSim}
              aria-pressed={showSim}
              title={t("map.sim_toggle_tooltip")}
              className={`pointer-events-auto order-last inline-flex items-center gap-1.5 rounded-md px-3 py-1.5 text-xs font-medium shadow ${
                showSim ? "bg-slate-300 text-slate-900" : "bg-slate-950/80 text-slate-200 hover:bg-slate-900"
              }`}
            >
              <span className="h-2 w-2 rounded-full bg-slate-400 ring-1 ring-slate-900/60" />
              {t("map.sim_toggle")} ({simPoints.length})
            </button>
          )}
          <div className="pointer-events-auto inline-flex items-center gap-2 rounded-md bg-slate-950/80 px-3 py-1.5 text-xs text-sf-text backdrop-blur ring-1 ring-sf-border">
            <MapPin className="h-3.5 w-3.5 text-emerald-300" />
            {distinctAirports} {distinctAirports === 1 ? t("map.airport_singular") : t("map.airport_plural")}
            {/* The map counter shows only SCENERY updates
   (the ones that are in fact painted as markers). Before
   we counted the total `updates.length` and it included AIRCRAFT,
   so it said "4" when there was only 1 on the map. */}
            {updatesByFolder.size > 0 && (
              <button
                onClick={() => useCommunityStore.getState().startUpdateAll()}
                title={t("map.update_all.tooltip")}
                className="ml-2 inline-flex items-center gap-1 rounded bg-amber-500/20 px-1.5 py-0.5 text-amber-300 ring-1 ring-amber-500/30 hover:bg-amber-500/30 hover:text-amber-200"
              >
                <Sparkles className="h-3 w-3" />
                {updatesByFolder.size} {updatesByFolder.size === 1 ? t("map.update_singular") : t("map.update_plural")}
              </button>
            )}
          </div>
          {lastScanError && (
            <div className="pointer-events-auto inline-flex items-center gap-2 rounded-md bg-rose-500/20 px-3 py-1.5 text-xs text-rose-200 ring-1 ring-rose-500/40">
              <AlertCircle className="h-3.5 w-3.5" />
              {lastScanError}
            </div>
          )}
        </div>

        {/* (v4.25.0) Contextual card of the selected airport:
   header with preview + "Tech sheet" accordion + critical
   actions always visible. It replaces the modal in this view. */}
        <AnimatePresence>
          {focusedPkg && (
            <MapAirportCard
              pkg={focusedPkg}
              update={focusedUpdate}
              onClose={() => setFocused(null)}
              gsxParkings={gsxParkings}
              pickedParking={pickedParking}
              onPickParking={setPickedParking}
              onGsxVisibleChange={setGsxVisible}
              onPlan={setPlanEnd}
            />
          )}
        </AnimatePresence>
        {zonePicked && <MapZoneModal packages={zonePackages} onClose={() => setZonePicked(null)} />}
      </div>
    </div>
  );
}

function Sidebar({
  visible,
  totalPackages,
  updatesByFolder,
  duplicated,
  updatesCount,
  onUpdateAll,
  focused,
  onFocus,
  filter,
  setFilter,
  gsxFilter,
  setGsxFilter,
  gsxCount,
  noGsxCount,
  extraFilters,
  sections,
}: {
  /** (06/11) Country, creator, groups and route. */
  extraFilters: ReactNode;
  sections: PackageGroup<CommunityPackage>[] | null;
  visible: CommunityPackage[];
  totalPackages: number;
  updatesByFolder: Map<string, AvailableUpdate>;
  duplicated: Set<string>;
  updatesCount: number;
  onUpdateAll: () => void;
  focused: string | null;
  onFocus: (folder: string) => void;
  filter: string;
  setFilter: (v: string) => void;
  gsxFilter: "all" | "gsx" | "no-gsx";
  setGsxFilter: (v: "all" | "gsx" | "no-gsx") => void;
  gsxCount: number;
  noGsxCount: number;
}) {
  const gsxInstalledIcaos = useGsxLocalStore((s) => s.installedIcaos);
  const gsxProfiles = useGsxLocalStore((s) => s.profiles);
  // (v6.2.44) GSX profiles with an update available (ICAO upper → info).
  const gsxUpdates = useGsxLocalStore((s) => s.updates);
  const gsxAckUpdate = useGsxLocalStore((s) => s.ackUpdate);
  const toggleGsx = (target: "gsx" | "no-gsx") => {
    setGsxFilter(gsxFilter === target ? "all" : target);
  };

  const renderRow = (p: CommunityPackage) => {
      const update = updatesByFolder.get(p.folderName);
      const isFocused = focused === p.folderName;
      // (v2.0.0) Does it have a local GSX profile for this ICAO? It only
      // makes sense for sceneries with a defined ICAO.
      const hasGsx =
        !!p.icao && gsxInstalledIcaos.has(p.icao.toUpperCase());
      // (v6.2.44) Does that installed GSX profile have an update? Clickable
      // amber badge → profile link on flightsim.to.
      const gsxUpdate = p.icao
        ? gsxUpdates.get(p.icao.toUpperCase())
        : undefined;
      return (
        <li
          key={p.folderName}
          className={`group flex items-start gap-2 px-3 py-2.5 transition-colors ${
            isFocused ? "bg-brand-500/15" : "hover:bg-sf-raised/70"
          }`}
        >
          {/* Main click: focus on the map. (v4.25.0) The
   focus also shows the contextual card with the
   tech sheet and the actions; the "i" button and the
   modal disappeared from this view. */}
          <button
            onClick={() => onFocus(p.folderName)}
            className="flex flex-1 items-start gap-2 text-left"
            title={t("map.focus_tooltip")}
          >
            <div className="mt-1 shrink-0">
              <span
                className={`inline-block h-2 w-2 rounded-full ${
                  update ? "bg-amber-400" : "bg-emerald-400"
                }`}
              />
            </div>
            <div className="min-w-0 flex-1">
              <div className="flex items-center gap-2">
                {p.icao && (
                  <span className="font-mono text-[11px] font-semibold text-brand-300">
                    {p.icao}
                  </span>
                )}
                {duplicated.has(p.folderName) && (
                  <span
                    className="rounded bg-amber-500/15 px-1.5 py-0.5 text-[10px] font-semibold text-amber-300 ring-1 ring-amber-500/30"
                    title={t("map.duplicate_tooltip", { icao: p.icao ?? "" })}
                  >
                    {t("map.duplicate_chip")}
                  </span>
                )}
                {p.icao && hasGsx && !gsxUpdate && (
                  <span
                    className="inline-flex items-center gap-0.5 rounded bg-emerald-500/15 px-1.5 py-0.5 text-[10px] font-semibold uppercase tracking-wide text-emerald-300 ring-1 ring-emerald-500/40"
                    title={t("map.gsx_detected_tooltip", { icao: p.icao! })}
                  >
                    ✓ GSX
                  </span>
                )}
                {p.icao && hasGsx && (() => {
                  const gsx = gsxStatusFor(p.icao!, [p], gsxProfiles);
                  if (gsx.status !== "duplicate" && gsx.status !== "other_scenery") return null;
                  return (
                    <span
                      className="rounded bg-amber-500/15 px-1.5 py-0.5 text-[10px] font-semibold text-amber-300 ring-1 ring-amber-500/30"
                      title={gsx.otherDev ?? gsx.profiles.map((x) => x.file).join(" · ")}
                    >
                      {t(`gsx.status.${gsx.status}`)}
                    </span>
                  );
                })()}
                {p.icao && hasGsx && gsxUpdate && (
                  <a
                    href="#"
                    onClick={(e) => {
                      e.preventDefault();
                      e.stopPropagation();
                      // (v6.2.58) Click → mark as handled (clears the
                      // badge). (26/10) Opens the exact profile flagged by your
                      // flightsim.to account (or the ICAO search) in
                      // the flightsim.to tab of Explore.
                      gsxAckUpdate(p.icao!);
                      openInFlightsimTab(gsxUpdate.link || gsxSearchUrl(p.icao!));
                    }}
                    className="inline-flex items-center gap-0.5 rounded bg-amber-500/15 px-1.5 py-0.5 text-[10px] font-semibold uppercase tracking-wide text-amber-300 ring-1 ring-amber-500/40 hover:bg-amber-500/25 hover:text-amber-200"
                    title={t("map.gsx_update_tooltip", {
                      icao: p.icao!,
                      version: gsxUpdate.latestVersion
                        ? ` (v${gsxUpdate.latestVersion})`
                        : "",
                    })}
                  >
                    ⬆ GSX
                  </a>
                )}
                {p.icao && !hasGsx && (
                  <a
                    href="#"
                    onClick={(e) => {
                      e.preventDefault();
                      e.stopPropagation();
                      // (v2.1.1) Canonical GSX search URL on
                      // flightsim.to: the `?q=ICAO` filters within
                      // the gsx-pro subcategory.
                      // (26/10) In the flightsim.to tab of Explore.
                      openInFlightsimTab(gsxSearchUrl(p.icao!));
                    }}
                    className="inline-flex items-center gap-0.5 rounded bg-rose-500/10 px-1.5 py-0.5 text-[10px] font-semibold uppercase tracking-wide text-rose-300/80 ring-1 ring-rose-500/30 hover:bg-rose-500/20 hover:text-rose-200"
                    title={t("map.gsx_missing_tooltip", { icao: p.icao! })}
                  >
                    ✗ GSX
                  </a>
                )}
                {update && (
                  <span className="inline-flex items-center gap-0.5 rounded bg-amber-500/20 px-1.5 py-0.5 text-[10px] font-medium text-amber-300 ring-1 ring-amber-500/30">
                    <Sparkles className="h-2.5 w-2.5" />
                    {update.installedVersion} → {update.latestVersion}
                  </span>
                )}
              </div>
              {/* (v4.31.0) REAL airport name (from the
   airports table). Many packs carry a generic
   title ("Airport" in the DominicDesignTeam ones);
   airportName gives "Chubu Centrair International
   Airport". Fallback to the title if there is no name. */}
              <div className="mt-0.5 truncate text-xs text-sf-text">
                {p.airportName ?? p.title}
              </div>
              {p.creator && (
                <div className="mt-0.5 truncate text-[11px] text-sf-muted">
                  {p.creator}
                  {p.packageVersion && ` · v${p.packageVersion}`}
                </div>
              )}
              <div className="mt-0.5 flex items-center gap-1.5 text-[11px] text-sf-muted">
                <StarsShown value={p.rating} />
                <span className="truncate">{fmtUpdate(p.lastUpdate)}</span>
              </div>
            </div>
          </button>
        </li>
      );
  };

  return (
    <aside className="flex flex-col overflow-hidden rounded-2xl border border-sf-border bg-sf-surface">
      <header className="flex items-center justify-between gap-2 border-b border-sf-border px-4 py-3">
        <div>
          <h3 className="text-sm font-semibold text-sf-text">
            {t("map.installed")} ({totalPackages})
          </h3>
        </div>
      </header>

      {updatesCount > 0 && (
        <div className="border-b border-sf-border bg-amber-500/5 px-3 py-2">
          <button
            onClick={onUpdateAll}
            className="inline-flex w-full items-center justify-center gap-2 rounded-md bg-amber-500 px-3 py-1.5 text-xs font-bold uppercase tracking-wide text-amber-950 shadow-md shadow-amber-500/20 hover:bg-amber-400"
          >
            <Sparkles className="h-3.5 w-3.5" />
            {t("map.update_all")} ({updatesCount})
          </button>
        </div>
      )}

      <div className="space-y-2 border-b border-sf-border px-3 py-2">
        <div className="relative">
          <Search className="pointer-events-none absolute left-2 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-sf-muted" />
          <input
            type="text"
            value={filter}
            onChange={(e) => setFilter(e.target.value)}
            placeholder={t("map.filter_placeholder")}
            className="w-full rounded-md border border-sf-border bg-sf-bg/50 py-1.5 pl-7 pr-2 text-xs text-sf-text placeholder:text-sf-muted focus:border-brand-500/40 focus:outline-none focus:ring-1 focus:ring-brand-500/30"
          />
        </div>
        {/* (v4.0.0 — P2) GSX / NO GSX chips. Mutually exclusive.
            Clicking the active chip turns it off → back to "all". */}
        <div className="flex flex-wrap gap-1.5">
          <GsxFilterChip
            active={gsxFilter === "gsx"}
            tone="violet"
            onClick={() => toggleGsx("gsx")}
            label={t("map.gsx_filter.with")}
            count={gsxCount}
          />
          <GsxFilterChip
            active={gsxFilter === "no-gsx"}
            tone="slate"
            onClick={() => toggleGsx("no-gsx")}
            label={t("map.gsx_filter.without")}
            count={noGsxCount}
          />
        </div>
        {extraFilters}
      </div>

      <div className="flex-1 overflow-y-auto">
        {visible.length === 0 && (
          <div className="px-4 py-8 text-center text-xs text-sf-muted">
            {totalPackages === 0
              ? t("map.empty.no_packages")
              : t("map.empty.no_match")}
          </div>
        )}
        {sections ? (
          sections.map((s) => (
            <section key={s.key}>
              <h4 className="sticky top-0 z-[1] flex items-center gap-2 bg-sf-raised px-3 py-1 text-[10px] font-semibold uppercase tracking-wide text-sf-muted">
                <span className="truncate">{s.label}</span>
                <span className="ml-auto shrink-0">{s.items.length}</span>
              </h4>
              <ul className="divide-y divide-sf-border">{s.items.map(renderRow)}</ul>
            </section>
          ))
        ) : (
          <ul className="divide-y divide-sf-border">{visible.map(renderRow)}</ul>
        )}
      </div>
    </aside>
  );
}

/** (05/11) Remembers whether the simulator's airports are shown. */
const SHOW_SIM_KEY = "simfleet.map.showSimAirports";

/** (06/11) SimBrief form with the route filled in. A signed-in session is needed. */
export function simbriefDispatchUrl(orig: string, dest: string, type: string | null | undefined): string {
  const query = new URLSearchParams({ orig, dest });
  if (type) query.set("type", type);
  return `https://dispatch.simbrief.com/options/custom?${query}`;
}

const GROUP_KEY = "simfleet.map.group";
const MAP_GROUPS = ["none", "country", "creator", "date"] as const;
type MapGroup = (typeof MAP_GROUPS)[number];
const NEAR_DISTANCES = [25, 50, 100];

function buildGeoJSON(
  packages: CommunityPackage[],
  updatesByFolder: Map<string, AvailableUpdate>,
  gsxInstalledIcaos: Set<string>,
  duplicated: Set<string>,
): GeoJSON.FeatureCollection<GeoJSON.Point> {
  return {
    type: "FeatureCollection",
    features: packages
      .filter((p) => p.latitude !== null && p.longitude !== null)
      .map((p) => ({
        type: "Feature",
        properties: {
          folderName: p.folderName,
          title: p.title,
          icao: p.icao,
          airportName: p.airportName,
          creator: p.creator,
          packageVersion: p.packageVersion,
          hasUpdate: updatesByFolder.has(p.folderName),
          duplicate: duplicated.has(p.folderName),
          // (v4.0.0 — P3.1) `hasGsx` per feature. If the ICAO is not
          // in the local set of GSX profiles → false → red marker in
          // the paint expression. Sceneries without ICAO are assumed "OK"
          // (we cannot correlate, they would go as green).
          hasGsx:
            !p.icao || gsxInstalledIcaos.has(p.icao.toUpperCase()),
        },
        geometry: {
          type: "Point",
          coordinates: [p.longitude!, p.latitude!],
        },
      })),
  };
}

/**
 * (v4.0.0 — P2) GSX / NO GSX filter chip in the Scenery sidebar.
 *
 * UX:
 *   · Not active → neutral border and bg, count with matching typography.
 *   · Active (mutually exclusive between the two chips):
 *       - "gsx" → violet tone (same accent as the existing GSX badge).
 *       - "no-gsx" → slate tone (visually "absence").
 *   · Click on the active chip deactivates it → the caller resets to "all".
 *
 * The count is rendered inside the pill with a semi-transparent bg
 * so it reads against the accent. Same visual pattern as the
 * type-chips of AddonsView.
 */
function GsxFilterChip({
  active,
  tone,
  onClick,
  label,
  count,
}: {
  active: boolean;
  tone: "violet" | "slate";
  onClick: () => void;
  label: string;
  count: number;
}) {
  const activeClass =
    tone === "violet"
      ? "border-violet-500 bg-violet-500/15 text-violet-100"
      : "border-slate-500 bg-slate-500/15 text-sf-text";
  const idleClass =
    "border-sf-border bg-sf-surface text-sf-text/90 hover:border-sf-border hover:bg-sf-raised";
  const countBgActive =
    tone === "violet"
      ? "bg-violet-500/30 text-violet-100"
      : "bg-slate-500/30 text-sf-text";
  const countBgIdle = "bg-sf-raised text-sf-muted";
  return (
    <button
      onClick={onClick}
      className={`inline-flex items-center gap-1.5 rounded-full border px-2.5 py-0.5 text-[11px] font-medium transition-colors ${
        active ? activeClass : idleClass
      }`}
    >
      {label}
      <span
        className={`rounded-full px-1.5 text-[10px] font-semibold ${
          active ? countBgActive : countBgIdle
        }`}
      >
        {count}
      </span>
    </button>
  );
}

/** (v4.26.0) Basemap according to the app's theme: CARTO dark_all (same
 *  labels provider the FlightBook uses) when the app is in
 *  dark, standard OSM in light. */
// (19/10) Color of each GSX position type (palette shared with the
// card's list, in lib/gsxKinds.ts).
const GSX_KIND_COLOR_EXPR = [
  "match",
  ["get", "kind"],
  ...Object.entries(GSX_KIND_COLORS).flat(),
  GSX_KIND_COLORS.other,
] as unknown as maplibregl.ExpressionSpecification;

function styleFor(theme: string): maplibregl.StyleSpecification {
  return theme === "light" ? OSM_STYLE : DARK_STYLE;
}

// (v7.4.2) Before: CARTO `dark_all`. CARTO started requiring an API key and its tiles
// return an "API KEY REQUIRED" image → the map came out covered. Now: Esri
// Dark Gray Canvas (base + names layer), same dark look, no key and
// from the same server as the FlightBook satellite.
// (8.4.x) Exported: the «In flight» screen also uses it.
export const DARK_STYLE: maplibregl.StyleSpecification = {
  version: 8,
  sources: {
    "esri-dark": {
      type: "raster",
      tiles: ["https://server.arcgisonline.com/ArcGIS/rest/services/Canvas/World_Dark_Gray_Base/MapServer/tile/{z}/{y}/{x}"],
      tileSize: 256,
      attribution: "Tiles © Esri — Esri, HERE, Garmin, © OpenStreetMap contributors",
      maxzoom: 16,
    },
    "esri-dark-labels": {
      type: "raster",
      tiles: ["https://server.arcgisonline.com/ArcGIS/rest/services/Canvas/World_Dark_Gray_Reference/MapServer/tile/{z}/{y}/{x}"],
      tileSize: 256,
      maxzoom: 16,
    },
  },
  layers: [
    { id: "esri-dark", type: "raster", source: "esri-dark" },
    { id: "esri-dark-labels", type: "raster", source: "esri-dark-labels" },
  ],
  glyphs: "https://demotiles.maplibre.org/font/{fontstack}/{range}.pbf",
};

const OSM_STYLE: maplibregl.StyleSpecification = {
  version: 8,
  sources: {
    osm: {
      type: "raster",
      // (v7.4.2) Single official host (the a/b/c subdomains are deprecated).
      tiles: ["https://tile.openstreetmap.org/{z}/{x}/{y}.png"],
      tileSize: 256,
      attribution:
        '&copy; <a href="https://www.openstreetmap.org/copyright">OpenStreetMap</a>',
      maxzoom: 19,
    },
  },
  layers: [{ id: "osm", type: "raster", source: "osm" }],
  glyphs: "https://demotiles.maplibre.org/font/{fontstack}/{range}.pbf",
};

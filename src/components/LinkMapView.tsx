import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  Background,
  BackgroundVariant,
  Controls,
  Handle,
  MarkerType,
  Position,
  ReactFlow,
  useEdgesState,
  useNodesState,
  type Connection,
  type Edge,
  type Node,
  type NodeProps,
  type ReactFlowInstance,
} from "@xyflow/react";
import "@xyflow/react/dist/style.css";
import dagre from "@dagrejs/dagre";
import {
  Cog,
  Filter,
  Gauge,
  GitBranch,
  HelpCircle,
  LayoutGrid,
  Link2,
  Loader2,
  MapPin,
  Music,
  Palette,
  Plane,
  Plus,
  Search,
  Trash2,
  X,
} from "lucide-react";
import type {
  AddonLink,
  AddonNodePosition,
  CommunityPackage,
} from "../lib/types";
import type { DerivedType } from "../lib/packageType";
import { looksLikePlaceholderTitle } from "../lib/packageType";
import { useThumbnail } from "../lib/thumbnails";
import { ToggleSwitch, usePackageToggle } from "./AddonToggle";
import { AddonFallbackArt } from "./AddonArt";
import { FindSearch } from "./FindSearch";
import { RegionBadge } from "./RegionBadge";
import { PerfBadge } from "./PerfBadge";
import { PerformanceModal } from "./PerformanceModal";
import { PackageDetailModal } from "./PackageDetailModal";
import { LinkConditionEditor } from "./LinkConditionEditor";
import { conditionsText } from "../lib/linkConditions";
import { useDispatchStore } from "../stores/useDispatchStore";
import { usePerfStore } from "../stores/usePerfStore";
import { airportRegion, continentLabel, type Continent } from "../lib/oaciRegion";
import { expandVendorQuery } from "../lib/vendorSynonyms";
import { api } from "../lib/tauri";
import { useToastStore } from "../stores/useToastStore";
import { t } from "../lib/i18n";
import { useEscapeLayer } from "../lib/escapeLayers";

/**
 * (v4.25.0) **Link Map** — grafo dirigido de dependencias de addons.
 *
 * · Cada nodo es una card del addon (thumbnail + badge + toggle).
 * · Las aristas punteadas ámbar van del paquete base (aircraft) a sus
 *   dependientes (liveries, soundpacks, tweaks). Las 'auto' se
 *   siembran del manifest en cada scan; el usuario crea 'manual'
 *   arrastrando del punto verde (salida) al punto azul (entrada).
 * · Encender un nodo raíz enciende EN CASCADA todo lo enlazado
 *   (transitivo, cycle-safe — BFS en el backend). El estado fluye por
 *   el store compartido, así que los switches de los nodos alcanzados
 *   se animan solos.
 * · Membresía del lienzo: addons con al menos un link + los añadidos
 *   a mano con "Add Item" (persisten por su posición guardada).
 * · Posiciones: se guardan en DB al soltar un drag; los nodos sin
 *   posición se acomodan con dagre (izquierda → derecha).
 */

interface AddonItem {
  p: CommunityPackage;
  t: DerivedType;
}

const NODE_W = 200;
const NODE_H = 140;

// ---------------------------------------------------------------------------
// Nodo custom — card de addon con handles y toggle
// ---------------------------------------------------------------------------

type AddonNodeType = Node<{ pkg: CommunityPackage; derived: DerivedType }, "addon">;

function AddonNode({ data }: NodeProps<AddonNodeType>) {
  const { pkg, derived } = data;
  const skipThumb = looksLikePlaceholderTitle(pkg.title);
  const thumb = useThumbnail(pkg.folderName, skipThumb);
  const { enabled, busy, toggle } = usePackageToggle(pkg);

  return (
    <div
      className={`w-[200px] overflow-hidden rounded-lg border bg-sf-bg shadow-lg transition-colors ${
        enabled ? "border-sf-border" : "border-sf-border opacity-70"
      }`}
    >
      {/* Handle de ENTRADA (izquierda, azul): este addon depende de… */}
      <Handle
        type="target"
        position={Position.Left}
        className="!h-2.5 !w-2.5 !border-2 !border-slate-950 !bg-sky-400"
      />
      {/* Handle de SALIDA (derecha, verde): …addons que dependen de este. */}
      <Handle
        type="source"
        position={Position.Right}
        className="!h-2.5 !w-2.5 !border-2 !border-slate-950 !bg-emerald-400"
      />

      <div className="relative h-[72px] w-full overflow-hidden bg-gradient-to-br from-slate-800 to-slate-950">
        {thumb ? (
          <img
            src={thumb}
            alt=""
            loading="lazy"
            decoding="async"
            className={`h-full w-full object-cover ${enabled ? "" : "opacity-40 grayscale"}`}
            onError={(e) => {
              (e.currentTarget as HTMLImageElement).style.display = "none";
            }}
          />
        ) : (
          // (v4.26.0) Sin thumbnail → mismo arte tipado que el grid.
          <div className={`h-full w-full ${enabled ? "" : "opacity-40 grayscale"}`}>
            <AddonFallbackArt derived={derived} title={pkg.title} />
          </div>
        )}
        <span className={nodeBadgeClass(derived)}>{nodeBadgeLabel(derived)}</span>
      </div>
      <div className="space-y-1 p-2">
        <p
          className={`line-clamp-1 text-[11px] font-semibold leading-tight ${
            enabled ? "text-sf-text" : "text-sf-muted"
          }`}
          title={pkg.title}
        >
          {pkg.title}
        </p>
        <p className="line-clamp-1 text-[10px] text-sf-muted">
          {pkg.creator ?? "—"}
          {pkg.packageVersion && ` · v${pkg.packageVersion}`}
        </p>
        <div className="flex items-center justify-between pt-0.5">
          <ToggleSwitch on={enabled} busy={busy} onToggle={toggle} small />
          <span className="text-[8px] uppercase tracking-wide text-sf-muted/70">
            {pkg.folderName.slice(0, 22)}
          </span>
        </div>
      </div>
    </div>
  );
}

// (v4.33.0 · v5.0.0) Nodo de AEROPUERTO — visualmente distinto del addon
// (borde verde, pin, ICAO). Standalone, sin aristas. Se agrupa por
// continente en clusters a la derecha del lienzo. Lleva micro-badge de
// región + toggle nativo para encender/apagar el escenario sin salir.
type AirportNodeType = Node<{ pkg: CommunityPackage }, "airport">;

function AirportNode({ data }: NodeProps<AirportNodeType>) {
  const { pkg } = data;
  const thumb = useThumbnail(pkg.folderName, false);
  const { enabled, busy, toggle } = usePackageToggle(pkg);
  const isOptimizable = usePerfStore((s) => s.optimizable.has(pkg.folderName));
  return (
    <div
      title={isOptimizable ? t("perf.open_button") : undefined}
      className={`w-[180px] overflow-hidden rounded-lg border-2 shadow-lg transition-colors ${
        enabled
          ? "border-emerald-600/60 bg-emerald-950/40"
          : "border-sf-border bg-slate-950/70 opacity-70"
      } ${isOptimizable ? "cursor-pointer ring-1 ring-amber-400/40" : ""}`}
    >
      <div className="relative h-[56px] w-full overflow-hidden bg-gradient-to-br from-emerald-900/40 to-slate-950">
        {thumb ? (
          <img
            src={thumb}
            alt=""
            className={`h-full w-full object-cover ${enabled ? "" : "opacity-40 grayscale"}`}
          />
        ) : (
          <div className="flex h-full w-full items-center justify-center text-emerald-500/40">
            <MapPin className="h-7 w-7" />
          </div>
        )}
        <span className="absolute left-1.5 top-1.5 rounded bg-emerald-500/90 px-1 py-0.5 font-mono text-[10px] font-bold text-emerald-950">
          {pkg.icao}
        </span>
        <span className="absolute right-1.5 top-1.5 flex flex-col items-end gap-1">
          <RegionBadge icao={pkg.icao} showLabel={false} />
          {isOptimizable && <PerfBadge showLabel={false} />}
        </span>
      </div>
      <div className="flex items-center gap-1.5 p-2">
        <p
          className={`line-clamp-1 min-w-0 flex-1 text-[10px] font-semibold ${
            enabled ? "text-emerald-100" : "text-sf-muted"
          }`}
          title={pkg.airportName ?? pkg.title}
        >
          {pkg.airportName ?? pkg.title}
        </p>
        <ToggleSwitch on={enabled} busy={busy} onToggle={toggle} small />
      </div>
    </div>
  );
}

// (v5.0.0) Cabecera de cluster: rótulo del continente sobre cada grupo
// de aeropuertos. Nodo no interactivo (solo etiqueta visual).
type RegionHeaderNodeType = Node<{ label: string; count: number }, "regionHeader">;

function RegionHeaderNode({ data }: NodeProps<RegionHeaderNodeType>) {
  return (
    <div className="pointer-events-none flex items-center gap-2 rounded-lg border border-emerald-500/30 bg-emerald-500/10 px-3 py-1.5 shadow-sm">
      <MapPin className="h-3.5 w-3.5 text-emerald-300" />
      <span className="text-[13px] font-bold uppercase tracking-wide text-emerald-200">
        {data.label}
      </span>
      <span className="rounded-full bg-emerald-500/20 px-2 py-0.5 text-[10px] font-bold tabular-nums text-emerald-200">
        {data.count}
      </span>
    </div>
  );
}

const NODE_TYPES = {
  addon: AddonNode,
  airport: AirportNode,
  regionHeader: RegionHeaderNode,
};
type FlowNode = AddonNodeType | AirportNodeType | RegionHeaderNodeType;

// Aspecto de las líneas del lienzo.
const PLAIN_EDGE = {
  animated: true,
  style: { stroke: "#f59e0b", strokeWidth: 1.25, strokeOpacity: 0.55 },
  markerEnd: { type: MarkerType.ArrowClosed, color: "#f59e0b", width: 14, height: 14 },
};

/** (05/11) Enlace con condición: punteado quieto, para distinguirlo del resto. */
const conditionEdge = () => ({
  animated: false,
  style: { stroke: "#a78bfa", strokeWidth: 1.5, strokeDasharray: "6 4" },
  markerEnd: { type: MarkerType.ArrowClosed, color: "#a78bfa", width: 14, height: 14 },
  label: t("linkmap.cond.edge"),
  labelStyle: { fill: "#c4b5fd", fontSize: 10 },
  labelBgStyle: { fill: "#1c1c1e", fillOpacity: 0.9 },
  labelBgPadding: [4, 2] as [number, number],
  labelBgBorderRadius: 4,
});

// ---------------------------------------------------------------------------
// Vista principal
// ---------------------------------------------------------------------------

export function LinkMapView({
  addons,
  airports = [],
}: {
  addons: AddonItem[];
  airports?: CommunityPackage[];
}) {
  const pushToast = useToastStore((s) => s.push);
  const [links, setLinks] = useState<AddonLink[]>([]);
  const [findActive, setFindActive] = useState(1);
  const [positions, setPositions] = useState<Map<string, AddonNodePosition>>(
    new Map(),
  );
  const [loaded, setLoaded] = useState(false);
  const [manageOpen, setManageOpen] = useState(false);
  // (05/11) Línea manual elegida en el lienzo y enlace que se abre para editar.
  const [pickedLinkId, setPickedLinkId] = useState<number | null>(null);
  const [editLinkId, setEditLinkId] = useState<number | null>(null);
  const [addOpen, setAddOpen] = useState(false);
  const [addQuery, setAddQuery] = useState("");
  const [findQuery, setFindQuery] = useState("");
  // (v5.0.0) Aeropuerto cuyo modal de rendimiento (FPS) está abierto —
  // exclusivo del Link Map: se abre al hacer clic en su card.
  const [perfPkg, setPerfPkg] = useState<CommunityPackage | null>(null);
  // (v6.1) Detalle del paquete (con sus liveries) al clicar un nodo addon.
  const [detailPkg, setDetailPkg] = useState<CommunityPackage | null>(null);
  const flowRef = useRef<ReactFlowInstance<FlowNode, Edge> | null>(null);

  const byFolder = useMemo(() => {
    const m = new Map<string, AddonItem>();
    for (const item of addons) m.set(item.p.folderName, item);
    return m;
  }, [addons]);

  const reloadGraph = useCallback(async () => {
    try {
      const [ls, ps] = await Promise.all([
        api.listAddonLinks(),
        api.listAddonNodePositions(),
      ]);
      setLinks(ls);
      useDispatchStore.setState({ links: ls });
      setPositions(new Map(ps.map((p) => [p.folderName, p])));
      setLoaded(true);
    } catch (e) {
      pushToast({
        kind: "error",
        title: t("linkmap.load_error"),
        message: String(e),
      });
    }
  }, [pushToast]);

  useEffect(() => {
    void reloadGraph();
  }, [reloadGraph]);

  // (v5.0.0) Badge "optimizable": carga los que YA tienen config; el
  // escáner masivo (botón) baja la nota de SceneryAddons para el resto.
  const ensurePerf = usePerfStore((s) => s.ensure);
  const scanAllFromSource = usePerfStore((s) => s.scanAllFromSource);
  const perfScanning = usePerfStore((s) => s.scanning);
  useEffect(() => {
    if (airports.length === 0) return;
    void ensurePerf(
      airports.map((ap) => ({
        folderName: ap.folderName,
        installPath: ap.installPath,
      })),
    );
  }, [airports, ensurePerf]);

  const scanFps = async () => {
    const res = await scanAllFromSource(
      airports.map((ap) => ({
        folderName: ap.folderName,
        installPath: ap.installPath,
        icao: ap.icao,
        creator: ap.creator,
      })),
    );
    pushToast({
      kind: "success",
      title: t("perf.scan_done", {
        found: String(res.found),
        total: String(res.total),
      }),
      ttlMs: 4500,
    });
  };

  // (v4.28.0) Membresía del lienzo: TODOS los addons del inventario
  // — el usuario pidió que el Link Map muestre todo, no solo lo
  // linkeado. Antes solo aparecían los que estaban en algún link o
  // tenían posición guardada.
  const members = useMemo(
    () => addons.map((a) => a.p.folderName),
    [addons],
  );

  const visibleLinks = useMemo(
    () =>
      links.filter(
        (l) => byFolder.has(l.sourceFolder) && byFolder.has(l.targetFolder),
      ),
    [links, byFolder],
  );

  const [nodes, setNodes, onNodesChange] = useNodesState<FlowNode>([]);
  const [edges, setEdges, onEdgesChange] = useEdgesState<Edge>([]);

  // (v5.0.0) Zona de aeropuertos: clusters compactos por CONTINENTE
  // (grilla de pocas columnas + cabecera con rótulo) apilados en una
  // franja a la DERECHA de los addons, físicamente aislada de los
  // flujos de aviones/liveries. No se persisten (siempre auto-ordenados).
  const airportLayout = useMemo(() => layoutAirportZone(airports), [airports]);

  // Reconstruye nodos/aristas cuando cambian membresía, links o el
  // inventario (un toggle refresca `enabled` dentro de data.pkg).
  // Posición: DB → posición actual en el lienzo → dagre.
  useEffect(() => {
    if (!loaded) return;
    setNodes((current) => {
      const currentPos = new Map(current.map((n) => [n.id, n.position]));
      const dagrePos = layoutWithDagre(
        members.filter((m) => !positions.has(m) && !currentPos.has(m)),
        members,
        visibleLinks,
        byFolder,
      );
      const addonNodes: FlowNode[] = members.map((folder) => {
        const item = byFolder.get(folder)!;
        const pos =
          positions.get(folder) ??
          (currentPos.get(folder)
            ? { folderName: folder, ...currentPos.get(folder)! }
            : null);
        const fallback = dagrePos.get(folder) ?? { x: 0, y: 0 };
        return {
          id: folder,
          type: "addon" as const,
          position: pos ? { x: pos.x, y: pos.y } : fallback,
          // Supr solo borra ARISTAS: la membresía se recalcula de
          // links+posiciones y un nodo "borrado" reaparecería en el
          // próximo rebuild — mejor no permitirlo.
          deletable: false,
          data: { pkg: item.p, derived: item.t },
        };
      });
      // (v5.0.0) Nodos de aeropuerto — clusters por continente a la
      // derecha, con sus cabeceras de región.
      const airportNodes: FlowNode[] = airports.map((ap) => {
        const p = airportLayout.positions.get(ap.folderName) ?? { x: 0, y: 0 };
        return {
          id: `airport:${ap.folderName}`,
          type: "airport" as const,
          position: { x: p.x, y: p.y },
          deletable: false,
          draggable: false,
          connectable: false,
          data: { pkg: ap },
        };
      });
      const headerNodes: FlowNode[] = airportLayout.headers.map((h) => ({
        id: h.id,
        type: "regionHeader" as const,
        position: { x: h.x, y: h.y },
        deletable: false,
        draggable: false,
        selectable: false,
        connectable: false,
        data: { label: h.label, count: h.count },
      }));
      return [...addonNodes, ...airportNodes, ...headerNodes];
    });
    setEdges(
      visibleLinks.map((l) => ({
        id: `${l.sourceFolder}->${l.targetFolder}`,
        source: l.sourceFolder,
        target: l.targetFolder,
        // (v5.0.0) smoothstep + trazo más fino y tenue: con cientos de
        // links las curvas rectas se cruzaban como ruido sobre las
        // tarjetas. Las ortogonales suaves leen mejor y van por debajo.
        type: "smoothstep",
        ...(l.conditions ? conditionEdge() : PLAIN_EDGE),
      })),
    );
  }, [loaded, members, visibleLinks, byFolder, positions, airports, airportLayout, setNodes, setEdges]);

  // Crear arista arrastrando verde → azul.
  const onConnect = useCallback(
    async (conn: Connection) => {
      if (!conn.source || !conn.target || conn.source === conn.target) return;
      try {
        await api.addAddonLink(conn.source, conn.target);
        await reloadGraph();
      } catch (e) {
        pushToast({
          kind: "error",
          title: t("linkmap.link_error"),
          message: String(e),
        });
      }
    },
    [reloadGraph, pushToast],
  );

  // (05/11) Un clic sigue seleccionando la línea para Supr; las manuales
  // enseñan además su condición.
  const onEdgeClick = useCallback(
    (_: unknown, edge: Edge) => {
      const link = links.find((l) => `${l.sourceFolder}->${l.targetFolder}` === edge.id);
      setPickedLinkId(link?.origin === "manual" ? link.id : null);
    },
    [links],
  );
  const pickedLink = links.find((l) => l.id === pickedLinkId) ?? null;

  // Borrar aristas seleccionadas (tecla Delete / Backspace).
  const onEdgesDelete = useCallback(
    async (deleted: Edge[]) => {
      try {
        for (const e of deleted) {
          await api.removeAddonLink(e.source, e.target);
        }
        await reloadGraph();
      } catch (e) {
        pushToast({
          kind: "error",
          title: t("linkmap.link_error"),
          message: String(e),
        });
      }
    },
    [reloadGraph, pushToast],
  );

  // Persistir posición al soltar el drag.
  const onNodeDragStop = useCallback(
    (_: unknown, node: FlowNode) => {
      // Los aeropuertos no se arrastran (draggable:false) ni se
      // persisten — solo addons.
      if (node.type !== "addon") return;
      const pos: AddonNodePosition = {
        folderName: node.id,
        x: node.position.x,
        y: node.position.y,
      };
      setPositions((prev) => new Map(prev).set(node.id, pos));
      void api.saveAddonNodePositions([pos]).catch(() => {});
    },
    [],
  );

  // (v5.0.0) Clic en una card de aeropuerto → abre su modal de
  // rendimiento (FPS). Exclusivo del Link Map. El toggle del nodo hace
  // stopPropagation, así que tocarlo NO abre el modal. Sólo se abre si el
  // aeropuerto es OPTIMIZABLE (tiene config); si no, queda bloqueado.
  const onNodeClick = useCallback((_: unknown, node: FlowNode) => {
    // (v6.1) Click en un addon (avión/livery pack) → abre su detalle, que
    // lista las liveries del pack con su matrícula.
    if (node.type === "addon") {
      setDetailPkg(node.data.pkg);
      return;
    }
    if (node.type !== "airport") return;
    if (!usePerfStore.getState().optimizable.has(node.data.pkg.folderName)) {
      return;
    }
    setPerfPkg(node.data.pkg);
  }, []);

  // "Add Item": añade un addon suelto al lienzo persistiendo una
  // posición cerca del centro actual del viewport.
  const addItem = async (folder: string) => {
    const inst = flowRef.current;
    let x = 0;
    let y = 0;
    if (inst) {
      const vp = inst.getViewport();
      // Centro del viewport en coordenadas del lienzo + jitter para
      // que múltiples adds no caigan apilados exactos.
      x = (-vp.x + 380) / vp.zoom + Math.random() * 60 - 30;
      y = (-vp.y + 200) / vp.zoom + Math.random() * 60 - 30;
    }
    const pos: AddonNodePosition = { folderName: folder, x, y };
    setPositions((prev) => new Map(prev).set(folder, pos));
    setAddOpen(false);
    setAddQuery("");
    await api.saveAddonNodePositions([pos]).catch(() => {});
  };

  // (v4.33.0) Auto-organizar: recalcula la posición de TODOS los nodos
  // de addon con el layout automático (clusters por marca) ignorando lo
  // que hubiera guardado, lo persiste y encuadra la cámara. El usuario
  // pidió no tener que arrastrar uno por uno.
  const autoArrange = async () => {
    const fresh = layoutWithDagre(members, members, visibleLinks, byFolder);
    const newPositions = new Map<string, AddonNodePosition>();
    for (const folder of members) {
      const p = fresh.get(folder);
      if (p) newPositions.set(folder, { folderName: folder, x: p.x, y: p.y });
    }
    setPositions(newPositions);
    setNodes((cur) =>
      cur.map((n) => {
        const p = fresh.get(n.id);
        return p ? { ...n, position: { x: p.x, y: p.y } } : n;
      }),
    );
    await api
      .saveAddonNodePositions([...newPositions.values()])
      .catch(() => {});
    setTimeout(
      () => flowRef.current?.fitView({ padding: 0.2, duration: 600 }),
      60,
    );
    pushToast({ kind: "success", title: t("linkmap.arranged"), ttlMs: 2500 });
  };

  // (v6.1) Auto-organizar al ABRIR si no hay ningún layout guardado: antes el
  // mapa salía desordenado y el usuario tenía que pulsar "Auto-arrange" cada
  // vez. Ahora la primera vez se ordena y se PERSISTE; las posiciones que el
  // usuario mueva después se guardan (UPSERT) y ya no se vuelve a reordenar
  // (todos los miembros tendrán posición), así su layout manual se respeta.
  const didInitialArrange = useRef(false);
  useEffect(() => {
    if (!loaded || didInitialArrange.current) return;
    if (members.length > 0 && positions.size === 0) {
      didInitialArrange.current = true;
      void autoArrange();
    }
    // autoArrange usa members/links/byFolder del scope actual; deps mínimas
    // para no re-disparar en bucle.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [loaded, members, positions]);

  // (v4.33.0) Find-in-page del lienzo: lista de nodos que matchean +
  // navegación prev/next que centra la cámara en cada uno.
  // (v5.0.0 N3) Ranking por relevancia: ICAO EXACTO primero, luego
  // nombre/título exacto, prefijos, y por último coincidencias parciales
  // (folder). Antes era un `includes` plano sin orden → "eham" podía
  // devolver SIKK (cuyo folder contenía "eham") antes que el EHAM real.
  const findMatches = useMemo(() => {
    const needle = findQuery.trim().toLowerCase();
    if (!needle) return [] as FlowNode[];
    const expanded = expandVendorQuery(needle);
    const score = (n: FlowNode): number => {
      if (n.type === "regionHeader") return Infinity;
      const pkg = n.data.pkg;
      const icao = (pkg.icao ?? "").toLowerCase();
      const title = pkg.title.toLowerCase();
      const name = (pkg.airportName ?? "").toLowerCase();
      const folder = n.id.toLowerCase();
      let best = Infinity;
      for (const term of expanded) {
        if (icao && icao === term) best = Math.min(best, 0);
        else if (icao && icao.startsWith(term)) best = Math.min(best, 1);
        if (name === term || title === term) best = Math.min(best, 1);
        if (name.startsWith(term) || title.startsWith(term))
          best = Math.min(best, 2);
        if (name.includes(term) || title.includes(term))
          best = Math.min(best, 3);
        if (folder.includes(term)) best = Math.min(best, 4);
      }
      return best;
    };
    return nodes
      .map((n) => ({ n, s: score(n) }))
      .filter((x) => Number.isFinite(x.s))
      .sort((a, b) => a.s - b.s)
      .map((x) => x.n);
  }, [findQuery, nodes]);

  // (v5.0.0) Resalta el nodo localizado con un pulso/glow ámbar para
  // ubicarlo de inmediato entre cientos de nodos. Sólo box-shadow (no
  // transform: React Flow usa transform para posicionar).
  const flashNode = useCallback(
    (id: string) => {
      setNodes((cur) =>
        cur.map((n) => (n.className ? { ...n, className: undefined } : n)),
      );
      requestAnimationFrame(() => {
        setNodes((cur) =>
          cur.map((n) => (n.id === id ? { ...n, className: "rf-focus-pulse" } : n)),
        );
      });
      window.setTimeout(() => {
        setNodes((cur) =>
          cur.map((n) =>
            n.className === "rf-focus-pulse" ? { ...n, className: undefined } : n,
          ),
        );
      }, 1700);
    },
    [setNodes],
  );

  const centerOnNode = useCallback(
    (n: FlowNode) => {
      if (!flowRef.current) return;
      flowRef.current.setCenter(
        n.position.x + NODE_W / 2,
        n.position.y + NODE_H / 2,
        { zoom: 1.1, duration: 500 },
      );
      flashNode(n.id);
    },
    [flashNode],
  );

  const stepFind = (delta: number) => {
    const total = findMatches.length;
    if (total === 0) return;
    const next = ((findActive - 1 + delta + total) % total) + 1;
    setFindActive(next);
    centerOnNode(findMatches[next - 1]);
  };

  // Al cambiar la query, resetea al primer match y centra en el MEJOR
  // resultado (mismo ranking que findMatches — ICAO exacto primero).
  const onFindChange = (q: string) => {
    setFindQuery(q);
    setFindActive(1);
    const needle = q.trim().toLowerCase();
    if (!needle) return;
    const expanded = expandVendorQuery(needle);
    let best: FlowNode | null = null;
    let bestScore = Infinity;
    for (const n of nodes) {
      if (n.type === "regionHeader") continue;
      const pkg = n.data.pkg;
      const icao = (pkg.icao ?? "").toLowerCase();
      const title = pkg.title.toLowerCase();
      const name = (pkg.airportName ?? "").toLowerCase();
      const folder = n.id.toLowerCase();
      let s = Infinity;
      for (const term of expanded) {
        if (icao && icao === term) s = Math.min(s, 0);
        else if (icao && icao.startsWith(term)) s = Math.min(s, 1);
        if (name === term || title === term) s = Math.min(s, 1);
        if (name.startsWith(term) || title.startsWith(term)) s = Math.min(s, 2);
        if (name.includes(term) || title.includes(term)) s = Math.min(s, 3);
        if (folder.includes(term)) s = Math.min(s, 4);
      }
      if (s < bestScore) {
        bestScore = s;
        best = n;
      }
    }
    if (best) centerOnNode(best);
  };

  const addCandidates = useMemo(() => {
    const onCanvas = new Set(members);
    const q = addQuery.trim().toLowerCase();
    return addons
      .filter(({ p }) => !onCanvas.has(p.folderName))
      .filter(
        ({ p }) =>
          !q ||
          p.title.toLowerCase().includes(q) ||
          p.folderName.toLowerCase().includes(q),
      )
      .slice(0, 30);
  }, [addons, members, addQuery]);

  return (
    // (v4.27.0) Pantalla casi completa — antes el lienzo quedaba con
    // ~480px y tocaba dar zoom + arrastrar para ver todo. Ahora el
    // contenedor llena el viewport descontando el header + nav
    // sticky + métricas + chips de vista (~10rem).
    <div className="relative h-full min-h-[560px] overflow-hidden rounded-2xl border border-sf-border bg-sf-bg/60">
      {/* Barra superior del lienzo — contadores + acciones. */}
      <div className="absolute left-3 top-3 z-10 flex items-center gap-2">
        <span className="inline-flex items-center gap-1.5 rounded-md bg-slate-950/80 px-2.5 py-1.5 text-[11px] text-sf-text/90 ring-1 ring-sf-border backdrop-blur">
          <GitBranch className="h-3 w-3 text-amber-300" />
          <b className="tabular-nums text-sf-text">{members.length}</b>
          {t("linkmap.addons_label")}
          <span className="text-sf-muted/70">·</span>
          <b className="tabular-nums text-sf-text">{visibleLinks.length}</b>
          {t("linkmap.links_label")}
        </span>
      </div>

      {/* (v4.33.0) Find-in-page del lienzo: contador + flechas que
          centran cada nodo coincidente. */}
      <div className="absolute left-1/2 top-3 z-10 -translate-x-1/2">
        <FindSearch
          value={findQuery}
          onChange={onFindChange}
          total={findMatches.length}
          active={findMatches.length === 0 ? 0 : findActive}
          onPrev={() => stepFind(-1)}
          onNext={() => stepFind(1)}
          onClose={() => onFindChange("")}
          placeholder={t("linkmap.find_placeholder")}
        />
      </div>

      <div className="absolute right-3 top-3 z-10 flex items-center gap-2">
        {/* (v5.0.0) Escáner de FPS: baja la nota "Optional Configuration"
            de SceneryAddons para todos los aeropuertos instalados y marca
            (badge) los que sí tienen optimización. */}
        <button
          onClick={() => void scanFps()}
          disabled={perfScanning || airports.length === 0}
          title={t("perf.scan_hint")}
          className="inline-flex items-center gap-1.5 rounded-lg bg-violet-600 px-2.5 py-1.5 text-[11px] font-semibold text-violet-50 shadow-md shadow-violet-600/20 hover:bg-violet-500 disabled:opacity-50"
        >
          {perfScanning ? (
            <Loader2 className="h-3 w-3 animate-spin" />
          ) : (
            <Gauge className="h-3 w-3" />
          )}
          {perfScanning ? t("perf.scanning") : t("perf.scan_button")}
        </button>
        {/* (v4.33.0) Auto-organizar: reposiciona TODOS los nodos con el
            layout automático. El usuario no mueve uno por uno. */}
        <button
          onClick={() => void autoArrange()}
          title={t("linkmap.auto_arrange")}
          className="inline-flex items-center gap-1.5 rounded-lg bg-sf-border px-2.5 py-1.5 text-[11px] font-semibold text-sf-text shadow-md hover:bg-slate-600"
        >
          <LayoutGrid className="h-3 w-3" />
          {t("linkmap.auto_arrange")}
        </button>
        <button
          onClick={() => setManageOpen(true)}
          className="inline-flex items-center gap-1.5 rounded-lg bg-amber-500 px-2.5 py-1.5 text-[11px] font-semibold text-amber-950 shadow-md shadow-amber-500/20 hover:bg-amber-400"
        >
          <Link2 className="h-3 w-3" />
          {t("linkmap.manage_links")}
        </button>
        <button
          onClick={() => setAddOpen((v) => !v)}
          className="inline-flex items-center gap-1.5 rounded-lg bg-emerald-500 px-2.5 py-1.5 text-[11px] font-semibold text-emerald-950 shadow-md shadow-emerald-500/20 hover:bg-emerald-400"
        >
          <Plus className="h-3 w-3" />
          {t("linkmap.add_item")}
        </button>
      </div>

      {/* Popover "Add Item" — addons fuera del lienzo, con buscador. */}
      {addOpen && (
        <div className="absolute right-3 top-12 z-20 w-72 overflow-hidden rounded-xl border border-sf-border bg-sf-bg shadow-2xl ring-1 ring-sf-border">
          <div className="flex items-center gap-2 border-b border-sf-border px-3 py-2">
            <Search className="h-3 w-3 shrink-0 text-sf-muted" />
            <input
              autoFocus
              value={addQuery}
              onChange={(e) => setAddQuery(e.target.value)}
              placeholder={t("linkmap.add_placeholder")}
              className="w-full bg-transparent text-[11px] text-sf-text placeholder:text-sf-muted/70 focus:outline-none"
            />
            <button aria-label={t("common.close")}
              onClick={() => setAddOpen(false)}
              className="rounded p-0.5 text-sf-muted hover:bg-sf-raised hover:text-sf-text"
            >
              <X className="h-3 w-3" />
            </button>
          </div>
          <ul className="max-h-72 overflow-y-auto py-1">
            {addCandidates.length === 0 ? (
              <li className="px-3 py-4 text-center text-[11px] text-sf-muted/70">
                {t("linkmap.add_empty")}
              </li>
            ) : (
              addCandidates.map(({ p, t: ty }) => (
                <li key={p.folderName}>
                  <button
                    onClick={() => void addItem(p.folderName)}
                    className="flex w-full items-center gap-2 px-3 py-1.5 text-left hover:bg-sf-raised"
                  >
                    <span className="shrink-0 text-sf-muted">
                      {nodeTypeIcon(ty, "h-3 w-3")}
                    </span>
                    <span className="min-w-0 flex-1 truncate text-[11px] text-sf-text">
                      {p.title}
                    </span>
                  </button>
                </li>
              ))
            )}
          </ul>
        </div>
      )}

      {/* Lienzo React Flow. */}
      <ReactFlow
        nodes={nodes}
        edges={edges}
        nodeTypes={NODE_TYPES}
        onNodesChange={onNodesChange}
        onEdgesChange={onEdgesChange}
        onConnect={onConnect}
        onEdgesDelete={onEdgesDelete}
        onNodeDragStop={onNodeDragStop}
        onNodeClick={onNodeClick}
        onEdgeClick={onEdgeClick}
        onPaneClick={() => setPickedLinkId(null)}
        onInit={(inst) => {
          flowRef.current = inst;
        }}
        fitView
        fitViewOptions={{ padding: 0.25, maxZoom: 1 }}
        minZoom={0.2}
        maxZoom={2}
        proOptions={{ hideAttribution: true }}
        deleteKeyCode={["Delete", "Backspace"]}
        nodesConnectable
        colorMode="dark"
      >
        <Background
          variant={BackgroundVariant.Dots}
          gap={22}
          size={1.5}
          color="#2c2c2e"
        />
        <Controls position="bottom-left" showInteractive={false} />
      </ReactFlow>

      {/* Estado vacío — guía rápida. */}
      {loaded && members.length === 0 && (
        <div className="pointer-events-none absolute inset-0 z-10 flex items-center justify-center">
          <div className="pointer-events-auto max-w-sm rounded-xl border border-sf-border bg-sf-bg/90 p-5 text-center backdrop-blur">
            <GitBranch className="mx-auto mb-2 h-7 w-7 text-amber-400" />
            <p className="text-sm font-semibold text-sf-text">
              {t("linkmap.empty.title")}
            </p>
            <p className="mt-1.5 text-xs text-sf-muted">
              {t("linkmap.empty.body")}
            </p>
            <button
              onClick={() => setAddOpen(true)}
              className="mt-3 inline-flex items-center gap-1.5 rounded-lg bg-emerald-500 px-3 py-1.5 text-xs font-semibold text-emerald-950 hover:bg-emerald-400"
            >
              <Plus className="h-3.5 w-3.5" />
              {t("linkmap.add_item")}
            </button>
          </div>
        </div>
      )}

      {pickedLink && (
        <div className="absolute bottom-12 left-1/2 z-10 flex max-w-[min(560px,80%)] -translate-x-1/2 items-center gap-2 rounded-lg border border-sf-border bg-sf-surface px-3 py-1.5 text-[11px] text-sf-text shadow-lg">
          <span className="min-w-0 truncate">
            {pickedLink.conditions ? conditionsText(pickedLink.conditions) : t("linkmap.cond.none")}
          </span>
          <button
            onClick={() => {
              setEditLinkId(pickedLink.id);
              setManageOpen(true);
            }}
            className="inline-flex shrink-0 items-center gap-1 rounded-md bg-violet-500 px-2 py-1 font-semibold text-white hover:bg-violet-400"
          >
            <Filter className="h-3 w-3" />
            {t("linkmap.cond.edit")}
          </button>
        </div>
      )}

      {/* Hint de conexión, abajo al centro (estilo barra de atajos). */}
      <div className="pointer-events-none absolute bottom-3 left-1/2 z-10 -translate-x-1/2 rounded-md bg-slate-950/80 px-3 py-1 text-[10px] text-sf-muted ring-1 ring-sf-border backdrop-blur">
        {t("linkmap.hint")}
      </div>

      {manageOpen && (
        <ManageLinksModal
          links={links}
          addons={addons}
          byFolder={byFolder}
          editId={editLinkId}
          onChanged={reloadGraph}
          onClose={() => {
            setManageOpen(false);
            setEditLinkId(null);
          }}
        />
      )}

      {/* (v5.0.0) Modal de Rendimiento (FPS) — exclusivo del Link Map,
          al hacer clic en una card de aeropuerto. */}
      {perfPkg && (
        <PerformanceModal pkg={perfPkg} onClose={() => setPerfPkg(null)} />
      )}
      {detailPkg && (
        <PackageDetailModal
          pkg={detailPkg}
          update={null}
          onClose={() => setDetailPkg(null)}
        />
      )}
    </div>
  );
}

// ---------------------------------------------------------------------------
// Modal "Manage Links"
// ---------------------------------------------------------------------------

function ManageLinksModal({
  links,
  addons,
  byFolder,
  editId,
  onChanged,
  onClose,
}: {
  links: AddonLink[];
  addons: AddonItem[];
  byFolder: Map<string, AddonItem>;
  /** (05/11) Enlace que se abre con su condición a la vista. */
  editId: number | null;
  onChanged: () => Promise<void>;
  onClose: () => void;
}) {
  useEscapeLayer(() => onClose());
  const pushToast = useToastStore((s) => s.push);
  const [source, setSource] = useState("");
  const [target, setTarget] = useState("");
  const [busy, setBusy] = useState(false);
  const [editing, setEditing] = useState(editId);
  const editingRow = useRef<HTMLLIElement | null>(null);
  useEffect(() => {
    editingRow.current?.scrollIntoView({ block: "center" });
  }, []);

  const sorted = useMemo(
    () =>
      [...addons].sort((a, b) => a.p.title.localeCompare(b.p.title)),
    [addons],
  );

  const titleOf = (folder: string) =>
    byFolder.get(folder)?.p.title ?? folder;

  // (05/11) Primero los manuales: son los que se pueden editar.
  const listed = useMemo(
    () => [...links].sort((a, b) => Number(a.origin === "auto") - Number(b.origin === "auto")),
    [links],
  );

  const addLink = async () => {
    if (!source || !target || source === target) return;
    setBusy(true);
    try {
      await api.addAddonLink(source, target);
      await onChanged();
      setSource("");
      setTarget("");
    } catch (e) {
      pushToast({
        kind: "error",
        title: t("linkmap.link_error"),
        message: String(e),
      });
    } finally {
      setBusy(false);
    }
  };

  const removeLink = async (l: AddonLink) => {
    setBusy(true);
    try {
      await api.removeAddonLink(l.sourceFolder, l.targetFolder);
      await onChanged();
    } catch (e) {
      pushToast({
        kind: "error",
        title: t("linkmap.link_error"),
        message: String(e),
      });
    } finally {
      setBusy(false);
    }
  };

  return (
    <div role="dialog" aria-modal="true"
      className="fixed inset-0 z-50 flex items-center justify-center bg-slate-950/70 backdrop-blur-sm"
      onClick={onClose}
    >
      <div
        onClick={(e) => e.stopPropagation()}
        className="flex max-h-[min(640px,calc(100vh-4rem))] w-[min(620px,calc(100vw-2rem))] flex-col overflow-hidden rounded-2xl border border-sf-border bg-sf-bg shadow-2xl ring-1 ring-sf-border"
      >
        <header className="flex items-center justify-between border-b border-sf-border px-5 py-3">
          <h3 className="inline-flex items-center gap-2 text-sm font-semibold text-amber-200">
            <Link2 className="h-4 w-4" />
            {t("linkmap.modal.title")}
          </h3>
          <button aria-label={t("common.close")}
            onClick={onClose}
            className="rounded-md p-1 text-sf-muted hover:bg-sf-raised hover:text-sf-text"
          >
            <X className="h-4 w-4" />
          </button>
        </header>

        {/* Form de creación: source (base) → target (dependiente). */}
        <div className="grid grid-cols-[1fr_auto_1fr_auto] items-center gap-2 border-b border-sf-border px-5 py-3">
          <select
            value={source}
            onChange={(e) => setSource(e.target.value)}
            className="w-full rounded-md border border-sf-border bg-sf-surface px-2 py-1.5 text-[11px] text-sf-text focus:border-amber-500/40 focus:outline-none"
          >
            <option value="">{t("linkmap.modal.source_placeholder")}</option>
            {sorted.map(({ p }) => (
              <option key={p.folderName} value={p.folderName}>
                {p.title}
              </option>
            ))}
          </select>
          <span className="text-amber-400">→</span>
          <select
            value={target}
            onChange={(e) => setTarget(e.target.value)}
            className="w-full rounded-md border border-sf-border bg-sf-surface px-2 py-1.5 text-[11px] text-sf-text focus:border-amber-500/40 focus:outline-none"
          >
            <option value="">{t("linkmap.modal.target_placeholder")}</option>
            {sorted.map(({ p }) => (
              <option key={p.folderName} value={p.folderName}>
                {p.title}
              </option>
            ))}
          </select>
          <button
            onClick={() => void addLink()}
            disabled={busy || !source || !target || source === target}
            className="inline-flex items-center gap-1 rounded-md bg-emerald-500 px-2.5 py-1.5 text-[11px] font-semibold text-emerald-950 hover:bg-emerald-400 disabled:opacity-50"
          >
            <Plus className="h-3 w-3" />
            {t("linkmap.modal.add")}
          </button>
        </div>

        <div className="min-h-0 flex-1 overflow-y-auto px-5 py-3">
          {links.length === 0 ? (
            <p className="py-6 text-center text-xs text-sf-muted">
              {t("linkmap.modal.no_links")}
            </p>
          ) : (
            <ul className="space-y-1.5">
              {listed.map((l) => (
                <li
                  key={l.id}
                  ref={l.id === editId ? editingRow : undefined}
                  className="rounded-lg border border-sf-border bg-sf-surface px-3 py-2"
                >
                  <div className="flex items-center gap-2">
                    <span className="min-w-0 flex-1 truncate text-[11px] text-sf-text" title={l.sourceFolder}>
                      {titleOf(l.sourceFolder)}
                    </span>
                    <span className="shrink-0 text-amber-400">→</span>
                    <span className="min-w-0 flex-1 truncate text-[11px] text-sf-text" title={l.targetFolder}>
                      {titleOf(l.targetFolder)}
                    </span>
                    <span
                      className={`shrink-0 rounded px-1.5 py-0.5 text-[10px] font-semibold uppercase tracking-wide ${
                        l.origin === "auto"
                          ? "bg-sky-500/15 text-sky-300 ring-1 ring-sky-500/30"
                          : "bg-violet-500/15 text-violet-300 ring-1 ring-violet-500/30"
                      }`}
                    >
                      {l.origin === "auto"
                        ? t("linkmap.modal.origin_auto")
                        : t("linkmap.modal.origin_manual")}
                    </span>
                    {l.origin === "manual" && (
                      <button
                        onClick={() => setEditing(editing === l.id ? null : l.id)}
                        aria-expanded={editing === l.id}
                        title={t("linkmap.cond.edit")}
                        className={`shrink-0 rounded p-1 hover:bg-violet-500/15 hover:text-violet-300 ${
                          l.conditions ? "text-violet-300" : "text-sf-muted"
                        }`}
                      >
                        <Filter className="h-3 w-3" />
                      </button>
                    )}
                    <button
                      onClick={() => void removeLink(l)}
                      disabled={busy}
                      title={t("linkmap.modal.delete")}
                      className="shrink-0 rounded p-1 text-sf-muted hover:bg-rose-500/15 hover:text-rose-300 disabled:opacity-50"
                    >
                      <Trash2 className="h-3 w-3" />
                    </button>
                  </div>
                  {l.conditions && editing !== l.id && (
                    <p className="mt-1 truncate text-[11px] text-violet-300" title={conditionsText(l.conditions)}>
                      {conditionsText(l.conditions)}
                    </p>
                  )}
                  {editing === l.id && (
                    <LinkConditionEditor
                      link={l}
                      onSaved={async () => {
                        await onChanged();
                        setEditing(null);
                      }}
                      onCancel={() => setEditing(null)}
                    />
                  )}
                </li>
              ))}
            </ul>
          )}
        </div>
      </div>
    </div>
  );
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/** (v4.28.0) Clasifica un nodo por marca para el layout del Link Map.
 *  - Airbus → bucket izquierdo
 *  - Boeing → bucket derecho
 *  - Otros aviones (CRJ, ATR, Embraer, MD, Cessna…) → bucket central
 *  - Resto (sound packs, utilities, mods sin avión) → bucket "misc"
 *    abajo. */
// --- Zona de aeropuertos (v5.0.0) -----------------------------------------
// Clusters compactos por CONTINENTE en vez de una columna por región (que
// generaba columnas larguísimas con 271 addons). Cada cluster es una
// grilla de pocas columnas con una cabecera de rótulo, apilados
// verticalmente y desplazados a la derecha para aislarse de los aviones.

const AP_COL_W = 200; // 180 (card) + gap
const AP_ROW_H = 104;
const AP_HEADER_H = 54;
const AP_CLUSTER_GAP = 76;
// X base de la zona de aeropuertos: a la derecha de los 3 buckets de
// aviones (Airbus|Otros|Boeing ≈ 2550) + margen amplio de separación.
const AIRPORT_X_BASE = 3200;

// Orden de continentes (oeste→este aprox.) para apilar los clusters.
const CONTINENT_ORDER: Continent[] = [
  "north_america",
  "central_america",
  "caribbean",
  "south_america",
  "europe",
  "africa",
  "middle_east",
  "asia",
  "oceania",
  "other",
];

interface AirportZoneLayout {
  positions: Map<string, { x: number; y: number }>;
  headers: { id: string; label: string; count: number; x: number; y: number }[];
}

/** (v5.0.0) Reparte los aeropuertos en clusters por continente: cada
 *  cluster es una grilla de pocas columnas con su cabecera. Devuelve las
 *  posiciones + descriptores de cabecera. Standalone, sin relación con
 *  los addons. */
function layoutAirportZone(airports: CommunityPackage[]): AirportZoneLayout {
  const positions = new Map<string, { x: number; y: number }>();
  const headers: AirportZoneLayout["headers"] = [];

  const byCont = new Map<Continent, CommunityPackage[]>();
  for (const ap of airports) {
    const cont = airportRegion(ap.icao).continent;
    if (!byCont.has(cont)) byCont.set(cont, []);
    byCont.get(cont)!.push(ap);
  }

  let y = 0;
  for (const cont of CONTINENT_ORDER) {
    const list = byCont.get(cont);
    if (!list || list.length === 0) continue;
    list.sort((a, b) => (a.icao ?? "").localeCompare(b.icao ?? ""));
    // Pocas columnas → clusters cuadrados/compactos, no tiras largas.
    const cols = Math.min(6, Math.max(3, Math.ceil(Math.sqrt(list.length))));
    headers.push({
      id: `hdr:${cont}`,
      label: continentLabel(cont),
      count: list.length,
      x: AIRPORT_X_BASE,
      y,
    });
    const gridTop = y + AP_HEADER_H;
    list.forEach((ap, i) => {
      positions.set(ap.folderName, {
        x: AIRPORT_X_BASE + (i % cols) * AP_COL_W,
        y: gridTop + Math.floor(i / cols) * AP_ROW_H,
      });
    });
    const rows = Math.ceil(list.length / cols);
    y = gridTop + rows * AP_ROW_H + AP_CLUSTER_GAP;
  }
  return { positions, headers };
}

function brandOf(item: AddonItem): "airbus" | "boeing" | "other" | "misc" {
  const hay = `${item.p.title} ${item.p.folderName}`.toLowerCase();
  // Airbus: A3xx + A32NX/A380X.
  if (/\b(airbus|a3(?:1[89]|2[01]|30|40|50|80)|a32nx|a380x)\b/.test(hay)) {
    return "airbus";
  }
  // Boeing: 7xx + dreamliner + B7xx.
  if (/\b(boeing|7[3-9][0-9](?:[\s-]?(?:max|er|lr|f))?|b73[6-9]|b74[78]|b75[7]|b76[7]|b77[7]|b78[7]|dreamliner|salty\s*747)\b/.test(hay)) {
    return "boeing";
  }
  // Otros aviones reales.
  if (
    item.t === "AIRCRAFT" ||
    item.t === "LIVERY" ||
    /\b(crj|atr|embraer|md-?\d+|cessna|piper|king\s*air|tbm|c1?7[2358]|c20[8]|dh[c]?-?8|q400|cj4|airliner|aircraft|airplane|jet)\b/.test(hay)
  ) {
    return "other";
  }
  return "misc";
}

/** Layout en 4 buckets verticales (Airbus | Otros | Boeing | Misc).
 *  Cada bucket organiza internamente sus nodos con dagre LR — así un
 *  avión + sus liveries siguen apareciendo como cluster horizontal,
 *  pero distintos aviones se apilan verticalmente DENTRO de su marca.
 *  Buckets dispuestos lado a lado con offsets X grandes para que no
 *  se solapen. */
function layoutWithDagre(
  unpositioned: string[],
  allMembers: string[],
  links: AddonLink[],
  byFolder: Map<string, AddonItem>,
): Map<string, { x: number; y: number }> {
  const out = new Map<string, { x: number; y: number }>();
  if (unpositioned.length === 0) return out;

  // Para evaluar la marca de un livery enlazado, usamos la marca del
  // padre (el aircraft base) — así "PMDG 777 (PMDG772)" va al lado
  // derecho con su avión Boeing.
  const parentOf: Map<string, string> = new Map();
  for (const l of links) {
    parentOf.set(l.targetFolder, l.sourceFolder);
  }
  const brandFor = (folder: string): "airbus" | "boeing" | "other" | "misc" => {
    const item = byFolder.get(folder);
    if (!item) return "misc";
    const direct = brandOf(item);
    if (direct !== "misc" && direct !== "other") return direct;
    // Si el direct es "other" o "misc" pero el padre es Boeing/Airbus,
    // hereda la marca del padre.
    const parent = parentOf.get(folder);
    if (parent) {
      const parentItem = byFolder.get(parent);
      if (parentItem) {
        const parentBrand = brandOf(parentItem);
        if (parentBrand !== "misc") return parentBrand;
      }
    }
    return direct;
  };

  // Buckets disjuntos por marca.
  const buckets: Record<string, string[]> = {
    airbus: [],
    other: [],
    boeing: [],
    misc: [],
  };
  for (const m of allMembers) {
    buckets[brandFor(m)].push(m);
  }

  // X base de cada bucket (gap horizontal generoso para que liveries
  // de Boeing no choquen con las de Airbus).
  const BUCKET_W = 850;
  const offsets: Record<string, number> = {
    airbus: 0,
    other: BUCKET_W,
    boeing: BUCKET_W * 2,
    misc: 0, // se coloca debajo de todos
  };

  let maxBucketY = 0;
  for (const bucket of ["airbus", "other", "boeing"] as const) {
    const folders = buckets[bucket];
    if (folders.length === 0) continue;

    const g = new dagre.graphlib.Graph();
    g.setGraph({ rankdir: "LR", nodesep: 26, ranksep: 90, marginx: 12, marginy: 12 });
    g.setDefaultEdgeLabel(() => ({}));
    const folderSet = new Set(folders);
    for (const f of folders) g.setNode(f, { width: NODE_W, height: NODE_H });
    for (const l of links) {
      if (folderSet.has(l.sourceFolder) && folderSet.has(l.targetFolder)) {
        g.setEdge(l.sourceFolder, l.targetFolder);
      }
    }
    dagre.layout(g);
    for (const f of folders) {
      const n = g.node(f);
      if (!n) continue;
      const x = offsets[bucket] + n.x - NODE_W / 2;
      const y = n.y - NODE_H / 2;
      maxBucketY = Math.max(maxBucketY, y + NODE_H);
      if (unpositioned.includes(f)) {
        out.set(f, { x, y });
      }
    }
  }

  // Bucket misc: grilla ancha debajo de los 3 buckets de aviones.
  const misc = buckets.misc;
  if (misc.length > 0) {
    const cols = Math.max(8, Math.min(24, Math.ceil(Math.sqrt(misc.length * 4))));
    const gapX = NODE_W + 26;
    const gapY = NODE_H + 26;
    const startY = maxBucketY + 120;
    misc.forEach((m, i) => {
      if (unpositioned.includes(m)) {
        out.set(m, {
          x: (i % cols) * gapX,
          y: startY + Math.floor(i / cols) * gapY,
        });
      }
    });
  }
  return out;
}

function nodeTypeIcon(t: DerivedType, className = "h-6 w-6"): React.ReactNode {
  switch (t) {
    case "AIRCRAFT":
      return <Plane className={className} />;
    case "LIVERY":
      return <Palette className={className} />;
    case "INSTRUMENT":
      return <Cog className={className} />;
    case "MISC":
      return <Music className={className} />;
    default:
      return <HelpCircle className={className} />;
  }
}

function nodeBadgeLabel(t: DerivedType): string {
  switch (t) {
    case "AIRCRAFT":
      return "ACFT";
    case "LIVERY":
      return "LIVERY";
    case "INSTRUMENT":
      return "UTIL";
    case "MISC":
      return "MISC";
    default:
      return "?";
  }
}

function nodeBadgeClass(t: DerivedType): string {
  const base =
    "absolute left-1.5 top-1.5 rounded px-1 py-0.5 text-[8px] font-bold uppercase tracking-wide backdrop-blur";
  switch (t) {
    case "AIRCRAFT":
      return `${base} bg-violet-500/80 text-violet-50`;
    case "LIVERY":
      return `${base} bg-sky-500/80 text-sky-50`;
    case "INSTRUMENT":
      return `${base} bg-fuchsia-500/80 text-fuchsia-50`;
    case "MISC":
      return `${base} bg-amber-500/80 text-amber-950`;
    default:
      return `${base} bg-slate-700/80 text-sf-text`;
  }
}


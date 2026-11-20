import { create } from "zustand";
import { api } from "../lib/tauri";
import type { Addon } from "../lib/types";

/**
 * (v6.2.26 / R3) Radar of NEW sceneries in the catalog. (26/10) And of what is
 * new on AeroHub and Simplaza (aircraft, sceneries, utilities…), each
 * catalog with its own "seen" mark.
 *
 * On startup (and on demand) it browses the first page of SceneryAddons
 * and compares the publication dates with a local marker: the addons
 * published AFTER the last time the user "saw the news"
 * are fresh. It respects the preferred MSFS version (2020/2024) by filtering
 * on the `simulator` field.
 *
 * We persist two things in localStorage:
 *   · SEEN_KEY  — timestamp (ms) of the most recent addon already acknowledged.
 *   · DISMISS   — ids of manually hidden addons.
 *
 * On the FIRST startup (no marker) we do NOT flood: we set the marker
 * to the most recent seen and `fresh` stays empty. From then on, only what is
 * genuinely new appears.
 */

const SEEN_KEY = "simfleet.newscenery.seen_ms.v1";

/** (26/10) Catalogs the radar watches, each with its "seen" mark
 *  (SceneryAddons keeps the usual one). */
const RADAR_SOURCES: { id: string; seenKey: string }[] = [
  { id: "sceneryaddons", seenKey: SEEN_KEY },
  { id: "aerohub", seenKey: "simfleet.newcatalog.aerohub.seen_ms.v1" },
  { id: "simplaza", seenKey: "simfleet.newcatalog.simplaza.seen_ms.v1" },
];
const DISMISS_KEY = "simfleet.newscenery.dismissed.v1";
/** (26/10) The first time, AeroHub and Simplaza count the last week. */
const FIRST_LOOK_MS = 7 * 24 * 3600 * 1000;

function loadSeen(key: string): number | null {
  let raw: string | null = null;
  try {
    raw = localStorage.getItem(key);
  } catch {
    return null;
  }
  if (!raw) return null;
  const n = Number(raw);
  return Number.isFinite(n) ? n : null;
}
function saveSeen(key: string, ms: number) {
  try {
    localStorage.setItem(key, String(ms));
  } catch {
    /* ignore */
  }
}
function loadDismissed(): Set<string> {
  try {
    const raw = localStorage.getItem(DISMISS_KEY);
    return raw ? new Set(JSON.parse(raw) as string[]) : new Set();
  } catch {
    return new Set();
  }
}
function saveDismissed(s: Set<string>) {
  try {
    localStorage.setItem(DISMISS_KEY, JSON.stringify([...s]));
  } catch {
    /* ignore */
  }
}

/** Does the addon match the preferred MSFS version? The field comes
 *  as "MSFS 2020", "MSFS 2024" or "MSFS 2020/2024". With no preference
 *  (empty setting) → we accept everything. */
function matchesSimVersion(sim: string, pref: string): boolean {
  if (!pref) return true;
  const s = sim.toLowerCase();
  if (pref === "msfs2024") return s.includes("2024");
  // msfs2020: accepts explicit 2020 and the shared 2020/2024.
  return s.includes("2020");
}

function releasedMs(a: Addon): number | null {
  if (!a.releasedAt) return null;
  const ms = Date.parse(a.releasedAt);
  return Number.isFinite(ms) ? ms : null;
}

interface NewSceneryState {
  /** What is new from all catalogs, most recent first. */
  fresh: Addon[];
  loading: boolean;
  lastCheckedAt: number | null;
  /** Browses the catalogs and recomputes `fresh` respecting the version. */
  check: (simVersion: string) => Promise<void>;
  /** Marks everything current as seen → clears `fresh`. */
  acknowledgeAll: () => void;
  /** Hides a specific addon from the radar. */
  dismiss: (id: string) => void;
}

/** What is new in ONE catalog since its "seen" mark (it seeds it the first
 *  time, without flooding). */
async function freshIn(source: { id: string; seenKey: string }, simVersion: string, dismissed: Set<string>) {
  const page = await api.browseSource(source.id, 1);
  // (26/10) AeroHub and Simplaza already arrive filtered by the chosen MSFS (a
  // 2020 addon is valid in 2024); SceneryAddons, as always, here.
  const dated = page.addons
    .filter((a) => source.id !== "sceneryaddons" || matchesSimVersion(a.simulator, simVersion))
    .map((a) => ({ a, ms: releasedMs(a) }))
    .filter((x): x is { a: Addon; ms: number } => x.ms !== null)
    .sort((x, y) => y.ms - x.ms);
  if (dated.length === 0) return [];
  let seen = loadSeen(source.seenKey);
  if (seen === null) {
    // First startup: SceneryAddons seeds the marker at the newest
    // (without flooding); (26/10) AeroHub and Simplaza, at a week ago, so that
    // the first time you see the latest that came in.
    seen = source.id === "sceneryaddons" ? dated[0].ms : Date.now() - FIRST_LOOK_MS;
    saveSeen(source.seenKey, seen);
  }
  const mark = seen;
  return dated.filter((x) => x.ms > mark && !dismissed.has(x.a.id));
}

export const useNewSceneryStore = create<NewSceneryState>((set, get) => ({
  fresh: [],
  loading: false,
  lastCheckedAt: null,

  async check(simVersion) {
    if (get().loading) return;
    set({ loading: true });
    const dismissed = loadDismissed();
    // Each catalog on its own: if one fails, the others continue.
    const lists = await Promise.all(
      RADAR_SOURCES.map((src) =>
        freshIn(src, simVersion, dismissed).catch((e) => {
          console.warn(`newScenery.check(${src.id}) failed:`, e);
          return [];
        }),
      ),
    );
    const fresh = lists
      .flat()
      .sort((x, y) => y.ms - x.ms)
      .map((x) => x.a);
    set({ fresh, loading: false, lastCheckedAt: Date.now() });
  },

  acknowledgeAll() {
    const { fresh } = get();
    if (fresh.length === 0) return;
    // Each catalog's mark advances to the newest one seen from it.
    for (const src of RADAR_SOURCES) {
      const newest = fresh
        .filter((a) => a.source === src.id)
        .map((a) => releasedMs(a))
        .filter((n): n is number => n !== null);
      if (newest.length) saveSeen(src.seenKey, Math.max(...newest));
    }
    set({ fresh: [] });
  },

  dismiss(id) {
    const d = loadDismissed();
    d.add(id);
    saveDismissed(d);
    set((s) => ({ fresh: s.fresh.filter((a) => a.id !== id) }));
  },
}));

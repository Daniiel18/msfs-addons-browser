import { create } from "zustand";
import { api } from "../lib/tauri";
import { useCommunityStore } from "./useCommunityStore";
import { useSettingsStore } from "./useSettingsStore";

/**
 * (v6.2.20 · v6.2.23) "FPS Optimization" notices for the bell:
 *  · NEW scenery installed with optional objects → notice;
 *  · UPDATED scenery (the update reinstalls it and DELETES the applied
 *    optimizations) → re-optimize notice.
 * The click opens the performance modal (same as the Link Map's gear).
 *
 * Mechanics: persisted folder→version map. Unknown folder = newly installed;
 * different version = update (the .bgl files went back to default). In both
 * cases it scans with `perf_list_optimizable` and if it has options it notifies.
 * The first time it is SEEDED without notifying (what is already installed is not "new").
 */

const KNOWN_V1_KEY = "simfleet.fps.known.v1"; // legacy: array of folders
const KNOWN_V2_KEY = "simfleet.fps.known.v2"; // legado: folder → version (sin sim)
// (v7.2.4) "sim::folder" → packageVersion map. The key carries the SIM because the
// SAME airport has different versions in 2020 vs 2024; without separating it,
// switching simulators was read as an "update" and triggered re-optimize notices
// on EVERY sim switch / startup (reported bug).
const KNOWN_KEY = "simfleet.fps.known.v3";
const NOTICES_KEY = "simfleet.fps.notices.v1";

export interface FpsNotice {
  folderName: string;
  title: string;
  at: number;
  /** "installed" = new scenery · "updated" = an update reinstalled it. */
  reason: "installed" | "updated";
}

function loadJson<T>(key: string, fallback: T): T {
  try {
    const raw = localStorage.getItem(key);
    return raw ? (JSON.parse(raw) as T) : fallback;
  } catch {
    return fallback;
  }
}

function saveJson(key: string, value: unknown) {
  try {
    localStorage.setItem(key, JSON.stringify(value));
  } catch {
    /* ignore */
  }
}

interface FpsNoticesState {
  notices: FpsNotice[];
  dismiss: (folderName: string) => void;
  /** Subscribes the diff to the Community listing. Idempotent. */
  start: () => void;
}

let started = false;
let checking = false;

export const useFpsNoticesStore = create<FpsNoticesState>((set, get) => ({
  // Legacy notices (pre-v6.2.23) without `reason` → treated as "installed".
  notices: loadJson<FpsNotice[]>(NOTICES_KEY, []).map((n) => ({
    ...n,
    reason: n.reason ?? ("installed" as const),
  })),

  dismiss: (folderName) => {
    const next = get().notices.filter((n) => n.folderName !== folderName);
    set({ notices: next });
    saveJson(NOTICES_KEY, next);
  },

  start: () => {
    if (started) return;
    started = true;

    const check = async () => {
      if (checking) return;
      const pkgs = useCommunityStore.getState().packages;
      if (pkgs.length === 0) return;
      // (v7.2.4) Baseline PER SIM: the same airport has a different
      // packageVersion in 2020 vs 2024, so the key carries the active sim.
      const sim = useSettingsStore.getState().settings.simVersion || "unknown";
      checking = true;
      try {
        const verOf = (v: string | null | undefined) => v ?? "";
        const keyFor = (folder: string) => `${sim}::${folder}`;
        const known = loadJson<Record<string, string>>(KNOWN_KEY, {});
        const simPrefix = `${sim}::`;
        const simSeen = Object.keys(known).some((k) => k.startsWith(simPrefix));

        // First time we see THIS sim (initial startup or the FIRST switch to
        // it) → we seed its baseline WITHOUT notifying. What is already installed is not "new",
        // and different versions between sims are NOT a real update.
        if (!simSeen) {
          const seeded = { ...known };
          for (const p of pkgs) {
            seeded[keyFor(p.folderName)] = verOf(p.packageVersion);
          }
          saveJson(KNOWN_KEY, seeded);
          try {
            localStorage.removeItem(KNOWN_V1_KEY);
            localStorage.removeItem(KNOWN_V2_KEY);
          } catch {
            /* ignore */
          }
          return;
        }

        // Diff within THIS sim: new folders (installed) or with a
        // different version (update: the reinstall wiped the optimizations).
        const fresh: { pkg: (typeof pkgs)[number]; reason: FpsNotice["reason"] }[] =
          [];
        for (const p of pkgs) {
          if (!p.folderName || !p.installPath) continue;
          const prev = known[keyFor(p.folderName)];
          if (prev === undefined) {
            fresh.push({ pkg: p, reason: "installed" });
          } else if (prev !== verOf(p.packageVersion)) {
            fresh.push({ pkg: p, reason: "updated" });
          }
        }
        if (fresh.length > 0) {
          // Records the new state BEFORE scanning (even if they are not
          // optimizable, we don't want to reprocess them).
          const nextKnown = { ...known };
          for (const f of fresh) {
            nextKnown[keyFor(f.pkg.folderName)] = verOf(f.pkg.packageVersion);
          }
          saveJson(KNOWN_KEY, nextKnown);

          const hits = await api.perfListOptimizable(
            fresh.map((f) => ({
              folderName: f.pkg.folderName,
              installPath: f.pkg.installPath,
            })),
          );
          if (hits.length > 0) {
            const hitSet = new Set(hits);
            const current = get().notices;
            const added: FpsNotice[] = [];
            for (const f of fresh) {
              if (!hitSet.has(f.pkg.folderName)) continue;
              added.push({
                folderName: f.pkg.folderName,
                title: f.pkg.title || f.pkg.folderName,
                at: Date.now(),
                reason: f.reason,
              });
            }
            if (added.length > 0) {
              // An update replaces that folder's previous notice (if there was one).
              const addedSet = new Set(added.map((n) => n.folderName));
              const next = [
                ...added,
                ...current.filter((n) => !addedSet.has(n.folderName)),
              ].slice(0, 20);
              set({ notices: next });
              saveJson(NOTICES_KEY, next);
            }
          }
        }
      } catch (e) {
        console.warn("fps notices check failed:", e);
      } finally {
        checking = false;
      }
    };

    // Initial check + on every change of the package listing.
    void check();
    let lastPkgs = useCommunityStore.getState().packages;
    useCommunityStore.subscribe((s) => {
      if (s.packages !== lastPkgs) {
        lastPkgs = s.packages;
        void check();
      }
    });
  },
}));

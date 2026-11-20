import { create } from "zustand";
import { api, isTauri } from "../lib/tauri";
import type { FlightLogEntry, LandingClip } from "../lib/types";

/**
 * (8.4.x) Shared landing clips (FlightBook, "Landing
 * video"). They are read once and reloaded when the FlightBook changes
 * (the clip is enriched with its flight ~30 s after touchdown).
 */
interface LandingClipsState {
  clips: LandingClip[];
  reload: () => Promise<void>;
  start: () => void;
}

let started = false;

export const useLandingClipsStore = create<LandingClipsState>((set, get) => ({
  clips: [],
  reload: async () => {
    try {
      set({ clips: await api.listLandingClips() });
    } catch {
      /* no clips (demo, folder not available) */
    }
  },
  start: () => {
    if (started) return;
    started = true;
    void get().reload();
    if (!isTauri) return;
    void import("@tauri-apps/api/event").then(({ listen }) => {
      void listen("flightlog://changed", () => void get().reload());
    });
  },
}));

/** Backend's `recordedAt`: "YYYY-MM-DD HH:MM:SS" in UTC (no zone). */
function parseUtc(s: string | null | undefined): number {
  if (!s) return NaN;
  const iso = /[zZ]|[+-]\d\d:?\d\d$/.test(s) ? s : `${s.replace(" ", "T")}Z`;
  return Date.parse(iso);
}

/**
 * The landing clip of `entry`: the one that stores its `flightId` (new
 * clips) or, for older ones, the one recorded at its destination between takeoff
 * and shortly after the flight was closed.
 */
export function clipForFlight(clips: LandingClip[], entry: FlightLogEntry): LandingClip | null {
  const own = clips.find((c) => c.flightId === entry.id);
  if (own) return own;
  const dest = entry.destinationIcao?.toUpperCase();
  const from = parseUtc(entry.startedAt);
  const to = entry.endedAt ? parseUtc(entry.endedAt) + 10 * 60_000 : Date.now();
  if (!dest || Number.isNaN(from)) return null;
  const cands = clips.filter((c) => {
    if (c.isTest || c.flightId != null || c.airportIcao?.toUpperCase() !== dest) return false;
    const at = parseUtc(c.recordedAt);
    return !Number.isNaN(at) && at >= from && at <= to;
  });
  return cands.sort((a, b) => parseUtc(b.recordedAt) - parseUtc(a.recordedAt))[0] ?? null;
}

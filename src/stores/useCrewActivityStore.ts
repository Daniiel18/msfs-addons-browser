import { useEffect, useMemo, useState } from "react";
import { create } from "zustand";
import { api } from "../lib/tauri";
import type { AirportBrief, CrewActivity } from "../lib/types";
import { friendFlying, useCrewLiveStore } from "./useCrewLiveStore";

/**
 * (04/12) Friends' activity: who is flying right now and each friend's
 * latest flight. The server answer (`crew_activity`, accepted friends only)
 * is polled while something shows it; the live presence (`useCrewLiveStore`)
 * moves the aircraft between polls.
 */

interface CrewActivityState {
  activity: CrewActivity[] | null;
  /** `Date.now()` of the last answer. */
  loadedAt: number;
  error: string | null;
  loading: boolean;
  load: (force?: boolean) => Promise<void>;
  /** The friends' side panel in the header. */
  panelOpen: boolean;
  setPanelOpen: (open: boolean) => void;
  /** «Watch live» from the panel: «In flight» centres on this friend. */
  focus: { identity: string; seq: number; at: number } | null;
  requestFocus: (identity: string) => void;
  /** Airports seen in friends' flights (names and coordinates). */
  airports: Record<string, AirportBrief>;
  wantAirports: (icaos: (string | null | undefined)[]) => void;
}

/** Polls closer than this reuse the last answer. */
const MIN_GAP_MS = 8_000;
let inFlight: Promise<void> | null = null;
const askedAirports = new Set<string>();

export const useCrewActivityStore = create<CrewActivityState>((set, get) => ({
  activity: null,
  loadedAt: 0,
  error: null,
  loading: false,
  panelOpen: false,
  setPanelOpen: (panelOpen) => set({ panelOpen }),
  focus: null,
  requestFocus: (identity) => set((s) => ({ focus: { identity, seq: (s.focus?.seq ?? 0) + 1, at: Date.now() } })),
  airports: {},
  wantAirports: (icaos) => {
    const have = get().airports;
    const want = [...new Set(icaos.filter((x): x is string => !!x).map((x) => x.toUpperCase()))].filter(
      (x) => !have[x] && !askedAirports.has(x),
    );
    if (want.length === 0) return;
    want.forEach((x) => askedAirports.add(x));
    void api
      .lookupAirports(want)
      .then((list) => set((s) => ({ airports: { ...s.airports, ...Object.fromEntries(list.map((a) => [a.icao, a])) } })))
      .catch(() => want.forEach((x) => askedAirports.delete(x)));
  },
  load: async (force = false) => {
    if (inFlight) return inFlight;
    if (!force && Date.now() - get().loadedAt < MIN_GAP_MS) return;
    set({ loading: true });
    inFlight = (async () => {
      try {
        const activity = await api.crewActivity();
        set({ activity, loadedAt: Date.now(), error: null });
      } catch (e) {
        set({ error: typeof e === "string" ? e : "other" });
      } finally {
        set({ loading: false });
        inFlight = null;
      }
    })();
    return inFlight;
  },
}));

/** A «watch live» request is acted on only while fresh (not on a later visit). */
export const FOCUS_FRESH_MS = 15_000;

/** Keeps the activity fresh while the caller is mounted (and `active`). */
export function useCrewActivityPolling(everyMs: number, active = true) {
  useEffect(() => {
    if (!active) return;
    const load = () => void useCrewActivityStore.getState().load();
    load();
    const id = window.setInterval(load, everyMs);
    return () => window.clearInterval(id);
  }, [everyMs, active]);
}

/** A friend flying right now, from his presence or the server. */
export interface FlyingFriend {
  identity: string;
  name: string | null;
  lat: number;
  lon: number;
  heading: number;
  altFt: number | null;
  gsKt: number | null;
  phase: string | null;
  origin: string | null;
  dest: string | null;
  aircraft: string | null;
  registration: string | null;
  airline: string | null;
  callsign: string | null;
  startedAt: string | null;
  track: { lat: number; lon: number }[];
  /** Position from the live presence (seconds old) rather than the last poll. */
  realtime: boolean;
}

/**
 * Every friend flying now. The presence wins when it is recent; otherwise the
 * server's live status (sent every 15 s by the friend's app) is used.
 */
export function flyingFriends(
  activity: CrewActivity[] | null,
  mates: ReturnType<typeof useCrewLiveStore.getState>["mates"],
  now = Date.now(),
): FlyingFriend[] {
  const out = new Map<string, FlyingFriend>();
  for (const a of activity ?? []) {
    const l = a.live;
    if (!l || l.lat == null || l.lon == null) continue;
    out.set(a.identity, {
      identity: a.identity,
      name: a.name,
      lat: l.lat,
      lon: l.lon,
      heading: l.heading ?? 0,
      altFt: l.altFt,
      gsKt: l.gsKt,
      phase: l.phase,
      origin: l.originIcao,
      dest: l.destinationIcao,
      aircraft: l.aircraft,
      registration: l.registration,
      airline: l.airline,
      callsign: l.callsign ?? l.flightNumber,
      startedAt: l.startedAt,
      track: (l.track ?? []).map(([lat, lon]) => ({ lat, lon })),
      realtime: false,
    });
  }
  for (const m of Object.values(mates)) {
    if (!m.pos || !friendFlying(m.posAt, now)) continue;
    const base = out.get(m.pilot.identity);
    const name = activity?.find((a) => a.identity === m.pilot.identity)?.name ?? base?.name ?? null;
    // The server track covers the whole flight; the presence one only since
    // this app started listening. Keep the longer and end it at the aircraft.
    const track =
      base && base.track.length > m.track.length && sameLeg(base, m.flight?.origin, m.flight?.dest)
        ? [...base.track, { lat: m.pos.lat, lon: m.pos.lon }]
        : m.track;
    out.set(m.pilot.identity, {
      identity: m.pilot.identity,
      name,
      lat: m.pos.lat,
      lon: m.pos.lon,
      heading: m.pos.heading,
      altFt: m.pos.alt,
      gsKt: m.pos.gs,
      phase: m.phase ?? base?.phase ?? null,
      origin: m.flight?.origin ?? base?.origin ?? null,
      dest: m.flight?.dest ?? base?.dest ?? null,
      aircraft: m.flight?.aircraft ?? base?.aircraft ?? null,
      registration: m.flight?.registration ?? base?.registration ?? null,
      airline: m.flight?.airline ?? base?.airline ?? null,
      callsign: m.flight?.callsign ?? base?.callsign ?? null,
      startedAt: base?.startedAt ?? null,
      track,
      realtime: true,
    });
  }
  return [...out.values()].sort((a, b) => (a.name ?? a.identity).localeCompare(b.name ?? b.identity));
}

function sameLeg(f: FlyingFriend, origin?: string | null, dest?: string | null): boolean {
  return (
    (!origin || (f.origin ?? "").toUpperCase() === origin.toUpperCase()) &&
    (!dest || (f.dest ?? "").toUpperCase() === dest.toUpperCase())
  );
}

/** Friends flying now, re-evaluated every few seconds. */
export function useFlyingFriends(): FlyingFriend[] {
  const activity = useCrewActivityStore((s) => s.activity);
  const mates = useCrewLiveStore((s) => s.mates);
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const id = window.setInterval(() => setNow(Date.now()), 5000);
    return () => window.clearInterval(id);
  }, []);
  return useMemo(() => flyingFriends(activity, mates, now), [activity, mates, now]);
}

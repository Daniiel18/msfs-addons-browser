import { create } from "zustand";
import { isLicensedProject, licensedClientOptions } from "../lib/supabaseAuth";
import { createClient, type RealtimeChannel, type SupabaseClient } from "@supabase/supabase-js";
import { vsChannelPrefix } from "../lib/testEnv";
import type { VsPos } from "./useLiveVsStore";

/**
 * (8.4.x) ALWAYS-ON live presence with the pilot's friends for the «In
 * flight» screen: each app announces who it is and, when flying, its flight
 * (route, aircraft) and its position — whatever the route.
 *
 * (04/12) Between friends: every pilot announces himself on his own channel
 * `<prefix>crew-<identity>` (only he may send there) and listens to his
 * friends' channels (only friends may listen: the licence server checks it).
 * The original two pilots also keep the old shared `<prefix>presence`
 * channel, so their older apps still see each other.
 */

export interface CrewPilot {
  /** Crew identity (pilot profile). */
  identity: string;
  name: string;
}

/** Flight a friend announces (from the OFP and the simulator). */
export interface CrewFlight {
  origin: string | null;
  dest: string | null;
  callsign: string | null;
  aircraft: string | null;
  registration: string | null;
  airline: string | null;
}

/** What is known of one friend. */
export interface CrewMate {
  pilot: CrewPilot;
  /** Connected (his presence is on his channel). */
  online: boolean;
  flight: CrewFlight | null;
  pos: VsPos | null;
  /** `Date.now()` of the last position received. */
  posAt: number;
  phase: string | null;
  track: { lat: number; lon: number }[];
}

interface CrewLiveState {
  connected: boolean;
  /** Every friend heard from, by identity. */
  mates: Record<string, CrewMate>;
  /** The friend shown on its own (the first one flying, else the first online). */
  friend: CrewPilot | null;
  friendFlight: CrewFlight | null;
  friendPos: VsPos | null;
  friendPosAt: number;
  friendPhase: string | null;
  friendTrack: { lat: number; lon: number }[];
  start: (url: string, key: string, me: CrewPilot, friends: CrewPilot[], legacy: boolean) => void;
  /** Emits my position and my flight (call every few seconds while I fly). */
  sendPos: (pos: VsPos, phase: string | null, flight: CrewFlight | null) => void;
  stop: () => void;
}

/** With no position in this time, a friend is no longer flying. */
export const CREW_STALE_MS = 20_000;

let client: SupabaseClient | null = null;
/** My own channel (I send) and the old shared one (original two only). */
let own: RealtimeChannel | null = null;
let legacyCh: RealtimeChannel | null = null;
/** Friends' channels (I listen). */
let listening: RealtimeChannel[] = [];
let channelKey = "";
let me: CrewPilot | null = null;
let friendIds = new Set<string>();
let ownReady = false;
let legacyReady = false;
/** Last flight announced by presence (so as not to re-announce on every tick). */
let trackedSig = "";

const sameRoute = (a: CrewFlight | null, b: CrewFlight | null) =>
  (a?.origin ?? "") === (b?.origin ?? "") && (a?.dest ?? "") === (b?.dest ?? "");

const EMPTY_FOCUS = {
  friend: null,
  friendFlight: null,
  friendPos: null,
  friendPosAt: 0,
  friendPhase: null,
  friendTrack: [],
};

/** Is this friend flying now (recent position)? */
export function friendFlying(posAt: number, now = Date.now()): boolean {
  return posAt > 0 && now - posAt < CREW_STALE_MS;
}

/** The friend to show on its own: the first one flying, else the first online. */
function focus(mates: Record<string, CrewMate>): Partial<CrewLiveState> {
  const list = Object.values(mates).sort((a, b) => a.pilot.name.localeCompare(b.pilot.name));
  const now = Date.now();
  const m = list.find((x) => friendFlying(x.posAt, now)) ?? list.find((x) => x.online);
  if (!m) return EMPTY_FOCUS;
  return {
    friend: m.pilot,
    friendFlight: m.flight,
    friendPos: m.pos,
    friendPosAt: m.posAt,
    friendPhase: m.phase,
    friendTrack: m.track,
  };
}

export const useCrewLiveStore = create<CrewLiveState>((set, get) => {
  const update = (identity: string, fn: (m: CrewMate) => CrewMate, name?: string) => {
    if (!friendIds.has(identity)) return; // only friends
    const mates = { ...get().mates };
    const prev: CrewMate = mates[identity] ?? {
      pilot: { identity, name: name ?? identity },
      online: false,
      flight: null,
      pos: null,
      posAt: 0,
      phase: null,
      track: [],
    };
    mates[identity] = fn(name ? { ...prev, pilot: { identity, name } } : prev);
    set({ mates, ...focus(mates) });
  };

  /** Presence and positions of the friends on one channel. */
  const listen = (ch: RealtimeChannel) => {
    const sync = () => {
      const state = ch.presenceState() as Record<string, Array<Record<string, unknown>>>;
      const here = new Map<string, { name?: string; flight?: CrewFlight | null }>();
      for (const metas of Object.values(state)) {
        const m = metas[0] as { identity?: string; name?: string; flight?: CrewFlight | null } | undefined;
        if (m?.identity && m.identity !== me?.identity) here.set(m.identity, m);
      }
      const mates = { ...get().mates };
      // Friends announced on this channel: online, with their flight.
      for (const [id, m] of here) {
        if (!friendIds.has(id)) continue;
        const prev = mates[id];
        mates[id] = {
          pilot: { identity: id, name: m.name ?? prev?.pilot.name ?? id },
          online: true,
          flight: m.flight ?? (prev?.pos ? prev.flight : null),
          pos: prev?.pos ?? null,
          posAt: prev?.posAt ?? 0,
          phase: prev?.phase ?? null,
          track: prev?.track ?? [],
        };
      }
      // A friend whose own channel this is and who left it: offline.
      const topicId = ch.topic.split("crew-")[1];
      if (topicId && !here.has(topicId) && mates[topicId]) {
        mates[topicId] = { ...mates[topicId], online: false, flight: null, pos: null, posAt: 0, phase: null, track: [] };
      }
      set({ mates, ...focus(mates) });
    };
    ch.on("presence", { event: "sync" }, sync);
    ch.on("presence", { event: "join" }, sync);
    ch.on("presence", { event: "leave" }, sync);
    ch.on("broadcast", { event: "pos" }, ({ payload }) => {
      const p = payload as
        | (VsPos & { identity?: string; name?: string; phase?: string | null; flight?: CrewFlight | null })
        | undefined;
      if (!p || !p.identity || p.identity === me?.identity) return;
      update(
        p.identity,
        (m) => {
          const flight = p.flight ?? m.flight;
          // Trace: reset on changing route or if the position jumps (another flight).
          const prev = sameRoute(flight, m.flight) ? m.track : [];
          const last = prev[prev.length - 1];
          let track = prev;
          if (!last || Math.abs(last.lat - p.lat) >= 1e-6 || Math.abs(last.lon - p.lon) >= 1e-6) {
            track =
              last && (Math.abs(last.lat - p.lat) > 1.5 || Math.abs(last.lon - p.lon) > 1.5)
                ? [{ lat: p.lat, lon: p.lon }]
                : [...prev, { lat: p.lat, lon: p.lon }].slice(-3000);
          }
          return {
            ...m,
            online: true,
            flight,
            pos: { lat: p.lat, lon: p.lon, heading: p.heading, alt: p.alt, gs: p.gs },
            posAt: Date.now(),
            phase: p.phase ?? null,
            track,
          };
        },
        p.name,
      );
    });
  };

  return {
    connected: false,
    mates: {},
    ...EMPTY_FOCUS,

    start: (url, key, pilot, friends, legacy) => {
      const prefix = vsChannelPrefix();
      // Never the pilot himself, and each friend once: a second channel with
      // the same topic is the one already subscribed, and adding callbacks
      // to it throws ("cannot add presence callbacks after subscribe()").
      friends = friends.filter(
        (f, i, all) => f.identity && f.identity !== pilot.identity && all.findIndex((g) => g.identity === f.identity) === i,
      );
      const ids = friends.map((f) => f.identity).sort();
      const sig = `${url}|${key}|${pilot.identity}|${pilot.name}|${legacy}|${ids.join(",")}`;
      if (own && channelKey === sig) return;
      get().stop();
      try {
        client = createClient(url, key, { realtime: { params: { eventsPerSecond: 5 } }, ...licensedClientOptions(url) });
      } catch {
        return;
      }
      me = pilot;
      channelKey = sig;
      friendIds = new Set(ids);
      const priv = isLicensedProject(url);
      // Friends known from the crew list (offline until heard from).
      const mates: Record<string, CrewMate> = {};
      for (const f of friends) {
        mates[f.identity] = { pilot: f, online: false, flight: null, pos: null, posAt: 0, phase: null, track: [] };
      }
      set({ mates, ...EMPTY_FOCUS });

      // My channel: I announce myself (presence) and send my position.
      own = client.channel(`${prefix}crew-${pilot.identity}`, {
        config: { presence: { key: pilot.identity }, broadcast: { self: false }, private: priv },
      });
      own.subscribe((status) => {
        if (status === "SUBSCRIBED") {
          ownReady = true;
          set({ connected: true });
          trackedSig = "";
          void own?.track({ identity: pilot.identity, name: pilot.name, flight: null });
        } else if (status === "CLOSED" || status === "CHANNEL_ERROR") {
          ownReady = false;
          set({ connected: false });
        }
      });

      // Each friend's channel: I listen.
      listening = friends.map((f) => {
        const ch = client!.channel(`${prefix}crew-${f.identity}`, {
          config: { broadcast: { self: false }, private: priv },
        });
        listen(ch);
        ch.subscribe();
        return ch;
      });

      // The original two: also the old shared channel (their older apps).
      if (legacy) {
        legacyCh = client.channel(`${prefix}presence`, {
          config: { presence: { key: pilot.identity }, broadcast: { self: false }, private: priv },
        });
        listen(legacyCh);
        legacyCh.subscribe((status) => {
          if (status === "SUBSCRIBED") {
            legacyReady = true;
            void legacyCh?.track({ identity: pilot.identity, name: pilot.name, flight: null });
          } else if (status === "CLOSED" || status === "CHANNEL_ERROR") {
            legacyReady = false;
          }
        });
      }
    },

    sendPos: (pos, phase, flight) => {
      if (!me) return;
      const targets = [ownReady ? own : null, legacyReady ? legacyCh : null].filter(
        (c): c is RealtimeChannel => c != null,
      );
      if (targets.length === 0) return;
      // Presence carries the current flight (for whoever joins later); it is
      // only re-announced when it changes.
      const sig = JSON.stringify(flight);
      const announce = sig !== trackedSig;
      trackedSig = sig;
      for (const ch of targets) {
        if (announce) void ch.track({ identity: me.identity, name: me.name, flight });
        void ch.send({
          type: "broadcast",
          event: "pos",
          payload: { identity: me.identity, name: me.name, phase, flight, ...pos },
        });
      }
    },

    stop: () => {
      if (client) {
        for (const ch of [own, legacyCh, ...listening]) {
          if (!ch) continue;
          try {
            void client.removeChannel(ch);
          } catch {
            /* ignore */
          }
        }
      }
      own = null;
      legacyCh = null;
      listening = [];
      channelKey = "";
      me = null;
      friendIds = new Set();
      ownReady = false;
      legacyReady = false;
      trackedSig = "";
      set({ connected: false, mates: {}, ...EMPTY_FOCUS });
    },
  };
});

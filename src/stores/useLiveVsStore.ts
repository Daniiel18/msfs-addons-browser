import { create } from "zustand";
import { isLicensedProject, licensedClientOptions } from "../lib/supabaseAuth";
import {
  createClient,
  type SupabaseClient,
  type RealtimeChannel,
} from "@supabase/supabase-js";
import { useToastStore } from "./useToastStore";
import { useSettingsStore } from "./useSettingsStore";
import { t } from "../lib/i18n";
import { supabaseTable, vsChannelPrefix } from "../lib/testEnv";
import {
  DEFAULT_VS_SUPABASE_URL,
  DEFAULT_VS_SUPABASE_KEY,
  normalizeSupabaseUrl,
} from "../lib/liveVsConfig";
import type { FlightLogEntry } from "../lib/types";

/**
 * (v6 #3) Live VS — state of the Daniel vs Héctor competitive mode over
 * Supabase Realtime.
 *
 * Model: both pilots, flying the SAME route on the SAME day, join the same
 * channel `simfleet-vs-<date>-<origin>-<destination>`. Through **presence** each client
 * publishes its identity + OFP; when the rival appears, the "Crew VS" button is
 * enabled. Through **broadcast** each client emits its live lat/lon and the other
 * draws the rival aircraft on the existing routemap (no new map is created).
 *
 * The Supabase client runs in the webview; the credentials come from Settings
 * (nothing in code). If there are no credentials, everything stays inert.
 */

export interface VsOfp {
  origin: string;
  dest: string;
  date: string; // YYYY-MM-DD
  aircraft: string | null;
  registration: string | null;
  callsign: string | null;
  flightNumber: string | null;
}

export interface VsPilot {
  identity: string; // "daniel" | "hector"
  name: string;
  ofp: VsOfp;
}

export interface VsPos {
  lat: number;
  lon: number;
  heading: number;
  alt: number;
  gs: number;
}

/** (v6.1 #34) Landing result for the duel's final comparison. */
export interface VsLanding {
  fpm: number;
  grade: string; // "butter" | "acceptable" | "hard"
}

/** (v8.3) A pilot's flight metrics for the finished duel. Each
 *  SimFleet uploads ITS OWN (from its FlightBook) to `vs_results` when the flight
 *  closes, so the rival sees them even if they didn't coincide online. */
export interface VsMetrics {
  maxAltFt: number | null;
  maxGsKt: number | null;
  distanceNm: number | null;
}

/** (v6.2.2) REAL aircraft each pilot is flying in the sim (not the SimBrief
 *  OFP's, which may not match). It is broadcast in the position broadcast
 *  so the card shows the correct photo/registration. */
export interface VsAircraft {
  registration: string | null; // real registration from the sim (for the photo)
  aircraftType: string | null; // type (e.g. "B38M")
  airlineName: string | null; // real airline (name or ICAO, for the logo)
}

interface LiveVsState {
  connected: boolean;
  self: VsPilot | null;
  rival: VsPilot | null;
  rivalPos: VsPos | null;
  /** (v6.2.36) Accumulated rival trace — accumulated in the STORE (not in
   *  the map) so it is complete even if you are not in the FlightBook when
   *  the rival flies. The map reads it as is. */
  rivalTrack: { lat: number; lon: number }[];
  /** A rival is present in the same channel (same route+day). */
  matchReady: boolean;
  /** Last update of the rival position (ms epoch) — for "stale". */
  rivalPosAt: number;
  /** (v6.1 #34) Own / rival landing (for the duel result). */
  selfLanding: VsLanding | null;
  rivalLanding: VsLanding | null;
  /** (v6.2.2) REAL aircraft in flight of each pilot (from the sim, not the OFP). */
  selfAircraft: VsAircraft | null;
  rivalAircraft: VsAircraft | null;
  /** (v6.2.7) Rival's phase (climbing/cruise/…), broadcast in the broadcast.
   *  Used by the rival's "Flying now" panel on clicking their aircraft. */
  rivalPhase: string | null;
  /** (v6.2.7) Current LIVE duel channel (empty if none). The FlightBook compares it
   *  with the selected flight's to decide live vs historical. */
  currentChannel: string;
  /** (v6.2.11) "Crew VS ready" notices (completed duels, both landed)
   *  pending to be seen — shown by the bell. */
  duelNotices: VsDuelNotice[];

  /** `topic`: the live channel (null: results only, no live duel yet). */
  start: (url: string, key: string, self: VsPilot, topic: string | null) => void;
  broadcastPos: (pos: VsPos, phase?: string | null) => void;
  broadcastLanding: (result: VsLanding) => void;
  /** (v6.2.2) Sets the own real aircraft (broadcast by the next broadcastPos). */
  setSelfAircraft: (a: VsAircraft) => void;
  /** (v6.2.11) Dismisses a "Crew VS ready" notice from the bell. */
  dismissDuelNotice: (channel: string) => void;
  stop: () => void;
}

// The client/channel do NOT go in the state (not serializable) — module refs.
let client: SupabaseClient | null = null;
let channel: RealtimeChannel | null = null;
let currentChannelName = "";
/** (04/12) Live topic of the duel (the pair's channel); "" without one. */
let currentTopic = "";

function channelName(ofp: VsOfp): string {
  // (v7.4.2) In the test environment, its own channel (`simfleet-test-vs-…`).
  return `${vsChannelPrefix()}${ofp.date}-${ofp.origin}-${ofp.dest}`.toLowerCase();
}

/**
 * (v6.2.2) PER-FLIGHT persistence of the duel result. The modal lived only
 * in memory, so the FPM and the aircraft "didn't persist" (#1) and each flight
 * didn't keep its own (#4). We save in localStorage keyed by channel name
 * (date+origin+destination), so each flight has its own
 * isolated record and survives remount/app close. Transient things (live
 * position) are NOT persisted.
 */
interface VsPersisted {
  selfLanding: VsLanding | null;
  rivalLanding: VsLanding | null;
  selfAircraft: VsAircraft | null;
  rivalAircraft: VsAircraft | null;
  // (v6.2.7) Duel pilots — saved so the Crew VS of a PAST
  // flight can be REVIEWED (on selecting it in the FlightBook) even if the rival is not
  // online now.
  self?: VsPilot | null;
  rival?: VsPilot | null;
  // (v8.3) Rival metrics read from `vs_results` (the own ones come from the
  // FlightBook flight). Cache to view the duel offline.
  rivalMetrics?: VsMetrics | null;
}

const VS_STORE_PREFIX = "simfleet.vs.";

function loadPersisted(name: string): VsPersisted | null {
  try {
    const raw = localStorage.getItem(VS_STORE_PREFIX + name);
    return raw ? (JSON.parse(raw) as VsPersisted) : null;
  } catch {
    return null;
  }
}

/** (v6.2.7) Channel name/duel key from date+route. The FlightBook
 *  uses it to load the Crew VS of the SELECTED flight. Same format as
 *  `channelName(ofp)`. */
export function vsChannelKey(
  date: string,
  origin: string,
  dest: string,
): string {
  return `${vsChannelPrefix()}${date}-${origin}-${dest}`.toLowerCase();
}

/** (v6.2.7) Loads the persisted snapshot (duel) of a channel/key. */
export function loadVsSnapshot(channel: string): VsPersisted | null {
  return loadPersisted(channel);
}

/** (v6.2.13) Loads a flight's duel snapshot TOLERANT to the date: tries
 *  the exact day and ±1 day. The live channel is named with the calendar date
 *  (UTC) of the flight day, and the historical one with `startedAt`; near midnight /
 *  across time zones they can differ by a day. Returns the first snapshot with
 *  data (self or rival). */
export function findVsSnapshot(
  dateYmd: string,
  origin: string,
  dest: string,
): VsPersisted | null {
  return findVsSnapshotEntry(dateYmd, origin, dest)?.snapshot ?? null;
}

/** (v8.3) Same as `findVsSnapshot` but it also returns the channel it
 *  was found in (to read/save the rival's metrics of that duel). */
export function findVsSnapshotEntry(
  dateYmd: string,
  origin: string,
  dest: string,
): { channel: string; snapshot: VsPersisted } | null {
  for (const d of dateCandidates(dateYmd)) {
    const channel = vsChannelKey(d, origin, dest);
    const snap = loadPersisted(channel);
    if (snap && (snap.self != null || snap.rival != null)) {
      return { channel, snapshot: snap };
    }
  }
  return null;
}

/** The exact day and then ±1 day (see `findVsSnapshot`). */
function dateCandidates(dateYmd: string): string[] {
  const base = dateYmd.slice(0, 10);
  const candidates = [base];
  const ms = Date.parse(base + "T00:00:00Z");
  if (!Number.isNaN(ms)) {
    candidates.push(new Date(ms - 86400000).toISOString().slice(0, 10));
    candidates.push(new Date(ms + 86400000).toISOString().slice(0, 10));
  }
  return candidates;
}

/** (v8.3) Saves the rival's metrics into the duel snapshot. */
export function saveVsRivalMetrics(channel: string, metrics: VsMetrics) {
  const snap = loadPersisted(channel);
  if (!snap) return;
  savePersisted(channel, { ...snap, rivalMetrics: metrics });
}

// (v8.3) REST-ONLY Supabase client (no realtime) for the Crew VS history:
// read the rival's metrics of a past duel and complete the own ones.
// Same credentials as Live VS (Settings or the embedded ones).
let restClient: SupabaseClient | null = null;
let restClientId = "";
function getRestClient(): SupabaseClient | null {
  try {
    const s = useSettingsStore.getState().settings;
    const url = normalizeSupabaseUrl(
      (s.vsSupabaseUrl ?? "").trim() || DEFAULT_VS_SUPABASE_URL,
    );
    const key = (s.vsSupabaseKey ?? "").trim() || DEFAULT_VS_SUPABASE_KEY;
    if (!url || !key) return null;
    if (!restClient || restClientId !== `${url}|${key}`) {
      restClient = createClient(url, key, {
        auth: { persistSession: false, autoRefreshToken: false },
        ...licensedClientOptions(url),
      });
      restClientId = `${url}|${key}`;
    }
    return restClient;
  } catch {
    return null;
  }
}

function numOrNull(v: unknown): number | null {
  return typeof v === "number" && Number.isFinite(v) ? v : null;
}

function metricsFromRow(row: Record<string, unknown>): VsMetrics | null {
  const m: VsMetrics = {
    maxAltFt: numOrNull(row.max_alt_ft),
    maxGsKt: numOrNull(row.max_gs_kt),
    distanceNm: numOrNull(row.distance_nm),
  };
  return m.maxAltFt == null && m.maxGsKt == null && m.distanceNm == null ? null : m;
}

/** (v8.3) Rival's metrics in a duel (`null` if they haven't uploaded them yet or there is no
 *  connection). The rival is the `rivalIdentity` row, or the one that isn't mine. */
export async function fetchVsRivalMetrics(
  channel: string,
  selfIdentity: string | null,
  rivalIdentity: string | null,
): Promise<VsMetrics | null> {
  const c = getRestClient();
  if (!c) return null;
  try {
    const { data, error } = await c
      .from(supabaseTable("vs_results"))
      .select("identity,max_alt_ft,max_gs_kt,distance_nm")
      .eq("channel", channel);
    if (error || !data) return null;
    const rows = data as Array<Record<string, unknown>>;
    const row = rows.find((r) =>
      rivalIdentity ? r.identity === rivalIdentity : r.identity !== selfIdentity,
    );
    return row ? metricsFromRow(row) : null;
  } catch {
    return null;
  }
}

/** FlightBook flight that corresponds to a duel (same route; the exact day
 *  first and then ±1). Only finished flights with metrics. */
function matchDuelEntry(
  entries: FlightLogEntry[],
  date: string,
  origin: string,
  dest: string,
): FlightLogEntry | null {
  const o = origin.toUpperCase();
  const d = dest.toUpperCase();
  for (const day of dateCandidates(date)) {
    const hits = entries.filter(
      (e) =>
        e.endedAt != null &&
        e.maxAltitudeFt != null &&
        (e.originIcao ?? "").toUpperCase() === o &&
        (e.destinationIcao ?? "").toUpperCase() === d &&
        (e.startedAt ?? "").slice(0, 10) === day,
    );
    if (hits.length > 0) {
      return hits.reduce((a, b) => ((a.endedAt ?? "") >= (b.endedAt ?? "") ? a : b));
    }
  }
  return null;
}

let metricsSyncRunning = false;

/** (v8.3) Completes in `vs_results` the metrics of MY duels that don't have them
 *  yet (max altitude and speed, distance) with the data of the
 *  FlightBook flight. Serves old duels (only once: a completed row
 *  is never touched again) and today's duel when the flight closes.
 *  It only updates rows that already exist. Returns how many it completed. */
export async function syncVsMetrics(
  identity: string,
  entries: FlightLogEntry[],
): Promise<number> {
  if (metricsSyncRunning || !identity || entries.length === 0) return 0;
  const c = getRestClient();
  if (!c) return 0;
  metricsSyncRunning = true;
  let filled = 0;
  try {
    const table = supabaseTable("vs_results");
    const { data, error } = await c
      .from(table)
      .select("channel")
      .eq("identity", identity)
      .is("max_alt_ft", null);
    if (error || !data) return 0;
    const prefix = vsChannelPrefix();
    for (const row of data as Array<{ channel?: unknown }>) {
      const channel = String(row.channel ?? "");
      if (!channel.startsWith(prefix)) continue;
      const m = /^(\d{4}-\d{2}-\d{2})-([a-z0-9]+)-([a-z0-9]+)$/.exec(
        channel.slice(prefix.length),
      );
      if (!m) continue;
      const entry = matchDuelEntry(entries, m[1], m[2], m[3]);
      if (!entry) continue;
      const { error: upErr } = await c
        .from(table)
        .update({
          max_alt_ft: Math.round(entry.maxAltitudeFt ?? 0),
          max_gs_kt:
            entry.maxGroundSpeedKt != null ? Math.round(entry.maxGroundSpeedKt) : null,
          distance_nm: entry.distanceNm != null ? Math.round(entry.distanceNm) : null,
        })
        .eq("channel", channel)
        .eq("identity", identity);
      if (!upErr) filled++;
    }
  } catch {
    /* no connection / missing columns → retried on the next pass */
  } finally {
    metricsSyncRunning = false;
  }
  return filled;
}

/** (v6.2.13) Callsign ownership rule for the SHARED SimBrief account:
 *  Héctor's callsigns contain "357"; everything else is Daniel's. Each PC
 *  uses this to pick ITS OWN OFP from the list (and not the other's) so as not to
 *  mix flight numbers between pilots. If the rules change, edit it here. */
const HECTOR_CALLSIGN_PATTERN = /357/;
export function vsCallsignOwner(
  callsign: string | null | undefined,
): "hector" | "daniel" {
  return callsign && HECTOR_CALLSIGN_PATTERN.test(callsign) ? "hector" : "daniel";
}

/** (v6.2.11) "Crew VS ready" notice — generated when a duel is COMPLETED
 *  (both pilots landed). Shown in the bell + toast and persists
 *  until the user dismisses it. */
export interface VsDuelNotice {
  channel: string;
  origin: string;
  dest: string;
  selfName: string;
  rivalName: string;
  selfFpm: number;
  rivalFpm: number;
  at: number;
}

const VS_NOTICES_KEY = "simfleet.vs.notices.v1";

function loadDuelNotices(): VsDuelNotice[] {
  try {
    const raw = localStorage.getItem(VS_NOTICES_KEY);
    return raw ? (JSON.parse(raw) as VsDuelNotice[]) : [];
  } catch {
    return [];
  }
}

function saveDuelNotices(list: VsDuelNotice[]) {
  try {
    localStorage.setItem(VS_NOTICES_KEY, JSON.stringify(list));
  } catch {
    /* ignore */
  }
}

function savePersisted(name: string, data: VsPersisted) {
  try {
    localStorage.setItem(VS_STORE_PREFIX + name, JSON.stringify(data));
  } catch {
    /* localStorage full or unavailable — the duel stays in memory */
  }
}

export const useLiveVsStore = create<LiveVsState>((set, get) => {
  // (v6.2.2) Dumps the current duel result to localStorage under the
  // current channel's key. Called after each "durable" change (landing /
  // aircraft), not on every position tick.
  const persist = () => {
    if (!currentChannelName) return;
    const st = get();
    savePersisted(currentChannelName, {
      selfLanding: st.selfLanding,
      rivalLanding: st.rivalLanding,
      selfAircraft: st.selfAircraft,
      rivalAircraft: st.rivalAircraft,
      self: st.self,
      rival: st.rival,
      // (v8.3) Don't overwrite the rival metrics cache saved by the history.
      rivalMetrics: loadPersisted(currentChannelName)?.rivalMetrics ?? null,
    });
  };

  // (v6.2.11) When BOTH pilots have landed (complete duel) and there is a real
  // rival, registers a "Crew VS ready" notice (bell + toast). Dedup by channel.
  const recordDuelIfComplete = () => {
    const st = get();
    if (
      !currentChannelName ||
      !st.self ||
      !st.rival ||
      !st.selfLanding ||
      !st.rivalLanding
    ) {
      return;
    }
    if (st.duelNotices.some((d) => d.channel === currentChannelName)) return;
    const notice: VsDuelNotice = {
      channel: currentChannelName,
      origin: st.self.ofp.origin,
      dest: st.self.ofp.dest,
      selfName: st.self.name,
      rivalName: st.rival.name,
      selfFpm: st.selfLanding.fpm,
      rivalFpm: st.rivalLanding.fpm,
      at: Date.now(),
    };
    const next = [notice, ...st.duelNotices].slice(0, 30);
    set({ duelNotices: next });
    saveDuelNotices(next);
    try {
      useToastStore.getState().push({
        kind: "success",
        title: t("liveVs.duel_ready_toast.title"),
        message: t("liveVs.duel_ready_toast.message", {
          origin: notice.origin,
          dest: notice.dest,
          selfFpm: String(Math.round(notice.selfFpm)),
          rivalName: notice.rivalName,
          rivalFpm: String(Math.round(notice.rivalFpm)),
        }),
        ttlMs: 8000,
      });
    } catch {
      /* ignore */
    }
  };

  // (v6.2.3) SHARED persistence in Supabase (`vs_results` table) so the
  // rival's result shows up EVEN IF you didn't coincide online (#2/#3). Realtime
  // only covers "both connected at the same time"; this covers "one flew earlier /
  // had to leave and came back later". Fails silently if the table doesn't exist → the app continues
  // with realtime + localStorage. (Creation SQL in the release notes.)
  const upsertResult = () => {
    const st = get();
    const self = st.self;
    if (!client || !currentChannelName || !self) return;
    void client
      .from(supabaseTable("vs_results"))
      .upsert(
        {
          channel: currentChannelName,
          identity: self.identity,
          name: self.name,
          callsign: self.ofp.callsign,
          fpm: st.selfLanding?.fpm ?? null,
          grade: st.selfLanding?.grade ?? null,
          registration: st.selfAircraft?.registration ?? null,
          aircraft_type: st.selfAircraft?.aircraftType ?? null,
          airline: st.selfAircraft?.airlineName ?? null,
          updated_at: new Date().toISOString(),
        },
        { onConflict: "channel,identity" },
      )
      .then(
        () => {},
        () => {},
      ); // ignore errors (missing table / RLS / network)
  };

  // Reads the persisted results of THIS flight and merges them. If the rival
  // didn't arrive via presence (offline), it RECONSTRUCTS them from their row (same route/day
  // as the own OFP) so the Crew VS button/modal appear anyway.
  const fetchPersistedResults = (name: string, selfPilot: VsPilot) => {
    if (!client) return;
    void client
      .from(supabaseTable("vs_results"))
      .select("*")
      .eq("channel", name)
      .then(
        ({ data }: { data: Array<Record<string, unknown>> | null }) => {
          if (!data || currentChannelName !== name) return;
          const patch: Partial<LiveVsState> = {};
          for (const row of data) {
            const fpm = (row.fpm as number | null) ?? null;
            const landing: VsLanding | null =
              fpm != null
                ? { fpm, grade: (row.grade as string) ?? "acceptable" }
                : null;
            const reg = (row.registration as string | null) ?? null;
            const acType = (row.aircraft_type as string | null) ?? null;
            const airline = (row.airline as string | null) ?? null;
            const aircraft: VsAircraft | null =
              reg || acType || airline
                ? { registration: reg, aircraftType: acType, airlineName: airline }
                : null;
            if (row.identity === selfPilot.identity) {
              if (landing && !get().selfLanding) patch.selfLanding = landing;
              if (aircraft && !get().selfAircraft) patch.selfAircraft = aircraft;
            } else {
              if (landing) patch.rivalLanding = landing;
              if (aircraft) patch.rivalAircraft = aircraft;
              if (!get().rival) {
                patch.rival = {
                  identity: row.identity as string,
                  name: (row.name as string) ?? (row.identity as string),
                  ofp: {
                    ...selfPilot.ofp,
                    registration: reg,
                    aircraft: acType ?? selfPilot.ofp.aircraft,
                    callsign: (row.callsign as string | null) ?? null,
                    flightNumber: null,
                  },
                };
                patch.matchReady = true;
              }
            }
          }
          if (Object.keys(patch).length) {
            set(patch);
            persist();
          }
        },
        () => {}, // ignore errors
      );
  };

  return {
  connected: false,
  self: null,
  rival: null,
  rivalPos: null,
  rivalTrack: [],
  matchReady: false,
  rivalPosAt: 0,
  selfLanding: null,
  rivalLanding: null,
  selfAircraft: null,
  rivalAircraft: null,
  rivalPhase: null,
  currentChannel: "",
  duelNotices: loadDuelNotices(),

  start: (url, key, self, topic) => {
    // `name` keys the duel's results (vs_results, local snapshot) by route
    // and day; `topic` is where it runs live, open only to the pair (04/12).
    const name = channelName(self.ofp);
    // Already on the same duel and topic with the same identity → nothing to do.
    if (
      client &&
      currentChannelName === name &&
      currentTopic === (topic ?? "") &&
      get().self?.identity === self.identity
    ) {
      set({ self, currentChannel: name });
      return;
    }
    get().stop();

    try {
      client = createClient(url, key, {
        realtime: { params: { eventsPerSecond: 5 } },
        ...licensedClientOptions(url),
      });
    } catch {
      return;
    }

    currentChannelName = name;
    currentTopic = topic ?? "";
    // (v6.2.2) Rehydrates the saved result of THIS flight (if there was one) so
    // the FPM and the aircraft persist after remount/restart. If it is a new
    // flight (another route/day) there will be no record → clean slate (#4).
    const saved = loadPersisted(name);
    set({
      self,
      currentChannel: name,
      connected: false,
      rival: null,
      rivalPos: null,
      rivalTrack: [],
      matchReady: false,
      selfLanding: saved?.selfLanding ?? null,
      rivalLanding: saved?.rivalLanding ?? null,
      selfAircraft: saved?.selfAircraft ?? null,
      rivalAircraft: saved?.rivalAircraft ?? null,
      rivalPhase: null,
    });

    // No friend on this route yet: the results (an earlier or later flight
    // of a friend) still come from vs_results; the live part waits.
    if (!topic) {
      fetchPersistedResults(name, self);
      return;
    }
    const ch = client.channel(topic, {
      config: {
        presence: { key: self.identity },
        broadcast: { self: false },
        private: isLicensedProject(url),
      },
    });

    const syncRival = () => {
      const stateMap = ch.presenceState() as Record<string, Array<Record<string, unknown>>>;
      let rival: VsPilot | null = null;
      for (const metas of Object.values(stateMap)) {
        const m = metas[0] as unknown as VsPilot | undefined;
        if (m && m.identity && m.identity !== self.identity) {
          rival = m;
          break;
        }
      }
      set({ rival, matchReady: rival != null });
    };

    ch.on("presence", { event: "sync" }, syncRival);
    ch.on("presence", { event: "join" }, syncRival);
    ch.on("presence", { event: "leave" }, syncRival);
    ch.on("broadcast", { event: "pos" }, ({ payload }) => {
      const p = payload as
        | (VsPos & {
            identity?: string;
            aircraft?: VsAircraft | null;
            phase?: string | null;
          })
        | undefined;
      if (!p || p.identity === self.identity) return;
      // (v6.2.2) The rival's aircraft only changes very rarely — we
      // only update (and persist) when it differs, not on every tick.
      const prevAc = get().rivalAircraft;
      const acChanged =
        !!p.aircraft &&
        (!prevAc ||
          prevAc.registration !== p.aircraft.registration ||
          prevAc.aircraftType !== p.aircraft.aircraftType ||
          prevAc.airlineName !== p.aircraft.airlineName);
      // (v6.2.36) Accumulates the rival's trace HERE (in the store), not in the
      // map: so it stays complete even if you are not in the FlightBook when
      // the rival flies. Same anti-jump criterion the map used before.
      const prevTrack = get().rivalTrack;
      let nextTrack = prevTrack;
      const last = prevTrack[prevTrack.length - 1];
      if (
        !last ||
        Math.abs(last.lat - p.lat) >= 1e-6 ||
        Math.abs(last.lon - p.lon) >= 1e-6
      ) {
        if (last && (Math.abs(last.lat - p.lat) > 1.5 || Math.abs(last.lon - p.lon) > 1.5)) {
          nextTrack = [{ lat: p.lat, lon: p.lon }];
        } else {
          nextTrack = [...prevTrack, { lat: p.lat, lon: p.lon }].slice(-3000);
        }
      }
      set({
        rivalPos: { lat: p.lat, lon: p.lon, heading: p.heading, alt: p.alt, gs: p.gs },
        rivalPosAt: Date.now(),
        rivalPhase: p.phase ?? null,
        rivalTrack: nextTrack,
        ...(acChanged ? { rivalAircraft: p.aircraft } : {}),
      });
      if (acChanged) persist();
    });
    // (v6.1 #34) Rival's landing result.
    ch.on("broadcast", { event: "landing" }, ({ payload }) => {
      const p = payload as (VsLanding & { identity?: string }) | undefined;
      if (!p || p.identity === self.identity) return;
      set({ rivalLanding: { fpm: p.fpm, grade: p.grade } });
      persist(); // (v6.2.2) saves the rival's landing for this flight
      recordDuelIfComplete(); // (v6.2.11) notice if the duel is already complete
    });

    ch.subscribe((status) => {
      if (status === "SUBSCRIBED") {
        set({ connected: true });
        void ch.track({
          identity: self.identity,
          name: self.name,
          ofp: self.ofp,
        });
        // (v6.2.3) Refresh in case the rival flew in the meantime.
        fetchPersistedResults(name, self);
      } else if (status === "CLOSED" || status === "CHANNEL_ERROR") {
        set({ connected: false });
      }
    });

    channel = ch;
    // (v6.2.3) Immediate load of persisted results (offline rival included).
    fetchPersistedResults(name, self);
  },

  broadcastPos: (pos, phase) => {
    if (!channel || !get().connected) return;
    const self = get().self;
    void channel.send({
      type: "broadcast",
      event: "pos",
      // (v6.2.2) We attach the REAL aircraft so the rival shows the correct
      // photo. (v6.2.7) + the phase, for the rival's "Flying now" panel.
      payload: {
        identity: self?.identity,
        aircraft: get().selfAircraft,
        phase: phase ?? null,
        ...pos,
      },
    });
  },

  setSelfAircraft: (a) => {
    const cur = get().selfAircraft;
    if (
      cur &&
      cur.registration === a.registration &&
      cur.aircraftType === a.aircraftType &&
      cur.airlineName === a.airlineName
    ) {
      return; // sin cambios
    }
    set({ selfAircraft: a });
    persist(); // (v6.2.2) saves the own real aircraft for this flight
    upsertResult(); // (v6.2.3) shares the real aircraft with the rival (async)
  },

  dismissDuelNotice: (channel) => {
    const next = get().duelNotices.filter((d) => d.channel !== channel);
    set({ duelNotices: next });
    saveDuelNotices(next);
  },

  broadcastLanding: (result) => {
    // Sets the own landing (even if there is no channel) and emits it to the rival.
    set({ selfLanding: result });
    persist(); // (v6.2.2) persists the own FPM for this flight (#1)
    upsertResult(); // (v6.2.3) shares the FPM with the rival even if offline
    recordDuelIfComplete(); // (v6.2.11) notice if the duel is already complete
    if (!channel || !get().connected) return;
    const self = get().self;
    void channel.send({
      type: "broadcast",
      event: "landing",
      payload: { identity: self?.identity, ...result },
    });
  },

  stop: () => {
    if (channel && client) {
      try {
        void client.removeChannel(channel);
      } catch {
        /* ignore */
      }
    }
    channel = null;
    currentChannelName = "";
    currentTopic = "";
    set({
      connected: false,
      currentChannel: "",
      rival: null,
      rivalPos: null,
      rivalTrack: [],
      matchReady: false,
      selfLanding: null,
      rivalLanding: null,
      rivalAircraft: null,
      rivalPhase: null,
    });
  },
  };
});

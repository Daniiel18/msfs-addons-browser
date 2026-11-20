import { useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { api, isTauri } from "../lib/tauri";
import { useSettingsStore } from "../stores/useSettingsStore";
import { useSimBriefStore } from "../stores/useSimBriefStore";
import { useFlightLogStore } from "../stores/useFlightLogStore";
import {
  useLiveVsStore,
  vsCallsignOwner,
  syncVsMetrics,
  type VsOfp,
} from "../stores/useLiveVsStore";
import {
  DEFAULT_VS_SUPABASE_URL,
  DEFAULT_VS_SUPABASE_KEY,
  normalizeSupabaseUrl,
} from "../lib/liveVsConfig";
import { useCrewLiveStore } from "../stores/useCrewLiveStore";

/**
 * (v6 #3) Headless component that orchestrates Live VS: it sets up the Supabase channel with
 * the pilot's identity + their current OFP, and emits the live position. It
 * paints nothing (the button/modal/marker live in their own components). It is mounted
 * once in App.
 */
export function LiveVsManager() {
  const url = useSettingsStore((s) => s.settings.vsSupabaseUrl);
  const key = useSettingsStore((s) => s.settings.vsSupabaseKey);
  const flights = useSimBriefStore((s) => s.flights);
  const start = useLiveVsStore((s) => s.start);
  const stop = useLiveVsStore((s) => s.stop);
  const broadcastPos = useLiveVsStore((s) => s.broadcastPos);
  const broadcastLanding = useLiveVsStore((s) => s.broadcastLanding);
  const setSelfAircraft = useLiveVsStore((s) => s.setSelfAircraft);

  const [identity, setIdentity] = useState<{ identity: string; name: string } | null>(
    null,
  );
  const entries = useFlightLogStore((s) => s.entries);

  // Pilot identity (daniel/hector) once.
  useEffect(() => {
    api
      .pilotProfile()
      .then((p) => setIdentity({ identity: p.identity, name: p.name }))
      .catch(() => {});
  }, []);

  // Credentials: those in Settings rule; if empty, we use the
  // default embedded ones. The URL is normalized (strips /rest/v1).
  const u = normalizeSupabaseUrl((url ?? "").trim() || DEFAULT_VS_SUPABASE_URL);
  const k = (key ?? "").trim() || DEFAULT_VS_SUPABASE_KEY;

  // (v6.2.13) SHARED SimBrief account: the list brings both pilots'
  // OFPs. We pick the one that belongs to ME by the callsign rule (Héctor =
  // "357", the rest = Daniel) instead of the most recent — so I never claim
  // the other's flight and the numbers do not get crossed in the database. If I
  // do not yet know my identity, I do not start (so as not to upload a wrong OFP).
  // Only the two crew members join Crew VS and the live presence: a guest
  // (any other installation) never broadcasts its position.
  const crew = identity?.identity === "daniel" || identity?.identity === "hector";
  const ofp = crew && identity != null ? flights.find((f) => vsCallsignOwner(f.callsign) === identity.identity) : undefined;

  // Start / stop the channel when credentials, identity or OFP change.
  useEffect(() => {
    if (!u || !k || !identity || !ofp) {
      stop();
      return;
    }
    // (v6.2.13) Channel per calendar DAY (UTC) + route — NOT by the OFP's
    // timestamp. This way each pilot's different OFPs meet in the same
    // duel and the name matches the one the FlightBook history uses
    // (which builds the channel with the flight's date). Before it used the OFP's
    // epoch → it never matched and the Crew VS button stayed off.
    const date = new Date().toISOString().slice(0, 10);
    if (!ofp.originIcao || !ofp.destinationIcao || !date) {
      stop();
      return;
    }
    const vsOfp: VsOfp = {
      origin: ofp.originIcao,
      dest: ofp.destinationIcao,
      date,
      aircraft: ofp.aircraftIcao,
      registration: ofp.aircraftReg ?? null,
      callsign: ofp.callsign,
      flightNumber: ofp.flightNumber,
    };
    start(u, k, { identity: identity.identity, name: identity.name, ofp: vsOfp });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [
    u,
    k,
    identity?.identity,
    ofp?.ofpId,
    ofp?.originIcao,
    ofp?.destinationIcao,
  ]);

  // (8.4.x) Presence always on with the other pilot («In flight»
  // screen): it does not depend on the OFP, only on the identity and the credentials.
  useEffect(() => {
    if (!u || !k || !identity || !crew) {
      useCrewLiveStore.getState().stop();
      return;
    }
    useCrewLiveStore.getState().start(u, k, { identity: identity.identity, name: identity.name });
  }, [u, k, crew, identity?.identity, identity?.name]);
  useEffect(() => () => useCrewLiveStore.getState().stop(), []);

  // Emit the live position every 1.5s (the store no-ops if there is no channel).
  useEffect(() => {
    let tick = 0;
    const interval = setInterval(() => {
      const s = useFlightLogStore.getState().status;
      // (v6.2.2) Set the REAL aircraft in flight (registration/airline from the sim) before
      // broadcasting the position — so the card shows the right photo and the
      // rival receives the real aircraft, not the OFP's.
      if (s?.aircraftRegistration || s?.aircraftAirline || s?.aircraftIcao) {
        setSelfAircraft({
          registration: s.aircraftRegistration ?? null,
          aircraftType: s.aircraftIcao ?? null,
          airlineName: s.aircraftAirline ?? null,
        });
      }
      if (s?.currentLat != null && s.currentLon != null) {
        broadcastPos(
          {
            lat: s.currentLat,
            lon: s.currentLon,
            heading: s.currentHeadingDeg ?? 0,
            alt: s.currentAltFt ?? 0,
            gs: s.currentGroundSpeedKt ?? 0,
          },
          s.phaseLabel ?? null,
        );
        // (8.4.x) To the presence, every 3 s: position + current flight.
        tick += 1;
        if (tick % 2 === 0) {
          const plan = useSimBriefStore
            .getState()
            .flights.find((f) => f.originIcao === s.originIcao && f.destinationIcao === s.destinationIcao);
          useCrewLiveStore.getState().sendPos(
            {
              lat: s.currentLat,
              lon: s.currentLon,
              heading: s.currentHeadingDeg ?? 0,
              alt: s.currentAltFt ?? 0,
              gs: s.currentGroundSpeedKt ?? 0,
            },
            s.phaseLabel ?? null,
            {
              origin: s.originIcao ?? null,
              dest: s.destinationIcao ?? plan?.destinationIcao ?? null,
              callsign: plan?.callsign ?? null,
              aircraft: s.aircraftIcao ?? plan?.aircraftIcao ?? null,
              registration: s.aircraftRegistration ?? plan?.aircraftReg ?? null,
              airline: s.aircraftAirline ?? null,
            },
          );
        }
      }
    }, 1500);
    return () => clearInterval(interval);
  }, [broadcastPos, setSelfAircraft]);

  // (v8.3) Fills in Supabase the metrics (max altitude/speed, distance)
  // of my duels that do not have them yet: the old ones when opening the app and today's
  // when the flight closes (the FlightBook reloads its flights). With a wait so as
  // not to query on every back-to-back reload.
  useEffect(() => {
    if (!identity || !crew) return;
    const timer = setTimeout(() => {
      void syncVsMetrics(identity.identity, useFlightLogStore.getState().entries);
    }, 5000);
    return () => clearTimeout(timer);
  }, [identity?.identity, crew, entries]);

  // (v6.1 #34) On touchdown the watcher emits `landing://osd` with the FPM/grade.
  // We relay it to the rival for the duel's final comparison.
  useEffect(() => {
    if (!isTauri) return;
    const un = listen<{ fpm: number; grade: string; bounced?: boolean; test?: boolean }>("landing://osd", (e) => {
      const p = e.payload;
      if (p && typeof p.fpm === "number" && !p.bounced && !p.test) {
        broadcastLanding({ fpm: p.fpm, grade: p.grade });
      }
    });
    return () => {
      un.then((f) => f()).catch(() => {});
    };
  }, [broadcastLanding]);

  return null;
}

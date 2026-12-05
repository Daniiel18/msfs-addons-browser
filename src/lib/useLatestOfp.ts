import { useMemo } from "react";
import { useSimBriefStore } from "../stores/useSimBriefStore";
import { useFlightLogStore } from "../stores/useFlightLogStore";
import type { FlightLogEntry, SimBriefFlight } from "./types";

/**
 * (04/12) #24: an OFP already flown (a closed flight on its route that
 * started after it was generated) is no longer a plan to prepare.
 */
export function isFlownOfp(ofp: SimBriefFlight, entries: FlightLogEntry[]): boolean {
  const generated = ofp.generatedAt ? parseInt(ofp.generatedAt, 10) * 1000 : 0;
  const orig = ofp.originIcao.toUpperCase();
  const dest = ofp.destinationIcao.toUpperCase();
  return entries.some(
    (e) =>
      e.endedAt != null &&
      (e.originIcao ?? "").toUpperCase() === orig &&
      (e.destinationIcao ?? "").toUpperCase() === dest &&
      Date.parse(e.startedAt) >= generated - 3600_000,
  );
}

/** The SimBrief OFPs not flown yet. */
export function useOpenOfps(): SimBriefFlight[] {
  const ofps = useSimBriefStore((s) => s.flights);
  const entries = useFlightLogStore((s) => s.entries);
  return useMemo(() => ofps.filter((f) => !isFlownOfp(f, entries)), [ofps, entries]);
}

/** An OFP older than this is no longer the "next flight". */
export const NEXT_OFP_MAX_AGE_MS = 36 * 60 * 60 * 1000;

/** Most recent SimBrief OFP if it is less than 36 h old ("next flight").
 *  (8.4.x) Shared by Home and the «In flight» screen. */
export function useLatestOfp() {
  const ofps = useOpenOfps();
  return useMemo(() => {
    let best: (typeof ofps)[number] | null = null;
    let bestTs = 0;
    for (const f of ofps) {
      const ts = f.generatedAt ? parseInt(f.generatedAt, 10) * 1000 : 0;
      if (ts > bestTs) {
        best = f;
        bestTs = ts;
      }
    }
    return best && Date.now() - bestTs < NEXT_OFP_MAX_AGE_MS ? best : null;
  }, [ofps]);
}

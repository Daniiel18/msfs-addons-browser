import { useMemo } from "react";
import { useSimBriefStore } from "../stores/useSimBriefStore";

/** An OFP older than this is no longer the "next flight". */
export const NEXT_OFP_MAX_AGE_MS = 36 * 60 * 60 * 1000;

/** Most recent SimBrief OFP if it is less than 36 h old ("next flight").
 *  (8.4.x) Shared by Home and the «In flight» screen. */
export function useLatestOfp() {
  const ofps = useSimBriefStore((s) => s.flights);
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

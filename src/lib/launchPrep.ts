import { t } from "./i18n";
import { usePreflightStore } from "../stores/usePreflightStore";
import { useFerryStore } from "../stores/useFerryStore";
import { useToastStore } from "../stores/useToastStore";

let running: Promise<boolean> | null = null;

/**
 * (04/12) #24: before Launch opens the sim, the plan's aircraft is moved to
 * the origin (transfer, without waiting for it to arrive) and reserved when
 * its real flights could move it. A repeated click shares the same run, and
 * the plan's checks reload after each step, so nothing is done twice.
 * Resolves `false` (and says why) when a step failed: nothing is launched.
 */
export function prepareAircraftForLaunch(): Promise<boolean> {
  running ??= run().finally(() => {
    running = null;
  });
  return running;
}

async function run(): Promise<boolean> {
  const prep = usePreflightStore.getState().launchPrep;
  const push = useToastStore.getState().push;
  if (prep.ferry) {
    const f = prep.ferry;
    try {
      await useFerryStore.getState().request(f.registration, f.toIcao, f.model);
      push({
        kind: "success",
        title: t("launch.prep.ferry_done", { reg: f.registration, to: f.toIcao, duration: f.duration }),
        message: t("preflight.ferry.requested_hint", { cost: f.cost }),
        ttlMs: 6000,
      });
    } catch (e) {
      push({ kind: "error", title: t("launch.prep.ferry_failed", { reg: f.registration }), message: String(e) });
      return false;
    }
  }
  if (prep.reserve) {
    try {
      const r = await useFerryStore.getState().reserve(prep.reserve);
      push({
        kind: "success",
        title: t(r.airborne ? "preflight.reserve.done_airborne" : "preflight.reserve.done"),
        ttlMs: 3600,
      });
    } catch (e) {
      push({ kind: "error", title: t("launch.prep.reserve_failed", { reg: prep.reserve }), message: String(e) });
      return false;
    }
  }
  return true;
}

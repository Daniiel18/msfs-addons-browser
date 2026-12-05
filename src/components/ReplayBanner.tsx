/**
 * (v4.0.0 P7.7) Top-right banner that appears when the watcher detects
 * Replay or Slew mode active in the simulator.
 *
 * The backend emits `flight://replay` with payload:
 *   { active: bool, simRate: number, isSlew: bool }
 *
 * While it is active, the watcher FREEZES all the state machine logic:
 * it does not persist the track, does not transition OOOI, does not write FPM.
 * This avoids corrupting the DB with relived telemetry when the pilot
 * uses replay to review their own landing, or when moving
 * freely with Slew.
 */

import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { AnimatePresence, motion } from "framer-motion";
import { PauseCircle, RotateCcw } from "lucide-react";
import { useEffect, useState } from "react";

import { t } from "../lib/i18n";
import { isTauri } from "../lib/tauri";

interface ReplayPayload {
  active: boolean;
  simRate: number;
  isSlew: boolean;
  isExternalReplay: boolean;
  /** "external_replay" | "slew" | "time_regress" | "sim_rate" | "normal" */
  cause: string;
}

export function ReplayBanner() {
  const [state, setState] = useState<ReplayPayload | null>(null);

  useEffect(() => {
    // (v7.4.2) In the browser demo there is no Tauri backend: `listen`
    // threw "Cannot read properties of undefined (transformCallback)".
    if (!isTauri) return;
    let unlisten: UnlistenFn | null = null;
    listen<ReplayPayload>("flight://replay", (event) => {
      if (event.payload.active) {
        setState(event.payload);
      } else {
        setState(null);
      }
    })
      .then((fn) => {
        unlisten = fn;
      })
      .catch((e) => {
        // eslint-disable-next-line no-console
        console.error("[ReplayBanner] listen failed", e);
      });
    return () => {
      if (unlisten) unlisten();
    };
  }, []);

  // (05/12) A resumed save is not a replay: its own calmer wording.
  const resuming = state?.cause === "reload";

  return (
    <AnimatePresence>
      {state && (
        <motion.div
          initial={{ opacity: 0, y: -20 }}
          animate={{ opacity: 1, y: 0 }}
          exit={{ opacity: 0, y: -20 }}
          transition={{ duration: 0.18 }}
          className={`fixed left-1/2 top-3 z-[85] -translate-x-1/2 transform rounded-full border px-4 py-1.5 shadow-2xl backdrop-blur ${
            resuming ? "border-sky-400/40 bg-sky-950/90" : "border-rose-400/40 bg-rose-950/90"
          }`}
        >
          {resuming ? (
            <div className="flex items-center gap-2 text-xs font-semibold uppercase tracking-wider text-sky-200">
              <RotateCcw size={14} className="animate-spin text-sky-300 [animation-direction:reverse] [animation-duration:2s]" />
              <span>{t("flight.replay.resuming")}</span>
            </div>
          ) : (
            <div className="flex items-center gap-2 text-xs font-semibold uppercase tracking-wider text-rose-200">
              <PauseCircle size={14} className="text-rose-300" />
              <span>{t("flight.replay.banner")}</span>
              <span className="rounded bg-rose-900/80 px-1.5 py-0.5 font-mono text-[11px] text-rose-100">
                {state.isExternalReplay
                  ? "REPLAY"
                  : state.isSlew
                    ? "SLEW"
                    : state.cause === "time_regress"
                      ? "TIME"
                      : `${state.simRate.toFixed(2)}×`}
              </span>
            </div>
          )}
        </motion.div>
      )}
    </AnimatePresence>
  );
}

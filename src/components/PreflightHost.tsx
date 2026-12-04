import { useEffect, useRef } from "react";
import { PreflightModal } from "./PreflightModal";
import { usePreflightStore } from "../stores/usePreflightStore";
import { useOpenOfps } from "../lib/useLatestOfp";
import { useToastStore } from "../stores/useToastStore";
import { pickTodayPlan } from "../lib/preflight";
import { usePreflight } from "../lib/usePreflight";
import { t } from "../lib/i18n";

/** Time for the new OFP's checks to finish loading (transfer,
 *  GSX, Tech Log…) before counting their pending points. */
const SETTLE_MS = 4000;

/**
 * (v6.2.34) App-level host of the pre-flight:
 *  · Renders the modal when `usePreflightStore.open`.
 *  · Watches the DAY's OFP.
 *
 * (8.4.x) The modal NO longer opens by itself (the user's request): on landing the
 * aircraft stays at the destination, the transfer check went to "pending" and
 * the modal popped up over the sim. Now a NEW OFP only leaves a
 * clickable notice (if it has points to review) and is marked as soon as it arrives,
 * so whatever changes during or after the flight does not warn again. The
 * pre-flight is opened from Home or the bell.
 */
export function PreflightHost() {
  const open = usePreflightStore((s) => s.open);
  const setOpen = usePreflightStore((s) => s.setOpen);
  const flights = useOpenOfps();
  const lastAlerted = usePreflightStore((s) => s.lastAlertedOfp);
  const setLastAlerted = usePreflightStore((s) => s.setLastAlertedOfp);
  const { issues, launchPrep } = usePreflight().result;
  const prepSig = JSON.stringify(launchPrep);
  useEffect(() => {
    usePreflightStore.getState().setLaunchPrep(JSON.parse(prepSig));
  }, [prepSig]);
  const issuesRef = useRef(issues);
  issuesRef.current = issues;
  const timer = useRef<number | null>(null);
  useEffect(
    () => () => {
      if (timer.current != null) window.clearTimeout(timer.current);
    },
    [],
  );

  useEffect(() => {
    const plan = pickTodayPlan(flights);
    if (!plan || plan.ofpId === lastAlerted) return;
    setLastAlerted(plan.ofpId);
    if (timer.current != null) window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => {
      timer.current = null;
      const n = issuesRef.current;
      if (n <= 0) return;
      useToastStore.getState().push({
        kind: "info",
        title: t("preflight.notice.title"),
        message: t("preflight.notice.body", { n: String(n) }),
        onClick: () => setOpen(true),
        ttlMs: 12000,
      });
    }, SETTLE_MS);
  }, [flights, lastAlerted, setLastAlerted, setOpen]);

  return open ? <PreflightModal onClose={() => setOpen(false)} /> : null;
}

import { t } from "./i18n";
import { useAppStore } from "../stores/useAppStore";
import { useConfirmStore } from "../stores/useConfirmStore";
import { normalizeTechLogReg, useTechLogStore } from "../stores/useTechLogStore";
import { useToastStore } from "../stores/useToastStore";
import { api } from "./tauri";

/**
 * Before launching: an aircraft the Tech Log marks NO-GO is not blocked (the
 * pilot decides), but the pilot is told why and may open its maintenance
 * instead. Taking off NO-GO still counts against the flight's score.
 * Resolves `true` when the launch should go ahead.
 */
export async function confirmNoGoLaunch(registration: string | null | undefined): Promise<boolean> {
  if (!registration) return true;
  const mx = useTechLogStore.getState().dispatch[normalizeTechLogReg(registration)];
  if (mx?.status !== "NO_GO") return true;
  // (29/11) Fixes queued in TechLog (it applies them when the sim opens):
  // what is fixed then doesn't warn now. Read fresh, the queue may have just changed.
  if (useTechLogStore.getState().isManaged(registration)) {
    const fresh = await api.techlogAircraft(registration).catch(() => null);
    if (fresh && fresh.dispatch.status !== "NO_GO") return true;
    if (fresh?.dispatchPending && fresh.dispatchPending.status !== "NO_GO") {
      useToastStore.getState().push({
        kind: "info",
        title: t("launch.nogo.queued_title", { reg: registration }),
        message: t("launch.nogo.queued_body"),
      });
      return true;
    }
  }
  const choice = await useConfirmStore.getState().ask({
    title: t("launch.nogo.title", { reg: registration }),
    lines: [t("launch.nogo.body"), ...mx.reasons.slice(0, 3)],
    confirmLabel: t("launch.nogo.launch_anyway"),
    secondaryLabel: t("launch.nogo.open_mx"),
    tone: "danger",
  });
  if (choice === "secondary") useAppStore.getState().requestHangarFocus(registration);
  return choice === "confirm";
}

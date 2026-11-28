import { t } from "./i18n";
import { useAppStore } from "../stores/useAppStore";
import { useConfirmStore } from "../stores/useConfirmStore";
import { normalizeTechLogReg, useTechLogStore } from "../stores/useTechLogStore";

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

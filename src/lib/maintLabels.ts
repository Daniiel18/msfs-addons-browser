import { t } from "./i18n";

/**
 * (19/10) Readable name of a `maintenance_log` component. The charges
 * for maintenance done in TechLog arrive as `techlog:<type>:<detail>`
 * (see `techlog::sync_charges`); the rest are SimFleet ids.
 */
/** (8.4.x) Refund of a service (water, toilets, catering) that GSX charged on
 *  the same scale: `refund:gsx:<component of the original charge>`. */
const REFUND_PREFIX = "refund:gsx:";

export function isRefundComponent(component: string): boolean {
  return component.startsWith(REFUND_PREFIX);
}

export function maintComponentLabel(component: string): string {
  if (isRefundComponent(component)) {
    // "refund:gsx:mx:service:WATER" → "WATER".
    const svc = (component.slice(REFUND_PREFIX.length).split(":")[2] ?? "").toUpperCase();
    const known = ["WATER", "WASTE", "CATERING"].includes(svc);
    return t("economy.refund_gsx", { name: known ? t(`economy.refund_svc.${svc}`) : svc });
  }
  // (19/10) Stage 3: the charges of SimFleet's Tech Log arrive as
  // `mx:<type>:<detail>` (same format as those of TechLog).
  const own = component.startsWith("mx:");
  if (!own && !component.startsWith("techlog:")) return t(`economy.comp.${component}`);
  const [, kind, ...rest] = component.split(":");
  const label = maintChargeLabel(kind, rest.join(":"));
  return own ? label.replace(/^TechLog/, "SimFleet") : label;
}

function maintChargeLabel(kind: string, detail: string): string {
  switch (kind) {
    case "part_replace":
      return t("techlog.charge.part_replace", { name: detail });
    case "part_repair":
      return t("techlog.charge.part_repair", { name: detail });
    case "service":
      return t("techlog.charge.service", { name: detail });
    case "defect":
      return t("techlog.charge.defect", { name: detail });
    case "check":
      return t("techlog.charge.check", { name: detail });
    default:
      return `TechLog · ${detail || kind}`;
  }
}

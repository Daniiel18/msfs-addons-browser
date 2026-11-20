import { Wrench } from "lucide-react";
import { t } from "../lib/i18n";

/**
 * (v5.0.0) "Optimizable" micro-badge: a YELLOW wrench that
 * marks the sceneries to which the FPS optimizer CAN be applied
 * (they have "Optional Configuration" in SceneryAddons). If an
 * airport does not carry it, it has no options and its modal stays locked.
 * Shared by the Link Map (airport nodes).
 */
export function PerfBadge({
  className = "",
  showLabel = true,
}: {
  className?: string;
  showLabel?: boolean;
}) {
  return (
    <span
      title={t("perf.badge_title")}
      className={`inline-flex items-center gap-0.5 rounded-md bg-amber-400/90 px-1.5 py-0.5 text-[10px] font-bold uppercase tracking-wide text-amber-950 shadow-sm ring-1 ring-amber-300 ${className}`}
    >
      <Wrench className="h-3 w-3" />
      {showLabel && "FPS"}
    </span>
  );
}

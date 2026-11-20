import { airportRegion, regionBadgeClass } from "../lib/oaciRegion";

/**
 * (v5.0.0) Region/country micro-badge from the ICAO. Color by
 * continent. Shared by the Map card, the sidebar and the Link Map's
 * airport nodes so the user can identify at a glance
 * which region each airport belongs to.
 */
export function RegionBadge({
  icao,
  className = "",
  showLabel = true,
}: {
  icao: string | null | undefined;
  className?: string;
  /** Shows the country name next to the code (false = code only). */
  showLabel?: boolean;
}) {
  const r = airportRegion(icao);
  return (
    <span
      title={r.label}
      className={`inline-flex items-center gap-1 rounded-md px-2 py-0.5 text-[11px] font-bold uppercase tracking-wide shadow-sm ring-1 ${regionBadgeClass(
        r.continent,
      )} ${className}`}
    >
      <span className="font-mono">{r.code}</span>
      {showLabel && (
        <span className="max-w-[10rem] truncate font-semibold normal-case tracking-normal">
          {r.label}
        </span>
      )}
    </span>
  );
}

import { isFromDeveloper } from "./addonMatch";
import type { CommunityPackage, GsxLocalProfile } from "./types";

export type GsxStatus = "none" | "ok" | "orphan" | "duplicate" | "other_scenery";

export interface GsxStatusInfo {
  status: GsxStatus;
  profiles: GsxLocalProfile[];
  /** With `other_scenery`, the developer the profile names. */
  otherDev?: string;
}

/**
 * (05/11) State of an airport's GSX profile. «From another scenery» only shows
 * if the profile name cites another developer from the catalog: a name with no
 * hint, like `cyeg-ee7mjp.ini`, says nothing and counts as correct.
 */
export function gsxStatusFor(
  icao: string,
  sceneries: CommunityPackage[],
  profiles: GsxLocalProfile[],
): GsxStatusInfo {
  const own = profiles.filter((p) => p.icao === icao.toUpperCase());
  if (own.length === 0) return { status: "none", profiles: own };
  if (own.length > 1) return { status: "duplicate", profiles: own };
  if (sceneries.length === 0) return { status: "orphan", profiles: own };
  const dev = own[0].sceneryDev;
  if (dev && !sceneries.some((p) => isFromDeveloper(p, dev))) {
    return { status: "other_scenery", profiles: own, otherDev: dev };
  }
  return { status: "ok", profiles: own };
}

import type { GsxParkingKind } from "./types";

/** (19/10) Color of each position type of a GSX profile. Shared by
 *  the Scenery map pins and the card's gate list. */
export const GSX_KIND_COLORS: Record<GsxParkingKind, string> = {
  gate: "#35cdb2",
  parking: "#38bdf8",
  ramp: "#a1a1a6",
  cargo: "#f59e0b",
  military: "#a3a3a3",
  pad: "#a78bfa",
  other: "#c4c4c8",
};

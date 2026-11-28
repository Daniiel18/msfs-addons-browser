import type { FlightLogEntry } from "./types";

/**
 * Whether a FlightBook row is a finished flight. A flight still open in the
 * database (no `endedAt`) is listed too, because an open row keeps the
 * default `completed` status: the live one, or one left open when the sim
 * crashed, which the app closes as incomplete only after 24 h without a
 * position, so it can still be resumed. One that already landed counts as
 * finished even before its engines-off close.
 */
export function isFinishedFlight(e: FlightLogEntry): boolean {
  return e.status === "completed" && (e.endedAt !== null || e.landingFpm != null);
}

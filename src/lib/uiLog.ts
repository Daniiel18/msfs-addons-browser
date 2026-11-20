import { invoke } from "@tauri-apps/api/core";
import { isTauri } from "./tauri";

/**
 * Problems of the interface written into `simfleet.log` (target `ui`), so a
 * support case shows what failed on screen. At most 30 a minute: a loop that
 * keeps failing must not flood the log.
 */
const PER_MINUTE = 30;
let minute = 0;
let sent = 0;

export function uiLog(level: "error" | "warn", message: string): void {
  if (!isTauri) return;
  const now = Math.floor(Date.now() / 60_000);
  if (now !== minute) {
    minute = now;
    sent = 0;
  }
  if (++sent > PER_MINUTE) return;
  void invoke("ui_log", { level, message }).catch(() => {});
}

/** Readable text of anything thrown or rejected. */
export function describeError(e: unknown): string {
  if (e instanceof Error) return e.stack ?? `${e.name}: ${e.message}`;
  if (typeof e === "string") return e;
  try {
    return JSON.stringify(e) ?? String(e);
  } catch {
    return String(e);
  }
}

/** Uncaught errors and unhandled promise rejections of this window go to
 *  the log too (installed once, from `main.tsx`). */
export function logUncaughtErrors(): void {
  window.addEventListener("error", (ev) => {
    const where = ev.filename ? ` (${ev.filename}:${ev.lineno}:${ev.colno})` : "";
    uiLog("error", `uncaught: ${ev.error ? describeError(ev.error) : ev.message}${where}`);
  });
  window.addEventListener("unhandledrejection", (ev) => {
    uiLog("error", `unhandled rejection: ${describeError(ev.reason)}`);
  });
}

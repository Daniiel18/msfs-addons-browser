import { invoke } from "@tauri-apps/api/core";
import { isTauri } from "./tauri";

/**
 * (v7.4.0) DESKTOP notices, separate from the in-app `<Toaster/>`. They are
 * fired mainly when the window is in the BACKGROUND: SimFleet usually
 * runs minimized to the tray while the user flies, so a "download finished"
 * notice has to arrive even if the app is not in front.
 * When the window HAS focus we let the in-app toast do the work and do
 * NOT duplicate (except `force`, e.g. errors).
 *
 * (23/10) They are no longer Windows notifications (Windows design and, in the
 * test environment, signed by "PowerShell"): they are a window of their own with
 * SimFleet's design in the screen corner, above the sim and without
 * stealing its focus (`desktop_notice` in the backend).
 *
 * The "Desktop notices" setting (`pref_desktop_notices`) is applied by the
 * backend, which also raises notices of its own. In a browser (demo build)
 * all of this is a no-op.
 */

/** Is the main window focused right now? */
async function windowFocused(): Promise<boolean> {
  try {
    const { getCurrentWindow } = await import("@tauri-apps/api/window");
    return await getCurrentWindow().isFocused();
  } catch {
    // If we cannot know, we assume NOT focused so as not to swallow the notice.
    return false;
  }
}

export interface NativeNotifyOptions {
  title: string;
  body?: string;
  /** Notice color (default "info"). */
  kind?: "info" | "success" | "error";
  /** Notify even if the window is focused (e.g. errors). */
  force?: boolean;
}

/**
 * Shows a desktop notice. Nothing happens in the browser (demo) or while the
 * window has focus (unless `force`); the backend drops it when the user
 * turned desktop notices off. Never throws: failures are logged.
 */
export async function nativeNotify(opts: NativeNotifyOptions): Promise<void> {
  if (!isTauri) return;
  try {
    if (!opts.force && (await windowFocused())) return;
    await invoke("desktop_notice", {
      title: opts.title,
      body: opts.body ?? null,
      kind: opts.kind ?? "info",
    });
  } catch (e) {
    console.warn("[nativeNotify] failed:", e);
  }
}

import { useEffect, useState, type ReactNode } from "react";
import { Minus, Square, X, Copy } from "lucide-react";
import { isTauri } from "../lib/tauri";
import { t } from "../lib/i18n";

/**
 * The app's single top bar (Redesign F1).
 *
 * Before there were TWO rows: the custom titlebar (36px, logo + window
 * controls) and the app header (repeated logo + shortcuts). Now it is
 * a single 44px row to the right of the side menu:
 *   · `leading`  → global search (opens the Ctrl+K palette).
 *   · `actions`  → global shortcuts (notifications, downloads, pilot…).
 *   · Window controls (minimize / maximize / close) on the right.
 *
 * The window runs with `decorations: false` in `tauri.conf.json`, so
 * this bar keeps `data-tauri-drag-region`: the background and the spacer
 * drag the window (and double click maximizes); the buttons do not.
 */
export function TitleBar({
  leading,
  actions,
}: {
  leading?: ReactNode;
  actions?: ReactNode;
}) {
  const [maximized, setMaximized] = useState(false);

  useEffect(() => {
    if (!isTauri) return;
    let cancelled = false;
    let unlisten: (() => void) | null = null;
    (async () => {
      try {
        const { getCurrentWindow } = await import("@tauri-apps/api/window");
        const win = getCurrentWindow();
        const m = await win.isMaximized();
        if (!cancelled) setMaximized(m);
        // Re-read when the user maximizes/restores by another route
        // (double click on the drag region, OS shortcuts).
        const off = await win.onResized(async () => {
          if (cancelled) return;
          const next = await win.isMaximized().catch(() => false);
          setMaximized(next);
        });
        if (cancelled) off();
        else unlisten = off;
      } catch {
        // No-Tauri (vitest, demo) — silenciamos.
      }
    })();
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, []);

  const callWin = async (op: "minimize" | "toggleMaximize" | "close") => {
    try {
      const { getCurrentWindow } = await import("@tauri-apps/api/window");
      const win = getCurrentWindow();
      if (op === "minimize") await win.minimize();
      else if (op === "toggleMaximize") await win.toggleMaximize();
      else if (op === "close") await win.close();
    } catch (e) {
      console.warn("titlebar window op failed:", e);
    }
  };

  return (
    <header
      data-tauri-drag-region
      className="app-shell-header relative z-40 flex h-11 shrink-0 select-none items-center gap-3 border-b border-sf-border/70 bg-sf-sidebar pl-4"
    >
      {leading}

      {/* Spacer: free drag area between the search box and the shortcuts. */}
      <div data-tauri-drag-region className="h-full min-w-4 flex-1" />

      {actions && (
        <div className="flex shrink-0 items-center gap-2">{actions}</div>
      )}

      {isTauri ? (
        <div className="ml-1 flex h-full shrink-0 items-center border-l border-sf-border/70">
          <button
            onClick={() => callWin("minimize")}
            title={t("titlebar.minimize")}
            className="inline-flex h-full w-11 items-center justify-center text-sf-muted hover:bg-sf-raised hover:text-sf-text"
          >
            <Minus className="h-3.5 w-3.5" />
          </button>
          <button
            onClick={() => callWin("toggleMaximize")}
            title={maximized ? t("titlebar.restore") : t("titlebar.maximize")}
            className="inline-flex h-full w-11 items-center justify-center text-sf-muted hover:bg-sf-raised hover:text-sf-text"
          >
            {maximized ? (
              <Copy className="h-3 w-3" />
            ) : (
              <Square className="h-3 w-3" />
            )}
          </button>
          <button
            onClick={() => callWin("close")}
            title={t("common.close")}
            className="inline-flex h-full w-11 items-center justify-center text-sf-muted hover:bg-rose-500/90 hover:text-white"
          >
            <X className="h-4 w-4" />
          </button>
        </div>
      ) : (
        <div className="w-2 shrink-0" />
      )}
    </header>
  );
}

import { useState } from "react";
import { createPortal } from "react-dom";
import { convertFileSrc } from "@tauri-apps/api/core";
import { AlertTriangle, ExternalLink, FolderOpen, X } from "lucide-react";
import type { LandingClip } from "../lib/types";
import { api, isTauri } from "../lib/tauri";
import { t } from "../lib/i18n";
import { useEscapeLayer } from "../lib/escapeLayers";
import { useUnits } from "../lib/units";
import { uiLog } from "../lib/uiLog";

/**
 * (8.4.x) Landing video player inside SimFleet (from the
 * FlightBook), with "Show in folder" and "Open in player".
 */
export function ClipPlayerModal({
  clip,
  title,
  onClose,
}: {
  clip: LandingClip;
  /** Flight route ("KSFO → CYYC") or similar. */
  title: string;
  onClose: () => void;
}) {
  useEscapeLayer(() => onClose());
  const u = useUnits();
  // Set when the webview can't play the file (no video frames, a codec it
  // lacks…): a message instead of a black player.
  const [failed, setFailed] = useState(false);

  let src: string | null = null;
  if (isTauri) {
    try {
      // `clip://` (backend `clip_protocol`) answers ranges in larger chunks
      // than the asset protocol, which failed now and then on big clips.
      src = convertFileSrc(clip.path, "clip");
    } catch {
      src = null;
    }
  }

  return createPortal(
    <div role="dialog" aria-modal="true" className="fixed inset-0 z-[60] flex items-center justify-center bg-black/70 p-6" onClick={onClose}>
      <div
        data-sf-overlay
        onClick={(e) => e.stopPropagation()}
        className="flex w-full max-w-4xl flex-col overflow-hidden rounded-2xl border border-sf-border bg-sf-bg shadow-2xl"
      >
        <header className="flex items-center gap-3 border-b border-sf-border px-4 py-3">
          <div className="min-w-0 flex-1">
            <div className="truncate text-sm font-semibold text-sf-text">{t("fb.clip.title")}</div>
            <div className="truncate font-mono text-[11px] text-sf-muted">
              {title}
              {clip.fpm != null ? ` · ${u.fmt.vs(-Math.abs(clip.fpm))}` : ""}
            </div>
          </div>
          <button
            type="button"
            onClick={onClose}
            className="rounded-lg p-1.5 text-sf-muted hover:bg-sf-raised hover:text-sf-text"
            aria-label={t("common.close")}
          >
            <X className="h-4 w-4" />
          </button>
        </header>
        <div className="bg-black">
          {src && failed ? (
            <div className="flex aspect-video flex-col items-center justify-center gap-2 px-6 text-center text-xs text-sf-muted">
              <AlertTriangle className="h-5 w-5 text-amber-300" />
              <p className="text-sf-text/90">{t("fb.clip.cant_play")}</p>
              <p>{t("fb.clip.cant_play_hint")}</p>
            </div>
          ) : src ? (
            <video
              key={src}
              src={src}
              controls
              autoPlay
              playsInline
              className="aspect-video w-full"
              onError={(e) => {
                const err = e.currentTarget.error;
                uiLog("warn", `landing clip can't play (${err?.code ?? "?"} ${err?.message ?? ""}): ${clip.path}`);
                setFailed(true);
              }}
            />
          ) : (
            <div className="flex aspect-video items-center justify-center text-xs text-sf-muted">
              {t("fb.clip.unavailable")}
            </div>
          )}
        </div>
        <footer className="flex items-center justify-end gap-2 px-4 py-3">
          <button
            type="button"
            onClick={() => void api.revealPath(clip.path, true).catch(() => {})}
            className="inline-flex items-center gap-1.5 rounded-lg border border-sf-border px-3 py-1.5 text-xs text-sf-text/90 hover:border-brand-500/40"
          >
            <FolderOpen className="h-3.5 w-3.5" />
            {t("fb.clip.show_folder")}
          </button>
          <button
            type="button"
            onClick={() => void api.openLocalPath(clip.path).catch(() => {})}
            className="inline-flex items-center gap-1.5 rounded-lg border border-sf-border px-3 py-1.5 text-xs text-sf-text/90 hover:border-brand-500/40"
          >
            <ExternalLink className="h-3.5 w-3.5" />
            {t("fb.clip.open_external")}
          </button>
        </footer>
      </div>
    </div>,
    document.body,
  );
}

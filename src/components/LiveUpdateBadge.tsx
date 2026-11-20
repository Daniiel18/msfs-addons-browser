import { useEffect, useState } from "react";
import { createPortal } from "react-dom";
import { AnimatePresence, motion } from "framer-motion";
import { Download, Loader2, Sparkles, X } from "lucide-react";
import { api } from "../lib/tauri";
import { t } from "../lib/i18n";
import type { UpdateInfo } from "../lib/types";
import { useAppUpdateDialog, useAutoUpdateChecks } from "../stores/useAppUpdateDialog";
import { useEscapeLayer } from "../lib/escapeLayers";

/**
 * (v2.1.0) "Update available" badge in the header — between the title and the
 * window controls. It appears when the app is open and the periodic
 * polling detects a newer version.
 *
 * Click → modal with changelog + "Install now" button + "Restart when done"
 * checkbox.
 */
export function LiveUpdateBadge() {
  const [update, setUpdate] = useState<UpdateInfo | null>(null);
  // The dialog is shared: the bell opens it too (`useAppUpdateDialog`).
  const dialogInfo = useAppUpdateDialog((s) => s.info);
  const showDialog = useAppUpdateDialog((s) => s.show);
  const hideDialog = useAppUpdateDialog((s) => s.hide);
  const autoChecks = useAutoUpdateChecks();
  const [autoRestart, setAutoRestart] = useState(true);
  const [installing, setInstalling] = useState(false);
  const [downloadPct, setDownloadPct] = useState<number | null>(null);
  const [installError, setInstallError] = useState<string | null>(null);
  const [dismissed, setDismissed] = useState<string | null>(null);
  useEscapeLayer(() => {
    if (!installing) hideDialog();
  }, !!dialogInfo);

  // (v2.2.0 / v3.3.0) Polling every 15 min + check on mount (5s
  // delay so as not to clash with the bootstrap) + immediate trigger on
  // window.focus. The user reported that with 1h the badge was slow
  // to appear when coming back to the app after a recent release.
  useEffect(() => {
    if (!autoChecks) return;
    let cancelled = false;
    const check = async () => {
      try {
        const u = await api.checkForUpdate();
        if (cancelled) return;
        if (u && u.latestVersion !== dismissed) {
          setUpdate(u);
        } else if (!u) {
          setUpdate(null);
        }
      } catch (e) {
        console.warn("LiveUpdateBadge: check failed:", e);
      }
    };
    const t1 = setTimeout(check, 5_000);
    const interval = setInterval(check, 15 * 60_000); // 15 min
    const onFocus = () => {
      if (!cancelled) void check();
    };
    window.addEventListener("focus", onFocus);
    return () => {
      cancelled = true;
      clearTimeout(t1);
      clearInterval(interval);
      window.removeEventListener("focus", onFocus);
    };
  }, [dismissed, autoChecks]);

  const onInstall = async () => {
    if (!dialogInfo?.assetUrl) return;
    setInstalling(true);
    setInstallError(null);
    setDownloadPct(0);
    try {
      const unsub = await api.onUpdateProgress((p) => {
        if (p.totalBytes && p.totalBytes > 0) {
          setDownloadPct(
            Math.min(100, Math.round((p.downloadedBytes / p.totalBytes) * 100)),
          );
        }
      });
      try {
        await api.installUpdate(dialogInfo.assetUrl, autoRestart);
        // If we get here without the app having closed, we show a
        // message. Normally the app does exit(0) and the user does not see this.
      } finally {
        unsub();
      }
    } catch (e) {
      console.error("install failed:", e);
      setInstallError(String(e));
      setInstalling(false);
      setDownloadPct(null);
    }
  };

  return (
    <>
      {update && (
        <button
          onClick={() => showDialog(update)}
          className="pointer-events-auto inline-flex items-center gap-1 rounded-full border border-emerald-500/40 bg-emerald-500/15 px-2 py-0.5 text-[11px] font-semibold text-emerald-200 shadow-lg shadow-emerald-500/10 hover:bg-emerald-500/25"
          title={t("liveUpdate.badgeTip", { version: update.latestVersion })}
        >
          <motion.span
            animate={{ scale: [1, 1.2, 1] }}
            transition={{ duration: 2, repeat: Infinity }}
            className="inline-block h-1.5 w-1.5 rounded-full bg-emerald-400"
          />
          <Sparkles className="h-2.5 w-2.5" />
          v{update.latestVersion}
        </button>
      )}

      {/* In a portal: the header's stacking context would put it under the
          Downloads panel. */}
      {createPortal(
      <AnimatePresence>
        {dialogInfo && (
          <motion.div role="dialog" aria-modal="true"
            className="fixed inset-0 z-[70] flex items-start justify-center overflow-y-auto bg-slate-950/80 px-4 py-10 backdrop-blur-sm"
            initial={{ opacity: 0 }}
            animate={{ opacity: 1 }}
            exit={{ opacity: 0 }}
            onClick={() => !installing && hideDialog()}
          >
            <motion.div
              initial={{ y: 16, opacity: 0 }}
              animate={{ y: 0, opacity: 1 }}
              exit={{ y: 16, opacity: 0 }}
              transition={{ duration: 0.18 }}
              onClick={(e) => e.stopPropagation()}
              className="w-full max-w-md rounded-2xl border border-emerald-500/30 bg-sf-bg shadow-2xl"
            >
              <header className="flex items-center justify-between border-b border-sf-border px-5 py-3">
                <div className="flex items-center gap-2 text-sm font-semibold text-emerald-200">
                  <Sparkles className="h-4 w-4 text-emerald-300" />
                  {t("liveUpdate.title")}
                </div>
                <button aria-label={t("common.close")}
                  onClick={() => !installing && hideDialog()}
                  className="rounded-md p-1 text-sf-muted hover:bg-sf-raised hover:text-sf-text disabled:opacity-50"
                  disabled={installing}
                >
                  <X className="h-4 w-4" />
                </button>
              </header>

              <div className="space-y-3 p-5">
                <div className="rounded-md border border-emerald-500/20 bg-emerald-500/5 px-3 py-2">
                  <div className="font-mono text-sm text-emerald-100">
                    v{dialogInfo.currentVersion} → v{dialogInfo.latestVersion}
                  </div>
                  <a
                    href={dialogInfo.releaseUrl}
                    target="_blank"
                    rel="noopener noreferrer"
                    className="mt-0.5 inline-block text-[11px] text-emerald-300 hover:underline"
                  >
                    {t("liveUpdate.viewRelease")}
                  </a>
                </div>

                {dialogInfo.notesMarkdown && (
                  <div>
                    <div className="mb-1 text-[11px] uppercase tracking-wider text-sf-muted">
                      {t("liveUpdate.changes")}
                    </div>
                    <div className="max-h-48 overflow-y-auto whitespace-pre-wrap rounded-md border border-sf-border bg-sf-surface px-3 py-2 font-mono text-[11px] leading-relaxed text-sf-text/90">
                      {dialogInfo.notesMarkdown.slice(0, 8000)}
                      {dialogInfo.notesMarkdown.length > 8000 && "…"}
                    </div>
                  </div>
                )}

                {installing && (
                  <div className="rounded-md border border-emerald-500/30 bg-emerald-500/5 px-3 py-2 text-xs text-emerald-200">
                    <div className="mb-1 flex items-center gap-2">
                      <Loader2 className="h-3.5 w-3.5 animate-spin" />
                      {t("liveUpdate.downloading")}
                      {downloadPct !== null && (
                        <span className="ml-auto font-mono">
                          {downloadPct}%
                        </span>
                      )}
                    </div>
                    {downloadPct !== null && (
                      <div className="h-1.5 w-full overflow-hidden rounded-full bg-sf-raised">
                        <div
                          className="h-full bg-emerald-400 transition-all duration-200"
                          style={{ width: `${downloadPct}%` }}
                        />
                      </div>
                    )}
                    <p className="mt-1.5 text-[11px] text-emerald-200/70">
                      {t("liveUpdate.willClose")}{" "}
                      {autoRestart
                        ? t("liveUpdate.willRestart")
                        : t("liveUpdate.openManually")}
                    </p>
                  </div>
                )}

                {installError && (
                  <div role="alert" className="rounded-md border border-rose-500/30 bg-rose-500/10 px-3 py-2 text-xs text-rose-200">
                    {t("liveUpdate.installFailed", { error: installError })}
                  </div>
                )}

                <label className="flex cursor-pointer items-center gap-2 text-xs text-sf-text/90">
                  <input
                    type="checkbox"
                    checked={autoRestart}
                    onChange={(e) => setAutoRestart(e.target.checked)}
                    disabled={installing}
                    className="accent-emerald-500"
                  />
                  {t("liveUpdate.autoRestartLabel")}
                </label>
              </div>

              <footer className="flex items-center justify-end gap-2 border-t border-sf-border bg-sf-surface px-5 py-3">
                <button
                  onClick={() => {
                    setDismissed(dialogInfo.latestVersion);
                    hideDialog();
                  }}
                  disabled={installing}
                  className="rounded-md border border-sf-border px-3 py-1.5 text-xs text-sf-text/90 hover:border-sf-border disabled:opacity-50"
                >
                  {t("liveUpdate.remindLater")}
                </button>
                <button
                  onClick={onInstall}
                  disabled={installing || !dialogInfo.assetUrl}
                  className="inline-flex items-center gap-1 rounded-md bg-emerald-500 px-3 py-1.5 text-xs font-semibold text-emerald-950 hover:bg-emerald-400 disabled:opacity-40"
                >
                  {installing ? (
                    <Loader2 className="h-3.5 w-3.5 animate-spin" />
                  ) : (
                    <Download className="h-3.5 w-3.5" />
                  )}
                  {t("liveUpdate.installNow")}
                </button>
              </footer>
            </motion.div>
          </motion.div>
        )}
      </AnimatePresence>,
      document.body,
      )}
    </>
  );
}

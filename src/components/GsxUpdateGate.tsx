import { useEffect } from "react";
import { AnimatePresence, motion } from "framer-motion";
import { AlertTriangle, Loader2, X } from "lucide-react";
import { useGsxUpdateStore } from "../stores/useGsxUpdateStore";
import { useFlightLogStore } from "../stores/useFlightLogStore";
import { t } from "../lib/i18n";
import { useEscapeLayer } from "../lib/escapeLayers";

/**
 * (v6.2.6) GSX update gate. GSX/couatl can't be updated with the
 * simulator open (the files are in use). When the user asks to
 * update and the sim is running, we show this warning and do NOT open the
 * FSDT Installer until the sim is detected closed. As soon as `simRunning` goes
 * false, we launch the installation (opens the installer + deletes the notification).
 *
 * Mounted once in App (headless except when there is a pending install).
 */
export function GsxUpdateGate() {
  const pendingInstall = useGsxUpdateStore((s) => s.pendingInstall);
  const performInstall = useGsxUpdateStore((s) => s.performInstall);
  const cancelInstall = useGsxUpdateStore((s) => s.cancelInstall);
  useEscapeLayer(() => cancelInstall(), !!pendingInstall);
  // `simRunning` is refreshed by the `flight://current` event (~5s after closing).
  const simRunning = useFlightLogStore((s) => s.status?.simRunning ?? false);

  useEffect(() => {
    // Sim closed while we were waiting → proceed: open installer + clean up.
    if (pendingInstall && !simRunning) {
      void performInstall();
    }
  }, [pendingInstall, simRunning, performInstall]);

  return (
    <AnimatePresence>
      {pendingInstall && (
        <motion.div role="dialog" aria-modal="true"
          initial={{ opacity: 0 }}
          animate={{ opacity: 1 }}
          exit={{ opacity: 0 }}
          className="fixed inset-0 z-[80] flex items-center justify-center bg-slate-950/70 p-4 backdrop-blur-sm"
        >
          <motion.div
            initial={{ scale: 0.95, y: 10 }}
            animate={{ scale: 1, y: 0 }}
            exit={{ scale: 0.95, y: 10 }}
            className="w-[min(440px,calc(100vw-2rem))] overflow-hidden rounded-2xl border border-amber-500/40 bg-sf-bg shadow-2xl ring-1 ring-amber-500/20"
          >
            <div className="flex items-start gap-3 border-b border-amber-500/20 bg-amber-500/10 px-5 py-4">
              <AlertTriangle className="mt-0.5 h-5 w-5 shrink-0 text-amber-300" />
              <div className="min-w-0 flex-1">
                <h3 className="text-sm font-semibold text-amber-100">
                  {t("gsx.gate.title")}
                </h3>
                <p className="mt-1 text-xs leading-relaxed text-amber-200/80">
                  {t("gsx.gate.body")}
                </p>
              </div>
              <button
                onClick={cancelInstall}
                title={t("common.cancel")}
                className="shrink-0 rounded-md p-1 text-amber-200/70 hover:bg-amber-500/20 hover:text-amber-100"
              >
                <X className="h-4 w-4" />
              </button>
            </div>
            <div className="flex items-center gap-2 px-5 py-4 text-sm text-sf-text/90">
              <Loader2 className="h-4 w-4 animate-spin text-amber-300" />
              {t("gsx.gate.waiting")}
            </div>
            <div className="flex justify-end border-t border-sf-border px-5 py-3">
              <button
                onClick={cancelInstall}
                className="rounded-md border border-sf-border px-3 py-1.5 text-xs text-sf-text/90 hover:bg-sf-raised"
              >
                {t("common.cancel")}
              </button>
            </div>
          </motion.div>
        </motion.div>
      )}
    </AnimatePresence>
  );
}

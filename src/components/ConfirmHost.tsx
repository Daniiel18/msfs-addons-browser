import { createPortal } from "react-dom";
import { AlertTriangle } from "lucide-react";
import { t } from "../lib/i18n";
import { useEscapeLayer } from "../lib/escapeLayers";
import { useConfirmStore } from "../stores/useConfirmStore";

/** The shared confirmation dialog (`useConfirmStore.ask`). */
export function ConfirmHost() {
  const request = useConfirmStore((s) => s.request);
  const answer = useConfirmStore((s) => s.answer);
  useEscapeLayer(() => answer("cancel"), request != null);
  if (!request) return null;
  const danger = request.tone === "danger";
  return createPortal(
    <div
      className="fixed inset-0 z-[80] flex items-center justify-center bg-black/60 p-6"
      onClick={() => answer("cancel")}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-labelledby="sf-confirm-title"
        onClick={(e) => e.stopPropagation()}
        className="w-full max-w-md rounded-2xl border border-sf-border bg-sf-bg p-5 shadow-2xl"
      >
        <div className="flex items-start gap-3">
          {danger && <AlertTriangle className="mt-0.5 h-5 w-5 shrink-0 text-amber-300" />}
          <div className="min-w-0">
            <h2 id="sf-confirm-title" className="text-sm font-semibold text-sf-text">
              {request.title}
            </h2>
            {request.lines?.map((line, i) => (
              <p key={i} className={`mt-1.5 text-xs ${i === 0 ? "text-sf-text/90" : "text-sf-muted"}`}>
                {line}
              </p>
            ))}
          </div>
        </div>
        <div className="mt-5 flex flex-wrap justify-end gap-2">
          <button
            type="button"
            onClick={() => answer("cancel")}
            className="rounded-lg border border-sf-border px-3 py-1.5 text-xs text-sf-text/90 hover:border-brand-500/40"
          >
            {t("common.cancel")}
          </button>
          {request.secondaryLabel && (
            <button
              type="button"
              onClick={() => answer("secondary")}
              className="rounded-lg border border-sf-border px-3 py-1.5 text-xs text-sf-text/90 hover:border-brand-500/40"
            >
              {request.secondaryLabel}
            </button>
          )}
          <button
            type="button"
            autoFocus
            onClick={() => answer("confirm")}
            className={`rounded-lg px-3 py-1.5 text-xs font-semibold ${
              danger ? "bg-rose-500 text-white hover:bg-rose-400" : "bg-brand-500 text-slate-950 hover:bg-brand-400"
            }`}
          >
            {request.confirmLabel}
          </button>
        </div>
      </div>
    </div>,
    document.body,
  );
}

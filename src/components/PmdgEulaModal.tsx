import { useEffect, useState } from "react";
import { createPortal } from "react-dom";
import { FileText, Loader2, X } from "lucide-react";
import { api, isTauri } from "../lib/tauri";
import { t } from "../lib/i18n";
import type { PmdgEula } from "../lib/types";
import { useToastStore } from "../stores/useToastStore";

/** Abre la ventana desde cualquier parte (p. ej. Ajustes). */
export const PMDG_EULA_EVENT = "simfleet:pmdg-eula";

/**
 * (16/11) La EULA de PMDG (1.t): una app que use su SDK tiene que enseñarla y
 * el usuario aceptarla a mano. Se lee del PMDG instalado. Se abre cuando el
 * Tech Log va a poner un fallo en un PMDG por primera vez, o desde Ajustes.
 */
export function PmdgEulaModal() {
  const [open, setOpen] = useState(false);
  const [eula, setEula] = useState<PmdgEula | null | undefined>(undefined);
  const [busy, setBusy] = useState(false);
  const pushToast = useToastStore((s) => s.push);

  useEffect(() => {
    const show = () => setOpen(true);
    window.addEventListener(PMDG_EULA_EVENT, show);
    let unlisten: (() => void) | null = null;
    if (isTauri) {
      import("@tauri-apps/api/event")
        .then(({ listen }) =>
          listen("mx://pmdg-eula", show).then((fn) => {
            unlisten = fn;
          }),
        )
        .catch(() => {});
    }
    return () => {
      window.removeEventListener(PMDG_EULA_EVENT, show);
      if (unlisten) unlisten();
    };
  }, []);

  useEffect(() => {
    if (!open) return;
    setEula(undefined);
    api
      .pmdgEula()
      .then(setEula)
      .catch(() => setEula(null));
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && setOpen(false);
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [open]);

  if (!open) return null;

  const accept = async () => {
    setBusy(true);
    try {
      await api.pmdgEulaAccept();
      pushToast({ kind: "success", title: t("pmdgEula.accepted"), ttlMs: 3500 });
      setOpen(false);
    } catch (e) {
      pushToast({ kind: "error", title: t("pmdgEula.error"), message: String(e) });
    } finally {
      setBusy(false);
    }
  };

  return createPortal(
    <div className="fixed inset-0 z-[70] flex items-center justify-center bg-black/70 p-6" onClick={() => setOpen(false)}>
      <div
        data-sf-overlay
        onClick={(e) => e.stopPropagation()}
        className="flex max-h-[85vh] w-full max-w-3xl flex-col overflow-hidden rounded-2xl border border-sf-border bg-sf-bg shadow-2xl"
      >
        <header className="flex items-center gap-3 border-b border-sf-border px-4 py-3">
          <FileText className="h-4 w-4 text-brand-300" />
          <div className="min-w-0 flex-1">
            <div className="truncate text-sm font-semibold text-sf-text">{t("pmdgEula.title")}</div>
            <div className="text-[11px] text-sf-muted">{t("pmdgEula.why")}</div>
          </div>
          <button
            type="button"
            onClick={() => setOpen(false)}
            className="rounded-lg p-1.5 text-sf-muted hover:bg-sf-raised hover:text-sf-text"
            aria-label={t("common.close")}
          >
            <X className="h-4 w-4" />
          </button>
        </header>
        <div className="min-h-0 flex-1 overflow-y-auto bg-sf-surface px-4 py-3">
          {eula === undefined ? (
            <div className="flex items-center gap-2 text-xs text-sf-muted">
              <Loader2 className="h-3.5 w-3.5 animate-spin" />
              {t("common.loading")}
            </div>
          ) : eula === null ? (
            <p className="text-xs text-sf-muted">{t("pmdgEula.missing")}</p>
          ) : (
            <>
              <p className="mb-1 font-mono text-[10px] text-sf-muted">{t("pmdgEula.source", { pkg: eula.package })}</p>
              <p className="mb-2 text-[11px] text-amber-300/90">{t("pmdgEula.original")}</p>
              <pre className="whitespace-pre-wrap font-sans text-[11px] leading-relaxed text-sf-text/90">{eula.text}</pre>
            </>
          )}
        </div>
        <footer className="flex items-center justify-end gap-2 border-t border-sf-border px-4 py-3">
          <button
            type="button"
            onClick={() => setOpen(false)}
            className="rounded-lg border border-sf-border px-3 py-1.5 text-xs text-sf-text/90 hover:border-brand-500/40"
          >
            {t("pmdgEula.later")}
          </button>
          <button
            type="button"
            onClick={() => void accept()}
            disabled={!eula || busy}
            className="inline-flex items-center gap-1.5 rounded-lg border border-brand-500/60 bg-brand-500/20 px-3 py-1.5 text-xs font-semibold text-brand-100 hover:bg-brand-500/30 disabled:opacity-50"
          >
            {busy && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
            {t("pmdgEula.accept")}
          </button>
        </footer>
      </div>
    </div>,
    document.body,
  );
}

import { useEffect, useState } from "react";
import { createPortal } from "react-dom";
import { Loader2, UserRound } from "lucide-react";
import { t } from "../lib/i18n";
import { useEscapeLayer } from "../lib/escapeLayers";
import { usePilotStore } from "../stores/usePilotStore";

/** Same limit as the backend and the server. */
const MAX = 40;

/**
 * (04/12) The pilot's name: asked once on the first start after signing in
 * (empty = the Google name) and editable later from the pilot card or
 * Settings › General.
 */
export function PilotNameModal() {
  const dialog = usePilotStore((s) => s.nameDialog);
  const close = usePilotStore((s) => s.closeName);
  const save = usePilotStore((s) => s.saveName);
  const [value, setValue] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState(false);

  useEffect(() => {
    if (dialog) {
      setValue(dialog.suggestion);
      setError(false);
    }
  }, [dialog]);

  const first = dialog?.mode === "first";
  // The first time it cannot be skipped: Escape does nothing then.
  useEscapeLayer(() => {
    if (!first && !busy) close();
  }, !!dialog);

  if (!dialog) return null;
  const preview = value.trim().replace(/\s+/g, " ");

  const submit = async (name: string) => {
    setBusy(true);
    setError(false);
    try {
      await save(name);
    } catch {
      setError(true);
    } finally {
      setBusy(false);
    }
  };

  return createPortal(
    <div className="fixed inset-0 z-[90] flex items-center justify-center bg-black/60 p-4">
      <div
        role="dialog"
        aria-modal="true"
        aria-labelledby="pilot-name-title"
        className="w-full max-w-md rounded-2xl border border-sf-border bg-sf-surface p-7 shadow-2xl ring-1 ring-sf-border"
      >
        <div className="mx-auto mb-4 flex h-14 w-14 items-center justify-center rounded-2xl bg-brand-500/15 text-brand-300">
          <UserRound className="h-7 w-7" />
        </div>
        <h2 id="pilot-name-title" className="text-center text-xl font-semibold text-sf-text">
          {t(first ? "pilot.name.first_title" : "pilot.name.edit_title")}
        </h2>
        <p className="mt-2 text-center text-sm text-sf-muted">
          {t(first ? "pilot.name.first_hint" : "pilot.name.edit_hint")}
        </p>

        <form
          className="mt-5"
          onSubmit={(e) => {
            e.preventDefault();
            void submit(value);
          }}
        >
          <label htmlFor="pilot-name-input" className="mb-1.5 block text-xs font-medium text-sf-muted">
            {t("pilot.name.label")}
          </label>
          <input
            id="pilot-name-input"
            autoFocus
            value={value}
            maxLength={MAX}
            onChange={(e) => setValue(e.target.value)}
            placeholder={t("pilot.name.placeholder")}
            className="w-full rounded-lg border border-sf-border bg-sf-bg px-3 py-2 text-sm text-sf-text outline-none focus:border-brand-500"
          />
          <p className="mt-2 text-xs text-sf-muted">
            {preview
              ? t("pilot.name.preview", { name: t("pilot.captain", { name: preview }) })
              : t("pilot.name.empty_hint")}
          </p>
          {error && <p className="mt-2 text-xs text-red-400">{t("pilot.name.error")}</p>}

          <div className="mt-6 flex items-center justify-end gap-2">
            {first ? (
              <button
                type="button"
                disabled={busy}
                onClick={() => void submit("")}
                className="rounded-lg px-3 py-2 text-sm text-sf-muted hover:bg-sf-raised hover:text-sf-text disabled:opacity-50"
              >
                {t("pilot.name.use_google")}
              </button>
            ) : (
              <button
                type="button"
                disabled={busy}
                onClick={close}
                className="rounded-lg px-3 py-2 text-sm text-sf-muted hover:bg-sf-raised hover:text-sf-text disabled:opacity-50"
              >
                {t("common.cancel")}
              </button>
            )}
            <button
              type="submit"
              disabled={busy}
              className="inline-flex items-center gap-2 rounded-lg bg-brand-500 px-4 py-2 text-sm font-medium text-white hover:bg-brand-400 disabled:opacity-50"
            >
              {busy && <Loader2 className="h-4 w-4 animate-spin" />}
              {t("pilot.name.save")}
            </button>
          </div>
        </form>
      </div>
    </div>,
    document.body,
  );
}

import { useState } from "react";
import { motion } from "framer-motion";
import { Check, Loader2, Plane } from "lucide-react";
import { useSettingsStore } from "../stores/useSettingsStore";
import { t } from "../lib/i18n";
import { useEscapeLayer } from "../lib/escapeLayers";

/**
 * (v5.1.0) MSFS version choice modal at first launch.
 * Blocking: the user picks 2020 or 2024 and the app applies the
 * SceneryAddons catalog filter + that version's Community folder. It only
 * appears when `settings.simVersion` is empty.
 *
 * (v5.2.3) Optional `onChosen`: when rendered DURING the splash
 * (before the Community scan), the bootstrap passes this callback to
 * continue startup without reloading — the version is already fixed in the
 * backend (atomically) BEFORE scanning. Without `onChosen` (legacy use outside the
 * splash) it reloads the app to reapply everything.
 */
export function SimVersionModal({ onChosen }: { onChosen?: () => void } = {}) {
  const setSimVersion = useSettingsStore((s) => s.setSimVersion);
  const [busy, setBusy] = useState<"msfs2020" | "msfs2024" | null>(null);
  // A choice is required: Escape does nothing here.
  useEscapeLayer(() => {});

  const choose = async (v: "msfs2020" | "msfs2024") => {
    if (busy) return;
    setBusy(v);
    try {
      await setSimVersion(v);
      if (onChosen) {
        // Splash: the backend's atomic is already set; we continue the
        // bootstrap (scan + catalog) with the correct version.
        onChosen();
      } else {
        // Reload to reapply Community + the catalog filter.
        window.location.reload();
      }
    } catch {
      setBusy(null);
    }
  };

  return (
    <div role="dialog" aria-modal="true" className="fixed inset-0 z-[120] flex items-center justify-center bg-slate-950/85 p-4 backdrop-blur-sm">
      <motion.div
        initial={{ opacity: 0, scale: 0.97, y: 8 }}
        animate={{ opacity: 1, scale: 1, y: 0 }}
        transition={{ duration: 0.18 }}
        className="w-[min(520px,calc(100vw-2rem))] overflow-hidden rounded-2xl border border-sf-border bg-sf-bg shadow-2xl ring-1 ring-sf-border"
      >
        <header className="flex items-center gap-2.5 border-b border-sf-border px-5 py-4">
          <div className="flex h-8 w-8 items-center justify-center rounded-lg bg-brand-500/15 ring-1 ring-brand-500/40">
            <Plane className="h-4 w-4 text-brand-300" />
          </div>
          <div>
            <h2 className="text-sm font-semibold text-sf-text">
              {t("simver.title")}
            </h2>
            <p className="text-[11px] text-sf-muted">{t("simver.subtitle")}</p>
          </div>
        </header>

        <div className="grid grid-cols-1 gap-3 p-5 sm:grid-cols-2">
          {(["msfs2020", "msfs2024"] as const).map((v) => (
            <button
              key={v}
              onClick={() => void choose(v)}
              disabled={!!busy}
              className="group flex flex-col items-center gap-2 rounded-xl border border-sf-border bg-sf-surface px-4 py-6 text-center transition-colors hover:border-brand-500/50 hover:bg-sf-surface disabled:opacity-50"
            >
              <span className="text-base font-bold text-sf-text">
                {v === "msfs2020" ? "MSFS 2020" : "MSFS 2024"}
              </span>
              <span className="text-[11px] leading-relaxed text-sf-muted">
                {v === "msfs2020"
                  ? t("simver.opt2020")
                  : t("simver.opt2024")}
              </span>
              {busy === v ? (
                <Loader2 className="mt-1 h-4 w-4 animate-spin text-brand-300" />
              ) : (
                <span className="mt-1 inline-flex items-center gap-1 text-[11px] font-semibold text-brand-300 opacity-0 transition-opacity group-hover:opacity-100">
                  <Check className="h-3 w-3" />
                  {t("simver.choose")}
                </span>
              )}
            </button>
          ))}
        </div>

        <p className="border-t border-sf-border px-5 py-3 text-[11px] text-sf-muted">
          {t("simver.note")}
        </p>
      </motion.div>
    </div>
  );
}

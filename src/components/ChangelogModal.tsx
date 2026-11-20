import { useEffect, useState } from "react";
import { AnimatePresence, motion } from "framer-motion";
import { AlertCircle, ExternalLink, FileText, Loader2, X } from "lucide-react";
import { api } from "../lib/tauri";
import { t } from "../lib/i18n";
import { useEscapeLayer } from "../lib/escapeLayers";

interface Props {
  /** URL of the addon's detail page (Simplaza/SceneryAddons).
   *  The backend scrapes the HTML looking for a "Changelog" /
   *  "What's new" / "Release notes" heading and returns the lines. */
  pageUrl: string;
  /** Title to show in the header — normally `addon.name`. */
  title: string;
  /** Source label to show next to the title.
   *  Optional — useful to tell Simplaza and SceneryAddons apart. */
  sourceLabel?: string;
  /** Addon version to show next to the title. Optional. */
  version?: string | null;
  onClose: () => void;
}

/**
 * Floating modal with the changelog scraped from the addon's
 * detail page. Loaded lazily on opening: the effect fires `fetchChangelog`
 * and reflects the state in spinner / error / list.
 *
 * Invoked by the "Changelog" button in `ResultCard.tsx` (only for
 * Simplaza results — SceneryAddons exposes no useful changelog).
 * Before it lived as a collapsible section inside `PackageDetailModal`,
 * but the user asked to move it to the search cards and leave it
 * out of the installed package detail.
 */
export function ChangelogModal({
  pageUrl,
  title,
  sourceLabel,
  version,
  onClose,
}: Props) {
  const [loading, setLoading] = useState(true);
  const [lines, setLines] = useState<string[] | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    setLoading(true);
    setError(null);
    setLines(null);
    api
      .fetchChangelog(pageUrl)
      .then((cl) => {
        if (cancelled) return;
        setLines(cl.lines);
      })
      .catch((e) => {
        if (cancelled) return;
        setError(String(e));
      })
      .finally(() => {
        if (!cancelled) setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [pageUrl]);

  useEscapeLayer(() => onClose());

  return (
    <AnimatePresence>
      <motion.div role="dialog" aria-modal="true"
        key="changelog-backdrop"
        initial={{ opacity: 0 }}
        animate={{ opacity: 1 }}
        exit={{ opacity: 0 }}
        transition={{ duration: 0.12 }}
        onClick={onClose}
        className="fixed inset-0 z-[60] flex items-center justify-center bg-slate-950/70 backdrop-blur-sm"
      >
        <motion.div
          key="changelog-modal"
          initial={{ opacity: 0, scale: 0.96, y: 8 }}
          animate={{ opacity: 1, scale: 1, y: 0 }}
          exit={{ opacity: 0, scale: 0.96, y: 8 }}
          transition={{ duration: 0.16 }}
          onClick={(e) => e.stopPropagation()}
          className="relative w-[min(600px,calc(100vw-2rem))] max-h-[calc(100vh-3rem)] overflow-hidden rounded-2xl border border-sf-border bg-sf-bg shadow-2xl ring-1 ring-sf-border"
        >
          <header className="flex items-start justify-between gap-3 border-b border-sf-border px-5 py-3">
            <div className="min-w-0 flex-1">
              <div className="flex items-center gap-2 text-xs text-sf-muted">
                <FileText className="h-3.5 w-3.5 text-brand-300" />
                <span>Changelog</span>
                {sourceLabel && (
                  <span className="rounded bg-sf-raised px-1.5 py-0.5 text-[11px] uppercase tracking-wide text-sf-muted">
                    {sourceLabel}
                  </span>
                )}
                {version && (
                  <span className="font-mono text-[11px] text-sf-muted">
                    v{version}
                  </span>
                )}
              </div>
              <h2 className="mt-1 truncate text-sm font-semibold text-sf-text">
                {title}
              </h2>
            </div>
            <div className="flex shrink-0 items-center gap-1">
              <button
                onClick={() => api.openExternal(pageUrl)}
                title={t("changelog.open_source")}
                className="rounded-md p-1.5 text-sf-muted hover:bg-sf-raised hover:text-sf-text"
              >
                <ExternalLink className="h-4 w-4" />
              </button>
              <button aria-label={t("common.close")}
                onClick={onClose}
                className="rounded-md p-1.5 text-sf-muted hover:bg-sf-raised hover:text-sf-text"
              >
                <X className="h-4 w-4" />
              </button>
            </div>
          </header>

          <div className="overflow-y-auto px-5 py-4 text-xs">
            {loading && (
              <div className="inline-flex items-center gap-2 text-sf-muted">
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
                {t("changelog.loading")}
              </div>
            )}
            {!loading && error && (
              <div className="flex items-start gap-2 rounded-md border border-rose-500/30 bg-rose-500/10 px-3 py-2 text-rose-200">
                <AlertCircle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
                <span>{error}</span>
              </div>
            )}
            {!loading && !error && lines && lines.length === 0 && (
              <p className="text-sf-muted">
                {t("changelog.not_found")}
              </p>
            )}
            {!loading && !error && lines && lines.length > 0 && (
              <ul className="ml-3 list-disc space-y-1 text-sf-text/90">
                {lines.slice(0, 80).map((l, i) => (
                  <li key={i} className="leading-snug">
                    {l}
                  </li>
                ))}
                {lines.length > 80 && (
                  <li className="italic text-sf-muted">
                    {t("changelog.more_lines", { count: String(lines.length - 80) })}
                  </li>
                )}
              </ul>
            )}
          </div>
        </motion.div>
      </motion.div>
    </AnimatePresence>
  );
}

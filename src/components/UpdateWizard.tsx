import { useEffect, useMemo, useState } from "react";
import { AnimatePresence, motion } from "framer-motion";
import {
  AlertCircle,
  Check,
  Download,
  Loader2,
  SkipForward,
  Sparkles,
  X,
} from "lucide-react";
import type { Addon, DownloadMethod } from "../lib/types";
import { api } from "../lib/tauri";
import { useCommunityStore } from "../stores/useCommunityStore";
import { useDownloadsStore } from "../stores/useDownloadsStore";
import { deriveUpdateSearchQuery } from "../lib/updateSearchQuery";
import { normalizeTitle, sameCreator } from "../lib/addonMatch";
import { t } from "../lib/i18n";
import { useEscapeLayer } from "../lib/escapeLayers";

/**
 * Global wizard that iterates the `updateQueue` of the community store
 * and shows for each item the available download methods. The
 * user:
 *   · Chooses a method → we launch the download and move on to the next. What is
 *     installed stays there until the new one finishes installing.
 *   · Skips → does not touch the package, just moves on to the next.
 *   · Cancels → empties the queue.
 *
 * The component is mounted once in `App` and rendered only
 * when there are items in the queue.
 */
export function UpdateWizard() {
  const queue = useCommunityStore((s) => s.updateQueue);
  const shift = useCommunityStore((s) => s.shiftUpdateQueue);
  const cancel = useCommunityStore((s) => s.cancelUpdateQueue);
  const startDownload = useDownloadsStore((s) => s.start);

  const current = queue[0] ?? null;
  const total = queue.length;
  // The initial total is frozen when the wizard opens so the
  // "1 of 5" counter is stable as we advance.
  const [initialTotal, setInitialTotal] = useState(total);
  useEffect(() => {
    if (total > initialTotal) setInitialTotal(total);
    if (total === 0) setInitialTotal(0);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [total]);

  const [matches, setMatches] = useState<Addon[]>([]);
  const [searching, setSearching] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  // Lazy-load of the catalog every time the current item changes.
  //
  // Bug v0.1.19 → fix v0.1.20: the AIRCRAFT branch of the SQL emits
  // `current.icao = ""` for non-SCENERY packages (aircraft, liveries,
  // sounds). Using `current.icao` directly as a query produced
  // two `search("", source)` calls that returned 0 results, and the wizard
  // stayed on "no methods available" for everything that was not
  // scenery. Now we derive a keyword from the title when
  // the icao is not plausible.
  useEffect(() => {
    if (!current) return;
    let cancelled = false;
    setMatches([]);
    setError(null);
    setSearching(true);
    const query = deriveUpdateSearchQuery(current.icao, current.title);
    // (25/10) Plus the exact addon from its own catalog (aerohub included).
    Promise.all([
      api.catalogAddon(current.addonId).catch(() => [] as Addon[]),
      api.search(query, "sceneryaddons").catch(() => [] as Addon[]),
      api.search(query, "simplaza").catch(() => [] as Addon[]),
    ])
      .then(([own, sa, sp]) => {
        if (!cancelled) setMatches([...own, ...sa, ...sp]);
      })
      .finally(() => {
        if (!cancelled) setSearching(false);
      });
    return () => {
      cancelled = true;
    };
  }, [current?.folderName]); // eslint-disable-line react-hooks/exhaustive-deps

  // Strict filter by the specific addon (not all the
  // developers). When the user has "LFPG Charles de
  // Gaulle (Merged)" installed and looks for an update, we only care about
  // that specific developer, not flooding with all the
  // "(Converted)", "(LSS Edit)" variants, etc. from other devs.
  //
  // Heuristic:
  //   1. Exact match by `addon.id === current.addonId` (the
  //      AvailableUpdate comes from the JOIN with the specific catalog row
  //      that triggered the notice).
  //   2. Fallback by normalized title (same creator/variant).
  //   3. Last resort: all those sharing the ICAO.
  // (04/11) The last two, only from the same developer: two sceneries of the
  // same airport have the same name and Update must not swap one for another.
  const grouped = useMemo(() => {
    if (!current) return [];
    const exactById = matches.filter((m) => m.id === current.addonId);
    if (exactById.length > 0) {
      return groupBySourceWithMethods(exactById, current.icao);
    }
    const sameDev = matches.filter(
      (m) => !m.developer || !current.developer || sameCreator(m.developer, current.developer),
    );
    const targetTitle = normalizeTitle(current.title);
    const sameTitle = sameDev.filter(
      (m) => normalizeTitle(m.name) === targetTitle,
    );
    if (sameTitle.length > 0) {
      return groupBySourceWithMethods(sameTitle, current.icao);
    }
    return groupBySourceWithMethods(sameDev, current.icao);
  }, [matches, current]);

  const pickMethod = async (addon: Addon, method: DownloadMethod) => {
    if (!current) return;
    setBusy(true);
    setError(null);
    try {
      // (04/11) It deletes nothing: if the download fails or is cancelled, the addon
      // stays as it was. What is installed is replaced when it finishes.
      await startDownload({
        addonId: addon.id,
        addonTitle: addon.name,
        source: addon.source,
        method,
        addonSimulator: addon.simulator,
        allMethods: addon.downloadMethods,
        notes: addon.notes,
        replaces: current.folderName,
      });
      shift();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const skip = () => {
    setError(null);
    shift();
  };

  // ESC cancels the whole wizard (with implicit confirm: the queue
  // is cleared, the updates stay in notifications).
  useEscapeLayer(() => {
    if (!busy) cancel();
  }, !!current);

  return (
    <AnimatePresence>
      {current && (
        <motion.div role="dialog" aria-modal="true"
          key="wizard-backdrop"
          initial={{ opacity: 0 }}
          animate={{ opacity: 1 }}
          exit={{ opacity: 0 }}
          transition={{ duration: 0.12 }}
          className="fixed inset-0 z-[60] flex items-center justify-center bg-slate-950/80 backdrop-blur-sm"
        >
          <motion.div
            initial={{ opacity: 0, scale: 0.96, y: 8 }}
            animate={{ opacity: 1, scale: 1, y: 0 }}
            exit={{ opacity: 0, scale: 0.96, y: 8 }}
            transition={{ duration: 0.16 }}
            className="w-[min(640px,calc(100vw-2rem))] max-h-[calc(100vh-3rem)] overflow-hidden rounded-2xl border border-amber-500/40 bg-sf-bg shadow-2xl ring-1 ring-amber-500/20"
          >
            <header className="flex items-start justify-between gap-3 border-b border-sf-border px-5 py-3">
              <div className="min-w-0 flex-1">
                <div className="flex items-center gap-2 text-[11px] uppercase tracking-wide text-amber-300">
                  <Sparkles className="h-3.5 w-3.5" />
                  {t("wizard.title")}
                  <span className="rounded bg-amber-500/15 px-1.5 py-0.5 text-amber-200">
                    {initialTotal - total + 1} / {initialTotal}
                  </span>
                </div>
                <h2 className="mt-1.5 truncate text-base font-semibold text-sf-text">
                  {current.title}
                </h2>
                <p className="mt-0.5 text-xs text-sf-muted">
                  <span className="font-mono text-emerald-300">{current.icao}</span>
                  {" · "}
                  <span className="text-sf-text/90">v{current.installedVersion}</span>
                  {" → "}
                  <span className="font-medium text-amber-200">v{current.latestVersion}</span>
                </p>
              </div>
              <button
                onClick={cancel}
                disabled={busy}
                className="rounded-md p-1.5 text-sf-muted hover:bg-sf-raised hover:text-sf-text disabled:opacity-50"
                title={t("wizard.cancel_tooltip")}
              >
                <X className="h-4 w-4" />
              </button>
            </header>

            <div className="max-h-[60vh] overflow-y-auto p-4">
              {error && (
                <div className="mb-3 flex items-start gap-2 rounded bg-rose-500/15 px-3 py-2 text-xs text-rose-200 ring-1 ring-rose-500/30">
                  <AlertCircle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
                  <span>{error}</span>
                </div>
              )}

              {searching ? (
                <div className="flex items-center justify-center gap-2 py-8 text-xs text-sf-muted">
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                  {t("wizard.searching", { query: deriveUpdateSearchQuery(current.icao, current.title) })}
                </div>
              ) : grouped.length === 0 ? (
                <p className="py-6 text-center text-xs text-sf-muted">
                  {t("wizard.no_methods")}
                </p>
              ) : (
                <ul className="space-y-3">
                  {grouped.map((g, gi) => (
                    <li
                      key={`${g.source}-${gi}`}
                      className="rounded-lg border border-sf-border bg-sf-surface p-3"
                    >
                      <div className="mb-1.5 flex items-center gap-2 text-[11px]">
                        <span className="rounded bg-sf-raised px-1.5 py-0.5 font-semibold uppercase tracking-wide text-sf-text/90">
                          {g.source}
                        </span>
                        {g.version && <span className="text-sf-muted">v{g.version}</span>}
                      </div>
                      <p className="mb-2 truncate text-xs text-sf-text">{g.title}</p>
                      <div className="grid grid-cols-1 gap-1.5 sm:grid-cols-2">
                        {g.methods.map((mm, mi) => (
                          <button
                            key={mi}
                            onClick={() => pickMethod(g.addon, mm)}
                            disabled={busy}
                            className={`inline-flex items-center gap-2 rounded-md border px-3 py-2 text-left text-xs font-medium transition-colors disabled:opacity-50 ${
                              mm.kind === "torrent"
                                ? "border-emerald-500/40 bg-emerald-500/10 text-emerald-200 hover:border-emerald-400 hover:bg-emerald-500/20"
                                : "border-sf-border bg-sf-raised text-sf-text hover:border-brand-500/40 hover:bg-sf-raised"
                            }`}
                          >
                            {busy ? (
                              <Loader2 className="h-3.5 w-3.5 shrink-0 animate-spin" />
                            ) : (
                              <Download className="h-3.5 w-3.5 shrink-0" />
                            )}
                            <span className="min-w-0 flex-1 truncate">{mm.name}</span>
                            <span className="shrink-0 rounded bg-sf-surface px-1.5 py-0.5 text-[11px] uppercase">
                              {mm.kind}
                            </span>
                          </button>
                        ))}
                      </div>
                    </li>
                  ))}
                </ul>
              )}
            </div>

            <footer className="flex items-center justify-between gap-2 border-t border-sf-border px-5 py-3 text-xs">
              <button
                onClick={skip}
                disabled={busy}
                className="inline-flex items-center gap-1.5 rounded-md border border-sf-border px-3 py-1.5 text-sf-text/90 hover:bg-sf-raised disabled:opacity-50"
              >
                <SkipForward className="h-3.5 w-3.5" />
                {t("wizard.skip")}
              </button>
              <span className="text-sf-muted">
                {total - 1 > 0
                  ? t("wizard.more_after", { n: total - 1 })
                  : t("wizard.last")}
              </span>
              <button
                onClick={cancel}
                disabled={busy}
                className="inline-flex items-center gap-1.5 rounded-md border border-sf-border px-3 py-1.5 text-sf-text/90 hover:bg-sf-raised disabled:opacity-50"
              >
                <Check className="h-3.5 w-3.5" />
                {t("wizard.finish")}
              </button>
            </footer>
          </motion.div>
        </motion.div>
      )}
    </AnimatePresence>
  );
}

interface Grouped {
  source: string;
  addon: Addon;
  title: string;
  version: string | null;
  methods: DownloadMethod[];
}

function groupBySourceWithMethods(matches: Addon[], icao: string): Grouped[] {
  const target = icao.toUpperCase();
  // We filter to the exact ICAO to avoid showing results from
  // other airports when the search returns a lot of stuff.
  const filtered = target
    ? matches.filter((m) => m.icao?.toUpperCase() === target)
    : matches;
  // We group by (source, addonId) to preserve the integrity
  // of the options: the same addon in several versions appears
  // as separate rows.
  return filtered
    .filter((m) => m.downloadMethods.length > 0)
    .sort((a, b) => (b.version ?? "").localeCompare(a.version ?? ""))
    .map((m) => ({
      source: m.source,
      addon: m,
      title: m.name,
      version: m.version,
      methods: orderMethods(m.downloadMethods),
    }));
}

function orderMethods(methods: DownloadMethod[]): DownloadMethod[] {
  const order: Record<string, number> = { torrent: 0, mirror: 1, direct: 2 };
  return [...methods].sort(
    (a, b) => (order[a.kind] ?? 9) - (order[b.kind] ?? 9),
  );
}

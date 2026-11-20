import { useEffect, useMemo, useState } from "react";
import { AnimatePresence, motion } from "framer-motion";
import {
  AlertCircle,
  ChevronDown,
  Download,
  ExternalLink,
  Folder,
  Loader2,
  RefreshCcw,
  Trash2,
  X,
} from "lucide-react";
import type {
  Addon,
  AvailableUpdate,
  CommunityPackage,
  DownloadMethod,
  PackLivery,
} from "../lib/types";
import { AirlineLogo } from "./AirlineLogo";
import { api } from "../lib/tauri";
import { useCommunityStore } from "../stores/useCommunityStore";
import { useDownloadsStore } from "../stores/useDownloadsStore";
import { useGsxLocalStore } from "../stores/useGsxLocalStore";
import { useToastStore } from "../stores/useToastStore";
import { derivedType, looksLikePlaceholderTitle } from "../lib/packageType";
import { liveryTargetsFor } from "../lib/liveryslugs";
import { useThumbnail } from "../lib/thumbnails";
import { AddonFallbackArt } from "./AddonArt";
import { useFlightsimUpdateStore } from "../stores/useFlightsimUpdateStore";
import { t } from "../lib/i18n";
import { AddonDocsSection } from "./AddonDocsView";
import { StarsPicker, fmtUpdate } from "./AddonStars";
import { reinstallChoices, type ReinstallChoice } from "../lib/addonMatch";
import { inSecondFolder, keptNote } from "../lib/packageLinks";
import { sceneriesFor } from "../lib/dispatch";
import { gsxStatusFor } from "../lib/gsxStatus";
import { useEscapeLayer } from "../lib/escapeLayers";

interface Props {
  pkg: CommunityPackage;
  update: AvailableUpdate | null;
  onClose: () => void;
}

/**
 * Modal with the detail of a package installed in Community.
 *
 * Three main actions in the bottom row:
 *   1. **Repair** — opens a sub-popup with this addon's download
 *      methods in each source. The user picks one and it downloads; what is
 *      installed stays there until the new one finishes installing.
 *   2. **Uninstall** — deletes the folder in ALL the detected
 *      Communities (Steam/MSStore × 2020/2024) + extra folders +
 *      DB rows. Additional confirmation to avoid accidents;
 *      the result is reported via toast (paths deleted / failed).
 *   3. **Open folder** — opens `install_path` with the explorer.
 *
 * The modal does a lazy search of the ICAO on opening to show the
 * user which methods are available right now in each source.
 *
 * Change v0.1.19: the **Changelog** section was removed from this
 * modal — it lived as an accordion for packages with ICAO (sceneries)
 * but the user reported it was noise in the detail of an
 * already installed package. The changelog now lives in a button inside the
 * Simplaza search cards (`ResultCard.tsx`).
 */
export function PackageDetailModal({ pkg, update, onClose }: Props) {
  // (v5.0.0) Addon image at the top of the modal, same as the airport
  // card. If there is no thumbnail (nor did the web fallback bring it), the
  // typed silhouette (aircraft/livery/…) is shown.
  const thumb = useThumbnail(pkg.folderName, looksLikePlaceholderTitle(pkg.title));
  // (v6.2.75) flightsim.to addon → we prefer ITS image (instead of the
  // placeholder many packs carry).
  const fstoThumb = useFlightsimUpdateStore((s) => s.thumbs).get(pkg.folderName);
  const shownThumb = fstoThumb ?? thumb;
  const derived = useMemo(() => derivedType(pkg), [pkg]);
  const [busy, setBusy] = useState<"none" | "uninstalling" | "repairing">("none");
  // (v7.4.2) Liveries menu when the package carries several aircraft.
  const [liveryMenuOpen, setLiveryMenuOpen] = useState(false);
  const [confirmingUninstall, setConfirmingUninstall] = useState(false);
  const [pickingRepair, setPickingRepair] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [matches, setMatches] = useState<Addon[]>([]);
  const [searching, setSearching] = useState(false);

  const rescan = useCommunityStore((s) => s.rescan);
  const startDownload = useDownloadsStore((s) => s.start);
  const pushToast = useToastStore((s) => s.push);

  // We search by ICAO if we have it (SCENERY) and, in addition, by
  // name/keyword in Simplaza always — that catalog searches by
  // free text and almost all non-airport addons (aircraft,
  // liveries, mods) live there. Without this, "Reinstall" came out
  // disabled for everything that wasn't a scenery.
  const searchKeyword = useMemo(() => {
    // First significant term of the title — strips generic
    // prefixes like "Airbus", "Boeing", etc, and keeps the
    // first word >= 3 letters that appears.
    const words = pkg.title
      .split(/[\s\-_]+/)
      .map((w) => w.replace(/[^A-Za-z0-9]/g, ""))
      .filter((w) => w.length >= 3);
    return words.slice(0, 3).join(" ").trim();
  }, [pkg.title]);

  const loadCatalogIfNeeded = async () => {
    if (matches.length > 0 || searching) return;
    setSearching(true);
    try {
      const queries: Promise<Addon[]>[] = [];
      // SceneryAddons only works with ICAO.
      if (pkg.icao) {
        queries.push(api.search(pkg.icao, "sceneryaddons").catch(() => [] as Addon[]));
      }
      // Simplaza accepts free queries — we search by ICAO if there is one,
      // and ALWAYS also by title keyword. That doubles the
      // chances of finding the package (aircraft, liveries, mods).
      if (pkg.icao) {
        queries.push(api.search(pkg.icao, "simplaza").catch(() => [] as Addon[]));
      }
      if (searchKeyword) {
        queries.push(api.search(searchKeyword, "simplaza").catch(() => [] as Addon[]));
      }
      const results = await Promise.all(queries);
      // Dedup by id — the search by ICAO and by keyword may
      // return the same addon if the title includes it.
      const seen = new Set<string>();
      const merged: Addon[] = [];
      for (const list of results) {
        for (const a of list) {
          if (seen.has(a.id)) continue;
          seen.add(a.id);
          merged.push(a);
        }
      }
      setMatches(merged);
    } finally {
      setSearching(false);
    }
  };

  // Escape steps back from the inside out: confirmation, then the
  // sub-dialog, then this dialog. Nothing while an action runs.
  useEscapeLayer(() => {
    if (busy !== "none") return;
    if (confirmingUninstall) setConfirmingUninstall(false);
    else if (pickingRepair) setPickingRepair(false);
    else onClose();
  });

  const doUninstall = async (deleteTarget: boolean) => {
    setBusy("uninstalling");
    setError(null);
    try {
      const report = await api.uninstallCommunityPackage(pkg.folderName, deleteTarget);
      await rescan();
      // Report to the user — green toast with how many locations were
      // cleaned. If there were partial failures (typically MSFS open
      // locking handles), a second red toast details them.
      const removed = report.removedPaths.length;
      pushToast({
        kind: removed > 0 ? "success" : "info",
        title: keptNote(report)
          ? t("pkg.uninstall_link.done")
          : removed === 0
            ? t("pkg.not_on_disk")
            : removed === 1
              ? t("pkg.uninstalled_one")
              : t("pkg.uninstalled_many", { n: removed }),
        message:
          keptNote(report) ??
          (removed > 0
            ? report.removedPaths.join(" · ")
            : t("pkg.uninstalled_db_only")),
      });
      if (report.failedPaths.length > 0) {
        pushToast({
          kind: "error",
          title: t("pkg.uninstall_failed", { n: report.failedPaths.length }),
          message: report.failedPaths
            .map((f) => `${f.path}: ${f.error}`)
            .join(" · "),
        });
      }
      onClose();
    } catch (e) {
      setError(String(e));
      setBusy("none");
    }
  };

  /** Repair with a method chosen by the user in the sub-popup.
   *  (04/11) It deletes nothing: it launches the download and `replaces` makes what is
   *  installed get replaced automatically once the new one is already installed. If the
   *  download fails or is canceled, the addon stays as it was. */
  const doRepairWith = async (addon: Addon, method: DownloadMethod) => {
    setBusy("repairing");
    setPickingRepair(false);
    setError(null);
    try {
      await startDownload({
        addonId: addon.id,
        addonTitle: addon.name,
        source: addon.source,
        method,
        addonSimulator: addon.simulator,
        allMethods: addon.downloadMethods,
        notes: addon.notes,
        replaces: pkg.folderName,
      });
      onClose();
    } catch (e) {
      setError(String(e));
      setBusy("none");
    }
  };

  const openFolder = () => api.openLocalPath(pkg.installPath);

  /** Opens the sub-popup. If we don't have a cached catalog yet in
   *  state, fires the search in the background — the popup shows a
   *  spinner while it arrives. Better UX than blocking the "Repair"
   *  button until both sources finish their HTTP. */
  const openRepairPicker = () => {
    setPickingRepair(true);
    void loadCatalogIfNeeded();
  };

  // Reinstall enabled if there is ANY term to
  // search by — ICAO (SCENERY) or title keyword (everything else).
  // Before we required `!!pkg.icao` and that is why liveries/aircraft were
  // blocked. Now they go through the Simplaza-by-name path.
  const canRepair = (!!pkg.icao || !!searchKeyword) && !pkg.linkManaged;

  return (
    <AnimatePresence>
      <motion.div role="dialog" aria-modal="true"
        key="backdrop"
        initial={{ opacity: 0 }}
        animate={{ opacity: 1 }}
        exit={{ opacity: 0 }}
        transition={{ duration: 0.12 }}
        onClick={() => busy === "none" && !pickingRepair && onClose()}
        className="fixed inset-0 z-50 flex items-center justify-center bg-slate-950/70 backdrop-blur-sm"
      >
        <motion.div
          key="modal"
          initial={{ opacity: 0, scale: 0.96, y: 8 }}
          animate={{ opacity: 1, scale: 1, y: 0 }}
          exit={{ opacity: 0, scale: 0.96, y: 8 }}
          transition={{ duration: 0.16 }}
          onClick={(e) => e.stopPropagation()}
          className="relative flex max-h-[calc(100vh-3rem)] w-[min(640px,calc(100vw-2rem))] flex-col overflow-hidden rounded-2xl border border-sf-border bg-sf-bg shadow-2xl ring-1 ring-sf-border"
        >
          {/* (v5.0.0) Addon preview at the top — same as the airport
              card. Local / web thumbnail, or typed silhouette. */}
          <div className="relative h-36 w-full shrink-0 overflow-hidden bg-gradient-to-br from-slate-800 to-slate-950">
            {shownThumb ? (
              <img
                src={shownThumb}
                alt=""
                className="h-full w-full object-cover"
                onError={(e) => {
                  (e.currentTarget as HTMLImageElement).style.display = "none";
                }}
              />
            ) : (
              <AddonFallbackArt derived={derived} title={pkg.title} />
            )}
            <div className="pointer-events-none absolute inset-0 bg-gradient-to-t from-slate-950 via-slate-950/20 to-transparent" />
          </div>

          <header className="flex shrink-0 items-start justify-between gap-3 border-b border-sf-border px-5 py-4">
            <div className="min-w-0 flex-1">
              <div className="flex items-center gap-2">
                {pkg.icao && (
                  <span className="rounded bg-emerald-500/15 px-2 py-0.5 font-mono text-xs font-semibold text-emerald-300 ring-1 ring-emerald-500/30">
                    {pkg.icao}
                  </span>
                )}
                {pkg.contentType && (
                  <span className="rounded bg-sf-raised px-1.5 py-0.5 text-[11px] uppercase tracking-wide text-sf-muted">
                    {pkg.contentType}
                  </span>
                )}
                {update && (
                  <span className="inline-flex items-center gap-1 rounded bg-amber-500/15 px-2 py-0.5 text-[11px] font-medium text-amber-300 ring-1 ring-amber-500/30">
                    Update {update.installedVersion} → {update.latestVersion}
                  </span>
                )}
              </div>
              <h2 className="mt-2 truncate text-base font-semibold text-sf-text">
                {pkg.title}
              </h2>
              {pkg.creator && (
                <p className="mt-0.5 text-xs text-sf-muted">
                  {pkg.creator}
                  {pkg.packageVersion && ` · v${pkg.packageVersion}`}
                </p>
              )}
              <div className="mt-1">
                <StarsPicker folder={pkg.folderName} value={pkg.rating} />
              </div>
            </div>
            <button aria-label={t("common.close")}
              onClick={onClose}
              disabled={busy !== "none"}
              className="rounded-md p-1.5 text-sf-muted hover:bg-sf-raised hover:text-sf-text disabled:opacity-50"
            >
              <X className="h-4 w-4" />
            </button>
          </header>

          <div className="min-h-0 flex-1 overflow-y-auto px-5 py-4">
            <dl className="grid grid-cols-2 gap-x-4 gap-y-2 text-xs">
              <Detail label={t("pkg.folder")} value={pkg.folderName} mono />
              <Detail label={t("pkg.version")} value={pkg.packageVersion ?? "—"} />
              <Detail
                label={t("pkg.size")}
                value={pkg.sizeBytes != null ? formatBytes(pkg.sizeBytes) : "—"}
              />
              <Detail
                label={t("pkg.min_msfs")}
                value={pkg.minimumGameVersion ?? "—"}
              />
              {pkg.airportName && (
                <Detail label={t("pkg.airport")} value={pkg.airportName} />
              )}
              <Detail
                label={t("pkg.last_modified")}
                value={fmtUpdate(pkg.lastUpdate) ?? "—"}
              />
              <GsxProfileRow icao={pkg.icao} />
              <PackageLinkRows pkg={pkg} />
            </dl>

            <PackLiveriesSection installPath={pkg.installPath} />
            <AddonDocsSection folder={pkg.folderName} />

            {error && (
              <div className="mt-4 flex items-start gap-2 rounded-lg bg-rose-500/15 px-3 py-2 text-xs text-rose-200 ring-1 ring-rose-500/30">
                <AlertCircle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
                <span className="flex-1">{error}</span>
              </div>
            )}

            {confirmingUninstall && (
              <div className="mt-4 rounded-lg border border-rose-500/30 bg-rose-500/10 p-3 text-xs text-rose-100">
                <UninstallChoices
                  pkg={pkg}
                  busy={busy !== "none"}
                  onCancel={() => setConfirmingUninstall(false)}
                  onConfirm={(deleteTarget) => void doUninstall(deleteTarget)}
                />
              </div>
            )}

          </div>

          <footer className="flex shrink-0 flex-wrap items-center gap-2 border-t border-sf-border px-5 py-3">
            <button
              onClick={openFolder}
              disabled={busy !== "none"}
              className="inline-flex items-center gap-1.5 rounded-lg border border-sf-border bg-sf-raised px-3 py-1.5 text-xs font-medium text-sf-text hover:border-brand-500/40 hover:bg-sf-raised disabled:opacity-50"
            >
              <Folder className="h-3.5 w-3.5" />
              {t("pkg.open_folder")}
            </button>
            {/* (v7.2.0) Only for REAL AIRCRAFT (strict rule of
                derivedType): opens the flightsim.to WebView on this aircraft's
                liveries page. Reuses the same scheme/window as the
                rest of the app (open_livery_browser). */}
            {derived === "AIRCRAFT" && (() => {
              // (v7.4.2) A package may carry SEVERAL aircraft (Fenix A319 &
              // A321): then the button opens a menu with one per model.
              const targets = liveryTargetsFor(pkg);
              const multi = targets.length > 1;
              return (
                <div className="relative">
                  <button
                    onClick={() =>
                      multi
                        ? setLiveryMenuOpen((v) => !v)
                        : api.openLiveryBrowser(targets[0].url)
                    }
                    disabled={busy !== "none"}
                    title={t("pkg.get_liveries_hint")}
                    aria-haspopup={multi ? "menu" : undefined}
                    aria-expanded={multi ? liveryMenuOpen : undefined}
                    className="inline-flex items-center gap-1.5 rounded-lg border border-sky-500/40 bg-sky-500/10 px-3 py-1.5 text-xs font-medium text-sky-200 hover:border-sky-400 hover:bg-sky-500/20 disabled:opacity-50"
                  >
                    {t("pkg.get_liveries")}
                    {multi && <ChevronDown className="h-3.5 w-3.5" />}
                  </button>
                  {multi && liveryMenuOpen && (
                    <>
                      {/* Click outside → close. */}
                      <div
                        className="fixed inset-0 z-10"
                        onClick={() => setLiveryMenuOpen(false)}
                      />
                      <div
                        role="menu"
                        className="absolute bottom-full left-0 z-20 mb-2 min-w-[220px] overflow-hidden rounded-lg border border-sf-border bg-sf-surface py-1 shadow-xl"
                      >
                        <div className="px-3 py-1.5 text-[11px] font-semibold uppercase tracking-wider text-sf-muted">
                          {t("pkg.get_liveries_pick")}
                        </div>
                        {targets.map((tg) => (
                          <button
                            key={tg.url}
                            role="menuitem"
                            onClick={() => {
                              setLiveryMenuOpen(false);
                              void api.openLiveryBrowser(tg.url);
                            }}
                            className="flex w-full items-center gap-2 px-3 py-2 text-left text-xs text-sf-text hover:bg-sky-500/15 hover:text-sky-100"
                          >
                            ✈ {tg.label}
                            <ExternalLink className="ml-auto h-3 w-3 text-sf-muted" />
                          </button>
                        ))}
                      </div>
                    </>
                  )}
                </div>
              );
            })()}
            <button
              onClick={openRepairPicker}
              disabled={busy !== "none" || !canRepair}
              title={
                canRepair
                  ? update
                    ? t("pkg.update_to", { v: update.latestVersion })
                    : pkg.icao
                      ? t("pkg.reinstall_picker")
                      : t("pkg.reinstall_by_name")
                  : t(pkg.linkManaged ? "pkg.reinstall_managed" : "pkg.cannot_reinstall")
              }
              className={`inline-flex items-center gap-1.5 rounded-lg border px-3 py-1.5 text-xs font-medium transition-colors disabled:cursor-not-allowed disabled:opacity-50 ${
                update
                  ? "border-amber-400 bg-amber-500 text-amber-950 shadow-md shadow-amber-500/20 hover:bg-amber-400"
                  : "border-amber-500/40 bg-amber-500/10 text-amber-200 hover:border-amber-400 hover:bg-amber-500/20"
              }`}
            >
              {busy === "repairing" ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : (
                <RefreshCcw className="h-3.5 w-3.5" />
              )}
              {update ? t("pkg.update_btn", { v: update.latestVersion }) : t("pkg.reinstall")}
            </button>
            <div className="ml-auto">
              <button
                onClick={() => setConfirmingUninstall(true)}
                disabled={busy !== "none"}
                className="inline-flex items-center gap-1.5 rounded-lg border border-rose-500/40 bg-rose-500/10 px-3 py-1.5 text-xs font-medium text-rose-200 hover:border-rose-400 hover:bg-rose-500/20 disabled:opacity-50"
              >
                <Trash2 className="h-3.5 w-3.5" />
                {t("pkg.uninstall")}
              </button>
            </div>
            {update && (
              <a
                href={update.pageUrl}
                onClick={(e) => {
                  e.preventDefault();
                  api.openExternal(update.pageUrl);
                }}
                className="inline-flex items-center gap-1 text-[11px] text-sf-muted hover:text-sf-text"
                title={t("pkg.view_source")}
              >
                <ExternalLink className="h-3 w-3" />
              </a>
            )}
          </footer>

          {/* Method-selection sub-popup for Repair. Lives
              inside the modal (overlay over the existing card)
              so the user doesn't lose context of the package
              they are repairing. */}
          <AnimatePresence>
            {pickingRepair && (
              <RepairMethodPicker
                pkg={pkg}
                matches={matches}
                searching={searching}
                onPick={doRepairWith}
                onCancel={() => setPickingRepair(false)}
              />
            )}
          </AnimatePresence>
        </motion.div>
      </motion.div>
    </AnimatePresence>
  );
}

/**
 * Sub-popup overlaid on the main modal with this addon's download
 * methods in each source. The user picks the one they prefer
 * (torrent recommended for auto-installation; mirrors open the
 * browser). Other developers' ones show only with «See others» and
 * with a warning. Cancel returns to the modal without touching anything.
 */
export function RepairMethodPicker({
  pkg,
  matches,
  searching,
  onPick,
  onCancel,
}: {
  pkg: CommunityPackage;
  matches: Addon[];
  searching: boolean;
  onPick: (addon: Addon, method: DownloadMethod) => void;
  onCancel: () => void;
}) {
  const { own, others } = useMemo(() => reinstallChoices(matches, pkg), [matches, pkg]);
  const [showOthers, setShowOthers] = useState(false);
  const nothing = own.length === 0 && others.length === 0;

  return (
    <motion.div
      key="repair-backdrop"
      initial={{ opacity: 0 }}
      animate={{ opacity: 1 }}
      exit={{ opacity: 0 }}
      transition={{ duration: 0.12 }}
      onClick={onCancel}
      className="absolute inset-0 z-10 flex items-center justify-center bg-slate-950/80 backdrop-blur-sm"
    >
      <motion.div
        initial={{ opacity: 0, scale: 0.96, y: 8 }}
        animate={{ opacity: 1, scale: 1, y: 0 }}
        exit={{ opacity: 0, scale: 0.96, y: 8 }}
        transition={{ duration: 0.14 }}
        onClick={(e) => e.stopPropagation()}
        className="flex w-[min(560px,calc(100%-2rem))] max-h-[calc(100%-2rem)] flex-col overflow-hidden rounded-xl border border-amber-500/30 bg-sf-bg shadow-2xl ring-1 ring-amber-500/20"
      >
        <header className="flex shrink-0 items-start justify-between gap-3 border-b border-sf-border px-5 py-3">
          <div className="min-w-0">
            <h3 className="text-sm font-semibold text-amber-200">
              {t("pkg.repair.title")}
            </h3>
            <p className="mt-0.5 text-[11px] text-sf-muted">
              {t("pkg.repair.body.before")}{" "}
              <span className="font-mono">{pkg.folderName}</span>{" "}
              {t("pkg.repair.body.after")}
            </p>
          </div>
          <button aria-label={t("common.close")}
            onClick={onCancel}
            className="rounded-md p-1 text-sf-muted hover:bg-sf-raised hover:text-sf-text"
          >
            <X className="h-4 w-4" />
          </button>
        </header>

        <div className="max-h-[60vh] min-h-0 flex-1 overflow-y-auto p-4">
          {searching && nothing ? (
            <div className="flex items-center justify-center gap-2 px-2 py-6 text-xs text-sf-muted">
              <Loader2 className="h-3.5 w-3.5 animate-spin" />
              {t("pkg.repair.searching", { icao: pkg.icao ?? pkg.title })}
            </div>
          ) : nothing ? (
            <p className="px-2 py-4 text-center text-xs text-sf-muted">
              {t("pkg.repair.no_methods")}
            </p>
          ) : (
            <div className="space-y-4">
              {own.length > 0 ? (
                <ChoiceRows choices={own} onPick={onPick} />
              ) : (
                <p className="px-2 py-2 text-center text-xs text-sf-muted">
                  {t("pkg.repair.not_found")}
                </p>
              )}
              {others.length > 0 &&
                (showOthers ? (
                  <div className="space-y-3 border-t border-sf-border pt-3">
                    <p className="flex items-start gap-2 rounded-md bg-amber-500/10 px-3 py-2 text-[11px] leading-snug text-amber-200 ring-1 ring-amber-500/30">
                      <AlertCircle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
                      <span>{t("pkg.repair.others_warning", { folder: pkg.folderName })}</span>
                    </p>
                    <ChoiceRows choices={others} onPick={onPick} />
                  </div>
                ) : (
                  <button
                    onClick={() => setShowOthers(true)}
                    className="w-full rounded-md border border-sf-border px-3 py-2 text-xs text-sf-muted hover:bg-sf-raised hover:text-sf-text"
                  >
                    {t("pkg.repair.see_others", { n: others.length })}
                  </button>
                ))}
            </div>
          )}
        </div>

        <footer className="flex shrink-0 justify-end gap-2 border-t border-sf-border px-5 py-3">
          <button
            onClick={onCancel}
            className="rounded-md border border-sf-border px-3 py-1.5 text-xs text-sf-text hover:bg-sf-raised"
          >
            {t("common.cancel")}
          </button>
        </footer>
      </motion.div>
    </motion.div>
  );
}

/** (05/11) Where the addon really is, if it isn't the normal case. */
export function PackageLinkRows({ pkg }: { pkg: CommunityPackage }) {
  return (
    <>
      {inSecondFolder(pkg) && <Detail label={t("pkg.location")} value="Community2024" />}
      {pkg.linkTarget && (
        <Detail
          label={t(pkg.linkManaged ? "pkg.link_installer" : "pkg.link_target")}
          value={pkg.linkTarget}
          mono
        />
      )}
      {pkg.alsoIn && <Detail label={t("pkg.also_in")} value={pkg.alsoIn} mono />}
    </>
  );
}

/** (05/11) Confirm Uninstall. With a link you have to decide what is deleted, and
 *  what belongs to an installer can only be unlinked. */
export function UninstallChoices({
  pkg,
  busy,
  onCancel,
  onConfirm,
}: {
  pkg: CommunityPackage;
  busy: boolean;
  onCancel: () => void;
  onConfirm: (deleteTarget: boolean) => void;
}) {
  const link = pkg.linkTarget;
  const danger =
    "inline-flex items-center gap-1 rounded-md bg-rose-500 px-3 py-1 font-medium text-rose-950 hover:bg-rose-400 disabled:opacity-50";
  return (
    <>
      <p className="font-medium">
        {t(link ? "pkg.uninstall_link.q" : "pkg.uninstall_confirm.q")}{" "}
        <span className="font-mono">{pkg.folderName}</span>?
      </p>
      <p className="mt-1 break-words text-rose-200/80">
        {link
          ? t(pkg.linkManaged ? "pkg.uninstall_link.managed" : "pkg.uninstall_link.body", { path: link })
          : t("pkg.uninstall_confirm.body")}
      </p>
      <div className="mt-2 flex flex-wrap justify-end gap-2">
        <button
          onClick={onCancel}
          className="rounded-md border border-sf-border px-3 py-1 text-sf-text hover:bg-sf-raised"
        >
          {t("common.cancel")}
        </button>
        {link && (
          <button
            onClick={() => onConfirm(false)}
            disabled={busy}
            className="rounded-md border border-rose-400/40 px-3 py-1 font-medium text-rose-100 hover:bg-rose-500/20 disabled:opacity-50"
          >
            {t("pkg.uninstall_link.only")}
          </button>
        )}
        {(!link || !pkg.linkManaged) && (
          <button onClick={() => onConfirm(true)} disabled={busy} className={danger}>
            {busy ? <Loader2 className="h-3 w-3 animate-spin" /> : <Trash2 className="h-3 w-3" />}
            {link ? t("pkg.uninstall_link.all") : t("common.confirm")}
          </button>
        )}
      </div>
    </>
  );
}

function ChoiceRows({
  choices,
  onPick,
}: {
  choices: ReinstallChoice[];
  onPick: (addon: Addon, method: DownloadMethod) => void;
}) {
  return (
    <ul className="space-y-3">
      {choices.map(({ addon, methods }) => (
        <li key={addon.id}>
          <div className="mb-1.5 flex flex-wrap items-center gap-2 text-[11px] text-sf-muted">
            <span className="rounded bg-sf-raised px-1.5 py-0.5 font-semibold uppercase tracking-wide">
              {addon.source}
            </span>
            {addon.developer && <span className="font-medium text-sf-text/90">{addon.developer}</span>}
            {addon.version && <span>v{addon.version}</span>}
            {addon.simulator && <span>{addon.simulator}</span>}
          </div>
          <p className="mb-2 truncate text-xs text-sf-text">{addon.name}</p>
          {/* Depending on the box width: in the map card, one column. */}
          <div className="grid grid-cols-[repeat(auto-fit,minmax(200px,1fr))] gap-1.5">
            {methods.map((mm, mi) => (
              <button
                key={mi}
                onClick={() => onPick(addon, mm)}
                className={`inline-flex items-center gap-2 rounded-md border px-3 py-2 text-left text-xs font-medium transition-colors ${
                  mm.kind === "torrent"
                    ? "border-emerald-500/40 bg-emerald-500/10 text-emerald-200 hover:border-emerald-400 hover:bg-emerald-500/20"
                    : "border-sf-border bg-sf-raised text-sf-text hover:border-brand-500/40 hover:bg-sf-raised"
                }`}
              >
                <Download className="h-3.5 w-3.5 shrink-0" />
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
  );
}

export function Detail({
  label,
  value,
  mono,
}: {
  label: string;
  value: string;
  mono?: boolean;
}) {
  return (
    <>
      <dt className="text-sf-muted">{label}</dt>
      <dd
        className={`truncate text-sf-text ${mono ? "font-mono text-[11px]" : ""}`}
        title={value}
      >
        {value}
      </dd>
    </>
  );
}

/** (v1.1.4) Renders the "GSX Profile" row with an installed/not
 *  installed badge. Reads from the local store hydrated at boot. */
export function GsxProfileRow({ icao }: { icao: string | null }) {
  const installedIcaos = useGsxLocalStore((s) => s.installedIcaos);
  const profiles = useGsxLocalStore((s) => s.profiles);
  const packages = useCommunityStore((s) => s.packages);
  if (!icao) return null;
  const has = installedIcaos.has(icao.toUpperCase());
  const gsx = gsxStatusFor(icao, sceneriesFor(icao, packages), profiles);
  const alert = gsx.status === "duplicate" || gsx.status === "other_scenery";
  return (
    <>
      <dt className="text-sf-muted">{t("pkg.gsx_profile")}</dt>
      <dd className="truncate">
        {alert ? (
          <span
            className="inline-flex items-center gap-1 rounded-md bg-amber-500/15 px-1.5 py-0.5 text-[11px] font-medium text-amber-200 ring-1 ring-amber-500/40"
            title={gsx.otherDev ?? gsx.profiles.map((p) => p.file).join(" · ")}
          >
            {t(`gsx.status.${gsx.status}`)}
          </span>
        ) : has ? (
          <span className="inline-flex items-center gap-1 rounded-md bg-violet-500/15 px-1.5 py-0.5 text-[11px] font-medium text-violet-200 ring-1 ring-violet-500/40">
            ✓ {t("pkg.gsx_installed")}
          </span>
        ) : (
          <span className="text-[11px] text-sf-muted">{t("pkg.gsx_not_detected")}</span>
        )}
      </dd>
    </>
  );
}

export function formatBytes(n: number): string {
  if (n < 1024) return `${n} B`;
  const k = ["KB", "MB", "GB", "TB"];
  let v = n / 1024;
  let i = 0;
  while (v >= 1024 && i < k.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v.toFixed(v < 10 ? 1 : 0)} ${k[i]}`;
}

/** (v6.1) Section with the pack's liveries (title + registration + airline).
 *  Lazy-load: only asks the backend on opening the detail. If the pack has no
 *  liveries (airport, sound…) it shows nothing. */
function PackLiveriesSection({ installPath }: { installPath: string }) {
  const [liveries, setLiveries] = useState<PackLivery[] | null>(null);

  useEffect(() => {
    let alive = true;
    api
      .packLiveries(installPath)
      .then((l) => alive && setLiveries(l))
      .catch(() => alive && setLiveries([]));
    return () => {
      alive = false;
    };
  }, [installPath]);

  if (!liveries || liveries.length === 0) return null;

  return (
    <div className="mt-4">
      <h3 className="mb-2 flex items-center gap-1.5 text-xs font-semibold uppercase tracking-wide text-sf-muted">
        {t("pkg.liveries.heading", { n: liveries.length })}
      </h3>
      <div className="max-h-56 space-y-1 overflow-y-auto pr-1">
        {liveries.map((l, i) => (
          <div
            key={`${l.container}-${l.registration ?? l.title}-${i}`}
            className="flex items-center gap-2.5 rounded-lg border border-sf-border bg-sf-surface px-2.5 py-1.5"
          >
            <AirlineLogo icao={null} name={l.airline ?? l.title} size={22} />
            <div className="min-w-0 flex-1">
              <div className="truncate text-xs font-medium text-sf-text">
                {l.airline ?? l.title}
              </div>
              {l.airline && (
                <div className="truncate text-[11px] text-sf-muted">{l.title}</div>
              )}
            </div>
            {l.registration && (
              <span className="shrink-0 rounded bg-sf-raised px-2 py-0.5 font-mono text-[11px] font-semibold text-sf-text">
                {l.registration}
              </span>
            )}
          </div>
        ))}
      </div>
    </div>
  );
}

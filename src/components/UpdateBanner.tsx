import { useEffect, useRef, useState } from "react";
import { motion, AnimatePresence } from "framer-motion";
import {
  AlertCircle,
  ChevronDown,
  ChevronUp,
  Download,
  ExternalLink,
  Loader2,
  Sparkles,
  X,
} from "lucide-react";
import { t } from "../lib/i18n";
import type { UpdateInfo } from "../lib/types";
import { api } from "../lib/tauri";
import { useAutoUpdateChecks } from "../stores/useAppUpdateDialog";

const DISMISSED_KEY = "msfs-addons-browser:updater:dismissed-version";

/**
 * Yellow banner at the top of the app that warns when
 * GitHub Releases has published a version newer than the installed one. It is
 * shown only once per version: if the user closes it, it is
 * recorded in `localStorage` with the dismissed version so as not to
 * repeat the notice. If a newer version comes out later,
 * the banner reappears (because `latestVersion` changes).
 *
 * The check fires once on mounting and does not insist — this
 * is intentional: the UX we want is "I tell you at startup", not
 * "I bother you every minute".
 */
export function UpdateBanner() {
  const [info, setInfo] = useState<UpdateInfo | null>(null);
  const [hidden, setHidden] = useState(false);
  const [expanded, setExpanded] = useState(false);
  const [installing, setInstalling] = useState(false);
  const [progress, setProgress] = useState<{
    downloadedBytes: number;
    totalBytes: number | null;
  } | null>(null);
  const [installError, setInstallError] = useState<string | null>(null);
  const unsubProgressRef = useRef<(() => void) | null>(null);
  const autoChecks = useAutoUpdateChecks();

  useEffect(() => {
    if (!autoChecks) return;
    let cancelled = false;
    // (v3.1.3 / v3.3.0) Polling every 15 min + initial check + check
    // on `window.focus`. The user reported that with 1h polling the
    // banner took a while to appear when they published a release and
    // went back to the app. Now:
    //   1. Check on mount (same).
    //   2. 15 min interval (down from 1h).
    //   3. Immediate trigger on window.focus — when the user
    //      returns to the app after being elsewhere (browser,
    //      Discord, etc.) it checks against GitHub instantly.
    const check = () => {
      api
        .checkForUpdate()
        .then((u) => {
          if (cancelled || !u) return;
          const dismissed = localStorage.getItem(DISMISSED_KEY);
          if (dismissed === u.latestVersion) return;
          setInfo(u);
          setHidden(false);
        })
        .catch((e) => console.warn("checkForUpdate failed:", e));
    };
    check();
    const interval = setInterval(check, 15 * 60_000);
    const onFocus = () => {
      if (cancelled) return;
      check();
    };
    window.addEventListener("focus", onFocus);
    return () => {
      cancelled = true;
      clearInterval(interval);
      window.removeEventListener("focus", onFocus);
    };
  }, [autoChecks]);

  // Listener cleanup on unmount.
  useEffect(() => {
    return () => {
      unsubProgressRef.current?.();
    };
  }, []);

  if (!info || hidden) return null;

  const dismiss = () => {
    localStorage.setItem(DISMISSED_KEY, info.latestVersion);
    setHidden(true);
  };

  const installNow = async () => {
    if (!info.assetUrl) return;
    setInstalling(true);
    setInstallError(null);
    setProgress({ downloadedBytes: 0, totalBytes: null });
    // Subscribe to progress before starting — avoids losing the
    // first chunks if the connection is very fast.
    try {
      unsubProgressRef.current = await api.onUpdateProgress((p) =>
        setProgress(p),
      );
    } catch (e) {
      console.warn("could not subscribe to updater://progress:", e);
    }
    try {
      await api.installUpdate(info.assetUrl);
      // If the call returns without error, the backend is about to
      // do exit(0). We leave the bar on "Launching installer…" until
      // the app dies.
      setProgress((prev) =>
        prev ? { ...prev, totalBytes: prev.downloadedBytes } : null,
      );
    } catch (e) {
      setInstallError(String(e));
      setInstalling(false);
      unsubProgressRef.current?.();
      unsubProgressRef.current = null;
    }
  };

  const lines = parseMarkdownLines(info.notesMarkdown);
  const pct =
    progress && progress.totalBytes && progress.totalBytes > 0
      ? Math.min(
          100,
          Math.round((progress.downloadedBytes / progress.totalBytes) * 100),
        )
      : null;
  const mbDown = progress ? (progress.downloadedBytes / 1_048_576).toFixed(1) : null;
  const mbTotal =
    progress?.totalBytes != null
      ? (progress.totalBytes / 1_048_576).toFixed(1)
      : null;

  return (
    <AnimatePresence>
      <motion.div
        initial={{ opacity: 0, y: -16 }}
        animate={{ opacity: 1, y: 0 }}
        exit={{ opacity: 0, y: -16 }}
        // (v2.2.0) Redesigned banner: more readable, responsive, with
        // clear visual hierarchy. The close X stays PROMINENT at the top
        // right without overlapping the other buttons.
        className="border-b border-emerald-500/30 bg-gradient-to-r from-emerald-500/15 via-emerald-500/10 to-emerald-500/15 text-emerald-100"
      >
        <div className="mx-auto flex w-full max-w-6xl items-start gap-3 px-4 py-3 sm:px-6">
          <div className="mt-0.5 shrink-0 rounded-md bg-emerald-500/20 p-1.5 ring-1 ring-emerald-500/40">
            <Sparkles className="h-4 w-4 text-emerald-300" />
          </div>
          <div className="flex min-w-0 flex-1 flex-col gap-2">
            <div className="flex flex-wrap items-baseline gap-x-3 gap-y-0.5">
              <span className="text-sm font-semibold text-emerald-50">
                {t("updateBanner.newVersion")}
              </span>
              <span className="font-mono text-xs text-emerald-200/80">
                v{info.currentVersion} → v{info.latestVersion}
              </span>
            </div>
            <div className="flex flex-wrap items-center gap-1.5">
              {info.assetUrl ? (
                <button
                  onClick={installNow}
                  disabled={installing}
                  className="inline-flex items-center gap-1.5 rounded-md bg-emerald-500 px-3 py-1.5 text-xs font-semibold text-emerald-950 hover:bg-emerald-400 disabled:opacity-60"
                  title={t("update.auto_tip")}
                >
                  {installing ? (
                    <Loader2 className="h-3.5 w-3.5 animate-spin" />
                  ) : (
                    <Download className="h-3.5 w-3.5" />
                  )}
                  {installing ? t("updateBanner.installing") : t("updateBanner.installNow")}
                </button>
              ) : (
                <button
                  onClick={() => api.openExternal(info.releaseUrl)}
                  className="inline-flex items-center gap-1.5 rounded-md bg-emerald-500 px-3 py-1.5 text-xs font-semibold text-emerald-950 hover:bg-emerald-400"
                >
                  <ExternalLink className="h-3.5 w-3.5" /> {t("updateBanner.viewOnGitHub")}
                </button>
              )}
              {lines.length > 0 && (
                <button
                  onClick={() => setExpanded((v) => !v)}
                  className="inline-flex items-center gap-1 rounded-md border border-emerald-500/30 px-2.5 py-1.5 text-xs text-emerald-100 hover:bg-emerald-500/15"
                >
                  {expanded ? (
                    <>
                      <ChevronUp className="h-3.5 w-3.5" /> {t("updateBanner.hideChanges")}
                    </>
                  ) : (
                    <>
                      <ChevronDown className="h-3.5 w-3.5" /> {t("updateBanner.viewChanges", { count: lines.length })}
                    </>
                  )}
                </button>
              )}
            </div>
          </div>
          <button
            onClick={dismiss}
            disabled={installing}
            title={t("update.later_tip")}
            className="ml-1 shrink-0 rounded-md border border-emerald-500/30 bg-emerald-500/10 p-1.5 text-emerald-100 hover:bg-emerald-500/25 disabled:opacity-50"
          >
            <X className="h-4 w-4" />
          </button>
        </div>
        <div className="mx-auto w-full max-w-6xl px-4 sm:px-6">
          {/* Progress + notes wrappers inherited from the previous block */}

          {/* Progress bar + status while the download is running. */}
          {installing && progress && (
            <div className="mb-2 mt-1 space-y-1 pl-9">
              <div className="flex items-center justify-between text-[11px] text-emerald-100">
                <span>
                  {pct !== null
                    ? t("updateBanner.downloadingPct", { pct })
                    : t("updateBanner.downloadingMb", { mb: mbDown ?? "0" })}
                </span>
                <span className="font-mono tabular-nums">
                  {mbDown ?? "0"} {mbTotal ? `/ ${mbTotal}` : ""} MB
                </span>
              </div>
              <div className="h-2 overflow-hidden rounded-full bg-emerald-500/20">
                <div
                  className="h-full bg-emerald-400 transition-all duration-150"
                  style={{
                    width: pct !== null ? `${pct}%` : "30%",
                  }}
                />
              </div>
              {pct === 100 && (
                <div className="text-[11px] text-emerald-200/80">
                  {t("updateBanner.downloadComplete")}
                </div>
              )}
            </div>
          )}

          {installError && (
            <div className="mb-2 mt-1 flex items-start gap-1.5 rounded-md bg-rose-500/15 px-3 py-2 text-xs text-rose-200 ring-1 ring-rose-500/30">
              <AlertCircle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
              <span>{installError}</span>
            </div>
          )}

          <AnimatePresence initial={false}>
            {expanded && lines.length > 0 && (
              <motion.ul
                initial={{ height: 0, opacity: 0 }}
                animate={{ height: "auto", opacity: 1 }}
                exit={{ height: 0, opacity: 0 }}
                transition={{ duration: 0.2 }}
                className="mb-3 list-disc space-y-0.5 overflow-hidden rounded-md border border-emerald-500/20 bg-emerald-500/5 pl-7 pr-3 py-2 text-xs text-emerald-100/90"
              >
                {lines.slice(0, 30).map((line, i) => (
                  <li key={i}>{line}</li>
                ))}
                {lines.length > 30 && (
                  <li className="text-emerald-300/70">
                    {t("updateBanner.moreOn", { count: lines.length - 30 })}{" "}
                    <button
                      onClick={() => api.openExternal(info.releaseUrl)}
                      className="underline"
                    >
                      GitHub
                    </button>
                  </li>
                )}
              </motion.ul>
            )}
          </AnimatePresence>
        </div>
      </motion.div>
    </AnimatePresence>
  );
}

/**
 * Converts the Markdown body of a GitHub release into a
 * flat list of readable lines. It is deliberately simple — we
 * do not want a full Markdown parser in the bundle:
 *
 *   · `## Heading` → a line on its own, without `##`
 *   · `- bullet` / `* bullet` → line with the bullet removed
 *   · `**bold**` / `*italic*` / backticks → plain text
 *   · empty or whitespace-only lines are discarded
 *
 * It is a port of the legacy .NET `ChangelogParser`, adapted to
 * Markdown instead of HTML (GitHub stores `body` in Markdown).
 */
function parseMarkdownLines(md: string): string[] {
  if (!md.trim()) return [];
  const out: string[] = [];
  for (const raw of md.split("\n")) {
    let line = raw.trim();
    if (!line) continue;
    // Headings: strip the leading `#`
    line = line.replace(/^#+\s*/, "");
    // Bullets: strip the `-`, `*`, `+` markers
    line = line.replace(/^[-*+]\s+/, "");
    // Strips basic emphasis (**bold**, *italic*, _italic_, `code`)
    line = line
      .replace(/\*\*(.+?)\*\*/g, "$1")
      .replace(/\*(.+?)\*/g, "$1")
      .replace(/_(.+?)_/g, "$1")
      .replace(/`(.+?)`/g, "$1");
    if (line.length > 1) out.push(line);
  }
  return out;
}

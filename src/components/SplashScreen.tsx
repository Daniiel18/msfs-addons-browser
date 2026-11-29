import { useEffect, useMemo, useState } from "react";
import { motion } from "framer-motion";
import {
  Download,
  Loader2,
  Lock,
  LogIn,
  Send,
  RefreshCw,
  Sparkles,
} from "lucide-react";
import type { LicenseStatus, UpdateInfo } from "../lib/types";
import { t } from "../lib/i18n";
import { BrandMark } from "./BrandMark";

/**
 * Splash screen — initial loading screen.
 *
 * (19/10) Redesign with the new UI's style (sf-* tokens, turquoise
 * accent) + STARTUP LOCK: the app does not open until the Windows
 * user is verified (Windows Hello or their Windows password). Loading
 * continues in the background in the meantime.
 *
 * Special states:
 *   · `appUpdate` populated → banner "There is vX.Y.Z" with Install / Skip.
 *   · `updateProgress` populated → installer download bar.
 *   · `lock.required` → unlock card.
 *
 * The component does NOT start work. App.tsx orchestrates everything and passes it
 * tasks + events.
 */
export interface SplashLock {
  /** The app is still locked (no valid licence yet). */
  required: boolean;
  /** null = still reading the stored licence. */
  status: LicenseStatus | null;
  busy: boolean;
  error: string | null;
  /** Loading finished and only the licence is missing. */
  waiting: boolean;
  onSignIn: () => void;
  onRetry: () => void;
  onSignOut: () => void;
  onRequest: () => Promise<boolean>;
}

export function SplashScreen({
  tasks,
  appVersion,
  appUpdate,
  installing,
  updateProgress,
  onInstallUpdate,
  onSkipUpdate,
  lock,
}: {
  tasks: SplashTask[];
  /** Current app version, read from Tauri at runtime. */
  appVersion: string | null;
  /** If populated, we show the update banner. */
  appUpdate: UpdateInfo | null;
  /** True while the installer download is in progress. */
  installing: boolean;
  /** Downloaded / total bytes of the installer in progress. */
  updateProgress: { downloadedBytes: number; totalBytes: number | null } | null;
  /** (v2.1.0) Callback receives the auto-restart preference. */
  onInstallUpdate: (autoRestart: boolean) => void;
  onSkipUpdate: () => void;
  /** (19/10) Startup lock with the Windows account. */
  lock?: SplashLock;
}) {
  // (v2.1.0) Auto-restart after installing (default true).
  const [autoRestart, setAutoRestart] = useState(true);
  const [showChangelog, setShowChangelog] = useState(false);
  const total = tasks.length;
  const done = tasks.filter((t) => t.status === "done").length;
  const errored = tasks.filter((t) => t.status === "error");
  const current = tasks.find((t) => t.status === "pending");
  const pct = total === 0 ? 0 : Math.round((done / total) * 100);

  // Random tagline remembered during the splash's lifecycle.
  const tagline = useMemo(() => pickTagline(), []);

  // So that the "Update available" appears only when the user has not
  // decided yet, we internally track whether they already pressed something.
  const [pendingDecision, setPendingDecision] = useState(true);
  useEffect(() => {
    if (appUpdate) setPendingDecision(true);
  }, [appUpdate]);

  const showUpdateBanner = !!appUpdate && pendingDecision && !installing;
  const downloadPct =
    updateProgress && updateProgress.totalBytes && updateProgress.totalBytes > 0
      ? Math.min(
          100,
          Math.round(
            (updateProgress.downloadedBytes / updateProgress.totalBytes) * 100,
          ),
        )
      : null;
  const mbDown = updateProgress
    ? (updateProgress.downloadedBytes / 1_048_576).toFixed(1)
    : null;
  const mbTotal =
    updateProgress?.totalBytes != null
      ? (updateProgress.totalBytes / 1_048_576).toFixed(1)
      : null;

  return (
    // The window is resized to 480x640 at the start of the bootstrap (see
    // App.tsx); here we only fill in what there is.
    <div
      data-tauri-drag-region
      className="fixed inset-0 z-50 overflow-hidden bg-sf-bg text-sf-text"
    >
      <div data-tauri-drag-region className="relative flex h-full w-full flex-col">
        {/* Background: turquoise glow + route strokes */}
        <div
          className="pointer-events-none absolute -top-24 left-1/2 h-80 w-80 -translate-x-1/2 rounded-full bg-brand-500/15 blur-3xl"
          aria-hidden
        />
        <SplashRouteArt className="pointer-events-none absolute inset-x-0 bottom-10 h-40 w-full text-brand-400/20" />

        <div className="relative flex flex-1 flex-col items-center justify-center px-8 pb-6 pt-4">
          {/* Logo */}
          <div className="relative mb-6 flex h-24 w-24 items-center justify-center">
            <motion.div
              animate={{ rotate: 360 }}
              transition={{ duration: 7, repeat: Infinity, ease: "linear" }}
              className="absolute inset-0 rounded-full"
              style={{
                background:
                  "conic-gradient(from 0deg, transparent 0deg, transparent 250deg, rgb(var(--sf-accent)) 360deg)",
                mask: "radial-gradient(circle, transparent 42px, black 43px, black 47px, transparent 48px)",
                WebkitMask:
                  "radial-gradient(circle, transparent 42px, black 43px, black 47px, transparent 48px)",
              }}
            />
            {/* (19/10) New logo (S monogram), the same as the app icon. */}
            <BrandMark className="relative h-16 w-16 rounded-2xl shadow-2xl shadow-brand-500/30" />
          </div>

          <h1 className="text-center text-2xl font-semibold tracking-tight text-sf-text">
            SimFleet
          </h1>
          <p className="mt-1 text-center text-xs text-sf-muted">{tagline}</p>

          {/* Banner update */}
          {showUpdateBanner && (
            <motion.div
              initial={{ opacity: 0, y: 8 }}
              animate={{ opacity: 1, y: 0 }}
              className="mt-6 w-full max-w-[340px] rounded-xl border border-brand-500/30 bg-sf-surface p-3"
            >
              <div className="flex items-start gap-2 text-xs">
                <Sparkles className="mt-0.5 h-4 w-4 shrink-0 text-brand-300" />
                <div className="flex-1">
                  <div className="font-semibold text-sf-text">
                    {t("update.banner.new_version", { version: appUpdate!.latestVersion })}
                  </div>
                  <div className="text-[11px] text-sf-muted">
                    {t("update.banner.body", { current: appUpdate!.currentVersion })}
                  </div>
                </div>
              </div>

              {appUpdate!.notesMarkdown && (
                <div className="mt-2">
                  <button
                    onClick={() => setShowChangelog((v) => !v)}
                    className="inline-flex items-center gap-1 text-[11px] text-brand-300 hover:text-brand-200"
                  >
                    {showChangelog ? "▲" : "▼"} {t("update.banner.view_changes")}
                  </button>
                  {showChangelog && (
                    <div className="mt-1 max-h-32 overflow-y-auto whitespace-pre-wrap rounded border border-sf-border bg-sf-bg/60 px-2 py-1.5 text-left font-mono text-[11px] leading-relaxed text-sf-text/90">
                      {appUpdate!.notesMarkdown.slice(0, 4000)}
                      {appUpdate!.notesMarkdown.length > 4000 && (
                        <>
                          …{"\n"}
                          <a
                            href={appUpdate!.releaseUrl}
                            target="_blank"
                            rel="noopener noreferrer"
                            className="text-brand-300 underline"
                          >
                            {t("update.banner.see_full_release")}
                          </a>
                        </>
                      )}
                    </div>
                  )}
                </div>
              )}

              <label className="mt-2 flex cursor-pointer items-center gap-1.5 text-[11px] text-sf-text/90">
                <input
                  type="checkbox"
                  checked={autoRestart}
                  onChange={(e) => setAutoRestart(e.target.checked)}
                  className="accent-[rgb(var(--sf-accent))]"
                />
                {t("update.banner.auto_restart")}
              </label>

              <div className="mt-2 flex gap-2">
                <button
                  onClick={() => onInstallUpdate(autoRestart)}
                  disabled={!appUpdate!.assetUrl}
                  className="inline-flex flex-1 items-center justify-center gap-1 rounded-md bg-brand-500 px-2 py-1.5 text-[11px] font-semibold text-slate-950 hover:bg-brand-400 disabled:opacity-50"
                >
                  <Download className="h-3 w-3" /> {t("update.banner.install_now")}
                </button>
                <button
                  onClick={() => {
                    setPendingDecision(false);
                    onSkipUpdate();
                  }}
                  className="rounded-md border border-sf-border px-2 py-1.5 text-[11px] text-sf-text/90 hover:bg-sf-raised"
                >
                  {t("common.skip")}
                </button>
              </div>
            </motion.div>
          )}

          {/* Installer download */}
          {installing && updateProgress && (
            <motion.div
              initial={{ opacity: 0, y: 8 }}
              animate={{ opacity: 1, y: 0 }}
              className="mt-6 w-full max-w-[320px]"
            >
              <div className="mb-1 flex items-center justify-between text-[11px] text-brand-200">
                <span>
                  {downloadPct !== null
                    ? t("update.progress.downloading_pct", {
                        version: appUpdate?.latestVersion ?? "",
                        pct: downloadPct,
                      })
                    : t("update.progress.downloading", {
                        version: appUpdate?.latestVersion ?? "",
                      })}
                </span>
                <span className="font-mono tabular-nums">
                  {mbDown ?? "0"} {mbTotal ? `/ ${mbTotal}` : ""} MB
                </span>
              </div>
              <div className="h-1.5 w-full overflow-hidden rounded-full bg-sf-raised">
                <div
                  className="h-full bg-brand-400 transition-all duration-150"
                  style={{ width: downloadPct !== null ? `${downloadPct}%` : "30%" }}
                />
              </div>
              {downloadPct === 100 && (
                <div className="mt-1 text-[11px] text-brand-200/80">
                  {t("update.progress.complete")}
                </div>
              )}
            </motion.div>
          )}

          {/* Bootstrap progress */}
          {!showUpdateBanner && !installing && (
            <div className="mt-6 w-full max-w-[300px]">
              <div className="relative h-1 w-full overflow-hidden rounded-full bg-sf-raised">
                <motion.div
                  className="absolute inset-y-0 left-0 rounded-full bg-gradient-to-r from-brand-600 to-brand-400"
                  initial={{ width: 0 }}
                  animate={{ width: `${pct}%` }}
                  transition={{ duration: 0.4, ease: "easeOut" }}
                />
              </div>
              <div className="mt-2.5 flex h-4 items-center justify-center text-[11px] text-sf-muted">
                {errored.length > 0 ? (
                  <span className="text-rose-300">
                    {errored.length}{" "}
                    {errored.length === 1 ? t("common.error").toLowerCase() : t("common.errors")} ·{" "}
                    {current?.label ?? t("splash.finishing")}
                  </span>
                ) : current ? (
                  <motion.span
                    key={current.label}
                    initial={{ opacity: 0 }}
                    animate={{ opacity: 1 }}
                    transition={{ duration: 0.2 }}
                  >
                    {current.label}…
                  </motion.span>
                ) : (
                  <span className="text-brand-300">
                    {lock?.required ? t("license.ready") : t("common.ready")}
                  </span>
                )}
              </div>
            </div>
          )}

          {/* (19/10) Unlock with the Windows account */}
          {lock?.required && !installing && <LockCard lock={lock} />}
        </div>

        {/* Footer — real version read from Tauri at runtime */}
        <div className="relative flex items-center justify-between border-t border-sf-border/60 px-5 py-2.5 text-[11px] text-sf-muted/80">
          <span className="font-mono tabular-nums">
            {done} / {total}
          </span>
          <span className="uppercase tracking-widest">v{appVersion ?? "?"}</span>
        </div>
      </div>
    </div>
  );
}

/** Licence card: Google sign-in and the licence state. */
function LockCard({ lock }: { lock: SplashLock }) {
  const st = lock.status;
  const state = st?.state ?? null;
  const needsSignIn = state === "signed_out" || state === "reauth_required" || state === "offline_expired";
  const signedIn = state != null && state !== "signed_out";
  // Signed in but the licence does not let the app run: pending, suspended or
  // revoked. The pilot can ask the owner for a licence.
  const blocked = signedIn && !needsSignIn && state !== "ok" && state !== "error";
  const [requested, setRequested] = useState(false);
  const [requesting, setRequesting] = useState(false);
  const request = async () => {
    setRequesting(true);
    try {
      if (await lock.onRequest()) setRequested(true);
    } finally {
      setRequesting(false);
    }
  };
  return (
    <motion.div
      initial={{ opacity: 0, y: 8 }}
      animate={{ opacity: 1, y: 0 }}
      className={`mt-6 w-full max-w-[320px] rounded-2xl border bg-sf-surface/90 p-4 shadow-xl shadow-black/20 ${
        lock.waiting ? "border-brand-500/40" : "border-sf-border"
      }`}
    >
      <div className="flex items-center gap-2 text-sm font-semibold text-sf-text">
        <Lock className="h-4 w-4 text-brand-300" />
        {t("license.title")}
      </div>
      <p className="mt-1 text-xs text-sf-muted">
        {state == null ? t("license.checking") : t(`license.state.${state}`)}
      </p>
      {signedIn && st?.email && (
        <p className="mt-0.5 truncate text-[11px] text-sf-muted/80">{t("license.account", { email: st.email })}</p>
      )}

      {state != null && (needsSignIn || state === "error") && (
        <button
          onClick={lock.onSignIn}
          disabled={lock.busy}
          className="mt-3 inline-flex w-full items-center justify-center gap-2 rounded-lg bg-brand-500 px-3 py-2 text-sm font-semibold text-slate-950 hover:bg-brand-400 disabled:opacity-60"
        >
          {lock.busy ? <Loader2 className="h-4 w-4 animate-spin" /> : <LogIn className="h-4 w-4" />}
          {t("license.sign_in")}
        </button>
      )}
      {state != null && state !== "signed_out" && (
        <div className="mt-2 flex gap-2">
          <button
            onClick={lock.onRetry}
            disabled={lock.busy}
            className="inline-flex flex-1 items-center justify-center gap-1.5 rounded-lg border border-sf-border px-2 py-1.5 text-[11px] text-sf-text/90 hover:border-brand-500/40 disabled:opacity-60"
          >
            <RefreshCw className="h-3.5 w-3.5" />
            {t("license.retry")}
          </button>
          <button
            onClick={lock.onSignOut}
            disabled={lock.busy}
            className="inline-flex flex-1 items-center justify-center rounded-lg border border-sf-border px-2 py-1.5 text-[11px] text-sf-text/90 hover:border-brand-500/40 disabled:opacity-60"
          >
            {t("license.other_account")}
          </button>
        </div>
      )}
      {blocked &&
        (requested ? (
          <p className="mt-3 rounded-lg bg-emerald-500/10 px-3 py-2 text-[11px] text-emerald-300">{t("license.request_sent")}</p>
        ) : (
          <button
            onClick={request}
            disabled={lock.busy || requesting}
            className="mt-3 inline-flex w-full items-center justify-center gap-2 rounded-lg bg-brand-500 px-3 py-2 text-sm font-semibold text-slate-950 hover:bg-brand-400 disabled:opacity-60"
          >
            {requesting ? <Loader2 className="h-4 w-4 animate-spin" /> : <Send className="h-4 w-4" />}
            {t("license.request")}
          </button>
        ))}
      {lock.busy && <p className="mt-2 text-[11px] text-sf-muted">{t("license.browser_hint")}</p>}
      {lock.error && <p className="mt-2 text-xs text-rose-300">{lock.error}</p>}
    </motion.div>
  );
}

/** Decorative route strokes (pure SVG). */
function SplashRouteArt({ className }: { className?: string }) {
  return (
    <svg viewBox="0 0 480 160" preserveAspectRatio="xMidYMid slice" className={className} fill="none" aria-hidden>
      <g stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeDasharray="2 7">
        <path d="M-10 140 C 120 40, 300 30, 490 90" />
        <path d="M40 160 C 160 90, 330 80, 480 20" />
      </g>
      <g fill="currentColor">
        <circle cx="490" cy="90" r="3" />
        <circle cx="480" cy="20" r="3" />
      </g>
    </svg>
  );
}

export interface SplashTask {
  label: string;
  status: "pending" | "done" | "error";
  error?: string;
}

/** (v3.4.0) i18n taglines. The keys are `splash.tagline.0..5`. */
const TAGLINE_COUNT = 6;
function pickTagline(): string {
  const idx = Math.floor(Math.random() * TAGLINE_COUNT);
  return t(`splash.tagline.${idx}`);
}

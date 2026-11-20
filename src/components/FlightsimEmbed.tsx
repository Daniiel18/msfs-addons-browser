import { useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { create } from "zustand";
import { Globe2, Loader2, RotateCw } from "lucide-react";
import { api, isTauri } from "../lib/tauri";
import { t } from "../lib/i18n";

/**
 * (19/10) flightsim.to INSIDE Explore.
 *
 * This component only reserves the space: the website is painted by a native webview
 * child of the main window (`commands/flightsim_embed.rs`) that we place
 * exactly on top. Since a native webview is ALWAYS above
 * SimFleet's HTML, we hide it while a modal is open (modals
 * use `fixed inset-0`) or a panel marked with `data-sf-overlay`
 * (notifications, downloads, overlaid side menu).
 */
const OVERLAY_SELECTOR = ".fixed.inset-0, [data-sf-overlay]";
const HOME = "https://flightsim.to/";

/** (v8.3) Is the flightsim.to webview in view? While it is, it covers
 *  any HTML that falls on top of it (e.g. the side menu's tooltips, which
 *  then use Windows' native tooltip). */
export const useFstoEmbedStore = create<{
  visible: boolean;
  setVisible: (v: boolean) => void;
  /** (25/10) Page to go to the next time it is shown (a
   *  flightsim.to update opened from the modal or the bell). */
  pendingUrl: string | null;
  openUrl: (url: string) => void;
}>((set) => ({
  visible: false,
  setVisible: (visible) => set({ visible }),
  pendingUrl: null,
  openUrl: (pendingUrl) => set({ pendingUrl }),
}));

/** The pending page, only once. */
function takePendingUrl(): string | undefined {
  const url = useFstoEmbedStore.getState().pendingUrl;
  if (url) useFstoEmbedStore.setState({ pendingUrl: null });
  return url ?? undefined;
}

export function FlightsimEmbed() {
  const hostRef = useRef<HTMLDivElement | null>(null);
  const [ready, setReady] = useState(false);
  // (25/10) Snapshot of the page while a panel/modal covers the space (the
  // native webview is hidden, otherwise it would stay on top): it does not "disappear".
  const [frozen, setFrozen] = useState<string | null>(null);
  // Incremented when the webview closes ("Cancel" button of the download
  // overlay) to create it again.
  const [epoch, setEpoch] = useState(0);

  useEffect(() => {
    if (!isTauri) return;
    const offClosed = listen("fsto-embed://closed", () => {
      setReady(false);
      setEpoch((n) => n + 1);
    });
    return () => {
      void offClosed.then((f) => f());
    };
  }, []);

  useEffect(() => {
    const el = hostRef.current;
    if (!isTauri || !el) return;
    let alive = true;
    let visible = false;
    let last = "";
    let raf = 0;
    // Invalidates photos that arrive late (the space is already visible again).
    let freezeSeq = 0;
    const sync = () => {
      cancelAnimationFrame(raf);
      raf = requestAnimationFrame(() => {
        if (!alive) return;
        const r = el.getBoundingClientRect();
        const covered = !!document.querySelector(OVERLAY_SELECTOR);
        if (covered || r.width < 40 || r.height < 40) {
          if (visible) {
            visible = false;
            useFstoEmbedStore.getState().setVisible(false);
            // (25/10) With a panel/modal on top: photo first, then it
            // hides (at most 0.4 s later even if the photo is slow).
            const seq = ++freezeSeq;
            let hidden = false;
            const hideNow = () => {
              if (hidden || seq !== freezeSeq) return;
              hidden = true;
              void api.fstoEmbedHide();
            };
            const timer = window.setTimeout(hideNow, 400);
            if (covered) {
              api
                .fstoEmbedSnapshot()
                .then((url) => {
                  if (alive && seq === freezeSeq && url) setFrozen(url);
                })
                .catch(() => {})
                .finally(() => {
                  window.clearTimeout(timer);
                  hideNow();
                });
            } else {
              window.clearTimeout(timer);
              hideNow();
            }
          }
          return;
        }
        const b = {
          x: Math.round(r.left),
          y: Math.round(r.top),
          width: Math.round(r.width),
          height: Math.round(r.height),
        };
        const key = `${b.x},${b.y},${b.width},${b.height}`;
        if (!visible) {
          visible = true;
          freezeSeq++;
          useFstoEmbedStore.getState().setVisible(true);
          last = key;
          api
            .fstoEmbedShow(b, takePendingUrl())
            .then(() => {
              if (!alive) return;
              setReady(true);
              // The real page is already on top: remove the photo.
              setFrozen(null);
            })
            .catch(() => {
              visible = false;
              useFstoEmbedStore.getState().setVisible(false);
            });
        } else if (key !== last) {
          last = key;
          void api.fstoEmbedBounds(b);
        }
      });
    };
    sync();
    const ro = new ResizeObserver(sync);
    ro.observe(el);
    window.addEventListener("resize", sync);
    const mo = new MutationObserver(sync);
    mo.observe(document.body, {
      childList: true,
      subtree: true,
      attributes: true,
      attributeFilter: ["class", "data-sf-overlay"],
    });
    // Already in view and a pending page arrives: it is shown again with it.
    const offUrl = useFstoEmbedStore.subscribe((s, prev) => {
      if (s.pendingUrl && s.pendingUrl !== prev.pendingUrl && visible) {
        visible = false;
        sync();
      }
    });
    return () => {
      alive = false;
      offUrl();
      cancelAnimationFrame(raf);
      ro.disconnect();
      mo.disconnect();
      window.removeEventListener("resize", sync);
      useFstoEmbedStore.getState().setVisible(false);
      void api.fstoEmbedHide();
    };
  }, [epoch]);

  return (
    <div className="flex min-h-0 flex-1 flex-col overflow-hidden rounded-2xl border border-sf-border bg-sf-surface">
      <div ref={hostRef} className="relative min-h-0 flex-1">
        {frozen && (
          <img src={frozen} alt="" draggable={false} className="pointer-events-none absolute inset-0 h-full w-full select-none" />
        )}
        {isTauri ? (
          !ready && !frozen && (
            <div className="absolute inset-0 flex items-center justify-center gap-2 text-sm text-sf-muted">
              <Loader2 className="h-4 w-4 animate-spin" />
              {t("fsto.loading")}
            </div>
          )
        ) : (
          <div className="absolute inset-0 flex flex-col items-center justify-center gap-3 px-6 text-center">
            <Globe2 className="h-8 w-8 text-sky-400" />
            <p className="max-w-sm text-sm text-sf-muted">{t("fsto.demo")}</p>
            <a
              href={HOME}
              target="_blank"
              rel="noreferrer"
              className="rounded-lg border border-sf-border bg-sf-raised px-3 py-1.5 text-xs font-medium text-sf-text hover:border-brand-500/40"
            >
              flightsim.to
            </a>
          </div>
        )}
      </div>
    </div>
  );
}

/** (v8.3) flightsim.to's only control: reload. It goes in the corner of the
 *  Explore header because an HTML button above the space would be covered
 *  by the native webview. */
export function FlightsimReloadButton() {
  return (
    <button
      onClick={() => void api.fstoEmbedNav("reload")}
      title={t("fsto.reload")}
      aria-label={t("fsto.reload")}
      className="inline-flex h-9 w-9 shrink-0 items-center justify-center rounded-full border border-sf-border bg-sf-surface text-sf-muted transition-colors hover:border-brand-500/40 hover:text-sf-text"
    >
      <RotateCw className="h-4 w-4" />
    </button>
  );
}

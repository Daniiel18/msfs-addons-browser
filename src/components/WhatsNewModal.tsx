import { useEffect, useState } from "react";
import { createPortal } from "react-dom";
import { AnimatePresence, motion } from "framer-motion";
import {
  Plane,
  Film,
  KeyRound,
  Truck,
  Navigation,
  Maximize2,
  type LucideIcon,
} from "lucide-react";
import { getActiveLocale } from "../lib/i18n";
import { useEscapeLayer } from "../lib/escapeLayers";

/**
 * "What's new": a blocking dialog shown once after the app updates to a
 * release that has notes here. It has no close button and ignores clicks
 * outside and Escape: each page waits a few seconds before "Next", so it is
 * not skipped with one click. A fresh install shows nothing (everything is
 * new) and just records the current notes as seen.
 *
 * Releasing: replace `FEATURES` with the release's highlights and set
 * `WHATS_NEW_VERSION` to its version. Without new notes, leave both as they
 * are and nothing shows.
 */
const WHATS_NEW_VERSION = "10.0.0";
const SEEN_KEY = "simfleet.whatsnew.seen.v5";
const PER_PAGE_SECONDS = 3;

type Feat = { Icon: LucideIcon; es: [string, string]; en: [string, string] };

const FEATURES: Feat[] = [
  {
    Icon: KeyRound,
    es: ["Licencia con tu cuenta de Google", "SimFleet se abre iniciando sesión con Google. Cada licencia vale para un PC y funciona hasta 7 días sin internet."],
    en: ["Licence with your Google account", "SimFleet opens with a Google sign-in. Each licence works on one PC and keeps working up to 7 days offline."],
  },
  {
    Icon: Film,
    es: ["Vídeos que se ven", "Los vídeos del aterrizaje que se quedaban en negro ya se reproducen dentro de SimFleet."],
    en: ["Videos that play", "Landing videos that stayed black now play inside SimFleet."],
  },
  {
    Icon: Truck,
    es: ["GSX en el Tech Log", "El agua, los lavabos y el catering que hace GSX quedan hechos en el Tech Log del avión, sin cobrarse dos veces."],
    en: ["GSX in the Tech Log", "Water, lavatories and catering done by GSX show as done in the aircraft's Tech Log, without being charged twice."],
  },
  {
    Icon: Navigation,
    es: ["AIRAC con revisión", "Ves la revisión instalada («2612 rev.1») y un aviso si algún add-on se queda en un ciclo anterior."],
    en: ["AIRAC with revision", "You see the installed revision (“2612 rev.1”) and a notice when an add-on is left on an older cycle."],
  },
  {
    Icon: Plane,
    es: ["NO-GO sin bloqueo", "Un avión NO-GO ya no impide lanzar: SimFleet te dice por qué y tú decides."],
    en: ["NO-GO without a block", "A NO-GO aircraft no longer stops the launch: SimFleet tells you why and you decide."],
  },
  {
    Icon: Maximize2,
    es: ["Pantallas grandes", "Con la ventana maximizada, Addons, Explorar, Ajustes y el Hangar aprovechan todo el espacio."],
    en: ["Large screens", "With a maximized window, Add-ons, Explore, Settings and the Hangar use all the space."],
  },
];

// Dynamic pagination: 4 news items per page.
const PAGES: Feat[][] = [];
for (let i = 0; i < FEATURES.length; i += 4) {
  PAGES.push(FEATURES.slice(i, i + 4));
}

/** Whether the dialog is due: notes newer than the ones last seen. `App.tsx`
 *  holds the welcome tour until it closes (both at once would leave the
 *  tour's backdrop over the dialog's button). A fresh install has nothing to
 *  announce: its first call records the notes as seen. */
export function isWhatsNewPending(): boolean {
  try {
    const seen = localStorage.getItem(SEEN_KEY);
    if (seen === null) {
      localStorage.setItem(SEEN_KEY, WHATS_NEW_VERSION);
      return false;
    }
    return seen !== WHATS_NEW_VERSION;
  } catch {
    return false;
  }
}

/** Event that the modal fires when it closes, to chain the tour. */
export const WHATS_NEW_CLOSED_EVENT = "simfleet:whatsnew-closed";

const UI = {
  es: { title: "Novedades de SimFleet", next: "Siguiente", done: "Empezar" },
  en: { title: "What's new in SimFleet", next: "Next", done: "Get started" },
} as const;

export function WhatsNewModal() {
  const [open, setOpen] = useState(false);
  // No skipping: Escape does nothing while it is open.
  useEscapeLayer(() => {}, open);
  const [page, setPage] = useState(0);
  const [left, setLeft] = useState(PER_PAGE_SECONDS);

  const locale = getActiveLocale();
  const ui = UI[locale] ?? UI.en;

  // Once per release notes, never on a fresh install.
  useEffect(() => {
    if (isWhatsNewPending()) setOpen(true);
  }, []);

  // Per-page countdown: restarts on opening and on page change.
  useEffect(() => {
    if (!open) return;
    setLeft(PER_PAGE_SECONDS);
    const id = setInterval(() => {
      setLeft((n) => {
        if (n <= 1) {
          clearInterval(id);
          return 0;
        }
        return n - 1;
      });
    }, 1000);
    return () => clearInterval(id);
  }, [open, page]);

  const isLast = page === PAGES.length - 1;
  const waiting = left > 0;

  const finish = () => {
    try {
      localStorage.setItem(SEEN_KEY, WHATS_NEW_VERSION);
    } catch {
      /* ignore */
    }
    setOpen(false);
    // Tells App.tsx that it has closed → only then does it open the welcome tour.
    try {
      window.dispatchEvent(new Event(WHATS_NEW_CLOSED_EVENT));
    } catch {
      /* ignore */
    }
  };

  const advance = () => {
    if (waiting) return;
    if (isLast) finish();
    else setPage((p) => p + 1);
  };

  const btnLabel = (isLast ? ui.done : ui.next) + (waiting ? ` (${left})` : "");

  return createPortal(
    <AnimatePresence>
      {open && (
        <motion.div
          className="fixed inset-0 z-[80] flex items-center justify-center bg-black/60 p-4"
          initial={{ opacity: 0 }}
          animate={{ opacity: 1 }}
          exit={{ opacity: 0 }}
        >
          {/* No close onClick: the backdrop is a block, not an exit. */}
          <motion.div
            initial={{ opacity: 0, scale: 0.96, y: 10 }}
            animate={{ opacity: 1, scale: 1, y: 0 }}
            exit={{ opacity: 0, scale: 0.96, y: 10 }}
            transition={{ duration: 0.16 }}
            role="dialog"
            aria-modal="true"
            className="w-full max-w-md rounded-2xl border border-sf-border bg-sf-surface p-7 text-center shadow-2xl ring-1 ring-sf-border"
          >
            <div className="mx-auto mb-4 flex h-16 w-16 items-center justify-center rounded-2xl bg-sky-500 text-white">
              <Plane className="h-8 w-8" />
            </div>
            <h2 className="mb-6 text-xl font-semibold text-sf-text">{ui.title}</h2>

            <AnimatePresence mode="wait">
              <motion.ul
                key={page}
                initial={{ opacity: 0, x: 14 }}
                animate={{ opacity: 1, x: 0 }}
                exit={{ opacity: 0, x: -14 }}
                transition={{ duration: 0.18 }}
                className="flex flex-col gap-4 text-left"
              >
                {PAGES[page].map((f) => {
                  const [title, desc] = locale === "es" ? f.es : f.en;
                  return (
                    <li key={title} className="flex gap-3">
                      <f.Icon className="mt-0.5 h-5 w-5 shrink-0 text-sky-300" />
                      <div>
                        <p className="text-sm font-medium text-sf-text">{title}</p>
                        <p className="mt-0.5 text-xs leading-relaxed text-sf-muted">{desc}</p>
                      </div>
                    </li>
                  );
                })}
              </motion.ul>
            </AnimatePresence>

            <div className="mt-6 flex items-center justify-center gap-1.5">
              {PAGES.map((_, n) => (
                <span
                  key={n}
                  className={`h-1.5 rounded-full transition-all ${
                    n === page ? "w-5 bg-sky-400" : "w-1.5 bg-sf-border"
                  }`}
                />
              ))}
            </div>

            <button
              onClick={advance}
              disabled={waiting}
              className={`mt-5 inline-flex h-11 min-w-[150px] items-center justify-center rounded-full px-6 text-sm font-semibold transition-colors ${
                waiting
                  ? "cursor-not-allowed bg-sf-raised text-sf-muted"
                  : "bg-sky-500 text-sky-950 hover:bg-sky-400"
              }`}
            >
              {btnLabel}
            </button>
          </motion.div>
        </motion.div>
      )}
    </AnimatePresence>,
    document.body,
  );
}

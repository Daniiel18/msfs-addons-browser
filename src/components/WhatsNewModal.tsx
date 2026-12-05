import { useEffect, useState } from "react";
import { createPortal } from "react-dom";
import { AnimatePresence, motion } from "framer-motion";
import {
  Plane,
  Users,
  Save,
  MessageSquare,
  Navigation,
  FastForward,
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
const WHATS_NEW_VERSION = "11.0.0";
const SEEN_KEY = "simfleet.whatsnew.seen.v5";
const PER_PAGE_SECONDS = 3;

type Feat = { Icon: LucideIcon; es: [string, string]; en: [string, string] };

const FEATURES: Feat[] = [
  {
    Icon: Users,
    es: ["Amigos y Crew VS", "Cada piloto tiene un código de amigo. Con tus amigos ves quién está volando ahora, su último vuelo y sus duelos de Crew VS, todos a la vez en «En vuelo»."],
    en: ["Friends and Crew VS", "Every pilot has a friend code. With your friends you see who is flying right now, their latest flight and your Crew VS duels, all at once on «In flight»."],
  },
  {
    Icon: Save,
    es: ["Autoguardado del vuelo", "SimFleet guarda tu vuelo en el aire cada pocos minutos. Si el simulador se cierra, el aviso del vuelo interrumpido te deja reanudarlo desde el último guardado."],
    en: ["Flight autosave", "SimFleet saves your flight in the air every few minutes. If the sim closes, the interrupted-flight notice lets you resume it from the latest save."],
  },
  {
    Icon: MessageSquare,
    es: ["Reportar un problema", "Desde el menú lateral envía un fallo o una idea con captura y registros. En «Mis reportes» sigues su estado y conversas con el desarrollador."],
    en: ["Report a problem", "From the sidebar, send a bug or an idea with a screenshot and logs. «My reports» shows its state and lets you talk with the developer."],
  },
  {
    Icon: Plane,
    es: ["GSX en vivo", "«En vuelo» muestra cada servicio de GSX (catering, combustible, embarque, pushback…) solicitado, en curso o completado, con los pasajeros a bordo."],
    en: ["GSX live", "«In flight» shows each GSX service (catering, fuel, boarding, pushback…) as requested, in progress or completed, with the passengers on board."],
  },
  {
    Icon: Navigation,
    es: ["Revisiones AIRAC", "La campana te avisa cuando Navigraph publica una nueva revisión del ciclo que tienes instalado, no solo un ciclo nuevo."],
    en: ["AIRAC revisions", "The bell tells you when Navigraph publishes a new revision of the cycle you have installed, not only a new cycle."],
  },
  {
    Icon: FastForward,
    es: ["Vuelos acelerados", "Un vuelo con aceleración del tiempo se registra normalmente y el FlightBook lo marca con la aceleración usada (×4)."],
    en: ["Accelerated flights", "A flight flown with time acceleration is recorded normally and the FlightBook marks it with the rate used (×4)."],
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

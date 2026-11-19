import { useEffect, useState } from "react";
import { createPortal } from "react-dom";
import { AnimatePresence, motion } from "framer-motion";
import {
  Plane,
  Wrench,
  Film,
  Cpu,
  ClipboardList,
  Gauge,
  SlidersHorizontal,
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
const WHATS_NEW_VERSION = "9.2.0";
const SEEN_KEY = "simfleet.whatsnew.seen.v5";
const PER_PAGE_SECONDS = 3;

type Feat = { Icon: LucideIcon; es: [string, string]; en: [string, string] };

const FEATURES: Feat[] = [
  {
    Icon: Wrench,
    es: ["Fallos en el avión", "Los fallos del Tech Log de SimFleet llegan al Fenix A320 y a los PMDG 737 y 777, y se quitan al repararlos. Los que pongas tú en el avión no se tocan."],
    en: ["Failures in the aircraft", "SimFleet's Tech Log failures reach the Fenix A320 and the PMDG 737 and 777, and clear when repaired. Failures you set yourself are left alone."],
  },
  {
    Icon: ClipboardList,
    es: ["TechLog 2.1", "Cada avión de TechLog 2.1 (FBW A32NX, 757, iFly 737 MAX, A350…) usa su propio catálogo de piezas, precios y ritmo de desgaste."],
    en: ["TechLog 2.1", "Every TechLog 2.1 aircraft (FBW A32NX, 757, iFly 737 MAX, A350…) uses its own parts catalogue, prices and wear rate."],
  },
  {
    Icon: Film,
    es: ["Vídeos del aterrizaje", "Los clips del Hangar tienen miniatura y se ven dentro de SimFleet; borrar uno pide confirmación."],
    en: ["Landing videos", "Hangar clips have thumbnails and play inside SimFleet; deleting one asks first."],
  },
  {
    Icon: Cpu,
    es: ["AMD Adrenalin bajo control", "SimFleet revisa tu perfil de MSFS en Adrenalin y lo restaura si se reinicia (Ajustes → Vuelo y sim)."],
    en: ["AMD Adrenalin kept in check", "SimFleet checks your MSFS profile in Adrenalin and restores it if it resets (Settings → Flight & sim)."],
  },
  {
    Icon: Gauge,
    es: ["Sin MobiFlight", "La temperatura de frenos del A32NX, la puerta de GSX y el desgaste de neumáticos del A350 se leen directamente del simulador."],
    en: ["No MobiFlight needed", "A32NX brake temperatures, the GSX gate and A350 tyre wear are read straight from the sim."],
  },
  {
    Icon: SlidersHorizontal,
    es: ["Ajustes que cumplen", "Los avisos de escritorio se pueden apagar, «Buscar actualizaciones» se respeta y los errores salen en rojo."],
    en: ["Settings that work", "Desktop notices can be turned off, “Look for app updates” is honoured and errors show in red."],
  },
];

// Paginado dinámico: 4 novedades por página.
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

/** Evento que dispara el modal al cerrarse, para encadenar el tour. */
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

  // Cuenta atrás por página: se reinicia al abrir y al cambiar de página.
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
    // Avisa a App.tsx que ya se cerró → recién ahí abre el tour de bienvenida.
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
          {/* Sin onClick de cierre: el fondo es un bloqueo, no una salida. */}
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

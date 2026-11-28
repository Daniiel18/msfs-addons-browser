import { useEffect, useState } from "react";
import { createPortal } from "react-dom";
import { AnimatePresence, motion } from "framer-motion";
import { Cpu, Loader2 } from "lucide-react";
import { api } from "../lib/tauri";
import { t } from "../lib/i18n";
import type { AdrenalinGpuOffer, AdrenalinLine } from "../lib/types";
import { useEscapeLayer } from "../lib/escapeLayers";

/** How long after opening before asking: the app settles first. */
const ASK_AFTER_MS = 20_000;

/**
 * (28/11) The recommended GPU tuning, offered once per PC: when SimFleet
 * finds an AMD card with manual tuning on factory values and no tuning
 * saved, it asks before touching anything. "Not now" asks again on
 * the next start; "Don't ask again" records it for this PC.
 */
export function GpuTuningOfferModal() {
  const [offer, setOffer] = useState<AdrenalinGpuOffer | null>(null);
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<{ ok: boolean; lines: AdrenalinLine[] } | null>(null);

  useEffect(() => {
    const timer = window.setTimeout(() => {
      api
        .adrenalinGpuOffer()
        .then((o) => setOffer(o))
        .catch(() => {});
    }, ASK_AFTER_MS);
    return () => window.clearTimeout(timer);
  }, []);

  const close = () => {
    if (busy) return;
    setOffer(null);
    setResult(null);
  };
  useEscapeLayer(close, !!offer);

  const apply = async () => {
    if (!offer) return;
    setBusy(true);
    try {
      const [ok, lines] = await api.adrenalinGpuOfferApply(offer.model);
      setResult({ ok, lines });
    } catch (e) {
      setResult({ ok: false, lines: [{ k: "fail", text: String(e) }] });
    } finally {
      setBusy(false);
    }
  };

  const never = async () => {
    if (!offer) return;
    await api.adrenalinGpuOfferDecline(offer.model).catch(() => {});
    close();
  };

  const signed = (n: number) => (n > 0 ? `+${n}` : String(n));

  return createPortal(
    <AnimatePresence>
      {offer && (
        <motion.div
          role="dialog"
          aria-modal="true"
          aria-labelledby="gpu-offer-title"
          className="fixed inset-0 z-[60] flex items-center justify-center bg-black/60 p-4"
          initial={{ opacity: 0 }}
          animate={{ opacity: 1 }}
          exit={{ opacity: 0 }}
        >
          <motion.div
            initial={{ opacity: 0, scale: 0.97, y: 8 }}
            animate={{ opacity: 1, scale: 1, y: 0 }}
            exit={{ opacity: 0, scale: 0.97, y: 8 }}
            transition={{ duration: 0.14 }}
            className="w-full max-w-md overflow-hidden rounded-xl border border-sf-border bg-sf-bg shadow-2xl ring-1 ring-sf-border"
          >
            <header className="flex items-start gap-3 border-b border-sf-border px-5 py-4">
              <Cpu className="mt-0.5 h-5 w-5 shrink-0 text-brand-400" />
              <div className="min-w-0">
                <h3 id="gpu-offer-title" className="text-sm font-semibold text-sf-text">
                  {t("gpuoffer.title", { card: offer.card.replace(/\s+/g, " ") })}
                </h3>
                <p className="mt-1 text-xs text-sf-muted">{t("gpuoffer.intro")}</p>
              </div>
            </header>

            <div className="space-y-2 px-5 py-4 text-xs">
              <div className="rounded-md border border-sf-border bg-sf-surface px-3 py-2">
                {offer.voltage !== null && offer.voltageFrom !== null && (
                  <div className="flex justify-between gap-3">
                    <span className="text-sf-muted">{t("gpuoffer.voltage")}</span>
                    <span className="text-sf-text">
                      {offer.voltageFrom} → <b>{offer.voltage} mV</b>
                    </span>
                  </div>
                )}
                {offer.power !== null && offer.powerFrom !== null && (
                  <div className="mt-1 flex justify-between gap-3">
                    <span className="text-sf-muted">{t("gpuoffer.power")}</span>
                    <span className="text-sf-text">
                      {signed(offer.powerFrom)} → <b>{signed(offer.power)} %</b>
                    </span>
                  </div>
                )}
                {offer.fanCurve.length > 0 && (
                  <div className="mt-1 flex justify-between gap-3">
                    <span className="shrink-0 text-sf-muted">{t("gpuoffer.fans")}</span>
                    <span className="text-right text-sf-text">
                      {offer.fanCurve.map((p) => `${p.temp} °C ${p.speed} %`).join(" · ")}
                    </span>
                  </div>
                )}
                {offer.zeroRpmOff && (
                  <div className="mt-1 flex justify-between gap-3">
                    <span className="text-sf-muted">Zero RPM</span>
                    <span className="text-sf-text">{t("gpuoffer.zero_rpm_off")}</span>
                  </div>
                )}
                <div className="mt-1 flex justify-between gap-3">
                  <span className="text-sf-muted">{t("gpuoffer.rest")}</span>
                  <span className="text-sf-text">{t("gpuoffer.rest_factory")}</span>
                </div>
              </div>
              <p className="text-sf-muted">{t("gpuoffer.safety")}</p>

              {result && (
                <div className="rounded border border-sf-border/60 bg-sf-bg/40 px-2 py-1.5">
                  {result.lines
                    .filter((l) => l.k !== "step")
                    .map((l, i) => (
                      <div
                        key={i}
                        className={
                          l.k === "fail" || l.k === "warn"
                            ? "text-amber-300/90"
                            : l.k === "done" || l.k === "ok"
                              ? "text-emerald-300"
                              : "text-sf-muted"
                        }
                      >
                        {l.text}
                      </div>
                    ))}
                </div>
              )}
            </div>

            <footer className="flex flex-wrap items-center justify-end gap-2 border-t border-sf-border px-5 py-3">
              {result ? (
                <button
                  type="button"
                  onClick={close}
                  className="rounded-md bg-brand-600 px-3 py-1.5 text-xs font-medium text-white hover:bg-brand-500"
                >
                  {t("gpuoffer.close")}
                </button>
              ) : (
                <>
                  <button
                    type="button"
                    onClick={() => void never()}
                    disabled={busy}
                    className="mr-auto rounded-md px-2 py-1.5 text-xs text-sf-muted hover:text-sf-text disabled:opacity-60"
                  >
                    {t("gpuoffer.never")}
                  </button>
                  <button
                    type="button"
                    onClick={close}
                    disabled={busy}
                    className="rounded-md border border-sf-border px-3 py-1.5 text-xs text-sf-text/90 hover:border-brand-500/40 disabled:opacity-60"
                  >
                    {t("gpuoffer.later")}
                  </button>
                  <button
                    type="button"
                    onClick={() => void apply()}
                    disabled={busy}
                    className="inline-flex items-center gap-1.5 rounded-md bg-brand-600 px-3 py-1.5 text-xs font-medium text-white hover:bg-brand-500 disabled:opacity-60"
                  >
                    {busy && <Loader2 className="h-3 w-3 animate-spin" />}
                    {t("gpuoffer.apply")}
                  </button>
                </>
              )}
            </footer>
          </motion.div>
        </motion.div>
      )}
    </AnimatePresence>,
    document.body,
  );
}

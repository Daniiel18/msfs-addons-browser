import { useState } from "react";
import { AnimatePresence, motion } from "framer-motion";
import { Loader2, Save, X } from "lucide-react";
import { api } from "../lib/tauri";
import { t } from "../lib/i18n";
import { useUnits } from "../lib/units";
import type { FlightLogEntry } from "../lib/types";
import { useEscapeLayer } from "../lib/escapeLayers";

interface Props {
  entry: FlightLogEntry;
  onClose: () => void;
  onSaved: () => void;
}

/**
 * Modal to manually edit an already closed flight (v0.1.25).
 *
 * Used when the watcher got some metric wrong:
 *   · Block time inflated by a long pause that SimConnect did not
 *     capture (old version without the "Pause" event subscription, or
 *     an OS pause/Tab-Alt+F4 that does not reach the sim).
 *   · Wrong gate: the fallback "Stand · 053° 659m de HKJK" is an
 *     offset from the airport center when the watcher could not
 *     detect the real parking spot. The user knows they landed at
 *     "9" and can fix it.
 *   · Passengers + cargo: without GSX integration, they are manual for now.
 *   · Fuel: automatic when SimConnect was connected at OUT,
 *     but the user can edit it if they want to report a
 *     different load (e.g. fuel for reserves).
 */
export function EditFlightModal({ entry, onClose, onSaved }: Props) {
  // (v6.2.3) User's weight unit (lb/kg). The DB ALWAYS stores kg;
  // we show/edit in the chosen unit and convert on save. Before
  // the modal showed raw kg even if the user had lbs.
  const units = useUnits();
  const wUnit = units.unit.weight; // "kg" | "lb"
  const perKg = units.conv.weight(1); // display/kg factor (1 if kg, ~2.2046 if lb)
  const kgToDisp = (kg: number) => Math.round(units.conv.weight(kg));
  const dispToKg = (disp: number) => Math.round(disp / perKg);

  // Form state: all as strings for a controlled input.
  const [hours, setHours] = useState(() =>
    entry.flightTimeS != null
      ? Math.floor(entry.flightTimeS / 3600).toString()
      : "",
  );
  const [minutes, setMinutes] = useState(() =>
    entry.flightTimeS != null
      ? Math.floor((entry.flightTimeS % 3600) / 60).toString()
      : "",
  );
  const [passengers, setPassengers] = useState(() =>
    entry.passengers != null ? entry.passengers.toString() : "",
  );
  // (v6.2.3) Cargo / fuel are SHOWN in the user's unit (display),
  // not in raw kg. They are converted back to kg in handleSave.
  const [cargo, setCargo] = useState(() =>
    entry.cargoKg != null ? kgToDisp(entry.cargoKg).toString() : "",
  );
  const [fuelUsed, setFuelUsed] = useState(() =>
    entry.fuelUsedKg != null ? kgToDisp(entry.fuelUsedKg).toString() : "",
  );
  const [depGate, setDepGate] = useState(() => entry.departureGate ?? "");
  const [arrGate, setArrGate] = useState(() => entry.arrivalGate ?? "");
  const [registration, setRegistration] = useState(
    () => entry.aircraftRegistration ?? "",
  );
  // (v4.0.0 — P6.2) Editable origin / destination. Useful when the watcher
  // detected a wrong ICAO or when a VAS import brings the airport
  // badly parsed. The user fixes it by typing an ICAO (3-4 letters).
  const [originIcao, setOriginIcao] = useState(() => entry.originIcao ?? "");
  const [destIcao, setDestIcao] = useState(() => entry.destinationIcao ?? "");
  // (19/10) Flight number and callsign: sometimes mistyped in SimBrief.
  const [flightNumber, setFlightNumber] = useState(() => entry.flightNumber ?? "");
  const [callsign, setCallsign] = useState(() => entry.callsign ?? "");
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  // Escape closes it, except while saving.
  useEscapeLayer(() => {
    if (!saving) onClose();
  });

  const handleSave = async () => {
    setSaving(true);
    setError(null);
    try {
      // We build the payload only with fields the user touched
      // (distinguishable because their string differs from the original value).
      // For times, we compare the total in seconds.
      const totalSec = (() => {
        const h = parseInt(hours || "0", 10);
        const m = parseInt(minutes || "0", 10);
        if (Number.isNaN(h) || Number.isNaN(m)) return null;
        if (h === 0 && m === 0 && (hours === "" || minutes === "")) return null;
        return h * 3600 + m * 60;
      })();
      const numOrNull = (s: string): number | null => {
        if (s.trim() === "") return null;
        const n = parseInt(s, 10);
        return Number.isNaN(n) ? null : n;
      };
      // (v6.2.3) Cargo/fuel come in the user's unit → to kg for the DB.
      const weightOrNull = (s: string): number | null => {
        const n = numOrNull(s);
        return n == null ? null : dispToKg(n);
      };
      const cargoKg = weightOrNull(cargo);
      const fuelUsedKg = weightOrNull(fuelUsed);

      const input = {
        flightTimeS:
          totalSec !== null && totalSec !== entry.flightTimeS
            ? totalSec
            : undefined,
        passengers:
          numOrNull(passengers) !== entry.passengers
            ? numOrNull(passengers)
            : undefined,
        cargoKg: cargoKg !== entry.cargoKg ? cargoKg : undefined,
        fuelUsedKg: fuelUsedKg !== entry.fuelUsedKg ? fuelUsedKg : undefined,
        departureGate:
          depGate !== (entry.departureGate ?? "") ? depGate : undefined,
        arrivalGate:
          arrGate !== (entry.arrivalGate ?? "") ? arrGate : undefined,
        aircraftRegistration:
          registration !== (entry.aircraftRegistration ?? "")
            ? registration
            : undefined,
        // (v4.0.0 — P6.2) Origin / destination: we only send if the
        // user really changed the value (string compare with the original
        // ICAO). The backend uppercases automatically.
        originIcao:
          originIcao.trim().toUpperCase() !== (entry.originIcao ?? "").toUpperCase()
            ? originIcao.trim()
            : undefined,
        destinationIcao:
          destIcao.trim().toUpperCase() !== (entry.destinationIcao ?? "").toUpperCase()
            ? destIcao.trim()
            : undefined,
        flightNumber:
          flightNumber.trim().toUpperCase() !== (entry.flightNumber ?? "").toUpperCase()
            ? flightNumber.trim()
            : undefined,
        callsign:
          callsign.trim().toUpperCase() !== (entry.callsign ?? "").toUpperCase()
            ? callsign.trim()
            : undefined,
      };
      await api.updateFlightLogEntry(entry.id, input);
      onSaved();
      onClose();
    } catch (e) {
      // (19/10) Same flight number as another flight completed that day.
      setError(
        String(e).includes("uq_flight_log_va_dedup_completed")
          ? t("editflight.err_duplicate")
          : String(e),
      );
    } finally {
      setSaving(false);
    }
  };

  return (
    <AnimatePresence>
      <motion.div role="dialog" aria-modal="true"
        initial={{ opacity: 0 }}
        animate={{ opacity: 1 }}
        exit={{ opacity: 0 }}
        transition={{ duration: 0.12 }}
        onClick={() => !saving && onClose()}
        // (v4.0.0 — P6.2 fix iter 3) The SCROLL lives on the backdrop,
        // not on the modal's body. Reason: SimFleet's window is
        // 540px tall; even with the modal's max-h and a scrollable body,
        // WebView2 + framer-motion in some cases do not honor the
        // flex/grid + overflow-y-auto chain well. More robust approach:
        // the backdrop scrolls the whole modal when it doesn't fit → on
        // large screens it is centered normally, on small ones it scrolls
        // vertically until reaching the footer with Save/Cancel.
        // Standard pattern of any web dialog (Tailwind UI,
        // Headless UI, Radix Dialog).
        className="fixed inset-0 z-[65] flex items-start justify-center overflow-y-auto bg-slate-950/75 p-4 backdrop-blur-sm"
      >
        <motion.div
          initial={{ opacity: 0, y: 8 }}
          animate={{ opacity: 1, y: 0 }}
          exit={{ opacity: 0, y: 8 }}
          transition={{ duration: 0.16 }}
          onClick={(e) => e.stopPropagation()}
          // `my-auto` centers vertically when there is room; when
          // the modal is taller than the viewport, the margins are 0
          // automatically and the content is fully visible via the
          // backdrop's scroll. `scale` was removed from the animation because it
          // interfered with the initial height calculation on mount.
          className="my-auto w-[min(560px,calc(100vw-2rem))] overflow-hidden rounded-2xl border border-amber-500/40 bg-sf-bg shadow-2xl ring-1 ring-amber-500/20"
        >
          <header className="flex items-start justify-between gap-3 border-b border-sf-border px-5 py-3">
            <div>
              <h3 className="text-sm font-semibold text-amber-200">
                {t("editflight.title")} · {entry.originIcao ?? "?"} → {entry.destinationIcao ?? "?"}
              </h3>
              <p className="mt-0.5 text-[11px] text-sf-muted">
                {t("editflight.desc")}
              </p>
            </div>
            <button aria-label={t("common.close")}
              onClick={onClose}
              disabled={saving}
              className="rounded-md p-1 text-sf-muted hover:bg-sf-raised hover:text-sf-text disabled:opacity-50"
            >
              <X className="h-4 w-4" />
            </button>
          </header>

          <div className="space-y-3 p-4">
            <Field label={t("editflight.block_time")}>
              <div className="flex items-center gap-1.5">
                <NumInput
                  value={hours}
                  onChange={setHours}
                  placeholder="h"
                  min={0}
                  max={48}
                  className="w-14"
                />
                <span className="text-xs text-sf-muted">h</span>
                <NumInput
                  value={minutes}
                  onChange={setMinutes}
                  placeholder="m"
                  min={0}
                  max={59}
                  className="w-14"
                />
                <span className="text-xs text-sf-muted">m</span>
                <span className="ml-2 text-[11px] text-sf-muted">
                  {t("editflight.block_time_note")}
                </span>
              </div>
            </Field>

            {/* (v4.0.0 — P6.2) Editable origin + destination ICAO.
   Useful when the watcher got the spawn wrong or when
   a VAS import brings the ICAO with a typo. The backend does
   .to_uppercase() before persisting. */}
            {/* (19/10) Flight number + callsign (the callsign defines the
   flight's airline in the FlightBook chips). */}
            <div className="grid grid-cols-2 gap-3">
              <Field label={t("editflight.flight_number")}>
                <input
                  type="text"
                  value={flightNumber}
                  onChange={(e) => setFlightNumber(e.target.value.toUpperCase())}
                  placeholder={t("editflight.ph.flight_number")}
                  maxLength={8}
                  className="w-full rounded-md border border-sf-border bg-sf-surface px-2 py-1.5 text-sm font-mono uppercase tracking-wide text-sf-text focus:border-amber-400 focus:outline-none"
                />
              </Field>
              <Field label={t("editflight.callsign")}>
                <input
                  type="text"
                  value={callsign}
                  onChange={(e) => setCallsign(e.target.value.toUpperCase())}
                  placeholder={t("editflight.ph.callsign")}
                  maxLength={10}
                  className="w-full rounded-md border border-sf-border bg-sf-surface px-2 py-1.5 text-sm font-mono uppercase tracking-wide text-sf-text focus:border-amber-400 focus:outline-none"
                />
              </Field>
            </div>

            <div className="grid grid-cols-2 gap-3">
              <Field label={t("editflight.origin")}>
                <input
                  type="text"
                  value={originIcao}
                  onChange={(e) => setOriginIcao(e.target.value.toUpperCase())}
                  placeholder={t("editflight.ph.dep_icao")}
                  maxLength={4}
                  className="w-full rounded-md border border-sf-border bg-sf-surface px-2 py-1.5 text-sm font-mono uppercase tracking-wide text-sf-text focus:border-amber-400 focus:outline-none"
                />
              </Field>
              <Field label={t("editflight.dest")}>
                <input
                  type="text"
                  value={destIcao}
                  onChange={(e) => setDestIcao(e.target.value.toUpperCase())}
                  placeholder={t("editflight.ph.arr_icao")}
                  maxLength={4}
                  className="w-full rounded-md border border-sf-border bg-sf-surface px-2 py-1.5 text-sm font-mono uppercase tracking-wide text-sf-text focus:border-amber-400 focus:outline-none"
                />
              </Field>
            </div>

            <div className="grid grid-cols-2 gap-3">
              <Field label={t("editflight.pax")}>
                <NumInput
                  value={passengers}
                  onChange={setPassengers}
                  placeholder="—"
                  min={0}
                  max={999}
                />
              </Field>
              <Field label={`${t("editflight.cargo")} · ${wUnit}`}>
                <NumInput
                  value={cargo}
                  onChange={setCargo}
                  placeholder="—"
                  min={0}
                  max={1_000_000}
                />
              </Field>
            </div>

            <Field label={`${t("editflight.fuel")} · ${wUnit}`}>
              <NumInput
                value={fuelUsed}
                onChange={setFuelUsed}
                placeholder="—"
                min={0}
                max={1_000_000}
              />
              <p className="mt-1 text-[11px] text-sf-muted">
                {t("editflight.fuel_note")}
              </p>
            </Field>

            <Field label={t("editflight.registration")}>
              <input
                type="text"
                value={registration}
                onChange={(e) => setRegistration(e.target.value.toUpperCase())}
                placeholder={t("editflight.ph.registration")}
                maxLength={10}
                className="w-full rounded-md border border-sf-border bg-sf-surface px-2 py-1.5 text-sm uppercase text-sf-text focus:border-amber-400 focus:outline-none"
              />
              <p className="mt-1 text-[11px] text-sf-muted">
                {t("editflight.registration_note")}
              </p>
            </Field>

            <div className="grid grid-cols-2 gap-3">
              <Field label={t("editflight.gate_dep")}>
                <input
                  type="text"
                  value={depGate}
                  onChange={(e) => setDepGate(e.target.value)}
                  placeholder={t("editflight.ph.gate_a")}
                  className="w-full rounded-md border border-sf-border bg-sf-surface px-2 py-1.5 text-sm text-sf-text focus:border-amber-400 focus:outline-none"
                />
              </Field>
              <Field label={t("editflight.gate_arr")}>
                <input
                  type="text"
                  value={arrGate}
                  onChange={(e) => setArrGate(e.target.value)}
                  placeholder={t("editflight.ph.gate_b")}
                  className="w-full rounded-md border border-sf-border bg-sf-surface px-2 py-1.5 text-sm text-sf-text focus:border-amber-400 focus:outline-none"
                />
              </Field>
            </div>

            {error && (
              <div className="rounded-md border border-rose-500/30 bg-rose-500/10 p-2 text-xs text-rose-200">
                {error}
              </div>
            )}
          </div>

          <footer className="flex items-center justify-between gap-2 border-t border-sf-border px-5 py-3">
            <p className="text-[11px] text-sf-muted">
              {t("editflight.saved_note")}
            </p>
            <div className="flex items-center gap-2">
              <button
                onClick={onClose}
                disabled={saving}
                className="rounded-md border border-sf-border px-3 py-1.5 text-xs text-sf-text/90 hover:bg-sf-raised disabled:opacity-50"
              >
                {t("common.cancel")}
              </button>
              <button
                onClick={handleSave}
                disabled={saving}
                className="inline-flex items-center gap-1.5 rounded-md bg-amber-500 px-3 py-1.5 text-xs font-medium text-amber-950 hover:bg-amber-400 disabled:opacity-50"
              >
                {saving ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                ) : (
                  <Save className="h-3.5 w-3.5" />
                )}
                {t("common.save")}
              </button>
            </div>
          </footer>
        </motion.div>
      </motion.div>
    </AnimatePresence>
  );
}

function Field({
  label,
  children,
}: {
  label: string;
  children: React.ReactNode;
}) {
  return (
    <div>
      <label className="mb-1 block text-[11px] uppercase tracking-wide text-sf-muted">
        {label}
      </label>
      {children}
    </div>
  );
}

function NumInput({
  value,
  onChange,
  placeholder,
  min,
  max,
  className,
}: {
  value: string;
  onChange: (v: string) => void;
  placeholder?: string;
  min?: number;
  max?: number;
  className?: string;
}) {
  return (
    <input
      type="number"
      value={value}
      onChange={(e) => onChange(e.target.value)}
      placeholder={placeholder}
      min={min}
      max={max}
      className={`rounded-md border border-sf-border bg-sf-surface px-2 py-1.5 text-sm tabular-nums text-sf-text focus:border-amber-400 focus:outline-none ${
        className ?? "w-full"
      }`}
    />
  );
}

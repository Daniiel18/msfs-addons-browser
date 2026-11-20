/**
 * (v3.28.0 P7.11 · v3.39.0 #3) Units system — PER CATEGORY.
 *
 * All telemetry is STORED in canonical units (the ones SimConnect / the
 * DB provide): distance=nm, altitude=ft, speed=kt,
 * vert.speed=fpm, weight=kg, temperature=°C, pressure=hPa, flow=pph.
 *
 * This module converts that canonical value to the unit chosen by the
 * user ONLY when displaying it. The DB is never rewritten — it is purely
 * presentation, so changing a unit is instant and reversible.
 *
 * (v3.39.0 #3) Each quantity is chosen separately (weight, altitude,
 * speed, V/S, distance, pressure, temperature). `useUnits()` reads the
 * 7 preferences from `useSettingsStore` → any component that uses it
 * re-renders when they change, without a restart. Fuel flow
 * follows the weight unit (kg→kg/h, lb→pph).
 */

import { useMemo } from "react";
import { useSettingsStore } from "../stores/useSettingsStore";
import type { UnitPrefs, UnitSystem, TempUnit } from "./unitsStorage";

export type {
  UnitSystem,
  TempUnit,
  UnitPrefs,
  WeightUnit,
  AltitudeUnit,
  SpeedUnit,
  VsUnit,
  DistanceUnit,
  PressureUnit,
} from "./unitsStorage";

// Conversion factors from the canonical unit.
const NM_TO_KM = 1.852;
const NM_TO_MI = 1.150779; // nm → millas terrestres
const FT_TO_M = 0.3048;
const KT_TO_KMH = 1.852;
const KT_TO_MPH = 1.150779;
const FPM_TO_MS = 0.00508; // 1 ft/min = 0.00508 m/s
const KG_TO_LB = 2.2046226218;
const HPA_TO_INHG = 0.0295299830714;
const PPH_TO_KGH = 0.45359237;

/** Thousands grouping consistent with the rest of the app ("41,000"). */
function group(n: number): string {
  return n.toLocaleString("en-US");
}

const DASH = "—";

export interface Units {
  /** (compat) "metric"|"imperial" derived from altitude, for the
   *  few places that still reason by "system" (e.g. visibility). */
  system: UnitSystem;
  temp: TempUnit;

  /** Active unit labels (for chart axes). */
  unit: {
    altitude: string;
    speed: string;
    distance: string;
    vs: string;
    weight: string;
    temp: string;
    pressure: string;
    fuelFlow: string;
  };

  /** Converts the canonical value → number in the active unit. */
  conv: {
    altitude: (ft: number) => number;
    speed: (kt: number) => number;
    distance: (nm: number) => number;
    vs: (fpm: number) => number;
    weight: (kg: number) => number;
    temp: (c: number) => number;
    pressure: (hpa: number) => number;
    fuelFlow: (pph: number) => number;
  };

  /** Full formatters (rounded number + suffix). `null` → "—". */
  fmt: {
    altitude: (ft: number | null | undefined) => string;
    speed: (kt: number | null | undefined) => string;
    distance: (nm: number | null | undefined) => string;
    vs: (fpm: number | null | undefined) => string;
    weight: (kg: number | null | undefined) => string;
    temp: (c: number | null | undefined) => string;
    pressure: (hpa: number | null | undefined) => string;
  };
}

/** Builds the set of converters/formatters for given prefs.
 *  Pure — no React. */
export function makeUnits(p: UnitPrefs): Units {
  const conv = {
    altitude: (ft: number) => (p.altitude === "m" ? ft * FT_TO_M : ft),
    speed: (kt: number) =>
      p.speed === "kmh" ? kt * KT_TO_KMH : p.speed === "mph" ? kt * KT_TO_MPH : kt,
    distance: (nm: number) =>
      p.distance === "km" ? nm * NM_TO_KM : p.distance === "mi" ? nm * NM_TO_MI : nm,
    vs: (fpm: number) => (p.vs === "ms" ? fpm * FPM_TO_MS : fpm),
    weight: (kg: number) => (p.weight === "lb" ? kg * KG_TO_LB : kg),
    temp: (c: number) => (p.temp === "F" ? c * 1.8 + 32 : c),
    pressure: (hpa: number) => (p.pressure === "inHg" ? hpa * HPA_TO_INHG : hpa),
    fuelFlow: (pph: number) => (p.weight === "kg" ? pph * PPH_TO_KGH : pph),
  };

  const unit = {
    altitude: p.altitude === "m" ? "m" : "ft",
    speed: p.speed === "kmh" ? "km/h" : p.speed === "mph" ? "mph" : "kt",
    distance: p.distance === "km" ? "km" : p.distance === "mi" ? "mi" : "nm",
    vs: p.vs === "ms" ? "m/s" : "fpm",
    weight: p.weight === "kg" ? "kg" : "lb",
    temp: p.temp === "F" ? "°F" : "°C",
    pressure: p.pressure === "inHg" ? "inHg" : "hPa",
    fuelFlow: p.weight === "kg" ? "kg/h" : "pph",
  };

  const fmt = {
    altitude: (ft: number | null | undefined) =>
      ft == null ? DASH : `${group(Math.round(conv.altitude(ft)))} ${unit.altitude}`,
    speed: (kt: number | null | undefined) =>
      kt == null ? DASH : `${group(Math.round(conv.speed(kt)))} ${unit.speed}`,
    distance: (nm: number | null | undefined) =>
      nm == null ? DASH : `${group(Math.round(conv.distance(nm)))} ${unit.distance}`,
    vs: (fpm: number | null | undefined) =>
      fpm == null
        ? DASH
        : p.vs === "ms"
          ? `${conv.vs(fpm).toFixed(1)} ${unit.vs}`
          : `${Math.round(fpm)} ${unit.vs}`,
    weight: (kg: number | null | undefined) =>
      kg == null ? DASH : `${group(Math.round(conv.weight(kg)))} ${unit.weight}`,
    temp: (c: number | null | undefined) =>
      c == null ? DASH : `${Math.round(conv.temp(c))}${unit.temp}`,
    pressure: (hpa: number | null | undefined) =>
      hpa == null
        ? DASH
        : p.pressure === "inHg"
          ? `${conv.pressure(hpa).toFixed(2)} ${unit.pressure}`
          : `${Math.round(conv.pressure(hpa))} ${unit.pressure}`,
  };

  // (compat) derived "system": the Weather's visibility and similar
  // reason by metric/imperial; we use altitude as the representative.
  const system: UnitSystem = p.altitude === "m" ? "metric" : "imperial";

  return { system, temp: p.temp, unit, conv, fmt };
}

// ────────────────────────────────────────────────────────────────────
// Hook reactivo
// ────────────────────────────────────────────────────────────────────

/** Returns the formatters bound to the CURRENT units.
 *  Re-renders the component when the user changes any unit. */
export function useUnits(): Units {
  const weight = useSettingsStore((s) => s.settings.unitWeight);
  const altitude = useSettingsStore((s) => s.settings.unitAltitude);
  const speed = useSettingsStore((s) => s.settings.unitSpeed);
  const vs = useSettingsStore((s) => s.settings.unitVs);
  const distance = useSettingsStore((s) => s.settings.unitDistance);
  const pressure = useSettingsStore((s) => s.settings.unitPressure);
  const temp = useSettingsStore((s) => s.settings.tempUnit);
  return useMemo(
    () =>
      makeUnits({
        weight: weight === "kg" ? "kg" : "lb",
        altitude: altitude === "m" ? "m" : "ft",
        speed: speed === "kmh" ? "kmh" : speed === "mph" ? "mph" : "kt",
        vs: vs === "ms" ? "ms" : "fpm",
        distance: distance === "km" ? "km" : distance === "mi" ? "mi" : "nm",
        pressure: pressure === "hPa" ? "hPa" : "inHg",
        temp: temp === "F" ? "F" : "C",
      }),
    [weight, altitude, speed, vs, distance, pressure, temp],
  );
}

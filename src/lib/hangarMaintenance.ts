import type { HangarAircraft } from "./types";
import { t } from "./i18n";

/**
 * (v6.1 #31 #32) SYNTHETIC maintenance of the Hangar.
 *
 * There is no real maintenance tracking; we derive a CREDIBLE history and
 * component state from the aircraft's real usage (hours, cycles = flights,
 * hard landings, gear health). Everything is DETERMINISTIC per registration: the
 * same aircraft always shows the same history across reloads.
 */

// Deterministic PRNG (mulberry32) seeded by a hash of the registration/model.
function hashSeed(s: string): number {
  let h = 2166136261 >>> 0;
  for (let i = 0; i < s.length; i++) {
    h ^= s.charCodeAt(i);
    h = Math.imul(h, 16777619);
  }
  return h >>> 0;
}
function mulberry32(seed: number): () => number {
  let a = seed >>> 0;
  return () => {
    a |= 0;
    a = (a + 0x6d2b79f5) | 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

/** Fictional MRO shops (name + code + brand color for the logo). */
const SHOPS = [
  { name: "AeroTech MRO", code: "ATM", color: "#0ea5e9" },
  { name: "SkyWrench Aviation", code: "SWA", color: "#f59e0b" },
  { name: "JetCare Services", code: "JCS", color: "#10b981" },
  { name: "Hangar 7 Maintenance", code: "H7M", color: "#a855f7" },
  { name: "Continental AeroCare", code: "CAC", color: "#ef4444" },
] as const;

const MECHANICS = [
  "M. Álvarez (AMT-2241)",
  "R. Okafor (AMT-1187)",
  "J. Tanaka (AMT-3390)",
  "L. Bianchi (AMT-0925)",
  "S. Novak (AMT-4412)",
];

export interface GearComponent {
  key: string;
  label: string;
  /** 0..100 desgaste (100 = nuevo invertido → mostramos salud = 100-wear). */
  healthPct: number;
  status: "good" | "watch" | "alert";
  /** Hours until the next service (can be negative = overdue). */
  nextDueHours: number;
}

export interface ReportPart {
  name: string;
  partNumber: string;
  qty: number;
  reason: string;
  cost: number;
}

export interface MaintenanceReport {
  id: string;
  /** ISO date. */
  date: string;
  shop: { name: string; code: string; color: string };
  mechanic: string;
  hoursAtService: number;
  cyclesAtService: number;
  type: string; // "A-Check" | "Line" | "Unscheduled" | ...
  parts: ReportPart[];
  laborCost: number;
  partsCost: number;
  totalCost: number;
  summary: string;
  nextDueHours: number;
  nextDueDate: string;
}

export interface MaintenanceData {
  hours: number;
  cycles: number;
  components: GearComponent[];
  reports: MaintenanceReport[];
  /** Accumulated total maintenance cost (sum of reports). */
  lifetimeCost: number;
  nextServiceHours: number;
}

const statusOf = (health: number): GearComponent["status"] =>
  health >= 80 ? "good" : health >= 50 ? "watch" : "alert";

/** Parts catalog per component (for the reports). Name/reason as
 *  i18n keys — resolved when building the report (render-time), not here
 *  at module level (which runs before the locale is set). */
interface PartCatalogEntry {
  nameKey: string;
  partNumber: string;
  qty: number;
  reasonKey: string;
  cost: number;
}
const PARTS_BY_COMPONENT: Record<string, PartCatalogEntry[]> = {
  gear: [
    { nameKey: "hangarMaintenance.partTireSet", partNumber: "TR-46x16", qty: 2, reasonKey: "hangarMaintenance.reasonTireSet", cost: 1850 },
    { nameKey: "hangarMaintenance.partBrakePads", partNumber: "BRK-CC-9", qty: 4, reasonKey: "hangarMaintenance.reasonBrakePads", cost: 2400 },
    { nameKey: "hangarMaintenance.partGearSeal", partNumber: "SEAL-LG-3", qty: 1, reasonKey: "hangarMaintenance.reasonGearSeal", cost: 320 },
  ],
  engine: [
    { nameKey: "hangarMaintenance.partOilFilter", partNumber: "OIL-F-22", qty: 2, reasonKey: "hangarMaintenance.reasonOilFilter", cost: 180 },
    { nameKey: "hangarMaintenance.partIgniters", partNumber: "IGN-7B", qty: 2, reasonKey: "hangarMaintenance.reasonIgniters", cost: 640 },
    { nameKey: "hangarMaintenance.partBorescope", partNumber: "SVC-BORO", qty: 1, reasonKey: "hangarMaintenance.reasonBorescope", cost: 1200 },
  ],
  hydraulics: [
    { nameKey: "hangarMaintenance.partHydFluid", partNumber: "HYD-5606", qty: 1, reasonKey: "hangarMaintenance.reasonHydFluid", cost: 260 },
    { nameKey: "hangarMaintenance.partHydPump", partNumber: "PMP-3000", qty: 1, reasonKey: "hangarMaintenance.reasonHydPump", cost: 3100 },
  ],
  avionics: [
    { nameKey: "hangarMaintenance.partAvBattery", partNumber: "BAT-AV-2", qty: 1, reasonKey: "hangarMaintenance.reasonAvBattery", cost: 540 },
    { nameKey: "hangarMaintenance.partNavDb", partNumber: "DB-NAV", qty: 1, reasonKey: "hangarMaintenance.reasonNavDb", cost: 90 },
  ],
};

/**
 * Derives the component state + a synthetic maintenance history from
 * the aircraft's real metrics.
 */
export function deriveMaintenance(ac: HangarAircraft): MaintenanceData {
  const hours = Math.round((ac.totalTimeS ?? 0) / 3600);
  const cycles = ac.flights ?? 0;
  const rng = mulberry32(hashSeed(`${ac.registration ?? ac.model ?? ac.key}`));

  // ── Componentes ──────────────────────────────────────────────────────────
  const gearHealth = ac.healthPct; // already derived from hard landings
  const engineHealth = Math.max(20, 100 - Math.round((hours % 4000) / 40));
  const brakesHealth = Math.max(
    15,
    100 - cycles * 2 - (ac.hardLandings ?? 0) * 6,
  );
  const hydHealth = Math.max(30, 100 - Math.round((hours % 6000) / 80));
  const avHealth = Math.max(45, 100 - Math.round((hours % 8000) / 160));

  const components: GearComponent[] = [
    { key: "gear", label: t("hangarMaintenance.componentGear"), healthPct: gearHealth, status: statusOf(gearHealth), nextDueHours: Math.round((gearHealth - 20) * 8) },
    { key: "engine", label: t("hangarMaintenance.componentEngines"), healthPct: engineHealth, status: statusOf(engineHealth), nextDueHours: Math.round((engineHealth - 15) * 10) },
    { key: "brakes", label: t("hangarMaintenance.componentBrakes"), healthPct: brakesHealth, status: statusOf(brakesHealth), nextDueHours: Math.round((brakesHealth - 10) * 4) },
    { key: "hydraulics", label: t("hangarMaintenance.componentHydraulics"), healthPct: hydHealth, status: statusOf(hydHealth), nextDueHours: Math.round((hydHealth - 20) * 12) },
    { key: "avionics", label: t("hangarMaintenance.componentAvionics"), healthPct: avHealth, status: statusOf(avHealth), nextDueHours: Math.round((avHealth - 25) * 20) },
  ];

  // ── Report history ────────────────────────────────────────────────
  // One event every ~120h of flight, up to 6 events, spread backwards in
  // time from the last flight.
  const eventCount = Math.min(6, Math.max(1, Math.floor(hours / 120) + 1));
  const lastFlight = ac.lastFlightAt ? new Date(ac.lastFlightAt) : new Date();
  const reports: MaintenanceReport[] = [];
  const checkTypes = ["Line Check", "A-Check", "Unscheduled", "Service Bulletin"];

  for (let i = 0; i < eventCount; i++) {
    const shop = SHOPS[Math.floor(rng() * SHOPS.length)];
    const mechanic = MECHANICS[Math.floor(rng() * MECHANICS.length)];
    const hoursAtService = Math.max(0, hours - i * Math.round(80 + rng() * 80));
    const cyclesAtService = Math.max(0, cycles - i * Math.round(8 + rng() * 10));
    // We choose 1-3 "serviced" components for this event.
    const compKeys = Object.keys(PARTS_BY_COMPONENT);
    const picked = compKeys
      .filter(() => rng() > 0.45)
      .slice(0, 3);
    const useKeys = picked.length ? picked : [compKeys[Math.floor(rng() * compKeys.length)]];
    const parts: ReportPart[] = [];
    for (const k of useKeys) {
      const pool = PARTS_BY_COMPONENT[k];
      const p = pool[Math.floor(rng() * pool.length)];
      // small deterministic cost variation
      parts.push({
        name: t(p.nameKey),
        partNumber: p.partNumber,
        qty: p.qty,
        reason: t(p.reasonKey),
        cost: Math.round(p.cost * (0.9 + rng() * 0.3)),
      });
    }
    const partsCost = parts.reduce((s, p) => s + p.cost * p.qty, 0);
    const laborCost = Math.round((300 + rng() * 1200) + parts.length * 240);
    const date = new Date(
      lastFlight.getTime() - i * (1000 * 60 * 60 * 24 * Math.round(18 + rng() * 30)),
    );
    const nextDueHours = Math.round(100 + rng() * 200);
    const nextDueDate = new Date(
      date.getTime() + 1000 * 60 * 60 * 24 * Math.round(60 + rng() * 120),
    );
    reports.push({
      id: `${ac.key}-mx-${i}`,
      date: date.toISOString(),
      shop,
      mechanic,
      hoursAtService,
      cyclesAtService,
      type: i === 0 ? checkTypes[0] : checkTypes[Math.floor(rng() * checkTypes.length)],
      parts,
      laborCost,
      partsCost,
      totalCost: laborCost + partsCost,
      summary:
        useKeys
          .map((k) => components.find((c) => c.key === k)?.label ?? k)
          .join(", ") + t("hangarMaintenance.summarySuffix"),
      nextDueHours,
      nextDueDate: nextDueDate.toISOString(),
    });
  }

  const lifetimeCost = reports.reduce((s, r) => s + r.totalCost, 0);
  const nextServiceHours = Math.min(...components.map((c) => c.nextDueHours));

  return { hours, cycles, components, reports, lifetimeCost, nextServiceHours };
}

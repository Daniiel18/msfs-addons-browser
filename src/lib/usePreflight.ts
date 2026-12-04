import { useEffect, useMemo } from "react";
import { useOpenOfps } from "./useLatestOfp";
import { computePreflight, pickTodayPlan, type PreflightResult } from "./preflight";
import { dispatchFlight, duplicateSceneries, planFlight } from "./dispatch";
import { useDispatchStore, useFlightCountries } from "../stores/useDispatchStore";
import { useFlightLogStore } from "../stores/useFlightLogStore";
import { useCommunityStore } from "../stores/useCommunityStore";
import { useAiracUpdateStore } from "../stores/useAiracUpdateStore";
import { useGsxLocalStore } from "../stores/useGsxLocalStore";
import { useSimContentStore } from "../stores/useSimContentStore";
import { usePreflightStore } from "../stores/usePreflightStore";
import { normalizeTechLogReg, useTechLogStore } from "../stores/useTechLogStore";
import { normalizeFerryReg, useFerryStore } from "../stores/useFerryStore";
import type { SimBriefFlight } from "./types";

/**
 * (v6.2.34) Shared pre-flight hook: crosses the OFP of the DAY with what is
 * installed/up to date + the user's bypass. Used by the Dashboard (badge),
 * the bell (persistent notice) and the modal, so they all agree.
 */
export function usePreflight(): {
  result: PreflightResult;
  plan: SimBriefFlight | null;
} {
  // (04/12) #24: a plan already flown is not prepared again.
  const flights = useOpenOfps();
  const status = useFlightLogStore((s) => s.status);
  const packages = useCommunityStore((s) => s.packages);
  const updates = useCommunityStore((s) => s.updates);
  const sceneryChoices = useDispatchStore((s) => s.sceneryChoices);
  const simAirports = useSimContentStore((s) => s.icaos);
  const gsxProfiles = useGsxLocalStore((s) => s.profiles);
  const airac = useAiracUpdateStore((s) => s.info);
  const gsxIcaos = useGsxLocalStore((s) => s.installedIcaos);
  const gsxUpdates = useGsxLocalStore((s) => s.updates);
  const bypass = usePreflightStore((s) => s.bypass);
  // (19/10) Dispatch of the plan's aircraft (TechLog / SimFleet's Tech Log).
  const dispatch = useTechLogStore((s) => s.dispatch);
  const epoch = useTechLogStore((s) => s.epoch);
  const managed = useTechLogStore((s) => s.managed);
  const todayPlan = useMemo(() => pickTodayPlan(flights), [flights]);
  const reg = todayPlan?.aircraftReg ?? status?.aircraftRegistration ?? null;
  useEffect(() => {
    if (reg) void useTechLogStore.getState().loadDispatch(reg);
  }, [reg, epoch, managed]);
  // (v8.3 · Stage 6.1) Location of the plan's aircraft → transfer notice.
  // Reloads when a transfer is requested/cancelled and when a flight is closed.
  const ferryInfo = useFerryStore((s) => s.info);
  const ferryEpoch = useFerryStore((s) => s.epoch);
  const flightsSig = useFlightLogStore(
    (s) => `${s.entries.length}|${s.entries[0]?.endedAt ?? ""}`,
  );
  // (03/11) Stage 8: the livery with the plan's registration.
  const links = useDispatchStore((s) => s.links);
  const liveries = useDispatchStore((s) => s.liveries);
  const picks = useDispatchStore((s) => s.picks);
  const todayFlight = useMemo(
    () =>
      todayPlan &&
      dispatchFlight(todayPlan.originIcao, todayPlan.destinationIcao, todayPlan.aircraftIcao, todayPlan),
    [todayPlan],
  );
  const countries = useFlightCountries(todayFlight);
  const liveryRow = useMemo(() => {
    const flight = todayFlight;
    if (!flight?.registration) return null;
    const { rows } = planFlight({
      mode: "just",
      flight,
      packages,
      links,
      keep: [],
      liveries,
      useAlternate: false,
      pick: picks[flight.key],
      countries,
    });
    return rows.find((r) => r.role === "livery") ?? null;
  }, [todayFlight, packages, links, liveries, picks, countries]);
  const planOrigin = todayPlan?.originIcao ?? status?.originIcao ?? null;
  const planModel = todayPlan?.aircraftIcao ?? status?.aircraftIcao ?? null;
  useEffect(() => {
    if (reg) void useFerryStore.getState().load(reg, planOrigin, planModel);
  }, [reg, planOrigin, planModel, ferryEpoch, flightsSig]);

  return useMemo(() => {
    const plan = todayPlan;
    const bypassSet = new Set(
      Object.keys(bypass).filter((k) => bypass[k]),
    );
    // The Tech Log stores the normalized registration; it is shown as the plan/sim has it.
    const mx = reg ? dispatch[normalizeTechLogReg(reg)] : undefined;
    const fi = reg ? ferryInfo[normalizeFerryReg(reg)] : undefined;
    const result = computePreflight({
      plan,
      status,
      packages,
      airac,
      updates,
      gsxInstalledIcaos: gsxIcaos,
      gsxUpdates,
      bypass: bypassSet,
      maintenance: mx && reg ? { ...mx, registration: reg.trim().toUpperCase() } : null,
      fleet:
        fi && reg
          ? { registration: reg.trim().toUpperCase(), model: planModel, ...fi }
          : null,
      livery: liveryRow,
      duplicates: duplicateSceneries(packages, sceneryChoices),
      simAirports,
      gsxProfiles,
    });
    return { result, plan };
  }, [todayPlan, status, packages, updates, airac, gsxIcaos, gsxUpdates, bypass, sceneryChoices, simAirports, gsxProfiles, reg, dispatch, ferryInfo, planModel, liveryRow]);
}

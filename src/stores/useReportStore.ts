import { create } from "zustand";
import { api } from "../lib/tauri";
import { useAppStore } from "./useAppStore";
import type { ReportKind } from "../lib/types";

/** An image the pilot added (file or Ctrl+V), already shrunk to JPEG. */
export interface ReportShot {
  id: string;
  name: string;
  url: string;
}

/**
 * What the pilot has written and not sent yet. It lives in memory only: it
 * survives closing the dialog, but not closing SimFleet or turning the PC off.
 */
export interface ReportDraft {
  kind: ReportKind;
  /** Null until the pilot picks a screen: then the current one is used. */
  area: string | null;
  title: string;
  description: string;
  steps: string;
  expected: string;
  actual: string;
  includeSnapshot: boolean;
  includeLogs: boolean;
  shots: ReportShot[];
}

const EMPTY: ReportDraft = {
  kind: "bug",
  area: null,
  title: "",
  description: "",
  steps: "",
  expected: "",
  actual: "",
  includeSnapshot: true,
  includeLogs: true,
  shots: [],
};

/** True when the draft holds anything the pilot typed or added. */
export const draftHasContent = (d: ReportDraft) =>
  !!(d.title.trim() || d.description.trim() || d.steps.trim() || d.expected.trim() || d.actual.trim() || d.shots.length);

/**
 * (#23) The in-app problem report dialog. Opening it first takes a picture of
 * SimFleet as it looks right now (before the dialog covers it), and the
 * screen the pilot is on becomes the report's area.
 */
interface ReportState {
  open: boolean;
  /** PNG data URL of the window when the report was opened. */
  snapshot: string | null;
  /** The screen the pilot was on when the dialog opened. */
  area: string;
  draft: ReportDraft;
  openReport: () => Promise<void>;
  close: () => void;
  patch: (p: Partial<ReportDraft>) => void;
  /** Forgets the draft (after sending, or when the pilot discards it). */
  clearDraft: () => void;
}

export const useReportStore = create<ReportState>((set, get) => ({
  open: false,
  snapshot: null,
  area: "dashboard",
  draft: EMPTY,
  openReport: async () => {
    if (get().open) return;
    const area = useAppStore.getState().view;
    let snapshot: string | null = null;
    try {
      snapshot = await api.captureMainWindow();
    } catch {
      snapshot = null;
    }
    set({ open: true, snapshot, area });
  },
  close: () => set({ open: false, snapshot: null }),
  patch: (p) => set((s) => ({ draft: { ...s.draft, ...p } })),
  clearDraft: () => set({ draft: EMPTY }),
}));

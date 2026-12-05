import { create } from "zustand";
import { api } from "../lib/tauri";
import { useAppStore } from "./useAppStore";
import type { MyReport, ReportKind } from "../lib/types";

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
  /** Which side of the dialog is showing. */
  tab: "new" | "mine";
  setTab: (tab: "new" | "mine") => void;
  /** The pilot's reports with the developer's answers (null = not loaded). */
  mine: MyReport[] | null;
  /** Why the list could not be loaded ("no_session", "offline", …). */
  mineError: string | null;
  loadMine: () => Promise<void>;
  /** Opens the dialog on «My reports». */
  openMine: () => Promise<void>;
  /** Marks every unread answer as read (on the server too). */
  markAllSeen: () => Promise<void>;
  /** (05/12) The pilot writes in a report; throws the refusal code. */
  sendMessage: (id: number, body: string) => Promise<void>;
  /** (05/12) The pilot rates a resolved report; throws the refusal code. */
  rate: (id: number, satisfied: boolean, comment: string | null) => Promise<void>;
}

/** The developer's answers the pilot has not read yet. */
export const unseenReplies = (mine: MyReport[] | null) =>
  (mine ?? []).flatMap((r) =>
    r.replies.filter((x) => x.author !== "pilot" && !x.seenAt).map((x) => ({ report: r, reply: x })),
  );

/** Resolved reports still waiting for the pilot's verdict. */
export const reportsToRate = (mine: MyReport[] | null) =>
  (mine ?? []).filter((r) => r.status === "done" && !r.rating && !r.isTest);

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
  close: () => set({ open: false, snapshot: null, tab: "new" }),
  patch: (p) => set((s) => ({ draft: { ...s.draft, ...p } })),
  clearDraft: () => set({ draft: EMPTY }),
  tab: "new",
  setTab: (tab) => set({ tab }),
  mine: null,
  mineError: null,
  loadMine: async () => {
    try {
      set({ mine: await api.bugReportMine(), mineError: null });
    } catch (e) {
      set({ mineError: String(e) });
    }
  },
  openMine: async () => {
    set({ tab: "mine" });
    await get().openReport();
    set({ tab: "mine" });
  },
  markAllSeen: async () => {
    const ids = unseenReplies(get().mine).map((x) => x.reply.id);
    if (!ids.length) return;
    const now = new Date().toISOString();
    set((s) => ({
      mine: (s.mine ?? []).map((r) => ({
        ...r,
        replies: r.replies.map((x) => (ids.includes(x.id) && !x.seenAt ? { ...x, seenAt: now } : x)),
      })),
    }));
    try {
      await api.bugReportSeen(ids);
    } catch {
      /* the next load shows them as unread again */
    }
  },
  sendMessage: async (id, body) => {
    const reply = await api.bugReportMessage(id, body);
    set((s) => ({
      mine: (s.mine ?? []).map((r) =>
        r.id === id ? { ...r, replies: [...r.replies, reply], updatedAt: reply.createdAt } : r,
      ),
    }));
  },
  rate: async (id, satisfied, comment) => {
    await api.bugReportRate(id, satisfied, comment);
    const now = new Date().toISOString();
    set((s) => ({
      mine: (s.mine ?? []).map((r) =>
        r.id !== id
          ? r
          : satisfied
            ? { ...r, rating: "satisfied", ratingComment: comment, ratedAt: now }
            : // Not satisfied: the server reopens it as «in progress».
              { ...r, rating: "unsatisfied", ratingComment: comment, ratedAt: now, status: "in_progress", doneAt: null, updatedAt: now },
      ),
    }));
  },
}));

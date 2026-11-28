import { create } from "zustand";

/** What the user chose in the shared confirmation dialog. */
export type ConfirmChoice = "confirm" | "secondary" | "cancel";

export interface ConfirmRequest {
  title: string;
  /** Lines of text under the title. */
  lines?: string[];
  confirmLabel: string;
  /** Optional third button (e.g. "Open maintenance"). */
  secondaryLabel?: string;
  /** "danger" paints the confirm button red. */
  tone?: "danger" | "normal";
}

interface ConfirmState {
  request: (ConfirmRequest & { resolve: (c: ConfirmChoice) => void }) | null;
  /** Shows the dialog; resolves with the user's choice (Escape = cancel). */
  ask: (r: ConfirmRequest) => Promise<ConfirmChoice>;
  answer: (c: ConfirmChoice) => void;
}

export const useConfirmStore = create<ConfirmState>((set, get) => ({
  request: null,
  ask: (r) =>
    new Promise<ConfirmChoice>((resolve) => {
      // A pending question is cancelled by a new one.
      get().request?.resolve("cancel");
      set({ request: { ...r, resolve } });
    }),
  answer: (c) => {
    const r = get().request;
    set({ request: null });
    r?.resolve(c);
  },
}));

import { create } from "zustand";
import type { DropInspection } from "../lib/types";
import type { DropRouting } from "../components/DragDropOverlay";

/**
 * (Settings 19/10) Installation queue.
 *
 * Before, if an installation modal was open and another file arrived
 * (drag and drop or a download from the embedded browser), the new one
 * REPLACED the previous one and that installation was lost. And a click outside the
 * modal cancelled the installation with no way back.
 *
 * Now:
 *   · `active`  → the batch the modal shows (one at a time).
 *   · `queue`   → batches waiting their turn; they are shown when the current one closes.
 *   · `pending` → "parked" batches (click outside / Escape / X). They live in the
 *     notifications bell with Install / Cancel; a click on the notice
 *     reopens the modal.
 *
 * The backend's extraction sessions are kept while the batch is
 * queued or pending (they are only cancelled on a real cancel).
 */
export interface InstallBatch {
  id: string;
  inspections: DropInspection[];
  routing: Map<string, DropRouting>;
  createdAt: number;
}

interface InstallQueueState {
  active: InstallBatch | null;
  queue: InstallBatch[];
  pending: InstallBatch[];
  /** Shows the batch right away if no modal is open; otherwise, it queues it. */
  enqueue: (batch: InstallBatch) => void;
  /** The modal finished (installed or cancelled) → moves on to the next. */
  finishActive: () => void;
  /** Parks the active batch in pending → moves on to the next. */
  deferActive: () => void;
  /** Reopens a pending one in the modal (or right after the current one). */
  openPending: (id: string) => void;
  /** Takes a pending one off the list (to install it or cancel it). */
  takePending: (id: string) => InstallBatch | null;
}

export const useInstallQueueStore = create<InstallQueueState>((set, get) => ({
  active: null,
  queue: [],
  pending: [],

  enqueue: (batch) =>
    set((s) => (s.active ? { queue: [...s.queue, batch] } : { active: batch })),

  finishActive: () =>
    set((s) => {
      const [next, ...rest] = s.queue;
      return { active: next ?? null, queue: rest };
    }),

  deferActive: () =>
    set((s) => {
      if (!s.active) return {};
      const [next, ...rest] = s.queue;
      return {
        pending: [...s.pending, s.active],
        active: next ?? null,
        queue: rest,
      };
    }),

  openPending: (id) => {
    const batch = get().takePending(id);
    if (!batch) return;
    set((s) => (s.active ? { queue: [batch, ...s.queue] } : { active: batch }));
  },

  takePending: (id) => {
    const batch = get().pending.find((b) => b.id === id) ?? null;
    if (batch) set((s) => ({ pending: s.pending.filter((b) => b.id !== id) }));
    return batch;
  },
}));

/** Short name of the batch for notices: first file (+N). */
export function batchLabel(batch: InstallBatch): string {
  const names = batch.inspections.map(
    (i) => i.archivePath.split(/[\\/]/).pop() ?? i.archivePath,
  );
  return names.length > 1 ? `${names[0]} (+${names.length - 1})` : names[0] ?? "";
}

/** Total number of installable items in the batch. */
export function batchItemCount(batch: InstallBatch): number {
  return batch.inspections.reduce((n, i) => n + i.items.length, 0);
}

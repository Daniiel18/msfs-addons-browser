import { create } from "zustand";

/**
 * Ephemeral notifications (toasts) for immediate feedback:
 *   · "info"    — download started, manual running…
 *   · "success" — installation completed successfully.
 *   · "error"   — download or installation failure.
 *
 * The `<Toaster />` component mounted globally in `App` reads
 * `toasts` and renders them with animation. Each toast auto-removes
 * after `ttlMs` (default 4500ms for info/success, 8000 for
 * errors the user should read).
 *
 * Deliberate design: it requires no `useToast()` hook or provider.
 * Any code (stores, components) can call
 * `useToastStore.getState().push({...})` directly — useful when the
 * event that fires the toast comes from the downloads WS and has
 * no React component above it.
 */

export type ToastKind = "info" | "success" | "error";

export interface Toast {
  id: string;
  kind: ToastKind;
  title: string;
  message?: string;
  /** If present, the toast is clickable and fires this callback. */
  onClick?: () => void;
  /** Time in ms before auto-closing. `null` = persistent. */
  ttlMs: number | null;
}

interface ToastInput {
  kind: ToastKind;
  title: string;
  message?: string;
  onClick?: () => void;
  ttlMs?: number | null;
}

interface ToastState {
  toasts: Toast[];
  push: (t: ToastInput) => string;
  dismiss: (id: string) => void;
  clear: () => void;
}

let counter = 0;
const nextId = () => `toast-${Date.now()}-${counter++}`;

function defaultTtl(kind: ToastKind): number | null {
  if (kind === "error") return 8000;
  return 4500;
}

export const useToastStore = create<ToastState>((set, get) => ({
  toasts: [],
  push(t) {
    const id = nextId();
    const toast: Toast = {
      id,
      kind: t.kind,
      title: t.title,
      message: t.message,
      onClick: t.onClick,
      ttlMs: t.ttlMs ?? defaultTtl(t.kind),
    };
    set((s) => ({ toasts: [...s.toasts, toast] }));
    if (toast.ttlMs !== null) {
      setTimeout(() => get().dismiss(id), toast.ttlMs);
    }
    return id;
  },
  dismiss(id) {
    set((s) => ({ toasts: s.toasts.filter((t) => t.id !== id) }));
  },
  clear() {
    set({ toasts: [] });
  },
}));

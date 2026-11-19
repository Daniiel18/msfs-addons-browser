import { useEffect, useRef } from "react";

/**
 * Escape closes only the most recently opened layer: a dialog, a side panel
 * or a menu. Every open layer registers here and the last one registered
 * gets the key, so a dialog opened over another one never closes both.
 *
 * Fields inside a layer can still take Escape first: they handle it in their
 * own `onKeyDown` and call `preventDefault()` or `stopPropagation()`, and the
 * key never reaches the layers.
 */
type Layer = { close: () => void };

const layers: Layer[] = [];

function onKeyDown(e: KeyboardEvent) {
  if (e.key !== "Escape" || e.defaultPrevented) return;
  const top = layers[layers.length - 1];
  if (!top) return;
  e.preventDefault();
  e.stopImmediatePropagation();
  top.close();
}

if (typeof window !== "undefined") {
  window.addEventListener("keydown", onKeyDown);
  // A development hot reload runs this module again: the old listener goes.
  (import.meta as ImportMeta & { hot?: { dispose(cb: () => void): void } }).hot?.dispose(() =>
    window.removeEventListener("keydown", onKeyDown),
  );
}

/**
 * Registers a layer while `active`: Escape calls `onClose` when this is the
 * top layer. `onClose` may decide to do nothing (busy, saving): the key is
 * still the top layer's, and nothing under it closes.
 */
export function useEscapeLayer(onClose: () => void, active = true): void {
  const latest = useRef(onClose);
  latest.current = onClose;
  useEffect(() => {
    if (!active) return;
    const layer: Layer = { close: () => latest.current() };
    layers.push(layer);
    return () => {
      const i = layers.lastIndexOf(layer);
      if (i >= 0) layers.splice(i, 1);
    };
  }, [active]);
}

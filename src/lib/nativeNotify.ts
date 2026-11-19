import { invoke } from "@tauri-apps/api/core";
import { isTauri } from "./tauri";

/**
 * (v7.4.0) Avisos de ESCRITORIO, separados del `<Toaster/>` in-app. Se
 * disparan sobre todo cuando la ventana está en SEGUNDO PLANO: SimFleet suele
 * correr minimizado a la bandeja mientras el usuario vuela, así que un aviso
 * de "descarga terminada" tiene que llegar aunque la app no esté al frente.
 * Cuando la ventana TIENE foco dejamos que el toast in-app haga el trabajo y
 * NO duplicamos (salvo `force`, p. ej. errores).
 *
 * (23/10) Ya no son notificaciones de Windows (diseño de Windows y, en el
 * entorno de pruebas, firmadas por "PowerShell"): son una ventana propia con
 * el diseño de SimFleet en la esquina de la pantalla, encima del sim y sin
 * robarle el foco (`desktop_notice` en el backend).
 *
 * The "Desktop notices" setting (`pref_desktop_notices`) is applied by the
 * backend, which also raises notices of its own. In a browser (demo build)
 * all of this is a no-op.
 */

/** ¿La ventana principal está enfocada ahora mismo? */
async function windowFocused(): Promise<boolean> {
  try {
    const { getCurrentWindow } = await import("@tauri-apps/api/window");
    return await getCurrentWindow().isFocused();
  } catch {
    // Si no lo podemos saber, asumimos NO enfocada para no tragarnos el aviso.
    return false;
  }
}

export interface NativeNotifyOptions {
  title: string;
  body?: string;
  /** Color del aviso (por defecto "info"). */
  kind?: "info" | "success" | "error";
  /** Notificar aunque la ventana esté enfocada (p. ej. errores). */
  force?: boolean;
}

/**
 * Shows a desktop notice. Nothing happens in the browser (demo) or while the
 * window has focus (unless `force`); the backend drops it when the user
 * turned desktop notices off. Never throws: failures are logged.
 */
export async function nativeNotify(opts: NativeNotifyOptions): Promise<void> {
  if (!isTauri) return;
  try {
    if (!opts.force && (await windowFocused())) return;
    await invoke("desktop_notice", {
      title: opts.title,
      body: opts.body ?? null,
      kind: opts.kind ?? "info",
    });
  } catch (e) {
    console.warn("[nativeNotify] failed:", e);
  }
}

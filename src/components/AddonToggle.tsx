import { useState } from "react";
import { Loader2 } from "lucide-react";
import type { CommunityPackage } from "../lib/types";
import { useCommunityStore } from "../stores/useCommunityStore";
import { useToastStore } from "../stores/useToastStore";
import { t } from "../lib/i18n";

/**
 * (v4.25.0) Physical addon switch + toggle hook.
 *
 * They live in their own file because TWO views consume them (the
 * cards of AddonsView's grid and the Link Map nodes) and putting them
 * in AddonsView would create a circular import with LinkMapView.
 */

/** Reactive physical switch. Turquoise (brand) = active, gray = off,
 *  spinner on the knob while the backend renames layout.json. */
export function ToggleSwitch({
  on,
  busy,
  onToggle,
  small,
}: {
  on: boolean;
  busy?: boolean;
  onToggle: (e: React.MouseEvent) => void;
  small?: boolean;
}) {
  const w = small ? "h-4 w-8" : "h-5 w-10";
  const knob = small ? "h-3 w-3" : "h-4 w-4";
  const shift = small ? "translate-x-4" : "translate-x-5";
  return (
    <button
      onClick={onToggle}
      disabled={busy}
      title={on ? t("addons.toggle.on_title") : t("addons.toggle.off_title")}
      className={`relative inline-flex ${w} shrink-0 items-center rounded-full transition-colors disabled:cursor-wait ${
        // (Rediseño F3) Acento turquesa encendido; apagado con el token de borde.
        on ? "bg-brand-500" : "bg-sf-border"
      }`}
    >
      <span
        className={`inline-flex ${knob} transform items-center justify-center rounded-full bg-white shadow transition-transform ${
          on ? shift : "translate-x-0.5"
        }`}
      >
        {busy && <Loader2 className="h-2.5 w-2.5 animate-spin text-slate-500" />}
      </span>
    </button>
  );
}

/** Per-addon toggle hook: invokes the store (cascade via Link Map
 *  included) and reports cascade/errors via toast. */
export function usePackageToggle(pkg: CommunityPackage) {
  const setEnabled = useCommunityStore((s) => s.setEnabled);
  const pushToast = useToastStore((s) => s.push);
  const [busy, setBusy] = useState(false);
  const enabled = pkg.enabled !== false;

  const toggle = async (e: React.MouseEvent) => {
    e.stopPropagation();
    if (busy) return;
    setBusy(true);
    try {
      const report = await setEnabled(pkg.folderName, !enabled);
      // If the cascade reached more addons, tell the user —
      // it is the Link Map's charm and must be visible.
      if (report.changed.length > 1) {
        pushToast({
          kind: "info",
          title: !enabled
            ? t("addons.toggle.cascade_on", { n: report.changed.length })
            : t("addons.toggle.cascade_off", { n: report.changed.length }),
          message: report.changed.join(" · "),
        });
      }
      if (report.failed.length > 0) {
        pushToast({
          kind: "error",
          title: t("addons.toggle.error"),
          message: report.failed.map((f) => `${f.path}: ${f.error}`).join(" · "),
        });
      }
    } catch (err) {
      pushToast({
        kind: "error",
        title: t("addons.toggle.error"),
        message: String(err),
      });
    } finally {
      setBusy(false);
    }
  };

  return { enabled, busy, toggle };
}

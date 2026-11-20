import { t } from "./i18n";
import type { CommunityPackage, UninstallReport } from "./types";

/** What to say after uninstalling if what went away was a link. */
export function keptNote(report: UninstallReport): string | undefined {
  const kept = report.keptTargets ?? [];
  return kept.length > 0 ? t("pkg.uninstall_link.kept", { path: kept.join(" · ") }) : undefined;
}

/** Does it live in `Community2024`? */
export const inSecondFolder = (p: CommunityPackage) => /[\\/]Community2024[\\/]/i.test(p.installPath);

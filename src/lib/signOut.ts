import { api } from "./tauri";
import { t } from "./i18n";
import { askConfirm } from "./confirmDialog";

/**
 * (05/12) Signs out on this PC after asking. The backend frees the licence's
 * device slot and announces the new state, which takes the app back to the
 * licence screen. Returns false when the pilot cancelled.
 */
export async function signOutWithConfirm(): Promise<boolean> {
  if (!(await askConfirm(t("settings.account.sign_out_confirm")))) return false;
  await api.licenseSignOut();
  return true;
}

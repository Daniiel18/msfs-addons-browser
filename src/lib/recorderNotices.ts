import { listen } from "@tauri-apps/api/event";
import { isTauri } from "./tauri";
import { t } from "./i18n";
import { useToastStore } from "../stores/useToastStore";

/**
 * (v8.3.2) Notices from the landing recorder (`recorder://notice`).
 *
 * The user chose to learn about failures ONLY inside SimFleet: a
 * persistent toast (it stays until dismissed), because when it happens they are flying and
 * will see it when returning to the app.
 *   · "error"  — the capture could not record (folder, encoder…).
 *   · "folder" — the chosen folder was not there: it was recorded in Videos.
 */
interface RecorderNotice {
  kind: "error" | "folder";
  message: string;
}

let wired = false;

export function initRecorderNotices() {
  if (wired || !isTauri) return;
  wired = true;
  void listen<RecorderNotice>("recorder://notice", (e) => {
    const n = e.payload;
    if (!n?.message) return;
    useToastStore.getState().push({
      kind: n.kind === "error" ? "error" : "info",
      title: t(n.kind === "error" ? "rec.notice.error_title" : "rec.notice.folder_title"),
      message: n.message,
      ttlMs: null,
    });
  });
}

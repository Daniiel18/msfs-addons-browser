/**
 * (05/12) A yes/no question that really waits for the answer. In the app,
 * `window.confirm` goes to the dialog plugin and returns a Promise (always
 * truthy), so `if (!window.confirm(…)) return` never stopped anything: the
 * action ran without asking. This awaits the plugin's native dialog; in the
 * browser demo it falls back to the browser's own confirm.
 */
export async function askConfirm(message: string): Promise<boolean> {
  try {
    const { confirm } = await import("@tauri-apps/plugin-dialog");
    return (await confirm(message, { title: "SimFleet", kind: "warning" })) === true;
  } catch {
    // Outside Tauri a real boolean; inside, a Promise (never `true`): no.
    return window.confirm(message) === true;
  }
}

import React from "react";
import ReactDOM from "react-dom/client";
import { getCurrentWindow } from "@tauri-apps/api/window";
import App from "./App";
import { ErrorBoundary } from "./components/ErrorBoundary";
import { LandingOsd } from "./components/LandingOsd";
import { DesktopNotices } from "./components/DesktopNotices";
import { preloadLocale } from "./lib/i18n";
import { logUncaughtErrors } from "./lib/uiLog";
import { applyProfileStorage } from "./lib/profileStorage";
// (Redesign F1) Inter bundled (offline): latin + latin-ext, 4 weights.
import "@fontsource/inter/latin-400.css";
import "@fontsource/inter/latin-500.css";
import "@fontsource/inter/latin-600.css";
import "@fontsource/inter/latin-700.css";
import "@fontsource/inter/latin-ext-400.css";
import "@fontsource/inter/latin-ext-500.css";
import "@fontsource/inter/latin-ext-600.css";
import "@fontsource/inter/latin-ext-700.css";
import "./styles/globals.css";

// (v3.4.0) Preload the locale SYNCHRONOUSLY before the first render.
//
// Tauri's DB is async, so without this the whole shell (tabs,
// splash, errors) started in "en" (default) and only got "corrected"
// after the bootstrap → the user never saw the UI in their real language
// until the stores loaded. Now we read localStorage["simfleet.locale"]
// (written by the store every time the user persists a language) and
// set the active dict BEFORE mounting React. The async bootstrap
// still happens and may overwrite the value if the DB
// says otherwise (rare — only after a cloud-sync that downloads
// preferences from another PC).
preloadLocale();

// (v6 #2b) This same index.html serves TWO windows: the app ("main") and the
// landing OSD ("osd", transparent overlay). We route by the Tauri window's
// label. Outside Tauri (browser demo) it is always the app.
function windowLabel(): string {
  try {
    return getCurrentWindow().label;
  } catch {
    return "main";
  }
}

const root = ReactDOM.createRoot(document.getElementById("root")!);
const label = windowLabel();
// (Redesign F1) Marks the window on <html> so the CSS can leave the
// OSD with its original typography (see globals.css).
document.documentElement.dataset.window = label;

if (label === "osd") {
  root.render(
    <React.StrictMode>
      <LandingOsd />
    </React.StrictMode>,
  );
} else if (label === "notify") {
  // (23/10) Desktop notices with SimFleet's design.
  root.render(
    <React.StrictMode>
      <DesktopNotices />
    </React.StrictMode>,
  );
} else {
  logUncaughtErrors();
  // (05/12) The interface's saved state follows the account's data profile;
  // the language is read again once it is in place.
  void applyProfileStorage().finally(() => {
    preloadLocale();
    root.render(
      <React.StrictMode>
        <ErrorBoundary>
          <App />
        </ErrorBoundary>
      </React.StrictMode>,
    );
  });
}

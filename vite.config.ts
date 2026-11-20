import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

const host = process.env.TAURI_DEV_HOST;

export default defineConfig(async () => ({
  // (v7.4.0) The browser demo is served under /<repo>/, so its asset URLs
  // need that prefix; it is built with VITE_DEMO=1. The Tauri build does not
  // set VITE_DEMO → base "/" (right for the tauri:// protocol).
  base: process.env.VITE_DEMO === "1" ? "/msfs-addons-browser/" : "/",
  plugins: [react()],
  clearScreen: false,
  server: {
    // 1420 is the port Tauri's webview expects (`npm run dev:safe`). A port
    // given through PORT wins, so a verification instance can run without
    // clashing with the real app.
    port: process.env.PORT ? Number(process.env.PORT) : 1420,
    strictPort: true,
    host: host || false,
    hmr: host
      ? { protocol: "ws", host, port: 1421 }
      : undefined,
    watch: { ignored: ["**/src-tauri/**"] },
  },
}));

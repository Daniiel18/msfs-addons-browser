# SimFleet architecture

SimFleet is a Windows desktop app built with Tauri 2: one process
(`simfleet.exe`) runs the Rust backend and hosts WebView2 windows that run the
React frontend. This page is the map; the code is the reference.

## Processes and windows

```
simfleet.exe (Tauri 2)
├─ WebView2 "main"    React 18 + TypeScript + Vite + Tailwind + Zustand
│                     MapLibre GL, Recharts, @xyflow/react, Framer Motion
│      invoke("command") / listen("event")   ← src/lib/tauri.ts (the api object)
├─ WebView2 "osd"     transparent always-on-top landing readout
├─ WebView2 "notify"  desktop notices over the sim (no IPC; fed by the backend)
├─ child webviews     flightsim.to inside Explore, hoster download windows
└─ Rust backend       commands (src-tauri/src/commands) + domain modules +
                      background tasks (tokio): SimConnect watcher, downloads,
                      Tech Log, live failures, cloud sync, recorder, updates
```

The same `index.html` serves every window; `src/main.tsx` routes by window
label. In a plain browser the frontend runs on `demoApi` (fake data) instead
of `realApi`.

## Data

- **Data folder** (`AppState.data_dir`): `<exe folder>\data` when writable,
  else `%LOCALAPPDATA%\SimFleet\data`; the test environment has its own. It
  holds the SQLite database `msfs-addons.db`, `logs/` (daily
  `simfleet.YYYY-MM-DD.log`, 30 days; `flights/` with per-flight reports,
  newest 200), `temp/` (the process's TEMP), `backups/`, caches and
  the clip index.
- **SQLite** through sqlx with embedded migrations (`src-tauri/migrations`,
  pinned in `src/db/migrations.lock`). The `settings` key/value table holds
  most configuration (`settings_kv`). Main tables: `flight_log`,
  `flight_log_track`, `flight_log_phase`, `flight_log_score_item`,
  `community_packages`, `addons`, `download_jobs`, `simbrief_flights`,
  Tech Log tables (`mx_*`), economy and ledger tables.
- **localStorage** keeps per-machine UI state (filters, dismissed notices,
  the "What's new" version).

## Backend subsystems

| Area | Modules |
|---|---|
| App shell | `lib.rs` (startup, `AppState`, background tasks), `logger`, `i18n` (`tr!`), `settings_kv`, `test_env`, `licensing` (Google sign-in and licence), `desktop_notice`, `diagnostics` |
| Addon catalogues | `sources/` (SceneryAddons, Simplaza, aerohub; Skybound off), `updates`, `addon_meta`, `fsto_account`, `flightsim_track` |
| Downloads and installs | `download/` (queue, librqbit torrents), `install/` (RAR, 7z, ZIP), `drop_install` (drag and drop), `commands/livery.rs` (embedded browsers), `package_ops`, `cross_link`, `folder_link`, `user_backup` |
| Community | `community` (UserCfg.opt, Community/Official/work folders), `community_scanner`, `sim_content`, `content_xml`, `optimizer`, `perf_config`, `link_conditions`, `addon_docs` |
| Flight tracking | `simconnect_ffi` (SimConnect.dll through libloading), `simconnect_watcher` (phases, track, touchdown), `sim_lvars`, `flight_log`, `damage`, `flight_report`, `metar`, `airports`, `runways`, `airport_card` |
| Scoring and progress | `scoring/` (rubric per phase), `achievements` |
| Tech Log and live failures | `mx/` (catalogue, store, live failures for Fenix and PMDG, PMDG setup), `pmdg_cdu`, `techlog`, `techlog_pages`, `tl_i18n`, `maint_prices`, `aircraft_maintenance`, `cockpit_std` |
| Airline | `airline_economy`, `my_fleet`, `ferry`, `opensky`, `aircraft_db`, `service_refunds`, `ledger_sync` |
| Integrations | `simbrief`, `dispatch` (OFP to sim setup), `launch_flow` (startup sequence), `gsx*`, `airac` (Navigraph), `vas_acars`, `discord_rpc`, `planespotters` |
| Sync | `cloud_sync` (Google Drive appDataFolder snapshot), `ledger_sync` (cross-PC ledger), `owner_ids`, `fleet_report` (summary, flights, add-ons and `error_capture` errors to the licence server for the owner's admin page) |
| Media | `landing_recorder` (Windows Graphics Capture + hardware H.264 + WASAPI), `clip_trim`, `clip_thumb` |
| Windows tools | `adrenalin/` (AMD Adrenalin profile check and restore; GPU tuning through AMD's ADLX in a child process, `simfleet.exe --simfleet-adlx`) |
| Updates | `updater` (GitHub Releases) |

## Integrations

- **SimConnect**: about 70 sim variables, the aircraft's identity, a
  frame-rate touchdown stream, airport facilities (gates) and L-vars (brake
  temperatures, the GSX gate, tyre wear).
- **Fenix**: its EFB gateway (`localhost:8083/fenix/failures/...`).
- **PMDG 737/777**: the SDK's CDU broadcast and key events through
  SimConnect, after the user accepts PMDG's EULA.
- **TechLog** (third party): its local API and catalogues, read-only by
  default; SimFleet steps aside when it runs.
- **SimBrief**: the pilot's OFPs (polled while the sim runs).
- **GSX Pro**: profiles from flightsim.to, receipts, the menu file, the
  remote API on the LAN.
- **Google Drive**: desktop OAuth with PKCE; one gzip JSON snapshot.
- **Supabase**: Crew VS (Realtime presence and results) for the two crew
  pilots only.
- **GitHub Releases**: the app's own updates.

## Security model

- Capabilities (`src-tauri/capabilities/`) list what each window may call;
  the main window gets the app commands, the OSD and notice windows almost
  nothing.
- The asset protocol starts with an empty scope; the backend grants each
  file the interface shows (photos, clips, documents).
- Secrets come from `src-tauri/secrets.local.toml` at build time and are
  never committed; account e-mails are compared as SHA-256 hashes.
- The updater only downloads installers hosted on GitHub.
- **Licence** (`licensing.rs`, `supabase/`): the app signs in with Google
  through Supabase Auth (PKCE, loopback on 127.0.0.1:47321) and asks the
  `license` Edge Function for a lease signed with Ed25519. Only the public
  key ships; the lease is bound to the PC (salted MachineGuid hash), lasts 7
  days offline and requires a fresh Google sign-in every 30 days. Without a
  valid lease the invoke handler in `lib.rs` refuses every command except
  `licensing::allowed_while_locked`. The schema (`licensing.*`, RLS, no
  client writes) and the function live in `supabase/`; admin SQL helpers are
  `licensing.set_status` and `licensing.release_devices`.

## Development

See `CLAUDE.md` for commands, the test environment and conventions, and
`CONTRIBUTING.md` for the contribution flow.

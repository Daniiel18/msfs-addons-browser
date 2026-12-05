# SimFleet — working notes for Claude

SimFleet is a Windows desktop companion for Microsoft Flight Simulator 2020 and
2024: an addon manager (catalogues, downloads, installs into Community) and a
flight companion (live flight tracking through SimConnect, FlightBook,
Hangar and Tech Log maintenance, airline economy, SimBrief, GSX, landing
videos). Tauri 2: a Rust backend (`src-tauri/`) and a React + TypeScript
frontend (`src/`).

The owner is Daniel Espinal (GitHub `Daniiel18`). Talk to him in Spanish.

`docs/ARCHITECTURE.md` maps the processes, data and subsystems.

## Ground rules

- **Language.** Code, comments, log messages, commit messages and technical
  docs are English. Everything the user reads is localized: the frontend uses
  `t("key")` with `src/lib/i18n/es.json` and `en.json` (add every key to
  both; their key sets must stay identical), the backend uses
  `crate::tr!("key")` with the table in `src-tauri/src/i18n.rs`. Never
  hard-code user-facing text, and never translate or drop existing UI text.
- **Commits.** Local identity `Daniel Espinal
  <48453022+Daniiel18@users.noreply.github.com>` (already in the repo's local
  config). No AI co-author trailers or "Generated with" lines. Never push,
  tag, publish a release, rewrite history or change repository visibility
  without the owner's explicit OK for that step.
- **Branches.** Work goes to `dev`; `main` changes only through a pull request
  from `dev`. No other long-lived branches.
- **The installed app is off limits.** Never stop, start or modify
  `B:\Program Files\SimFleet\simfleet.exe` or its `data` folder. Builds run
  in the test environment only (below).
- **Aircraft.** Never modify aircraft installation files or work around an
  aircraft's own failure system. The one file SimFleet edits in an aircraft's
  user folder is PMDG's `737_Options.ini` / `777_Options.ini`
  (`EnableCDUBroadcast`), only with the sim closed and with a backup.
- **TechLog and Bob Dispatcher.** Their licences forbid reverse engineering:
  use their documentation, settings files and observable behaviour only.
  Never send requests to a real TechLog instance (ports 7720, 7733, 7755)
  without the owner's OK.
- **Secrets** (`src-tauri/secrets.local.toml`, Google OAuth, OpenSky keys and
  activation code) never go into the repository.

## Layout

```
src/                       React frontend
  App.tsx, main.tsx        startup (splash tasks), views, global dialogs
  components/              views and dialogs (DashboardView, FlightBookView,
                           HangarView, EconomyView, SettingsModal, …)
  stores/                  Zustand stores
  lib/tauri.ts             the `api` object: every backend command (realApi)
                           plus an in-memory demo (demoApi) for the browser
  lib/types.ts             mirrors the backend's serde structs (camelCase)
  lib/i18n/{es,en}.json    UI texts
src-tauri/
  src/lib.rs               run(): plugins, AppState, init_state, background
                           tasks, the generate_handler! command list
  src/commands/            thin Tauri command layer
  src/*.rs                 domain modules (simconnect_watcher, flight_log,
                           mx/ for the Tech Log and live failures, techlog,
                           cloud_sync, ledger_sync, download/, install/, …)
  migrations/              SQLite migrations (sqlx), pinned in
                           src/db/migrations.lock
  resources/               bundled files (airports.csv is fetched at release)
scripts/build-release.ps1  clean release build (NSIS installer)
dev-safe.ps1               launches the test environment
```

## Commands

```powershell
npx tsc --noEmit -p .                         # frontend types
cd src-tauri; cargo test --lib                # backend tests (offline)
cd src-tauri; cargo check --all-targets       # warnings across every target
.\dev-safe.ps1                                # the app, in the test environment
.\dev-safe.ps1 -NoSimConnect                  # same, without a SimConnect client
```

Key parity: `node -e "const es=require('./src/lib/i18n/es.json'),en=require('./src/lib/i18n/en.json');console.log(Object.keys(es).length,Object.keys(en).length)"`.

Ignored tests need real installs (TechLog, VAS-ACARS) and are run by hand.

## Test environment

`dev-safe.ps1` sets `SIMFLEET_SAFE_MODE=1` and runs `npm run tauri dev`. It
runs next to the installed app and never shares its data: own data folder
(`%LOCALAPPDATA%\SimFleet-Pruebas\data`, marked with `ENTORNO_DE_PRUEBAS.txt`;
the installed app refuses that folder and vice versa), own WebView2 profile,
own Drive file (`msfs-addons-data.PRUEBAS.json`), Supabase `*_test` tables,
own autostart entry and clip folder. The Community folder, SimConnect and
Discord are shared on purpose.

Switches that make the test environment touch real things (all off by
default): `SIMFLEET_FAILURES_REAL` (live failures to the aircraft),
`SIMFLEET_REAL_SIM` (launch flow opens the sim), `SIMFLEET_ADRENALIN_REAL`,
`SIMFLEET_OPTIMIZER_REAL`, `SIMFLEET_CONTENT_REAL`. Fakes and redirections:
`SIMFLEET_COMMUNITY_DIR`, `SIMFLEET_LAUNCH_SIM_PROCESS`,
`SIMFLEET_PMDG_WORK_ROOT`, `SIMFLEET_FENIX_GATEWAY`, `SIMFLEET_FAKE_AIRCRAFT`,
`SIMFLEET_ADRENALIN_ROOT`, `SIMFLEET_OPTIMIZER_ROOT`, `SIMFLEET_CONTENT_ROOT`,
`SIMFLEET_TECHLOG_<WHO>_<DIR|PORT>` (a TechLog copy on another port),
`SIMFLEET_DISABLE_WATCHER` (no SimConnect client). `SIMFLEET_FORCE_UPDATE_CHECK`
lets a local build look for app updates.

## Things that are easy to get wrong

Backend:
- **Licence.** Release builds refuse every command until `licensing.rs`
  holds a valid signed lease (`allowed_while_locked` lists the exceptions).
  New commands need nothing; a command the licence screen or the splash calls
  before sign-in must be added to that list. The test environment (debug
  build) runs without a licence. Server side: `supabase/` (migrations and the
  `license` Edge Function), managed with `npx.cmd supabase@3.4.0 …` (linked to
  project `irdsvqxnomatntkwfmax`); `db query --remote -f <file>` applies SQL.
  The lease signing key is a Supabase secret, never in the repo.
- **Data folder.** `AppState.data_dir` is the only place for SimFleet's own
  files (portable `<exe>\data`, else `%LOCALAPPDATA%\SimFleet\data`; the test
  environment's own). Don't use `app.path().app_*_dir()`.
- **Settings table.** Read and write through `crate::settings_kv`: every
  write stamps `updated_at`, which the cross-PC ledger (`ledger_sync`) uses
  to keep the newest value of synced settings.
- **Registrations.** Compare with `airline_economy::normalize_reg`; TechLog
  airframe ids go through `techlog::airframe_reg` (it drops TechLog's
  `-<type>-<engine>` suffix).
- **Migrations.** Never edit one that has shipped. Add a new file and pin it
  in `src/db/migrations.lock`; `released_migrations_keep_their_text` prints
  the line to add.
- **User files outside the data folder** (GSX profiles, aircraft configs) are
  replaced only through `user_backup::copy_over`, which keeps the old copy.
- **MSFS running.** Uninstalling or moving a package is refused while the
  sim runs (its Community files are locked).
- **Asset protocol.** Its scope is empty: grant each file the webview shows
  with `app.asset_protocol_scope().allow_file(..)` when serving it. Landing
  videos go through `clip://` (`clip_protocol.rs`, same scope, larger range
  chunks); `clip_repair.rs` fixes clips whose first AAC packet is partial,
  which WebView2 can't decode.
- **Live failures** (`mx/failures.rs`): the ledger `mx_applied_failure` owns
  what SimFleet set (Failed, Degraded, Pulse, Pending); Pilot and Unsupported
  rows are never touched. Fenix goes through its EFB gateway; PMDG through
  the SDK's right CDU, which is borrowed only when free and given back to the
  page the pilot had. L-vars are read through SimConnect (`sim_lvars.rs`).
- **Logs.** `tracing` with a target per subsystem. Release builds log at
  info (debug only for `download` and `install`); interface errors arrive
  through the `ui_log` command (target `ui`).

Frontend:
- **Escape** goes through `useEscapeLayer(onClose, active)`
  (`src/lib/escapeLayers.ts`): only the top layer closes. Register every
  dialog, side panel and menu; fields that use Escape call `preventDefault()`.
- **Dialogs** carry `role="dialog" aria-modal="true"`; icon-only buttons get
  an `aria-label`.
- **Units and numbers.** Show measurements with `useUnits()`
  (`u.fmt.distance/altitude/speed/weight`); numbers use the app's grouping
  ("41,000"); dates follow the app language.
- **Desktop notices** go through `nativeNotify` (the backend honours the
  "Desktop notices" setting); app updates through the shared dialog
  (`useAppUpdateDialog`).
- **Uncaught errors** are written to the log (`src/lib/uiLog.ts`); use
  `uiLog` for failures worth a support trace, not for routine ones.

## Releasing

1. Bump the version in `package.json`, `src-tauri/tauri.conf.json` and
   `src-tauri/Cargo.toml` together (a mismatch once made the updater loop).
2. Add the `CHANGELOG.md` entry. If the release has highlights, replace the
   "What's new" notes (`FEATURES` and `WHATS_NEW_VERSION` in
   `src/components/WhatsNewModal.tsx`); otherwise leave them as they are.
3. Build with `scripts/build-release.ps1` (needs `secrets.local.toml`).
4. `scripts/publish-release.ps1` creates the draft in both public
   repositories: 9.2+ update from `Daniiel18/SimFleet`, 8.x–9.1 from
   `Daniiel18/msfs-addons-browser` (made public on 5 December 2026 for that).
   Publish both, or the older copies stay behind.
5. Tagging, pushing and publishing need the owner's explicit OK.

# SimFleet — source

SimFleet is a Windows desktop companion for Microsoft Flight Simulator 2020
and 2024: an addon manager (catalogues, in-app downloads, installs into the
right Community folder) and a flight companion (live tracking through
SimConnect, FlightBook, Hangar and Tech Log maintenance with live aircraft
failures, airline economy, SimBrief, GSX, landing videos).

This is the development repository. Installers, release notes and issue
reports live in the public repository:
**[github.com/Daniiel18/SimFleet](https://github.com/Daniiel18/SimFleet)**.

**Current version: 10.2.0** (fleet report for the owner's admin page,
NO-GO with queued TechLog fixes). Changes per version: [`CHANGELOG.md`](CHANGELOG.md).

## Build

Prerequisites: Node.js 20+, Rust 1.77+ (stable), the Tauri v2 prerequisites
(Microsoft Edge WebView2 and the MSVC build tools).

```powershell
npm install
npx tsc --noEmit -p .                     # frontend types
cd src-tauri; cargo test --lib; cd ..     # backend tests
.\dev-safe.ps1                            # the app, in the isolated test environment
powershell -File scripts\build-release.ps1   # release installer (NSIS)
```

`npm run dev` runs the interface alone in a browser, on sample data
(`demoApi` in `src/lib/tauri.ts`); nothing that touches the PC works there.

Release builds read their OAuth and API credentials from
`src-tauri/secrets.local.toml`, which is never committed.

Release builds also need a licence: they refuse every command until the
`license` Edge Function in `supabase/` returns a signed lease for a Google
account whose licence is active. The test environment (debug build) runs
without one.

## Documentation

- [`CLAUDE.md`](CLAUDE.md) — working rules, commands, the test environment,
  and the details that are easy to get wrong.
- [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) — processes, data and
  subsystems.
- [`CONTRIBUTING.md`](CONTRIBUTING.md), [`SECURITY.md`](SECURITY.md),
  [`CHANGELOG.md`](CHANGELOG.md).

## License & disclaimer

**Proprietary — All Rights Reserved.** © Daniel Espinal
([@Daniiel18](https://github.com/Daniiel18)). Not licensed for reuse,
redistribution or derivative works.

**Unofficial / not affiliated.** SimFleet is an independent project. It is not
affiliated with, endorsed by or associated with Microsoft, Asobo Studio, Xbox
Game Studios, FSDreamTeam / GSX, PMDG, Fenix, flightsim.to or any addon
developer. All trademarks belong to their respective owners.

# Changelog

All notable changes to SimFleet are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [11.0.2]

### Fixed
- **Signing out stays signed out**: right after signing out SimFleet sometimes went back to the home screen on its own, because a licence check already running saved the session again.
- **«state not managed … license_status» on start**: the licence was checked before the account's profile was ready. It now waits for it.
- **Each account has its own photo**: two accounts of the developer shared one pilot identity, so both showed the same photo. The identity now comes from your account on the server.

## [11.0.1]

### Fixed
- **Each account keeps its own data**: signing out and in with another account showed the previous pilot's flights, name, photo and friends. Now every account has its own profile on the PC (flights, FlightBook, Hangar and Tech Log, finances, settings, friends, photo and the interface's saved state). Signing in with another account restarts SimFleet in that account's profile; signing back in brings yours back. Nothing is deleted: the account that already had data on the PC keeps it where it was.
- **Pilot name from your account**: the name is read from the server on every start, so another account's name can never show.
- **One Drive backup per account**: two SimFleet accounts that use the same Google account no longer share a backup. Your first sync carries the existing backup over to your account's own file (the old one is left as it was).
- **Adding a friend crashed the interface** («cannot add presence callbacks»): fixed.
- **Confirmations now ask**: signing out, resetting settings, disconnecting Drive, deleting the cloud backup and deleting imported flights went ahead without showing «Are you sure?». They wait for your answer now.

### Added
- **Donate** button in the sidebar, above Report a problem.

## [11.0.0]

### Added
- **Crew VS between friends**: every pilot gets a friend code (Settings › Flights › Crew VS friends, or Friends on the pilot card). Add a friend by his code; once he accepts, you see each other's duels, photo and live flight on the In flight screen. Only friends see each other: the server enforces it, and each duel runs on a channel open only to the pair.
- **Friends panel**: a Friends button next to the notifications bell shows who is flying right now (route, aircraft, phase, altitude, speed, progress and arrival time) and everyone else's latest flight (route, aircraft, date, duration, landing and grade). Requests can be accepted and friends added from the same panel. The In flight screen now shows every friend flying at once, each with his aircraft, trace and card.
- **Your own pilot name**: the first time SimFleet starts after signing in it asks what to call you (left empty, your Google name) and shows «Captain <name>» on the pilot card, the home screen, the FlightBook and Crew VS. Change it any time from the pilot card or Settings › General; it is saved to your account, so every PC and a reinstall find it again.
- **Flight autosave** (#22): while a flight is in progress and the aircraft is airborne above a minimum height, SimFleet saves it through SimConnect every few minutes (10 min and 1,000 ft by default, both in Settings › Flights › Flight autosave). The last 3 saves of each flight are kept in SimFleet's data folder (with the PMDG panel state of the ones removed) and are deleted when the flight ends normally. No saves on the ground, while paused or during a replay. Settings has buttons for the saves folder and PMDG's PanelState folders, and «Open a .FLT…» loads any saved flight in the sim (copied first; MSFS 2024 files start where they were saved, not at the gate). Loading one of a flight's saves continues that flight: no false takeoff, landing or new flight while the sim rebuilds it.
- **Resume from an autosave**: the interrupted-flight notice lists the flight's saves with a Resume button each (and «Decide later», to open the sim first); the FlightBook shows an interrupted flight with its saves at the top; «In flight» shows when the current flight was last saved, with its saves a click away.
- **Report a problem** (#23), from the sidebar or the command palette: a bug, an idea or a comment, with a picture of SimFleet taken on opening, your own images (Ctrl+V pastes one) and, optionally, the logs. What you write, the version, the simulator and Windows become a public GitHub issue; the logs, the app context and the images go privately to the developer, with your Windows user name, e-mails, keys and tokens removed. What you wrote stays if you close the window without sending, until SimFleet closes. Without a connection the report is kept and sent later. The «My reports» tab lists what you sent, its state (open, in progress, completed) and the developer's answers; a new answer shows in the bell and as a desktop notice. Reports sent from the test environment are marked as tests and never reach GitHub.
- **Talk to the developer about your reports**: «My reports» shows each report as a conversation, and you can answer the developer from there (your messages are private, never on GitHub). When a report is marked completed, SimFleet asks whether you were satisfied (yes or not really, with an optional comment) from the report, the bell and a desktop notice. A new answer or a resolved report also plays a short chime, and SimFleet looks for them every few minutes instead of every half hour.
- **The sim stopped answering** (#11): when MSFS sends no data for 90 s during a flight and Windows marks it as not responding, SimFleet says so in minutes (it once took 80).
- **GSX turnaround, live** (#7): «In flight» shows each GSX service (deboarding, catering, refuelling, boarding, pushback, de-icing) as GSX reports it: available, requested, in progress (with passengers and cargo while boarding or deboarding), completed or bypassed. A completed catering, water or lavatory service reaches the Tech Log within seconds.
- **New AIRAC revision** (#12): when Navigraph publishes a new revision of the cycle you have installed (for example 2612 rev.1 → rev.3), the bell and Home say so, with its date. A new cycle still comes first.
- **Sign out** (#27) from Settings › General › Account or the pilot card: SimFleet goes back to the sign-in screen.
- **Real flights on or off**: Settings › Real flights has a switch (on by default) for the OpenSky real-flight data, and no activation code is asked any more.
- **Accelerated flights** (#32): a flight flown with the simulator's time acceleration is recorded like any other (before, it was taken for a replay and its phases froze) and the FlightBook marks it with the highest rate used (×4).
- **Baggage loaded by GSX** (#10) in the FlightBook flight detail: bags or ULDs and weight, hold by hold, from the departure's handling receipt.

### Changed
- **One Google sign-in for everything**: signing in to the licence goes straight to Google with SimFleet's own client (the account chooser names SimFleet instead of the server's address) and also connects Google Drive sync, with no second sign-in. Any pilot can sync, each with his own Drive.
- **Settings in nine groups** by what belongs together: General, Flights, Maintenance, Simulator, PC performance, Integrations, Data, Folders and space, and Help. Each group opens with a chip per section to jump to it.
- **A flight cut short by the sim closing** (#11) shows in the incomplete-flight notice right away instead of after 24 h. Reopening the sim where it was left still resumes it; anywhere else it stays incomplete.
- **Finances opens at once** (#8): it shows the last computed figures and recomputes behind them, with a discreet "Updating figures…" note.
- **Launch takes care of the aircraft** (#24): when the plan's aircraft is at another airport, Launch orders its transfer on its own and opens the sim without waiting for it; an aircraft whose real flights could move it is reserved first (only once). If either step fails, the sim is not launched and SimFleet says why.
- **Suspending or revoking a licence** reaches an open SimFleet at once instead of at the next check.
- **Reports follow GitHub**: an issue closed there marks your report completed, a reopened one puts it back in progress, and answering «not really» to a completed report reopens it.
- **With a flight in progress** the Launch button becomes "View the flight in progress" and opens In flight.

### Fixed
- **MSFS gates** (#31): every flight load gave a SimConnect DATA_ERROR and the MSFS parking spots (used at airports without a GSX profile) never loaded. Gate names now follow the SDK numbering.
- **«Deboarding» before departure** (#29): with engines running before pushback the phase said deboarding; it now says engine running, and deboarding only shows after a flight.
- **Aircraft type names** (#30) like «ATCCOM.ATC_NAME BOEING.0.text» show as «Boeing».
- **Flight phases** follow the app language.
- **Settings section shortcuts** scrolled the whole window and left an empty strip under the app; they now scroll only the settings panel, and opening Settings on a given group no longer falls back to General.
- **Long-haul tracks over the Pacific**: a flight crossing the 180° meridian (for example Tokyo to Calgary) drew its track, replay trail and Crew VS rival track the long way round the globe. Tracks and planned routes are now cut at the meridian, and the night shading no longer leaves a thin line along it.
- **SimBrief plans of new pilots**: the 357 flight-number rule (two pilots sharing one SimBrief account) applied to every pilot who was not the owner, so other pilots could lose their plans. It now applies only to that shared account.
- **Scenery map opened on an airport** (from In flight, the bell or the palette): it stayed on the world view and its GSX gates never appeared, so picking a gate zoomed in with no pin. A stale retry emptied the gates; the world framing no longer undoes the airport's.
- **Incomplete-flight map** (#26): when the notice opened with the window still hidden, its map stayed zoomed out with the world repeated. It now frames the track once the window shows.
- **A plan already flown came back** (#24): after the flight closed, Prepare flight and In flight offered the same SimBrief plan again (with a transfer from the destination). A plan with a closed flight on its route is no longer prepared.
- **"Revert to previous version" did nothing** (#25): it always looked for v8.4.1, which is no longer published. It now offers the newest published version older than yours and, when there is none, says so.

## [10.3.1]

### Fixed
- **Start-up loop.** If a licence re-check returned a non-OK answer while the app was open, SimFleet reloaded, re-checked, got the same answer and reloaded again — an endless loop at start-up. It now shows the licence screen in place instead of reloading, and recovers on its own when the next check is OK.

## [10.3.0]

### Added
- **Licence re-check and request.** SimFleet re-checks your licence with the server about every minute, so a change applies within a minute. If your licence does not let the app run, the lock screen has a "Request a licence" button that reaches the owner.
- **Duplicate a startup sequence:** a button in the sequence editor makes "Copy of …" with the same steps; its aircraft types are left empty (each type belongs to one sequence).

### Fixed
- **AMD Adrenalin took GSX for the sim.** GSX's Couatl inherits MSFS's Steam ID, so when Adrenalin restarted with the sim open it pointed the MSFS entry to `couatl64_MSFS2024.exe` and MSFS lost its graphics profile. Now:
  - Adrenalin is checked (and fixed and restarted if needed) right after the sim and GSX close, and before SimFleet's startup sequence opens the sim (a new "Check AMD Adrenalin" step).
  - Nothing is fixed, and Adrenalin is never restarted, while MSFS or GSX is open; "Check now" then only checks and says what will be fixed when the sim closes.
  - If it happens during a session, the hourly check notices it (without touching anything) and a desktop notice says so once: MSFS's graphics settings are not applied until the sim restarts. Tested: fixing it with GSX open does not hold, Adrenalin takes the Couatl again within a minute.
- **In flight after landing:** with the sim still open at the gate and the flight closed, the screen showed the next SimBrief plan from that airport as a flight in progress (its whole distance remaining). It now shows the finished flight.

## [10.2.1]

### Fixed
- **NO-GO with fixes queued:** when the fixes for a NO-GO aircraft are queued in TechLog (they wait until the sim opens), launching no longer warns; a notice says TechLog applies them when the sim opens.
- **"Fix" on an overdue check** (for example "Daily check overdue") is sent to TechLog as that check, which TechLog accepts; before, TechLog refused it ("Do the check on the Checks page") and the aircraft stayed NO-GO. Orders already queued are sent the same way.

## [10.2.0]

### Fixed
- **NO-GO with fixes queued:** when the fixes for a NO-GO aircraft are queued in TechLog (they wait until the sim opens), launching no longer warns; a notice says TechLog applies them when the sim opens.
- **"Fix" on an overdue check** (for example "Daily check overdue") is sent to TechLog as that check, which TechLog accepts; before, TechLog refused it ("Do the check on the Checks page") and the aircraft stayed NO-GO. Orders already queued are sent the same way.

## [10.1.0]

### Added
- **AMD Adrenalin: GPU performance tuning.** "Save my settings (MSFS and GPU)" also saves the card's Performance › Tuning (minimum and maximum frequency, voltage, power limit, VRAM, fan curve and Zero RPM), and every check puts it back if Adrenalin loses it (for example after "Default performance tuning settings have been restored"). It goes through AMD's own API and is applied live, without closing Adrenalin.

- **Recommended GPU tuning for any AMD card.** When SimFleet finds an AMD card with manual tuning on factory values and no tuning saved, it asks once whether to apply a cautious tuning based on the community's guides: 50 mV less voltage (an offset on the RX 9000), the power limit at its maximum, a fan curve that cools earlier (35 °C 25 %, 50 °C 35 %, 60 °C 48 %, 70 °C 65 %, 82 °C 85 %) with Zero RPM off; clocks and VRAM stay at factory. Every value is kept within the driver's limits for that card. "Not now" asks again next time; "Don't ask again" is remembered on that PC.
- **Fans first.** The fan curve is set before voltage and power, since a fan change through AMD's API can reset the rest of the tuning.
- **GPU crash guard.** A tuning that Adrenalin keeps losing is not put back blindly: the recommended one gets 25 mV more after its first loss and is left at factory after the second; your own tuning is paused after three losses in 7 days (power cuts reset it too). A desktop notice says so, and saving again resumes it.

### Changed
- **GPU tuning is only put back when Adrenalin lost it** (the card is back at factory values). A change you make in Adrenalin on purpose is left alone, with a note to save it.
- **AMD Adrenalin and driver updates:** nothing is touched while the AMD driver is being installed. If the new driver kept your MSFS settings they are recorded with it instead of warning every hour; if it changed them, it says so once. The GPU tuning is checked against the new driver's limits and only a value outside them is skipped.

## [10.0.0]

### Added
- **Licence and Google sign-in:** SimFleet now starts with a sign-in with your Google account. A new account waits until its licence is activated; each licence works on one PC and keeps working up to 7 days without internet, and asks you to sign in again every 30 days. Signing out frees the PC. The licence is checked by the server and signed, so it cannot be edited on the PC.
- **GSX services in the Tech Log:** potable water, lavatory service and catering that GSX performs fill the water, empty the waste and load the catering of the aircraft in SimFleet's Tech Log, about a minute after GSX bills them. They are not charged twice: Finances charges GSX's receipt.
- **AIRAC revision and add-ons:** the installed cycle shows its revision ("2612 rev.1"), and the bell, the Home and the pre-flight check warn when an add-on's navdata (PMDG, Fenix, iFly, Active Sky…) is still on an older cycle.

### Changed
- **NO-GO aircraft:** launching one asks instead of refusing. You see why it is NO-GO and can launch anyway or open its maintenance.
- **Wide windows:** installed add-ons show up to 7 columns, the catalogue grows to the window, Settings keeps a readable width, the Hangar fleet list fills its panel at any size and the FlightBook airline bar shows when there are more airlines.
- **Optimizer:** with OptiScaler installed, the card name it shows MSFS (an RTX 4090) is explained instead of warned about.

### Fixed
- **Landing videos stayed black** inside SimFleet while Windows' player showed them. Clips whose audio track started with a partial packet are fixed on their own (only their index is rewritten, and the old one is kept), and a clip that can't play shows a message and "Open in player".
- A clip recorded while the sim hung (no picture) is no longer kept.
- **A straight amber line** from far away (MSFS's menu airport) to the gate appeared on the In flight map at the start of a flight.
- The Home's recent flights listed a flight left open by a sim crash, which looked like a deleted flight coming back.

### Security
- **Windows Hello and the Windows password lock were removed;** access now depends on your Google account and your licence.
- Crew VS, avatars and the live crew channels will answer only signed-in users with an active licence.

## [9.2.0]

### Added
- **Failures in the aircraft:** failures from SimFleet's Tech Log are applied live in the Fenix A319/A320/A321 (through its EFB) and in the PMDG 737 NG and 777 (through PMDG's SDK and the right CDU), and clear when repaired. SimFleet borrows the right CDU only when it is free (powered, empty scratchpad, no pending route change) and gives it back on the page you had. Failures you set yourself are never touched, and an arming condition you set on a Fenix failure is kept. Settings shows why failures are not applied yet when the CDU is busy.
- **Landing videos:** Hangar clips show thumbnails and play inside SimFleet, also from the airport card; deleting one asks first.
- **AMD Adrenalin kept in check** (Settings › Flight & sim): every hour SimFleet checks Adrenalin's MSFS entry, statistics, microphone and your saved graphics profile, and restores the profile if it resets. Windows asks once for permission, only to close Adrenalin's protected service.
- **Ctrl+K** can open the In flight screen.

### Changed
- **Updates** come from the new public releases repository (github.com/Daniiel18/SimFleet) and are installed only when the installer matches the SHA-256 checksum GitHub publishes for it. The bell installs updates inside the app.
- **TechLog 2.1:** the FlyByWire A32NX, BlueBird 757 and iFly 737 MAX use their own parts catalogue and prices instead of the Fenix ones, wear rates follow each aircraft's TechLog setting, and the TechLog port is read from its own settings.
- **No MobiFlight module needed:** A32NX brake temperatures, the GSX gate and A350 tyre wear are read straight from the sim, and SimFleet no longer interferes with MobiFlight Connector.
- **Units everywhere:** the Hangar, the Tech Log flight views, the FlightBook readouts, the airport card and Finance show distances, altitudes, speeds, weights and landing rates in your units. Numbers use one format across the app and dates follow the app language.
- **Messages in your language:** the tray menu, download, add-on health, OpenSky, SimBrief and TechLog errors and the Community inventory export were always in Spanish; they now follow the app language.
- **Escape** closes only the window on top.
- **"What's new"** appears once after an update, never on a fresh install.
- Airport photos are kept in SimFleet's data folder, so a portable install keeps everything together.
- Smaller logs: only downloads and installs log in detail, and the newest 200 flight reports are kept.

### Fixed
- Settings showed errors in the green success banner.
- "Look for app updates" and "Desktop notices" had no effect.
- Uninstalling or moving a package while MSFS was running could leave it half deleted; it now waits until the sim is closed.
- Installing a GSX profile or an aircraft configuration replaced yours without a copy; the old file is now saved in SimFleet's backups first.
- PMDG aircraft from the Marketplace or the Microsoft Store: their licence acceptance and settings folder are now found.

### Security
- Only the two crew accounts get a crew identity; any other installation is a guest, with no live position sharing, Crew VS or cloud avatar.
- Commands the interface never used were removed, and the app's access to local files is granted file by file.

### Removed
- The browser demo on GitHub Pages, the start-view setting and the Hangar filter button (neither did anything).

## [9.1.0]

### Changed
- **Flight detail modal redesigned:** two-column glass layout (route + times on the left, aircraft on the right), dotted guide lines, inline metric chips for peak altitude/speed, landing rate and brakes, gradient timeline with glowing dots.
- **TechLog card compact mode:** above the FlightBook map the Tech Log card now shows only a single header line (score, warning count, wear count) instead of listing every warning and wear item. Click it to open the full report in the Hangar.
- **TechLog card chips:** in the checklist panel, warnings display phase chips (TAXI, CLIMB, LANDING) and wear items render as compact chips instead of a long text line.
- **Clickable registration:** the aircraft registration in the flight summary card (on the map overlay) is now a link that navigates to the Hangar.
- **DetailModal compact prop:** the modal can now shrink to fit its content instead of using a fixed height.

## [8.4.1]

### Fixed
- If flightsim.to didn't load when SimFleet checked your account for updates, the hidden window used for that check stayed open until you closed SimFleet.
- Small code cleanups from a full review of 8.4.0 (no other visible changes).

## [8.4.0]

### Added
- **Airport card with tabs:** Summary · Runways · Gates. Runways show length, width, surface and lighting (from OurAirports, downloaded once and refreshed monthly); Gates list the GSX gates, parkings and helipads. Click a runway or gate to zoom the map in on it with satellite imagery, then "Back to routes". Real airport photos (no logos, maps or diagrams), with a satellite view when there's none, and photos preloaded so the card opens instantly.
- **FlightBook airline filter on the map:** with an airline selected, the airport card only counts your flights with that airline (departures, arrivals, passengers, money spent, best landing, top gate, aircraft parked) and the airports you never flew with it are dimmed and can't be clicked.
- **GSX gates by airline:** gates assigned to an airline in the GSX profile show its logo. Without a filter you get one chip per airline (plus "Unassigned"); with the FlightBook filter you see that airline's gates and the free ones, or — when the profile assigns none — the gates you actually used with it. Same chips on the Scenery map, which also filters the pins.
- **Visual Tech Log in the Hangar:** an aircraft drawing with where each fault is, engine cards with EGT gauge and section cut-away, wheels and brakes, and a systems grid with the same actions as before. The "SimFleet Tech Log" box in the FlightBook opens it. Own drawings for each family (narrowbody, 737, widebody, quad, regional, turboprop).
- **Interactive Hangar dashboards:** tap an aircraft type, airline, destination or region (the radar's countries and dots) to open a detail card with KPIs, breakdowns and recent flights, with shortcuts to Finances and to the airport on the map.
- **AeroHub filters** (All · Planes · Helicopters · Sceneries · Utilities) and **"What's new" in the catalogs:** Home and Pre-flight now also list what's new on AeroHub and Simplaza since your last visit.
- **flightsim.to updates from your account:** if you're signed in to flightsim.to, SimFleet reads your downloads list (at startup and every 6 hours) and shows the updates of what you have installed, GSX profiles included.
- **Pause and resume downloads**, also after closing SimFleet (torrents, direct downloads and those that go through the browser). Redesigned Downloads panel with thumbnails, "In progress" and a collapsible history.

### Changed
- **Landing clips are now the last 30 seconds before touchdown and up to 10 seconds after**, instead of the whole approach. The approach is still recorded and then trimmed to the exact frame with Windows' own encoder (no quality loss you can see); if trimming ever fails, the full recording is kept.
- **The clip list no longer sits next to your videos:** it moved to SimFleet's data folder (your existing clips and favorites move over automatically), and the recording in progress is kept in a hidden folder until it becomes a clip.
- **Redesigned bell:** a side panel like Downloads, with cards grouped by Pending, Updates, Fleet & flights and Suggestions; addon updates show the first 3 and "See all N updates". At startup a small bubble under the bell replaces the panel opening by itself.

### Fixed
- "See on the map" from the Hangar only moved the camera and didn't show the airport.
- Filtering by an airline whose routes cross the antimeridian (e.g. Seattle–Tokyo) zoomed out to a world view centred on Africa.
- VaultDrop links that expired or failed showed a blank page; now SimFleet tells you what the host said.
- The flightsim.to tab went blank while a window or menu was open on top of it; it now keeps showing the page behind.
- In the clip list, clips without a landing rate were listed before the best landings.

## [8.3.3]

### Added
- **Pending updates window.** The "Addon updates" notice and the Updates card on Home open a window with every addon that has a new version, as cards like the ones in Explore: the catalog image, where it comes from and "Update vX → vY". Click one to go straight to its card in its catalog (SceneryAddons, Simplaza or AeroHub) or to its page in the flightsim.to tab. You can also ignore that version, see a scenery on the map, or update everything with the wizard.
- **AeroHub updates without opening its catalog:** at startup SimFleet reads AeroHub's listing (at most every 12 hours) and compares the versions with what you have installed.
- **flightsim.to updates** count on Home and appear in the window too. They open in Explore's flightsim.to tab (also from the bell) instead of a separate window.
- **Airport card on the FlightBook map:** hover an airport to see its name; click it for your departures and arrivals, passengers, what you spent there (GSX services, fuel, landing fees), your best and average landing (with its clip), the aircraft parked there, top gate and route, last visit and a photo.
- **PMDG 777 with PMDG TechLog 0.2:** each aircraft uses its own TechLog catalog (the 777 has its own parts, MEL and limits) and widebody prices for parts and checks.
- **Cloud sync carries maintenance, finances and deletions** between your PCs: each aircraft's Tech Log state (the latest change wins), maintenance and GSX charges, airline policies, ferries and reservations. A flight deleted on one PC is deleted on the others, and comes back everywhere if you import it again.

### Changed
- **Real maintenance prices** for A320 and 737 parts (exchange/overhauled price plus removal and installation), consumables and checks, with the labor rate of the region where the aircraft is (North America, Europe and Oceania 110 USD/h; Asia and the Middle East 95; Latin America and Africa 85). Past TechLog and Tech Log charges are recalculated once.
- **GSX is charged per service:** each line of a GSX receipt goes to the flight it belongs to (deboarding to the arriving flight; boarding, pushback, catering and fuel to the departing one; taxes pro rata). Only the last attempt before takeoff and the first after landing count. Fuel is charged at the GSX price per kg for the fuel burned, and TechLog servicing that GSX already billed is not charged twice.
- **Deleting a flight undoes everything it caused:** its P&L, GSX charges, automatic ferry and its Tech Log effects (wear, defects, records), here and in the cloud.
- **Fenix/PMDG TechLog orders wait for the aircraft:** an order (fix, service, defer…) is queued until that aircraft is loaded in the sim and parked, and work still running in TechLog isn't charged until it's done.
- **A requested ferry arrives in 5 minutes**, with a live countdown in Pre-flight and the Hangar. It still costs the full trip.
- Engine oil quantities follow Fenix TechLog 2.2.1.

### Fixed
- **Livery downloads from flightsim.to no longer pause when you close its window:** SimFleet downloads the file itself.
- Updates weren't detected when the installed version has a two-digit year (ChasePlane 26.33.5 vs 2026.39.1.16), and versions with four numbers are now compared number by number.
- The PMDG 777F wasn't matched with AeroHub's "777-Freighter" (whose card showed as the 777-200ER), and the 777-200LR opened the 777-200ER's card.
- Clicking an update in the bell searched by keyword and could show many results; "Update all" didn't find AeroHub addons.
- Opening a result from the bell or Ctrl+K while Explore was on flightsim.to left it hidden behind the page.
- "View on map" showed for aircraft and utilities; now it's only for sceneries.
- The bell stayed empty when browsing a catalog found new updates.

## [8.3.2]

### Added
- **Cabin page from Fenix TechLog 2.1** in the Hangar maintenance tab, for the Fenix loaded in the sim: water and waste (with the pre-select mark), doors and slides, lavatories, cabin temperature and pressure, lights and signs. You can also set the water pre-select (0–100 % in 25 % steps) and the cabin lights from SimFleet.
- **Fenix readings from Fenix TechLog 2.2** in the Hangar, live and read only: engine oil, engines (vibration, EPR, N1 limits), hydraulics and electrical/air. Checked against Fenix TechLog 2.1.2 and 2.2.0: everything else keeps working as before.
- **SimFleet's own desktop notices.** Notices outside the app (download ready, installed…) now use SimFleet's design in a corner of the screen, above the sim and without taking the focus, instead of Windows notifications (which showed as "PowerShell" in some builds).

### Changed
- **The Tech Log speaks Spanish.** With the app in Spanish, flight events, wear, summaries, part and system names, defect and MEL titles, checks, alerts and action messages from SimFleet's Tech Log and from Fenix/PMDG TechLog are shown in Spanish, also for flights already logged. Long MEL procedures and finding texts stay in English.
- **FlightBook:** the flight list is narrower (300 → 240 px) with two lines per flight, so the map gets more room and more flights fit.
- With Fenix TechLog 2.2 the Fenix keeps the engine oil level, so the Hangar shows "Kept by the Fenix" instead of a Fill button.

### Fixed
- **Landing recordings were never saved** since 8.0 when the clips folder didn't exist (a new PC, or the folder was deleted): the recording failed silently and the log only said "no frames". SimFleet now creates the folder. If the folder you chose isn't available (a disconnected disk, for example), the landing is recorded in Windows' Videos › SimFleet Landings and SimFleet tells you so. The Best Landings list shows clips from both folders.
- If a recording fails for any other reason, SimFleet now shows the real reason in a notice instead of failing silently.
- The landing video is no longer lost when the audio device runs at a rate the encoder doesn't accept (96/192 kHz): the audio is resampled to 48 kHz, or the clip is saved without audio.
- Maintenance notices in the bell (and "Ready to fly?") stayed after fixing or servicing an aircraft until SimFleet was restarted.
- In-app notices were hidden behind flightsim.to while it was open in Explore (e.g. when a download started): they now also show on top, in the corner of the SimFleet window.

## [8.3.1]

### Changed
- **Balance history moves with every flight:** each of your flights is a point and real operations show hour by hour (each hour's flights minus its share of the fixed costs). Aircraft purchases appear as red dots and no longer flatten the curve; the axis shows the change from the starting value.
- **Airline cards show the totals:** total flights (yours + real), passengers carried (from your SimBrief OFP on your flights, estimated by aircraft size on real ones) and, for cargo airlines, tonnes of cargo instead of passengers. Mixed airlines show both.
- **Cargo is decided per flight:** freighters (777F, 747-8F, MD-11F, converted 737s…), cargo airlines, or flights carrying cargo with three people or fewer on board. A freighter carries at most 3 people (jumpseats).

### Fixed
- Airlines with a single cargo flight (e.g. Korean Air with a 777F) were treated as cargo airlines, which priced all their real flights as freighters.
- After closing SimFleet to the tray, clicking the tray icon didn't bring it back once flightsim.to had been opened.

## [8.3.0]

### Added
- **AeroHub (aerohub.st) as a source** in Explore and search: MSFS add-ons with their VaultDrop/ModsFire links, multi-part downloads merged into one, and the install notes on the card.
- **Installers, apps and navdata** (anything that doesn't go to Community) are extracted into a folder you choose and opened in Explorer. Mixed archives install the Community packages and offer the rest. Works for every source and for drag & drop.
- **The Downloads panel follows every hoster download:** waiting, progress, processing, ready, installed or saved, failed and cancelled. Windows tells you when a download is ready, an "about to start" hint appears while the server prepares the file, and interrupted downloads resume on their own.
- **Crew VS:** finished duels show the max altitude, max ground speed and distance of both pilots.
- **Aircraft location and ferry flights:** each aircraft is where it last landed (shown in the Hangar). When your OFP departs from another airport, "Ready to fly?" offers a ferry that takes the real flight time and is charged to the airline in Finances (cancellable before it arrives). Flying anyway charges the ferry when the flight closes, only for flights from this version on.
- **Real airline operations (OpenSky):** after entering the activation code in Settings › Real flights, the airlines in Finances operate on their own with the real flights OpenSky saw (complete UTC days), priced like your flights, plus fleet fixed costs. A "Real operations" card and one balance-curve point per day show it. Nothing goes to the FlightBook.
- **Real fleets:** Finances › airline › new Fleet tab with the aircraft seen flying for that airline in the last 30 days plus yours (registration, type, flights, last landing).
- **Your aircraft fly on their own:** aircraft from your FlightBook, Fenix/PMDG TechLog and installed liveries move with their real flights (their maintenance is never touched). "Ready to fly?" tells you when the real aircraft is flying right now and lets you reserve it so it stays with you after it lands.

### Changed
- flightsim.to downloads go to the Downloads panel without blocking the page, and the flightsim.to toolbar is gone (reload button in the Explore header).
- In-app notifications use a single style; the install results panel and the "Installed" screen became regular notifications.
- Cancelling or failing the install of an internal download deletes its temporary files right away.

### Fixed
- GSX receipts are read again (GSX now bills in local currency with a USD equivalent); past flights are recalculated.
- With minimize to tray on, closing a download window no longer leaves it running hidden.
- Windows Hello unlock failing while flightsim.to was open, and sidebar tooltips hidden behind flightsim.to.
- Accented and special characters (e.g. "°") in Fenix/PMDG TechLog catalogs. Checked against Fenix TechLog 2.0.1.

## [8.2.0]

### Added
- **New FlightBook evaluation rules:** stabilized approach from 1,000 ft, stable speed below 500 ft, no bounce on touchdown, touchdown under 1.6 G, no exceedances recorded by the Tech Log and dispatched without NO-GO items.
- **The evaluation explains itself:** each missed item shows what was measured (e.g. "max IAS 273 kt") and each skipped one says why (e.g. "this aircraft doesn't pass its transponder code to the sim").
- **Tech Log note in the evaluation:** the flight's Fenix/PMDG TechLog or SimFleet Tech Log score and events appear at the top of the evaluation.

### Changed
- Your past flights are re-evaluated once with the new rules after updating.

### Fixed
- "Parking brake applied" failing on every FlyByWire and FSLabs flight (they don't pass the parking brake to the sim). New FlyByWire flights read the aircraft's own parking brake lever.
- "Parking brake applied" failing when the brake was released at the gate for the GSX pushback.
- "≤ 250 kt below 10,000 ft" and "Landing lights used" now use altitude above sea level, so approaches into high airports (Bogotá, Lhasa…) are no longer penalised above 10,000 ft.
- "Landing gear deployed" is checked from 1,000 ft above the runway instead of 1,800 ft.
- "Landing lights turned off" gives a minute to vacate the runway; taxi speed allows 2 kt of margin; the transponder rule no longer fails on the iFly 737, which doesn't publish its code.
- G-force spikes from the sim (e.g. 9 G when loading) no longer fail the G-force rules.

## [8.1.1]

### Fixed
- Clicking a maintenance alert (or "View maintenance" in "Ready to fly?") for an aircraft that is in Fenix or PMDG TechLog but was never flown with SimFleet now opens that aircraft's maintenance. These aircraft now appear in the Hangar fleet, marked "TechLog only", instead of the Hangar staying on the fleet overview.
- After updating, the taskbar and tray now show the new SimFleet logo: the installer refreshes Windows' icon cache, which kept showing the old icon.

## [8.1.0]

### Added
- **Fenix TechLog and PMDG TechLog in SimFleet.** If you use them, the Hangar shows their maintenance (GO / MEL / NO-GO, open and deferred defects, worn parts, consumables and checks), FlightBook shows each flight's TechLog score and events, and what TechLog does is charged in Finance at the airline's maintenance level. TechLog stays in charge: SimFleet reads it and sends it your orders.
- **Orders from SimFleet, even with TechLog closed.** Fix, defer, replace, service or do a check from the Hangar: if TechLog is closed, SimFleet opens it (minimised) and picks the aircraft. If the sim has another aircraft loaded, the order waits in a queue and is applied by itself when you load that one.
- **SimFleet Tech Log for every other aircraft** (iFly 737, PMDG 777, iniBuilds, FlyByWire and the rest): parts that wear with use, defects and the MEL, checks, and landings and exceedances recorded in flight. Record-only: nothing is ever set in the aircraft.
- **"Ready to fly?" checks maintenance.** A NO-GO aircraft gets a warning with a shortcut to its maintenance; departing anyway marks the flight with a dispatch violation.
- **Airline night maintenance.** With the Premium maintenance level, the airline does the pending work of SimFleet Tech Log aircraft every night.
- **Wear rate setting** (×1 realistic to ×5 demanding) in Settings › Flight & sim › Maintenance.
- **GSX gates and parking on the Scenery map.** Zoom in on an airport with a GSX profile to see its stands as pins, and pick one in the airport card.
- **flightsim.to inside Explore**, next to SceneryAddons and Simplaza.
- **New SimFleet logo** for the window, taskbar, tray and installer.

### Changed
- The Hangar's overall condition, Performance, History, Documents, the aircraft report and Finance maintenance now come from each aircraft's Tech Log. The old component wear system and its estimated reports are gone.
- Maintenance alerts in the notification bell come from the Tech Log and open the aircraft's maintenance.
- MSFS 2020 with Fenix TechLog 1.3.0: brake temperatures are worked out from the braking when the sim gives none, and a button opens TechLog's page (MSFS 2020 has no EFB).

### Fixed
- Clicking a recent flight on Home now focuses that flight in FlightBook.

## [8.0.0]

### Added
- **Brand-new interface.** Compact collapsible sidebar, a single top bar with Ctrl+K search, a modern dark theme with a teal accent (light theme kept and polished) and the bundled Inter font. Every screen and ~40 modals and panels were redesigned on the same design tokens.
- **New Home.** Welcome hero with your current, next or last flight — now with a photo of the aircraft in your SimBrief plan behind it — plus quick actions, KPIs, recent flights and a notices panel.
- **Startup lock.** SimFleet asks you to confirm it's you before opening: Windows Hello (PIN, fingerprint or face) or, as a fallback, your Windows account password. SimFleet never sees or stores your password.
- **Install queue.** A new drop or download no longer replaces the install dialog that is already open — it waits its turn. Clicking outside the dialog, pressing Escape or choosing "Later" keeps the install as pending in Notifications, with **Install** (no dialog) and **Cancel** buttons; click the card to reopen the dialog.
- **"Not mine" button** for SimBrief plans on Home and on the live map, for shared SimBrief accounts.
- **Edit flight number and callsign** of a FlightBook flight (the callsign also updates the flight's airline).
- New splash screen in the new style.
- Explore: card grid with a Download menu. Installed: new List view. FlightBook: flight details dock as a right column and year tabs. Hangar: aircraft KPI strip. Finance: global summary and cost breakdown.

### Changed
- Settings now opens as its own screen inside the app instead of a modal.
- The "Hide" list buttons were removed from FlightBook and Scenery map.
- SimBrief plans on a shared account are told apart reliably: the owner rule now applies across the whole app (with your Drive email = your plans; without it = the plans marked 357), and a plan must depart from the airport you're at, or where your open flight started, before it's used for live tracking.
- AIRAC now reads the real installed cycle from the Navigraph manifests and re-checks at local midnight.
- Simplaza is available again in MSFS 2024 mode; Skybound is hidden while the site is down.

### Fixed
- Someone else's SimBrief plan from a shared account no longer shows up as your live route in FlightBook (the latest plan of the account was being used even when it wasn't yours).
- Google Drive sync: "UNIQUE constraint" failure when downloading the snapshot, and sign-in with the renewed OAuth client.
- Map tiles showing "API key required".
- Mixdrop / Cloudflare Turnstile "Verification failed" on download pages.
- Share card rounded corners and text layout; FlightBook night overlay kept in sync with the world clock.
- Light theme: hover tints and borders no longer stick.

## [7.4.1]

### Fixed
- **Update loop.** The "new version available" prompt kept reappearing on every launch even after installing. Two root causes: (1) the crate version in `Cargo.toml` was not bumped in 7.4.0, so the app reported itself as 7.3.0 and never matched the published release; (2) locally-built binaries (run from `target/`) were offered a GitHub update the installer cannot apply. Now all version files are kept in sync, local/development builds no longer check for updates, and the startup "Skip" persists per version.

## [7.4.0]

### Added
- Native Windows desktop notifications: when a download finishes or fails while SimFleet is minimized to the tray, an alert surfaces in the Windows Action Center — so you can keep flying and still know when your addon is ready.
- Addon Health Center on the dashboard: sim-compatibility checks (flags 2024-built addons sitting in a 2020 Community folder), orphaned-livery detection, and leftover-artifact cleanup, each with one-click fix/move/remove actions. This release also ships the previously local-only 7.3.0 Health Center work.
- Public browser demo of the UI (downloads and installs disabled by design).

### Changed
- Overhauled the README and repository documentation.

## [7.2.0]

### Added
- Per-aircraft "Get Liveries" button that opens matching liveries on flightsim.to, backed by a verified slug mapping (`liveryslugs.ts`).
- Livery download tracking for update checks.
- MSFS 2020/2024 compatibility handling on install so archives target the correct simulator.
- Per-simulator scenery re-optimize.

### Changed
- Aircraft classification now keys off flight-model presence, correctly detecting encrypted study-level aircraft (PMDG, Fenix).
- Improved scenery ICAO extraction, including GSX profile lookups.

### Fixed
- AIRAC cycle now uses the local date.

## [7.1.0]

### Added
- Automatic torrent-to-mirror download recovery when a torrent has no seeds.
- Automatic cleanup of stale build artifacts.

### Changed
- Large internationalization (i18n) cleanup across the UI.

## [7.0.0]

### Added
- Achievements system with tiered medal badges derived from your flight history.
- Discord Rich Presence (optional, off by default).
- flightsim.to update center in the Addons section.

## Earlier

For 6.x and older history, see the [GitHub Releases](https://github.com/Daniiel18/msfs-addons-browser/releases).

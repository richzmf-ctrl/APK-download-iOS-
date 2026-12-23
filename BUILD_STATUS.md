# Build status: V0.1.0 — THE BEGINNING

As of 23 December 2026. Only results that were actually observed are listed as passed.

## Completed

- **Hosting engine (Windows, Rust):** installs, runs, stops, updates, duplicates, archives and deletes genuine servers; two at a time;
  crash and restart recovery; version and Java management; backups; files; content; roles, audit log, pairing, TLS.
- **WorldVision:** reads world files from 1.12 to 26.4.1 without a plugin or mod; 2D tiles, 3D meshes, globe; Nether, End and custom dimensions.
- **iPhone app (SwiftUI):** pairing, dashboard, server wizard, control panel, console, charts, players, applications, backups, files,
  content, network help, map (2D, 3D, globe), activity, devices, audit log, engine settings, external servers.
- **Distribution:** unsigned IPA, Windows installer, portable ZIP, service, uninstaller, all built by GitHub Actions.

## Acceptance tests

| # | Test | Result |
|---|---|---|
| 1, 2, 3 | Two genuine Vanilla servers created and running together | **Passed** (26.4.1 and 1.12.2) |
| 4 | Real Minecraft clients join both servers | **Partly.** Protocol test clients joined Vanilla 1.21.4, Vanilla 26.4.1 and Fabric 26.4.1 after being whitelisted, with online mode switched off for the test only. No official client with an account has been used |
| 5, 6 | Servers stay online when the app is in the background or closed | **Not tested with an iPhone.** Servers kept running with no client connected at all |
| 7 | Engine restart and crash recovery | **Passed** |
| 8, 9, 10 | 1.12.2, 26.4.1 and versions between | **Passed**, see [compatibility](documentation/COMPATIBILITY.md) |
| 11, 12, 13 | Paper, Fabric, Forge, NeoForge | **Passed** |
| 14, 17, 18 | Real terrain, changed chunk, Nether | **Passed** |
| 15 | Live player position | **Passed** on 1.21.4 and 26.4.1 with the test clients |
| 16 | Skin head | **Passed** in the engine; not yet seen on the map with a real player |
| 19, 20 | Backup and restore; servers independent | **Passed** |
| 21 | Player from another network | **Not tested** |
| 22 | Authentication and roles | **Passed** |
| 23 | Low memory; low storage | Low memory **passed**; low storage **not tested** |
| 24 | Installation artifacts | **Passed**: IPA (unsigned), Windows installer and portable ZIP |

The Windows installer, service under a restricted account, service restart and uninstaller passed on a Windows runner.

## Known limitations

- **The IPA is unsigned.** No Apple signing credentials were available. See [INSTALL-IOS](documentation/INSTALL-IOS.md).
- The app has not been run on a physical iPhone. In the iPhone simulator it paired with a real engine, stayed paired after a
  relaunch, and showed a genuine 1.21.11 world in 2D, 3D and on the globe; its 10 automated tests pass.
- Background alerts depend on when iOS lets the app refresh; there is no remote push service.
- The engine can't turn CPU priority into a hard guarantee, and priority only applies on Windows.
- 3D terrain draws whole cubes in average colours, without textures; stairs, fences and similar shapes are simplified.
- Terrain on the map is as current as the last world save. Recent Minecraft versions generate almost no terrain before a player joins.
- 1.12.x has no safe live-position command; the last saved position is shown and labelled.
- Windows files aren't code-signed, so SmartScreen warns.

## Not implemented

- SFTP connections to external servers.
- Live Activities.
- Remote push notifications.
- Hosting on the iPhone itself: measured as unplayable without JIT; untested with it ([details](documentation/IPHONE-HOSTING.md)).
- Public map links without signing in; players choosing their own map visibility.
- Automatic Playit.gg setup. The app explains the steps instead.

## Missing dependencies

Apple signing certificate and provisioning profile; a CurseForge API key (personal, optional).

## Build

See [README](README.md). GitHub Actions: *Hosting engine* and *iOS app (IPA)*.

## Remaining work

1. Install on an iPhone and test pairing, the camera and Local Network permission.
2. Join with official Minecraft accounts, from inside and outside the home network.
3. Run both servers for days on the target OptiPlex and measure.
4. The items under "Not implemented".

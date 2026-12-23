# Architecture

```
 iPhone app (SwiftUI)                         Hosting computer (Windows 10/11 x64)
 ┌───────────────────┐  HTTPS + WebSocket    ┌──────────────────────────────────────────┐
 │ Store ← API       │  port 8443, pinned    │ zmf-engine (Rust, Windows service)       │
 │ 2D / 3D / globe   │◄────certificate──────►│  api → app → Java process × 2 (max)      │
 │ Keychain token    │  bearer token + role  │        ├ worldvision  (reads .mca files) │
 └───────────────────┘                       │        ├ backup, content, player-tracking│
                                             │        └ SQLite: tokens, events, audit   │
 Minecraft players ──── game port only ─────►│  server.jar  (25565, 25566, …)           │
 Applicants ─────────── optional port 8765 ─►│  application form, nothing else          │
                                             └──────────────────────────────────────────┘
```

The servers are child processes of the engine. The phone is only a remote control: closing, locking
or losing it changes nothing on the computer.

| Folder | Contents |
|---|---|
| `apps/ios` | SwiftUI app and unit tests. No third-party packages. |
| `apps/windows`, `installers`, `scripts` | Shortcuts, Inno Setup installer, packaging |
| `services/hosting-engine` | The `zmf-engine` program: API, processes, setup page, Windows service |
| `services/worldvision` | Region/NBT reader, map tiles, meshes, globe |
| `services/player-tracking` | Positions, saved player data, skin heads |
| `services/backup-engine` | Verified ZIP backups and staged restore |
| `services/content-manager` | Modrinth, Hangar, CurseForge, `.mrpack` |
| `services/networking` | Addresses, SRV, status ping, RCON (private addresses only) |
| `packages/minecraft-versions` | Mojang manifest, checksummed downloads, Java runtimes |
| `packages/server-adapters` | Vanilla, Paper, Purpur, Spigot, Fabric, Quilt, Forge, NeoForge, custom |
| `packages/shared-protocol` | Types shared by engine and app |
| `packages/security` | Path containment, tokens, rate limits, input checks |

## Decisions

- **Rust engine.** One small program without a runtime, so memory stays available for Java.
- **Map without a plugin.** WorldVision opens region files read-only and redraws only chunks whose
  timestamps changed. It shows what Minecraft last *saved*; the app prints the age of the terrain.
  The engine never forces repeated saves to make the map look live.
- **Player positions** come from console queries on supported versions (`data get entity`), and are then
  labelled live. Otherwise they come from save files and are labelled "last saved". Only administrators see them
  unless the owner changes that.
- **3D** uses greedy-meshed blocks nearby and coarser height data further away, streamed as a quadtree.
- **Globe** wraps the explored area around a sphere. It is an illustration: Minecraft worlds are flat.
- **Two servers.** The limit is enforced by the engine, not by the app.

## Security

- Pairing codes work once and expire after 10 minutes. The QR code carries the SHA-256 of the engine's
  certificate, and the app accepts only that certificate.
- Tokens are stored as hashes on the computer and in the Keychain on the phone. Revoking a device takes effect at once.
- Roles: read-only, moderator, administrator, owner. Refused and changing requests are written to the audit log.
- Console input is passed to Minecraft's standard input. No shell is involved.
- Account verification (`online-mode`) is on by default. The owner can turn it off after a warning. The settings refuse to enable RCON.
  An administrator can still edit `server.properties` by hand in the file manager.
- The Windows service runs under its own restricted account, not as an administrator.
- Plugins and mods are third-party programs. They run with that account's rights; the engine can't make them safe.

## Prepared for later, not built

Remote push alerts, public read-only map links, more than two servers, and Android need no change to the
data model: every request already carries a server id and a role.

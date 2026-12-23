# Compatibility matrix

**Tested** means: GitHub Actions installed the genuine server through the engine, started it, received an answer to a
status ping, rendered its world without a plugin or mod, and stopped it cleanly (23 December 2026, Linux x64).

| Software | Tested versions |
|---|---|
| Vanilla | 1.12.2, 1.13.2, 1.14.4, 1.15.2, 1.16.5, 1.17.1, 1.18.2, 1.19.4, 1.20.6, 1.21.11, 26.4.1 |
| Paper | 1.12.2, 1.21.11 (also with LuckPerms installed), 26.4.1 |
| Purpur | 26.4.1 |
| Spigot (compiled by BuildTools) | 26.4.1 |
| Fabric | 1.21.11, 26.4.1 (both also with Lithium installed) |
| Quilt | 1.21.1 |
| Forge | 1.12.2, 1.20.1, 26.4.1 |
| NeoForge | 1.21.1 (also with Lithium installed), 26.4.1 (beta loader) |

**Partially tested**

- Windows: Vanilla 26.4.1 as a service, with backup, map and service restart. Other software only on Linux.
- Joining and live player positions: Vanilla 1.21.4 and 26.4.1, Fabric 26.4.1, with test clients (online mode off). 1.12.x has no safe command for it, so the last saved position is shown.

**Untested**

- Every version not listed. The wizard offers what each project publishes, but that isn't a promise that it runs.
- Custom JARs, imported server folders, CurseForge (needs a personal key), Hangar, hosting-panel connections, large modpacks.
- Real players with Minecraft accounts, connections from another network, tunnels.

**Not supported**

- Versions before 1.12, Bedrock Edition, client-only mods, SFTP connections.
- Mod-specific blocks get a neutral fallback colour on the map and are listed by the engine.

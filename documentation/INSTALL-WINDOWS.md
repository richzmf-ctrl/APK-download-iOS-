# Installing the hosting engine on Windows

Windows 10 or 11, 64-bit. Java isn't needed; the engine downloads the right version for each server.

Get it from GitHub → **Actions** → **Hosting engine** → newest green run → `ZMF-Hosting-Engine-Windows`:

- `ZMF-Hosting-Engine-Setup-0.1.0.exe`: installer, recommended
- `ZMF-Hosting-Engine-Portable-0.1.0.zip`: extract and open `Start Engine.cmd`

The files aren't code-signed, so SmartScreen warns about an unknown publisher. Compare the SHA-256 with the one in
the workflow log if you want certainty about the origin.

## Installer

1. Run it. Keep **Windows service** ticked: your servers then start with the computer, before anyone signs in.
2. Open **Pair a Phone** in the Start menu and scan the code with the app.

Data is in `C:\ProgramData\ZMF Hosting Engine`. Uninstalling keeps it, so worlds aren't lost; delete that
folder yourself if you no longer want them.

## Settings for the hosting computer

- Turn off sleep: Settings → System → Power. A sleeping computer can't host.
- 16 GB RAM: two servers with 4 GB each leave enough room for Windows. The engine refuses to start a server
  that would leave less than 1 GB.
- The graphics card doesn't matter. Minecraft servers and the map renderer don't use it.

## Build it yourself

```powershell
cargo build --release --locked -p zmf-hosting-engine
./scripts/package-windows.ps1     # needs Inno Setup 6
```

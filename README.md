# ZMF SERVER HOSTING

**V0.1.0 — THE BEGINNING** · Two worlds. Endless adventures. · Developed by ZMF Technologies

Host up to two Minecraft Java servers on your own Windows computer and run them from your iPhone.

- **[Install the iPhone app](documentation/INSTALL-IOS.md)**: GitHub Actions builds an unsigned IPA you sign with your own Apple ID
- **[Install the hosting engine](documentation/INSTALL-WINDOWS.md)**: Windows 10/11
- [Let friends join](documentation/NETWORKING.md)
- [What works, what was tested, what is missing](BUILD_STATUS.md)
- [Compatibility](documentation/COMPATIBILITY.md) · [Architecture](documentation/ARCHITECTURE.md) · [Hosting on the iPhone itself](documentation/IPHONE-HOSTING.md) · [Release notes](documentation/RELEASE-NOTES.md)

## Build

```bash
cargo test --workspace                       # engine
cargo run -p zmf-hosting-engine -- run       # start it
python3 tests/acceptance.py offline          # API tests, no internet needed
open apps/ios/ZMFServerHosting.xcodeproj     # app, needs Xcode 26
```

Running a server requires accepting the [Minecraft EULA](https://aka.ms/MinecraftEULA).
Not an official Minecraft product. Not approved by or associated with Mojang or Microsoft.

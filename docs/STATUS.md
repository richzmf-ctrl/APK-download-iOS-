# ZMF ANDROID V0.1.0 — Development Report

No test in this report was run on a physical iPhone. Nothing was run on physical hardware.

## Architecture decision

| Option | Result |
|---|---|
| QEMU with JIT (TCG) | Needs `dynamic-codesigning` / debugger JIT. Not available through Signulous without extra tooling → optional only, not used for the default build. |
| Hardware virtualization (Hypervisor.framework) | Needs private Apple entitlements → **blocked by iOS**. |
| **QEMU TCI (Tiny Code Interpreter), as in UTM SE** | Works with normal signing, no JIT. **Chosen.** Slow but real. |
| Custom CPU emulator from scratch | Rejected — QEMU is mature and already ported to iOS. |
| Guest OS: AOSP ARM64 on `virt` machine | No maintained public bootable image for QEMU `virt`; would need a full AOSP build (hundreds of GB). Roadmap. |
| **Guest OS: Android-x86 9.0** | Public ISOs, open source, boots under QEMU x86. **Chosen.** |

## IMPLEMENTED AND TESTED (in the cloud build, not on iPhone)
These are checked by `scripts/verify-ipa.sh` on every build; see `verify-report.txt` on the release.
* IPA compiles for `iphoneos` (physical device, not simulator).
* Correct `Payload/*.app` structure, fake-signed for external signing (Signulous).
* Main executable and all embedded frameworks are arm64.
* QEMU x86_64, i386 and aarch64 system emulators are embedded.
* No JIT / debugger / hypervisor / private entitlements.
* Bundle id `com.zmfstudios.ZMFAndroid`, name "ZMF Android", version 0.1.0.
* SHA-256 checksum generated; IPA published as release asset and build artifact.

## IMPLEMENTED BUT UNTESTED ON IPHONE (provided by the UTM SE engine/UI)
* App launches without JIT (TCI build).
* Create / clone / delete / rename / edit virtual devices; multiple devices.
* Import / export `.utm` device packages via Files, iCloud Drive, USB-C storage (Files app providers).
* Per-device CPU cores, RAM, architecture, display card, resolution behaviour, network card.
* Dynamically allocated qcow2 disks with any capacity (4–128 GB or custom).
* Removable CD/DVD (ISO) drives, picked from Files.
* User-mode (SLIRP) networking through iPhone Wi-Fi/cellular, DNS, HTTPS from the guest.
* Touch → pointer input, on-screen keyboard, hardware keyboard / mouse / trackpad.
* Guest audio output.
* Start / stop / restart / pause; suspend-to-disk where the engine supports it.
* Android guest boot, launcher, settings, notifications, file manager, package manager,
  permissions, persistent data — these are **Android-x86 features** and run for real once the
  guest boots; boot under the interpreter on iPhone 16 Pro is **not yet verified**.

## EXPERIMENTAL
* Android-x86 64-bit vs 32-bit performance under TCI (expect the 32-bit Lite profile to be faster).
* `virtio-vga` vs `VGA` display card with Android-x86 (software rendering in both cases).
* ARM-only apps via Android-x86 native bridge (houdini) — double translation, very slow.
* Google Play (see below).

## BLOCKED BY iOS
* **JIT by default**: iOS forbids writable+executable memory for normally signed apps. JIT needs a
  debugger attached (e.g. via a computer/StikDebug-type tool) and the full UTM build; out of scope for
  the Signulous-only path. Consequence: interpreter speed only.
* **Hardware virtualization**: Hypervisor.framework on iPhone requires private entitlements.
* **GPU-accelerated Android graphics**: no virgl/GL path in the TCI build for x86 guests; the guest
  renders in software. Metal is used only to present the frame on the iPhone screen.
* **Camera / microphone / GPS passthrough into Android**: no QEMU device for these in UTM SE.
* **Background execution**: iOS suspends the app (and Android) when it leaves the foreground.

## BLOCKED BY GOOGLE SERVICES
* **Google Play Store / Play Services are not included.** Google does not license GApps for
  redistribution in third-party images, so ZMF cannot ship them. Android-x86 ISOs contain none.
* A user could sideload GApps themselves; the device would be **uncertified**. Google provides a
  legitimate registration page for uncertified custom-ROM devices
  (https://www.google.com/android/uncertified), but **Play Integrity** will still fail, so apps that
  enforce it (many games, banking, Roblox, Pokémon GO…) will refuse to run. ZMF will not spoof it.
* Verdict for V0.1.0: Google Play **not operational**. Use F-Droid, official developer APKs, or your
  own APK files. Google sign-in, if ever used, happens only inside Android — ZMF never sees passwords.

## NOT IMPLEMENTED (V0.1.0)
* Custom ZMF SwiftUI shell: HOME / GAMES / APPS / STORES / APK MANAGER / DEVICES / SETTINGS tabs.
* Host-side APK/APKS/XAPK/APKM parser (manifest, icon, ABI, signature, permissions display).
* One-tap Files/Share-Sheet → Android APK transfer and `adb install` bridge.
* Split-APK and OBB installers (inside Android, SAI from F-Droid can install split APKs).
* Gaming library, compatibility database UI, virtual gamepad editor, per-game profiles.
* Eco / Balanced / Performance presets and automatic thermal throttling.
* Clipboard sharing, shared folders with the Android guest.
* Snapshots UI beyond what UTM provides.

## APK / game compatibility report
Nothing has been run on an iPhone yet, so every entry is **NOT TESTED**. Expectations:

| App | Expected under V0.1.0 | Reason |
|---|---|---|
| F-Droid client | Likely works (slow) | Java only, no GPU, Android 5+ |
| Simple open-source tools (calculator, notes) | Likely works (slow) | Java/Kotlin only |
| Minecraft | Expected unplayable | Needs OpenGL ES GPU; licensed purchase via Play |
| Roblox | Expected to fail | Requires Play Integrity / anti-cheat; ARM64; GPU |
| The Sims FreePlay / Mobile | Expected unplayable | ARM-only, GPU-heavy, Google services |
| Stardew Valley / Terraria | Expected unplayable | Heavy, ARM (native bridge), Play licensing |
| Among Us | Expected unplayable | Unity ARM, GPU, online services |

## Performance report
Not measured — no device testing. Expected: interpreter at roughly 1/10–1/50 of native speed;
Android-x86 first boot in the range of many minutes; UI responsive enough for simple apps only.
Recommended conservative start: 2 cores, 2048 MB, 8 GB disk, VGA/virtio-vga at default resolution.

## Roadmap
1. **V0.1.x** — Verify boot on iPhone 16 Pro; record timings; tune default VM settings; ship a
   ready-made ZMF Android device template (`.utm`) so setup is one tap.
2. **V0.2** — Native ZMF SwiftUI shell over the engine; host APK inspector (manifest, icon, ABI,
   permissions, signature); APK transfer into the guest via a virtual drive or `adb` over the
   SLIRP port-forward; installation results read back from Android's package manager.
3. **V0.3** — Gaming layer: on-screen controller editor mapped to keyboard events, MFi/Xbox/PS
   controllers, per-app profiles, screenshots; Eco/Balanced/Performance presets; thermal monitor.
4. **V0.4** — ARM64 guest (AOSP `virt`-style image) to avoid ARM→x86 translation; optional JIT
   path for users who can attach a debugger.
5. **Later** — Android 12/14 profiles once a bootable image is verified under the interpreter.

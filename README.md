# ZMF ANDROID — V0.1.0 Alpha "Genesis"

**Android system emulation for iPhone (iOS 26, arm64), no jailbreak, no JIT required.**
Developed by ZMF STUDIOS. Owner: Zachary Froelicher.

## Download (iPhone)

**Direct IPA link (after the cloud build finishes):**
https://github.com/richzmf-ctrl/APK-download-iOS-/releases/download/v0.1.0-alpha/ZMF-ANDROID-V0.1.0-ALPHA.ipa

Release page (IPA + SHA-256 + automated test report):
https://github.com/richzmf-ctrl/APK-download-iOS-/releases/tag/v0.1.0-alpha

Build progress: https://github.com/richzmf-ctrl/APK-download-iOS-/actions

The first build takes several hours (the QEMU engine and ~30 libraries compile from source on a
GitHub macOS runner). Later builds reuse the cached engine and finish in roughly 30–60 minutes.
If the link returns "Not Found", the build is still running or failed — check the Actions page.

## What this is (honest summary)

ZMF ANDROID V0.1.0 is a branded, reproducible build of **UTM SE** (Apache-2.0), which embeds
**QEMU 10.0** (GPL-2.0) compiled with the *Tiny Code Interpreter* (TCI). That means:

* It is a **real full-system emulator** running entirely on the iPhone. No streaming, no server.
* It does **not** need JIT, a jailbreak, or private entitlements, so it can be signed by Signulous.
* Android runs as a guest operating system: **Android-x86** (open source, AOSP-based), booted from
  an ISO you download once. Apps are installed by Android's real package manager.
* It is **slow**. An interpreter is roughly 10–50x slower than native code. Booting Android takes
  minutes, and 3D games are not expected to be playable. Simple apps work best.

The custom ZMF interface described in the master assignment (Games/Stores/APK Manager tabs,
controller mapper, thermal governor, etc.) is **not implemented in V0.1.0**: the interface is UTM's
proven VM manager with ZMF name, icon and bundle id. See [docs/STATUS.md](docs/STATUS.md).

## Documents

| Document | Contents |
|---|---|
| [docs/INSTALL.md](docs/INSTALL.md) | Download → Signulous → install, step by step from iPhone |
| [docs/ANDROID_SETUP.md](docs/ANDROID_SETUP.md) | Android image download (size + checksum), VM settings, install, APKs |
| [docs/STATUS.md](docs/STATUS.md) | Development report, APK/game compatibility, performance, Google Play report, limitations, roadmap |
| [NOTICE.md](NOTICE.md) | Open-source licenses and source availability |

## Repository layout

```
.github/workflows/build-ipa.yml   "Build ZMF ANDROID IPA" — macOS cloud build, tests, release
scripts/apply-branding.sh         ZMF bundle id + icon applied to the pinned UTM source
scripts/brand-archive.sh          Display name "ZMF Android" + version 0.1.0 in the built app
scripts/verify-ipa.sh             Automated IPA tests (Payload, arm64, QEMU engines, entitlements)
branding/                         ZMF icon (Icon Composer .icon + 1024 px PNG)
docs/                             Install, Android setup, status report
```

Pinned engine: UTM `v5.0.9-2` (commit `3d4b8d8cb1ce93a8b1a9610695c12487685f0c15`), QEMU 10.0.12.
Bundle identifier: `com.zmfstudios.ZMFAndroid`.

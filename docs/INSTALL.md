# Installing ZMF ANDROID with Signulous (iPhone only, no Mac)

## 1. Download the IPA
1. On the iPhone, open Safari:
   https://github.com/richzmf-ctrl/APK-download-iOS-/releases/download/v0.1.0-alpha/ZMF-ANDROID-V0.1.0-ALPHA.ipa
2. Tap **Download**. The file goes to Files → Downloads. It is a plain `.ipa` (no ZIP to extract).
3. Optional: compare its SHA-256 with `ZMF-ANDROID-V0.1.0-ALPHA.ipa.sha256` on the release page.

Alternative: GitHub → Actions → latest green "Build ZMF ANDROID IPA" run → Artifacts →
`ZMF-ANDROID-V0.1.0-ALPHA` (this one *is* a ZIP; extract it in Files by tapping it).
Downloading Actions artifacts requires being signed in to GitHub.

## 2. Sign and install
1. Open Signulous → upload/import the IPA from Files.
2. Sign it with your Signulous certificate and install.
3. Launch **ZMF Android** from the Home Screen.

### Entitlements
The IPA requests only two entitlements:
`com.apple.developer.kernel.increased-memory-limit` and
`com.apple.developer.kernel.extended-virtual-addressing`.
No JIT, debugger, hypervisor or private entitlements. If your signing service drops these two,
the app still runs but iOS allows it less memory — use 1–1.5 GB guest RAM in that case.
Whether Signulous keeps them has **not been tested** (no physical-device testing has been done).

## 3. Updates
Future builds keep bundle id `com.zmfstudios.ZMFAndroid`. If Signulous signs updates with the same
certificate and bundle id, installing over the old version keeps your virtual machines.
Back up important VMs first (long-press VM → Share/Export to Files).

## 4. Next step
Set up Android: [ANDROID_SETUP.md](ANDROID_SETUP.md).

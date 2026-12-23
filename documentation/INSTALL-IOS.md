# Installing the iPhone app

Requires iOS 26 or later.

## Get the IPA

GitHub → **Actions** → **iOS app (IPA)** → newest green run → **Artifacts** → `ZMF-Server-Hosting-IPA-unsigned`.
GitHub wraps it in a ZIP; extract it to get `ZMF-Server-Hosting-0.1.0-unsigned.ipa` and its checksum.

**The IPA is unsigned.** An iPhone refuses unsigned apps, so it has to be signed with *your* Apple ID or
developer certificate. Every method below does that legitimately.

### AltStore or SideStore (free Apple ID)

1. Install [AltServer](https://altstore.io) on your computer and use it to put AltStore on the iPhone.
2. On the iPhone: Settings → Privacy & Security → Developer Mode → on, then restart.
3. Copy the IPA to the iPhone (Files, AirDrop or iCloud Drive).
4. AltStore → My Apps → **+** → choose the IPA.

With a free Apple ID the app runs for **7 days** before AltStore has to refresh it, and Apple allows three
sideloaded apps at a time. These are Apple's limits.

### Sideloadly (free Apple ID)

Connect the iPhone by cable, open the IPA in [Sideloadly](https://sideloadly.io), enter your Apple ID and press Start.
Then trust the profile under Settings → General → VPN & Device Management. The 7-day limit applies here too.

### Xcode on a Mac

Open `apps/ios/ZMFServerHosting.xcodeproj`, choose your team under Signing & Capabilities, change the bundle
identifier if Xcode asks, connect the iPhone and press Run.

### Signed IPA from GitHub Actions (paid Apple Developer account)

Add these repository secrets (Settings → Secrets and variables → Actions). The workflow then also produces a signed IPA:

| Secret | Value |
|---|---|
| `IOS_CERTIFICATE_P12_BASE64` | Your signing certificate with its private key, exported as `.p12`, Base64 encoded |
| `IOS_CERTIFICATE_PASSWORD` | Password of the `.p12` |
| `IOS_PROVISIONING_PROFILE_BASE64` | Provisioning profile that includes your iPhone, Base64 encoded |

This path hasn't been tested, because no signing certificate was available.

## Connect

1. Install the engine on your computer ([INSTALL-WINDOWS.md](INSTALL-WINDOWS.md)).
2. Open **Pair a Phone** there.
3. Scan the code in the app. Allow *Local Network* access when iOS asks.

## What iOS does not allow

- The app doesn't host servers itself; see [IPHONE-HOSTING.md](IPHONE-HOSTING.md).
- Alerts are fetched while the app is open and when iOS grants a background refresh. iOS decides when that is.
  They can be late, and they stop if you swipe the app away. Nothing is lost: the engine keeps the history.

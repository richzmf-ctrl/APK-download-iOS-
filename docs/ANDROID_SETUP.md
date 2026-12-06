# Android guest setup (first virtual device)

All steps happen on the iPhone. Status: **written from the Android-x86 + QEMU documentation, not yet
verified on a physical iPhone.** Please report what works.

## 1. Download an Android image (once, ~0.7–1 GB, Wi-Fi recommended)

Source: the official Android-x86 project on SourceForge (open source, AOSP-based, no Google apps).
Checksums are the MD5 values published by SourceForge.

| Profile | File | Size (bytes) | MD5 | Use |
|---|---|---|---|---|
| **ZMF Android Standard** (recommended) | `android-x86_64-9.0-r2.iso` | 965,738,496 | `e9ba997cede7bf3514d2ba3e624ff767` | Android 9, 64-bit; best app compatibility |
| **ZMF Android Lite** | `android-x86-9.0-r2.iso` | 761,266,176 | `a58dd3e12385f368edee978f8ce20a03` | Android 9, 32-bit; lighter, slightly faster |
| Lightweight (Android 8) | `android-x86_64-8.1-r6.iso` | 888,143,872 | `01dc4055d0f848e2dc8bfb113d381e35` | Android 8.1 |

Links:
* https://sourceforge.net/projects/android-x86/files/Release%209.0/android-x86_64-9.0-r2.iso/download
* https://sourceforge.net/projects/android-x86/files/Release%209.0/android-x86-9.0-r2.iso/download
* https://sourceforge.net/projects/android-x86/files/Release%208.1/android-x86_64-8.1-r6.iso/download

Android 10/12/14+ profiles: no maintained, freely redistributable x86 ISO from AOSP itself exists for
these; community builds (BlissOS, etc.) are heavier and untested under the interpreter. Android 9
is the first target per the "one verified version first" rule.

## 2. Create the virtual device in ZMF Android
1. Tap **+** → **Emulate** → **Other** (or **Linux**).
2. **Boot ISO Image** → Browse → pick the ISO from Files → Downloads.
3. Hardware:
   * Architecture: **x86_64** (Standard) or **i386** (Lite)
   * System: **Standard PC (Q35 + ICH9, 2009)**
   * Memory: **2048 MB** (Lite: 1536 MB; use ≤1536 if the memory entitlement was dropped)
   * CPU cores: **2**
4. Storage: **8 GB** (qcow2 — grows only as used; 16/32/64 GB are fine, nothing is reserved up front).
5. Name: **ZMF Android Standard** → Save.
6. Edit the VM (long-press → Edit):
   * **Display** → Emulated display card: **virtio-vga**. (If the screen stays black later, switch to **VGA**.)
   * **Network** → Mode: **Shared Network**, card: **Intel Gigabit Ethernet (e1000)**.
   * **Input** → USB support enabled (tablet pointer makes touch map correctly).

## 3. Install Android to the virtual disk
1. Start the VM. Booting from the ISO is slow — **expect many minutes**; leave the app in the foreground.
2. At the boot menu choose **Advanced options… → Auto Installation** (installs to the virtual disk
   automatically). If unavailable: **Installation – Install Android-x86 to harddisk** → Create/Modify
   partitions → no GPT → new primary partition, bootable, write → select it → **ext4** → install
   GRUB **yes** → system read-write **yes**.
3. When done, shut down, then in VM settings **eject / remove the ISO** (CD/DVD drive → clear).
4. Start again: Android boots from the virtual disk. First boot takes the longest.
5. Complete Android's setup wizard (skip Google sign-in; Wi-Fi is not needed — the network is wired
   Ethernet inside the guest and is shared from the iPhone's Wi-Fi/cellular).

Live mode (no install, nothing saved): choose **Live CD – Run Android-x86 without installation**.

If the screen stays black: at the boot menu press **e** (or Tab), append `nomodeset xforcevesa`
to the kernel line and boot; or switch the display card to **VGA**.

## 4. Install an APK (real Android package manager)
First end-to-end test (small, open source, pure Java/Kotlin → runs on x86):
1. In Android, open **Browser** → `https://f-droid.org` → **Download F-Droid**.
2. Open the download → Android asks to allow installs from the browser → allow → **Install**.
3. Open F-Droid → install a small app (e.g. a calculator or notes app) → **Open**.

Other APK sources: official developer download pages, F-Droid, your own APKs.
APKs on the iPhone (Files) can be moved into the guest by putting them online (iCloud Drive web
link, your own web server) and downloading them in the Android browser. A direct Files → Android
transfer is on the roadmap (not in V0.1.0).

## 5. ARM-only apps and games
Most Play-Store games ship ARM code only. Android-x86 can translate ARM → x86 using Intel's
proprietary "houdini" library: Android Settings → **Android-x86 options → Enable native bridge**
(downloads it from the internet; not bundled by ZMF because it is not redistributable).
Under the interpreter this double translation is extremely slow.

## 6. Daily use
* Shut down from Android's power menu (hold power in the toolbar) or use the VM toolbar.
* Your apps and data persist in the qcow2 disk.
* Offline: once installed, apps that do not need the internet work without a connection.
* Backup: long-press the VM → **Share** → save the `.utm` package to Files / iCloud Drive / USB-C drive.
* Duplicate: long-press → **Clone** (e.g. "ZMF Android Gaming" with more RAM).

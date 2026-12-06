# Notices

ZMF ANDROID build scripts, branding and documentation © ZMF STUDIOS.

The ZMF ANDROID IPA contains third-party open-source software, unmodified except for the
bundle identifier, display name, version string and app icon:

* **UTM / UTM SE** — Copyright © osy and UTM contributors. Apache License 2.0.
  Source: https://github.com/utmapp/UTM (tag `v5.0.9-2`). "UTM" is the name of that project;
  ZMF ANDROID is not affiliated with or endorsed by the UTM project.
* **QEMU** 10.0.12 (with UTM patches) — GPL-2.0. Source: https://github.com/qemu/qemu and the
  patch set in the UTM repository at the tag above (`patches/qemu-10.0.12-utm.patch`).
* Libraries built by UTM's `build_dependencies.sh` (GLib, pixman, SPICE, libslirp, libusb,
  GStreamer, OpenSSL, libjpeg-turbo, ANGLE/virglrenderer components, and others) under their
  respective licenses (LGPL, MIT, BSD, Apache). Exact versions and URLs are listed in
  `scripts/build_dependencies.sh` of the pinned UTM tag.

**Corresponding source (GPL):** everything needed to rebuild the IPA is this repository plus the
pinned UTM tag; the workflow `.github/workflows/build-ipa.yml` reproduces the build.

The Android guest (Android-x86) is **not** included in the IPA; the user downloads it from the
Android-x86 project (Apache-2.0 / GPL-2.0). Google apps are not included.

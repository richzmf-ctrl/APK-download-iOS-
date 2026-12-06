#!/bin/bash
# Sets user-visible name/version inside the built xcarchive (post-build, pre-packaging).
# Usage: brand-archive.sh <path/to/UTM.xcarchive> <version>
set -euo pipefail
APP="$1/Products/Applications/UTM SE.app"
VER="$2"
PB=/usr/libexec/PlistBuddy
PL="$APP/Info.plist"
[ -f "$PL" ] || { echo "missing $PL"; exit 1; }
$PB -c "Delete :CFBundleDisplayName" "$PL" 2>/dev/null || true
$PB -c "Add :CFBundleDisplayName string ZMF Android" "$PL"
$PB -c "Set :CFBundleShortVersionString $VER" "$PL"
$PB -c "Delete :ZMFUpstream" "$PL" 2>/dev/null || true
$PB -c "Add :ZMFUpstream string UTM SE (Apache-2.0) + QEMU (GPL-2.0)" "$PL"
for ext in "$APP"/PlugIns/*.appex "$APP"/Extensions/*.appex; do
  [ -f "$ext/Info.plist" ] && $PB -c "Set :CFBundleShortVersionString $VER" "$ext/Info.plist" || true
done
$PB -c "Print :CFBundleIdentifier" "$PL"
$PB -c "Print :CFBundleDisplayName" "$PL"

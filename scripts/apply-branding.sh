#!/bin/bash
# Applies ZMF ANDROID branding to a pinned UTM source checkout (pre-build).
# Usage: apply-branding.sh <utm-source-dir> <repo-root>
set -euo pipefail
UTM="$1"
ROOT="$2"
PBX="$UTM/UTM.xcodeproj/project.pbxproj"

# 1. Bundle identifiers: com.utmapp.UTM-SE -> com.zmfstudios.ZMFAndroid
#    (the iOSHelper extension follows via UTM_HOST_BUNDLE_IDENTIFIER)
sed -i '' 's/default=com\.utmapp)\.UTM-SE"/default=com.utmapp).ZMFAndroid"/g' "$PBX"
sed -i '' 's/default=com\.utmapp)/default=com.zmfstudios)/g' "$PBX"
grep -q 'com.zmfstudios).ZMFAndroid' "$PBX" || { echo "bundle id patch failed"; exit 1; }
sed -i '' 's/BUNDLE_ID="com\.utmapp\.UTM-SE"/BUNDLE_ID="com.zmfstudios.ZMFAndroid"/' "$UTM/scripts/package.sh"
grep -q 'com.zmfstudios.ZMFAndroid' "$UTM/scripts/package.sh" || { echo "package.sh patch failed"; exit 1; }

# 2. App icon (Icon Composer .icon used by iOS 26, plus legacy PNG set)
rm -rf "$UTM/Platform/AppIcon.icon"
cp -R "$ROOT/branding/AppIcon.icon" "$UTM/Platform/AppIcon.icon"
SET="$UTM/Platform/Assets.xcassets/AppIcon.appiconset"
for f in "$SET"/*.png; do
  w=$(sips -g pixelWidth "$f" | awk '/pixelWidth/{print $2}')
  h=$(sips -g pixelHeight "$f" | awk '/pixelHeight/{print $2}')
  sips -s format png -z "$h" "$w" "$ROOT/branding/AppIcon-1024.png" --out "$f" >/dev/null
done
echo "Branding applied."

#!/bin/bash
# Build a signed IPA from the owner's own certificate and provisioning profile (CI secrets).
set -euo pipefail
PROJECT=$1 OUT=$2 W=$(mktemp -d)
KC="$W/sign.keychain-db" KP=$(uuidgen)
trap 'security delete-keychain "$KC" 2>/dev/null || true; rm -rf "$W"' EXIT
echo "$CERTIFICATE" | base64 --decode > "$W/c.p12"
echo "$PROFILE" | base64 --decode > "$W/p.mobileprovision"
security create-keychain -p "$KP" "$KC"
security set-keychain-settings -lut 3600 "$KC"
security unlock-keychain -p "$KP" "$KC"
security import "$W/c.p12" -k "$KC" -P "${CERTIFICATE_PASSWORD:-}" -T /usr/bin/codesign
security set-key-partition-list -S apple-tool:,apple: -s -k "$KP" "$KC" >/dev/null
security list-keychains -d user -s "$KC" login.keychain-db
security cms -D -i "$W/p.mobileprovision" > "$W/p.plist"
get() { /usr/libexec/PlistBuddy -c "Print $1" "$W/p.plist"; }
UUID=$(get UUID) TEAM=$(get TeamIdentifier:0) NAME=$(get Name)
APPID=$(get Entitlements:application-identifier); BUNDLE=${APPID#*.}
[ "$BUNDLE" = "*" ] && BUNDLE=com.zmftechnologies.serverhosting
D="$HOME/Library/Developer/Xcode/UserData/Provisioning Profiles"; mkdir -p "$D"; cp "$W/p.mobileprovision" "$D/$UUID.mobileprovision"
if get ProvisionsAllDevices >/dev/null 2>&1; then METHOD=enterprise
elif ! get ProvisionedDevices >/dev/null 2>&1; then METHOD=app-store-connect
elif [ "$(get Entitlements:get-task-allow)" = true ]; then METHOD=debugging
else METHOD=release-testing; fi
# Only the app target takes the profile; the test target isn't part of an archive.
xcodebuild archive -project "$PROJECT" -scheme ZMFServerHosting -configuration Release -destination "generic/platform=iOS" -archivePath "$W/a.xcarchive" \
  CODE_SIGN_STYLE=Manual DEVELOPMENT_TEAM="$TEAM" PROVISIONING_PROFILE_SPECIFIER="$NAME" PRODUCT_BUNDLE_IDENTIFIER="$BUNDLE" OTHER_CODE_SIGN_FLAGS="--keychain $KC" -quiet
cat > "$W/e.plist" <<P
<?xml version="1.0" encoding="UTF-8"?><!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict><key>method</key><string>$METHOD</string><key>teamID</key><string>$TEAM</string><key>signingStyle</key><string>manual</string><key>provisioningProfiles</key><dict><key>$BUNDLE</key><string>$NAME</string></dict></dict></plist>
P
xcodebuild -exportArchive -archivePath "$W/a.xcarchive" -exportOptionsPlist "$W/e.plist" -exportPath "$OUT" -quiet
ls -la "$OUT"

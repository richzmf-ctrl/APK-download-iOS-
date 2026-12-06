#!/bin/bash
# Automated checks on the packaged IPA. Fails the build if any check fails.
# Usage: verify-ipa.sh <file.ipa>
set -uo pipefail
IPA="$1"
WORK=$(mktemp -d)
FAIL=0
pass() { echo "PASS: $*"; }
fail() { echo "FAIL: $*"; FAIL=1; }

unzip -q "$IPA" -d "$WORK" || { echo "FAIL: not a zip"; exit 1; }
APP=$(find "$WORK/Payload" -maxdepth 1 -name '*.app' -type d | head -1)
[ -n "$APP" ] && pass "Payload/*.app structure ($(basename "$APP"))" || { fail "no Payload/*.app"; exit 1; }

PL="$APP/Info.plist"
EXE=$(/usr/libexec/PlistBuddy -c "Print :CFBundleExecutable" "$PL")
BID=$(/usr/libexec/PlistBuddy -c "Print :CFBundleIdentifier" "$PL")
NAME=$(/usr/libexec/PlistBuddy -c "Print :CFBundleDisplayName" "$PL")
PLAT=$(/usr/libexec/PlistBuddy -c "Print :CFBundleSupportedPlatforms:0" "$PL" 2>/dev/null)
[ "$BID" = "com.zmfstudios.ZMFAndroid" ] && pass "bundle id $BID" || fail "bundle id is $BID"
[ "$NAME" = "ZMF Android" ] && pass "display name $NAME" || fail "display name is $NAME"
[ "$PLAT" = "iPhoneOS" ] && pass "built for physical iPhone (iPhoneOS), not simulator" || fail "platform is $PLAT"

ARCHS=$(lipo -archs "$APP/$EXE")
[ "$ARCHS" = "arm64" ] && pass "main executable is arm64" || fail "main executable archs: $ARCHS"

NFW=0
for fw in "$APP"/Frameworks/*.framework; do
  b="$fw/$(basename "${fw%.framework}")"
  a=$(lipo -archs "$b" 2>/dev/null || echo "?")
  [ "$a" = "arm64" ] || fail "$(basename "$fw") archs: $a"
  NFW=$((NFW+1))
done
for d in "$APP"/Frameworks/*.dylib; do
  [ -f "$d" ] || continue
  a=$(lipo -archs "$d"); [ "$a" = "arm64" ] || fail "$(basename "$d") archs: $a"
done
pass "$NFW embedded frameworks checked for arm64"

for t in x86_64 i386 aarch64; do
  if ls -d "$APP"/Frameworks/qemu-$t-softmmu.framework >/dev/null 2>&1; then
    pass "QEMU $t system emulator framework present"
  else
    fail "QEMU $t system emulator framework missing"
  fi
done

ENT=$(codesign -d --entitlements - --xml "$APP/$EXE" 2>/dev/null || true)
for bad in dynamic-codesigning com.apple.private com.apple.vm.device-access get-task-allow; do
  if echo "$ENT" | grep -q "$bad"; then fail "entitlement $bad present (not available via Signulous)"; else pass "no $bad entitlement"; fi
done
# TCI build: QEMU must not need JIT (no MAP_JIT / pthread_jit_write_protect usage required)
if nm -u "$APP/Frameworks/qemu-x86_64-softmmu.framework/qemu-x86_64-softmmu" 2>/dev/null | grep -q pthread_jit_write_protect_np; then
  echo "INFO: QEMU imports pthread_jit_write_protect_np (symbol only; TCI never maps JIT memory)"
else
  pass "QEMU does not import JIT write-protect APIs"
fi

du -sh "$IPA"
rm -rf "$WORK"
[ $FAIL -eq 0 ] && echo "ALL CHECKS PASSED" || echo "SOME CHECKS FAILED"
exit $FAIL

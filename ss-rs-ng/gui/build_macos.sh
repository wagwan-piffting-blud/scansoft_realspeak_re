#!/bin/bash
# Build ss-rs-ng.app and its .dmg for macOS as one universal bundle (Apple
# silicon + Intel), signed with the Developer ID certificate pinned in
# tauri.conf.json and notarized with the App Store Connect API key.
#
#     ./build_macos.sh
#     VOICELESS=1 ./build_macos.sh         # no voice built in: ss-rs-ng-voiceless_*.dmg
#     NOTARY_ISSUER= ./build_macos.sh      # sign only
#     NO_SIGN=1 ./build_macos.sh           # ad-hoc signed, not notarized (CI's pull requests)
#
# Run on the Mac, from this folder. Over SSH the login keychain is locked and
# codesign fails with errSecInternalComponent; run `security unlock-keychain`
# first (build_targets.ps1 does). The .dmg lands in dist/.
#
# The full build bakes both Toms in from ../speech.

set -euo pipefail

NOTARY_KEY="${NOTARY_KEY:-$HOME/Desktop/AuthKey_9BK7245XTR.p8}"
NOTARY_KEY_ID="${NOTARY_KEY_ID:-9BK7245XTR}"
NOTARY_ISSUER="${NOTARY_ISSUER:-cf1db9e5-65cc-4af6-a1a5-a6516e4b1d88}"
SIGN_ID="303D624AEF460613E64D9F807DBB15B7939369B9"

export PATH="$HOME/.cargo/bin:$PATH"
# the source sits on an NFS share; building there is slow and would share
# target/ with the Linux builds
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$HOME/.cache/ss-rs-ng-gui-target}"
export MACOSX_DEPLOYMENT_TARGET=11.0

for t in aarch64-apple-darwin x86_64-apple-darwin; do
    rustup target list --installed | grep -qx "$t" || rustup target add "$t"
done
cargo tauri --version >/dev/null 2>&1 || cargo install tauri-cli --version "^2" --locked

# Ad-hoc signing needs no identity, so a build without the Developer ID works
# too; nothing ad-hoc signed can be notarized.
if [ -n "${NO_SIGN:-}" ]; then
    export APPLE_SIGNING_IDENTITY=-
    NOTARY_ISSUER=
fi

# tauri notarizes and staples the .app itself when these are set
if [ -n "$NOTARY_ISSUER" ]; then
    export APPLE_API_KEY="$NOTARY_KEY_ID"
    export APPLE_API_ISSUER="$NOTARY_ISSUER"
    export APPLE_API_KEY_PATH="$NOTARY_KEY"
fi

name=ss-rs-ng
if [ -n "${VOICELESS:-}" ]; then
    export SSRSNG_BAKE=none
    name=ss-rs-ng-voiceless
else
    export SSRSNG_BAKE=rs,ss
fi

bundle="$CARGO_TARGET_DIR/universal-apple-darwin/release/bundle"
rm -rf "$bundle"
cargo tauri build --target universal-apple-darwin --bundles app

app="$bundle/macos/ss-rs-ng.app"
codesign --verify --deep --strict --verbose=2 "$app"
if [ -z "${NO_SIGN:-}" ]; then
    codesign -dvv "$app" 2>&1 | grep -E "Authority=Developer ID Application|Timestamp"
fi

# The renderer is this same executable started with --render: prove both
# slices speak before anything is shipped. A voiceless one has nothing to
# speak with, so it has to say so.
exe="$app/Contents/MacOS/ss-rs-ng-gui"
for a in arm64 x86_64; do
    if [ -n "${VOICELESS:-}" ]; then
        if printf 'Testing.' | arch -$a "$exe" --render realspeak Tom 100 50 2>&1 >/dev/null | grep -q "not built in"; then
            echo "$a slice runs (no voice built in)"
        else
            echo "$a slice did not start" >&2
            exit 1
        fi
        continue
    fi
    n=$(printf 'Testing one two three.' | arch -$a "$exe" --render realspeak Tom 100 50 | wc -c)
    [ "$n" -gt 10000 ] || { echo "$a slice rendered $n bytes" >&2; exit 1; }
    echo "$a slice renders: $n bytes"
done

# Not tauri's dmg bundler: its bundle_dmg.sh lays the window out by scripting
# Finder, which fails over SSH. hdiutil needs no session. ditto keeps the
# stapled ticket and extended attributes that cp -R can drop.
version=$(sed -n 's/^  "version": "\(.*\)",$/\1/p' tauri.conf.json)
dmg="$bundle/${name}_${version}_universal.dmg"
stage=$(mktemp -d)
ditto "$app" "$stage/ss-rs-ng.app"
ln -s /Applications "$stage/Applications"
# hdiutil fails now and then with "Resource busy" while XProtect or Spotlight
# is still scanning the freshly copied app, most often on CI's runners. It
# goes through on a later try.
for try in 1 2 3 4 5; do
    hdiutil create -volname ss-rs-ng -srcfolder "$stage" -format ULFO -ov "$dmg" && break
    [ "$try" -lt 5 ] || exit 1
    echo "hdiutil create failed (try $try of 5); again in $((try * 10)) s" >&2
    sleep $((try * 10))
done
rm -rf "$stage"

if [ -n "$NOTARY_ISSUER" ]; then
    # the app inside is stapled already; this staples the image too, so it
    # opens offline on first launch
    codesign --force --timestamp --sign "$SIGN_ID" "$dmg"
    xcrun notarytool submit "$dmg" --wait \
        --key "$NOTARY_KEY" --key-id "$NOTARY_KEY_ID" --issuer "$NOTARY_ISSUER"
    xcrun stapler staple "$dmg"
    spctl --assess --type open --context context:primary-signature --verbose=2 "$dmg"
    state=notarized
else
    state="not notarized"
fi

mkdir -p dist
cp "$dmg" dist/
echo "dist/$(basename "$dmg"): $state"

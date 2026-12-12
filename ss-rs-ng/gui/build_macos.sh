#!/bin/bash
# Build ss-rs-ng.app and its .dmg for macOS as one universal bundle (Apple
# silicon + Intel), signed with the Developer ID certificate pinned in
# tauri.conf.json and notarized with the App Store Connect API key. The app
# carries the system speech extension (ttsbuild/ttsvoice/macos): every voice
# it lists becomes a macOS voice, once the app is notarized.
#
#     ./build_macos.sh
#     VOICELESS=1 ./build_macos.sh         # no voice built in: ss-rs-ng-voiceless_*.dmg
#     NOTARY_ISSUER= ./build_macos.sh      # sign only
#     NO_SIGN=1 ./build_macos.sh           # ad-hoc signed, not notarized (CI's pull requests)
#     DIST_DIR=/tmp/out ./build_macos.sh   # the .dmg somewhere other than dist/
#     TTSVOICE_DIR=../../ttsbuild/ttsvoice ./build_macos.sh   # not the submodule's
#
# Run on the Mac, from this folder. Over SSH the login keychain is locked and
# codesign fails with errSecInternalComponent; run `security unlock-keychain`
# first (build_targets.ps1 does). The .dmg lands in dist/.
#
# Nothing is baked in. The full build ships both Toms' files (../speech/rs
# and ../speech/ss, tauri.macos.conf.json) and moves them into the speech
# extension, where the app's binary reads them too, so the app carries them
# once instead of in two baked binaries (crates/ss-rs-ng/src/bundle.rs).

set -euo pipefail

NOTARY_KEY="${NOTARY_KEY:-$HOME/Desktop/AuthKey_9BK7245XTR.p8}"
NOTARY_KEY_ID="${NOTARY_KEY_ID:-9BK7245XTR}"
NOTARY_ISSUER="${NOTARY_ISSUER:-cf1db9e5-65cc-4af6-a1a5-a6516e4b1d88}"
SIGN_ID="303D624AEF460613E64D9F807DBB15B7939369B9"
here=$(cd "$(dirname "$0")" && pwd -P)
dist="${DIST_DIR:-dist}"
ttsvoice="${TTSVOICE_DIR:-$here/../ttsbuild/ttsvoice}"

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
# too; nothing ad-hoc signed can be notarized, and macOS lists the speech
# extension's voices only from a notarized app.
sign=$SIGN_ID
if [ -n "${NO_SIGN:-}" ]; then
    export APPLE_SIGNING_IDENTITY=-
    sign=-
    NOTARY_ISSUER=
fi

# No APPLE_API_* for tauri: it would notarize the app before the extension
# goes in, which breaks the seal; the .dmg is notarized below instead.
unset APPLE_API_KEY APPLE_API_ISSUER APPLE_API_KEY_PATH

export SSRSNG_BAKE=none
name=ss-rs-ng
build=(--target universal-apple-darwin --bundles app)
moves=(--move-resource speech/rs --move-resource speech/ss)
if [ -n "${VOICELESS:-}" ]; then
    name=ss-rs-ng-voiceless
    # tauri.voiceless.json: updates from the voiceless installers
    build+=(--config '{"bundle":{"resources":null}}' --config tauri.voiceless.json)
    moves=()
fi
# CI's release version, as installers need it (ttsbuild/calver/SPEC.md)
if [ -n "${TTSBUILD_TAURI_CONFIG:-}" ]; then
    build+=(--config "$TTSBUILD_TAURI_CONFIG")
fi

bundle="$CARGO_TARGET_DIR/universal-apple-darwin/release/bundle"
rm -rf "$bundle"
cargo tauri build "${build[@]}"

# The extension runs a copy of the app's own binary as its engine, sandboxed;
# the sandbox lets it read voices from its own bundle and, besides, only from
# the user's voices folder (ss_rs_ng::user_voices; voice_roots has no other
# place on macOS).
app="$bundle/macos/ss-rs-ng.app"
bash "$ttsvoice/macos/build_appex.sh" --app "$app" \
    --helper "$app/Contents/MacOS/ss-rs-ng-gui" \
    --bundle-id io.github.wagwan-piffting-blud.ss-rs-ng --product ss-rs-ng \
    --voices-dir "~/Library/Application Support/ss-rs-ng/voices" \
    "${moves[@]+"${moves[@]}"}" --sign "$sign" --resign-app
codesign --verify --deep --strict --verbose=2 "$app"

if [ -z "${NO_SIGN:-}" ]; then
    codesign -dvv "$app" 2>&1 | grep -E "Authority=Developer ID Application|Timestamp"
fi

# The renderer is this same executable started with --render: prove both
# slices speak, from the files the extension holds, before anything is
# shipped, and list them first as the baked Toms were. A voiceless one has
# nothing to speak with, so it has to say so.
exe="$app/Contents/MacOS/ss-rs-ng-gui"
speech="$app/Contents/PlugIns/TTSVoice.appex/Contents/Resources/speech"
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
    n=$(printf 'Testing one two three.' | arch -$a "$exe" --render realspeak Tom 100 50 "$speech/rs" | wc -c)
    [ "$n" -gt 10000 ] || { echo "$a slice rendered $n bytes" >&2; exit 1; }
    list=$(arch -$a "$exe" --ttsvoice voices)
    first=$(printf '%s\n' "$list" | awk -F'"' '/"id":/ { print $4; exit }')
    [ "$first" = realspeak-tom ] || { echo "$a slice lists ${first:-no voice} first" >&2; exit 1; }
    echo "$a slice renders: $n bytes; lists realspeak-tom first"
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

mkdir -p "$dist"
if [ -n "$NOTARY_ISSUER" ]; then
    # One submission: Apple notarizes only the outermost container, and the
    # image's ticket covers the app inside it. Opening the stapled image
    # registers that ticket, so the app dragged out of it passes offline.
    codesign --force --timestamp --sign "$SIGN_ID" "$dmg"
    xcrun notarytool submit "$dmg" --wait \
        --key "$NOTARY_KEY" --key-id "$NOTARY_KEY_ID" --issuer "$NOTARY_ISSUER"
    xcrun stapler staple "$dmg"
    spctl --assess --type open --context context:primary-signature --verbose=2 "$dmg"
    # The app beside the image has the same cdhash, so its ticket exists
    # too; stapled, it becomes the updater's archive. A ticket can lag the
    # verdict by a few seconds.
    for try in 1 2 3 4 5; do
        xcrun stapler staple "$app" && break
        [ "$try" -lt 5 ] || exit 1
        sleep 15
    done
    spctl --assess --type execute --verbose=2 "$app"
    COPYFILE_DISABLE=1 tar -czf "$dist/$(basename "$dmg" .dmg).app.tar.gz" -C "$(dirname "$app")" "$(basename "$app")"
    state=notarized
else
    state="not notarized"
fi

cp "$dmg" "$dist/"
echo "$dist/$(basename "$dmg"): $state"

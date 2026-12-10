#!/bin/sh
# Build ss-rs-ng for macOS as ONE universal binary (Apple silicon + Intel),
# sign it with the Developer ID and notarize it. The steps are shared by every
# engine and live in ttsbuild/build_macos.common.sh, which explains them; this
# file holds what is ss-rs-ng's own: its signing identity, notary key and
# checks.
# Runs on a Mac; build_targets.ps1 drives it over ssh from Linux.
#
#     sh build_macos.sh                build, sign, check both slices, notarize
#     sh build_macos.sh --no-check     skip the slice check
#     sh build_macos.sh --no-notarize  sign only
#     sh build_macos.sh --no-sign      leave the linker's ad-hoc signature

set -eu

# ---- per-app -----------------------------------------------------------------

APP=ss-rs-ng
IDENT=com.wags.ss-rs-ng
CRATE_DIR=.
CARGO_SEL="-p ss-rs-ng"
TARGET_CACHE=ss-rs-ng-target
MACOS_MIN=

# By SHA-1, not name: the expiring G1 and the new G2 Developer ID Application
# certificates share a name, and codesign refuses an ambiguous one.
SIGN_ID=303D624AEF460613E64D9F807DBB15B7939369B9
NOTARY_KEY_ID=9BK7245XTR
NOTARY_ISSUER=cf1db9e5-65cc-4af6-a1a5-a6516e4b1d88
NOTARY_KEY="$HOME/Desktop/AuthKey_9BK7245XTR.p8"

# Hardened runtime needs no entitlements here: the guest window is mapped
# read/write, never executable.
app_env() {
    export CARGO_PROFILE_RELEASE_STRIP=debuginfo
    # Written by build_targets.ps1 (-Bake); absent (CI), both Toms are built in.
    if [ -s "$ROOT/.ssrsng_bake" ]; then
        SSRSNG_BAKE="$(cat "$ROOT/.ssrsng_bake")"
        export SSRSNG_BAKE
    fi
}

# $1 the signed universal binary, $2 the slices this Mac can run.
# Every slice renders each Tom from speech/ and, when built in, from inside,
# all to the same bytes; build_targets.ps1 -Check holds them to
# windows-amd64's.
app_check() {
    t="Is this the right road? Yes -- turn left at the third light, then go 2.5 miles north."
    for s in $2; do
        arch -$s "$1" -V
    done
    for p in realspeak scansoft; do
        case $p in realspeak) d="$ROOT/speech/rs" ;; *) d="$ROOT/speech/ss" ;; esac
        ref=""
        for s in $2; do
            for how in "--speech $d" "--version $p"; do
                case "$how" in
                    --version*) arch -$s "$1" -V | grep -q "^$p *: .*; built in: .*Tom" || continue ;;
                esac
                h=$(arch -$s "$1" -q $how --raw -o - "$t" | shasum -a 256 | cut -c1-16)
                # the hash of no output at all
                if [ "$h" = e3b0c44298fc1c14 ]; then
                    echo "$p, $s, $how: no audio" >&2
                    exit 1
                fi
                [ -n "$ref" ] || ref=$h
                if [ "$h" != "$ref" ]; then
                    echo "$p, $s, $how: $h, the first was $ref" >&2
                    exit 1
                fi
            done
        done
        echo "$p: every slice and source renders $ref"
    done
}

# ---- end per-app -------------------------------------------------------------

ROOT=$(cd "$(dirname "$0")" && pwd -P)
. "$ROOT/ttsbuild/build_macos.common.sh"

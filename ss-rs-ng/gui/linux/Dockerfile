# ss-rs-ng for Linux: .deb and .AppImage, built in Ubuntu 22.04 so the result
# runs on glibc 2.35 and newer (Ubuntu 22.04+, Debian 12+, Raspberry Pi OS
# bookworm+). The context is ss-rs-ng; Dockerfile.dockerignore keeps its build
# output, notes and oracle out.
#
# build_targets.ps1 runs it; by hand, from ss-rs-ng:
#     docker build --platform linux/amd64 --build-arg FLAVOR=voiceless \
#         -f gui/linux/Dockerfile --output type=local,dest=out .
#
# --build-arg FLAVOR=full (the default) builds both Toms in from speech/;
# voiceless leaves them out (SSRSNG_BAKE=none).
#
# Built natively on each host (this machine or CI's ubuntu-24.04 for amd64,
# the Pi 5 or CI's ubuntu-24.04-arm for arm64): under qemu the 52 MB
# translated engine takes hours to compile.

# ttsbuild's docker/gui-base, published by its gui-base workflow: Ubuntu 22.04
# with Tauri's build dependencies, Rust stable, cargo-tauri and sccache. In CI,
# build_targets.ps1 hands this build the Actions cache's credentials as the
# secrets gha_token and gha_url, and rustc runs through sccache; without them
# it runs as is.
FROM ghcr.io/wagwan-piffting-blud/ttsbuild-gui-base:22.04 AS base

WORKDIR /src/ss-rs-ng

FROM base AS build
ARG FLAVOR=full
# --build-arg TAURI_FLAGS=--verbose shows linuxdeploy's own output on failure
ARG TAURI_FLAGS=""
# The release version CI hands the build (ttsbuild/calver/SPEC.md); unset
# outside a release run.
ARG TTSBUILD_VERSION
ARG TTSBUILD_REPO
ARG TTSBUILD_TAURI_CONFIG
COPY . .
# Speak plays through WebKit's <audio>, which is GStreamer; the AppImage
# carries the plugins above (bundleMediaFramework in tauri.conf.json), or
# WebKit finds no autoaudiosink and its web process crashes. The gstreamer
# linuxdeploy plugin needs patchelf.
# linuxdeploy is itself an AppImage, and a container has no FUSE to mount it;
# its strip is too old for current toolchains' sections, hence NO_STRIP. The
# bundle folder goes first: /target is a cache shared by both flavors, and a
# stale AppDir would carry one flavor's binary into the other.
# The renderer is the same executable started with --render: a full build
# must speak, a voiceless one must say it has nothing to speak with.
ENV APPIMAGE_EXTRACT_AND_RUN=1 \
    NO_STRIP=true \
    CARGO_TARGET_DIR=/target
# The target cache's id is this engine's own: without one BuildKit keys the
# mount by its path, and every engine's GUI build on a host shares /target.
RUN --mount=type=cache,target=/root/.cargo/registry \
    --mount=type=cache,id=ss-rs-ng-gui-target,sharing=locked,target=/target \
    --mount=type=secret,id=gha_token \
    --mount=type=secret,id=gha_url \
    if [ -s /run/secrets/gha_token ]; then \
        export ACTIONS_RUNTIME_TOKEN="$(cat /run/secrets/gha_token)" \
               ACTIONS_RESULTS_URL="$(cat /run/secrets/gha_url)" \
               ACTIONS_CACHE_SERVICE_V2=on SCCACHE_GHA_ENABLED=true; \
        if sccache --start-server; then \
            export RUSTC_WRAPPER=sccache; \
        else \
            echo "sccache did not start; compiling without it"; \
        fi; \
    fi \
    && if [ -n "$TTSBUILD_TAURI_CONFIG" ]; then \
        printf '%s' "$TTSBUILD_TAURI_CONFIG" > /tmp/ttsbuild-tauri.json && set -- --config /tmp/ttsbuild-tauri.json; \
    fi \
    && if [ "$FLAVOR" = full ]; then \
        export SSRSNG_BAKE=rs,ss; \
    else \
        export SSRSNG_BAKE=none; \
        set -- "$@" --config tauri.voiceless.json; \
    fi \
    && cd gui \
    && rm -rf /target/release/bundle \
    && cargo tauri build --bundles deb,appimage $TAURI_FLAGS "$@" \
    && if [ "$FLAVOR" = full ]; then \
        n=$(printf 'Testing one two three.' | /target/release/ss-rs-ng-gui --render realspeak Tom 100 50 | wc -c) \
        && echo "the renderer made $n bytes" && test "$n" -gt 10000; \
    else \
        printf 'Testing.' | /target/release/ss-rs-ng-gui --render realspeak Tom 100 50 2>&1 >/dev/null | grep "not built in"; \
    fi \
    && mkdir /out \
    && cp /target/release/bundle/deb/*.deb /target/release/bundle/appimage/*.AppImage /out/ \
    && { [ -z "$RUSTC_WRAPPER" ] || sccache --show-stats; }

FROM scratch
COPY --from=build /out/ /

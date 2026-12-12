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

FROM ubuntu:22.04 AS base

ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
        build-essential ca-certificates curl wget file pkg-config \
        libwebkit2gtk-4.1-dev libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev \
        xdg-utils \
        gstreamer1.0-plugins-base gstreamer1.0-plugins-good patchelf \
    && rm -rf /var/lib/apt/lists/*

RUN curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain stable
ENV PATH=/root/.cargo/bin:$PATH
# Tauri's own build, not `cargo install`: compiling it took CI ~10 minutes a
# run. It needs glibc 2.35 at most. Keep in step with TAURI_CLI_VERSION in
# ttsbuild's engine.yml.
ARG TAURI_CLI_VERSION=2.13.0
RUN curl -fsSL "https://github.com/tauri-apps/tauri/releases/download/tauri-cli-v${TAURI_CLI_VERSION}/cargo-tauri-$(uname -m)-unknown-linux-gnu.tgz" \
        | tar -xz -C /root/.cargo/bin cargo-tauri \
    && cargo tauri --version

WORKDIR /src/ss-rs-ng

FROM base AS build
ARG FLAVOR=full
# --build-arg TAURI_FLAGS=--verbose shows linuxdeploy's own output on failure
ARG TAURI_FLAGS=""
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
    if [ "$FLAVOR" = full ]; then \
        export SSRSNG_BAKE=rs,ss; \
    else \
        export SSRSNG_BAKE=none; \
    fi \
    && cd gui \
    && rm -rf /target/release/bundle \
    && cargo tauri build --bundles deb,appimage $TAURI_FLAGS \
    && if [ "$FLAVOR" = full ]; then \
        n=$(printf 'Testing one two three.' | /target/release/ss-rs-ng-gui --render realspeak Tom 100 50 | wc -c) \
        && echo "the renderer made $n bytes" && test "$n" -gt 10000; \
    else \
        printf 'Testing.' | /target/release/ss-rs-ng-gui --render realspeak Tom 100 50 2>&1 >/dev/null | grep "not built in"; \
    fi \
    && mkdir /out \
    && cp /target/release/bundle/deb/*.deb /target/release/bundle/appimage/*.AppImage /out/

FROM scratch
COPY --from=build /out/ /

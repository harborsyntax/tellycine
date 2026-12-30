#!/usr/bin/env bash
# Gets what building needs, for Linux on x86-64: the webOS SDK (the compiler and the TV's libraries,
# about 350 MB), ares-package, which makes the package TVs install, and SDL for webOS, which it builds
# (with cmake). Rust itself comes from rustup, which reads rust-toolchain.toml.
set -euo pipefail

sdk=${WEBOS_SDK:-$HOME/webos-sdk}
download=$(mktemp -d)
trap 'rm -rf "$download"' EXIT

fetch() { # address, sha256
    curl -fL --retry 3 -o "$download/file.tar.gz" "$1"
    echo "$2  $download/file.tar.gz" | sha256sum -c -
}

if [ ! -x "$sdk/bin/arm-webos-linux-gnueabi-gcc" ]; then
    fetch https://github.com/openlgtv/buildroot-nc4/releases/download/2026.11-webos/arm-webos-linux-gnueabi_sdk-buildroot-x86_64.tar.gz \
        6037927d651a0ee7721337af5ee23f015cde5cfac298cd457db9d5f3df6c56f6
    mkdir -p "$sdk"
    tar xzf "$download/file.tar.gz" -C "$sdk" --strip-components=1
    "$sdk/relocate-sdk.sh"
fi
if [ ! -x "$sdk/ares/ares-package" ]; then
    fetch https://github.com/webosbrew/ares-cli-rs/releases/download/v0.7.3/ares-cli-rs-v0.7.3-linux-x86_64.tar.gz \
        4cc59a6d4a3a1835eaea7d7f789b0de3be3eb7e7f8feb01436bc6a434120c9ae
    mkdir -p "$sdk/ares"
    tar xzf "$download/file.tar.gz" -C "$sdk/ares" --strip-components=1
fi
# The SDK's SDL is only a placeholder. This is the webOS one, pinned to a commit, with just the window,
# OpenGL ES and the remote's keys: linked into the app, so it doesn't depend on the TV's. (It doesn't
# compile without game controllers, which the app never starts.)
sdl=195cc1c52835e9189e13c90b768caeffb0ca9350
if [ "$(cat "$sdk/sdl-webos/commit" 2> /dev/null)" != "$sdl" ]; then
    git init -q "$download/sdl"
    git -C "$download/sdl" fetch -q --depth 1 https://github.com/webosbrew/SDL-webOS "$sdl"
    git -C "$download/sdl" checkout -q FETCH_HEAD
    cmake -S "$download/sdl" -B "$download/sdl-build" \
        -DCMAKE_TOOLCHAIN_FILE="$sdk/share/buildroot/toolchainfile.cmake" \
        -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$sdk/sdl-webos" -DCMAKE_INSTALL_LIBDIR=lib \
        -DWEBOS=ON -DSDL_SHARED=OFF -DSDL_STATIC=ON -DSDL_STATIC_PIC=ON -DSDL_TEST=OFF -DSDL_VENDOR_INFO="webOS" \
        -DSDL_{AUDIO,RENDER,POWER}=OFF \
        -DSDL_{X11,KMSDRM,OFFSCREEN,DUMMYVIDEO,OPENGL,DBUS,IBUS}=OFF
    cmake --build "$download/sdl-build" --parallel
    rm -rf "$sdk/sdl-webos"
    cmake --install "$download/sdl-build"
    echo "$sdl" > "$sdk/sdl-webos/commit"
fi
echo "Ready to build, with the SDK in $sdk"

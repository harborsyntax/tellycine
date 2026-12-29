#!/usr/bin/env bash
# Downloads the webOS SDK (the compiler and the TV's libraries, about 350 MB) for Linux on x86-64.
# Rust itself comes from rustup, which reads rust-toolchain.toml.
set -euo pipefail

release=2026.11-webos
file=arm-webos-linux-gnueabi_sdk-buildroot-x86_64.tar.gz
sha256=6037927d651a0ee7721337af5ee23f015cde5cfac298cd457db9d5f3df6c56f6
sdk=${WEBOS_SDK:-$HOME/webos-sdk}

if [ -x "$sdk/bin/arm-webos-linux-gnueabi-gcc" ]; then
    echo "The SDK is already in $sdk"
    exit
fi
download=$(mktemp -d)
trap 'rm -rf "$download"' EXIT
curl -fL --retry 3 -o "$download/$file" "https://github.com/openlgtv/buildroot-nc4/releases/download/$release/$file"
echo "$sha256  $download/$file" | sha256sum -c -
mkdir -p "$sdk"
tar xzf "$download/$file" -C "$sdk" --strip-components=1
"$sdk/relocate-sdk.sh"
echo "The SDK is in $sdk"

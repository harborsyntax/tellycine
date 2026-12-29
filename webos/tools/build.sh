#!/usr/bin/env bash
# Builds the app for the TV and packs it: out/tellycine.ipk. Run tools/setup.sh first.
set -euo pipefail
cd "$(dirname "$0")/.."

sdk=${WEBOS_SDK:-$HOME/webos-sdk}
target=armv7-unknown-linux-gnueabi
export WEBOS_SYSROOT=$sdk/arm-webos-linux-gnueabi/sysroot
export CARGO_TARGET_ARMV7_UNKNOWN_LINUX_GNUEABI_LINKER=$sdk/bin/arm-webos-linux-gnueabi-gcc

cargo build --release --locked --target "$target" -p tellycine
python3 tools/package.py "target/$target/release/tellycine" out/tellycine.ipk

#!/usr/bin/env bash
# Builds the app for the TV and packs it: out/tellycine.ipk. Run tools/setup.sh first.
set -euo pipefail
cd "$(dirname "$0")/.."

export WEBOS_SDK=${WEBOS_SDK:-$HOME/webos-sdk}
target=armv7-unknown-linux-gnueabi
export CARGO_TARGET_ARMV7_UNKNOWN_LINUX_GNUEABI_LINKER=$WEBOS_SDK/bin/arm-webos-linux-gnueabi-gcc
# For the parts of the TLS library that are C.
export CC_armv7_unknown_linux_gnueabi=$WEBOS_SDK/bin/arm-webos-linux-gnueabi-gcc
export AR_armv7_unknown_linux_gnueabi=$WEBOS_SDK/bin/arm-webos-linux-gnueabi-ar

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml)
if ! grep -q "\"version\": \"$version\"" ipk/appinfo.json; then
    echo "ipk/appinfo.json doesn't have Cargo.toml's version, $version" >&2
    exit 1
fi
cargo build --release --locked --target "$target" -p tellycine

# The TV refuses packages that aren't quite as LG's own tools make them, so leave it to ares-package.
rm -rf out
mkdir -p out/app
cp ipk/* "target/$target/release/tellycine" out/app/
tools/licences.py out/app/LICENSES.txt
"$WEBOS_SDK/ares/ares-package" out/app -o out > /dev/null
mv out/*.ipk out/tellycine.ipk
ls -l out/tellycine.ipk

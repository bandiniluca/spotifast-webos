#!/usr/bin/env bash
# Build and package the webOS host spike (milestone 1) as an IPK.
#
#   WEBOS_SDK=/opt/arm-webos-linux-gnueabi_sdk-buildroot ./webos/build.sh
#
# Needs: the webosbrew native toolchain (buildroot-nc4), a nightly Rust with
# rust-src (for -Zbuild-std on the custom softfp+NEON target), and ares-cli
# or webosbrew's `ares-package` for the IPK.
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
: "${WEBOS_SDK:?point WEBOS_SDK at the extracted arm-webos-linux-gnueabi_sdk-buildroot}"
CRATE="${CRATE:-$HERE/host-spike}"
TARGET_JSON="$HERE/targets/armv7-webos-linux-gnueabi.json"
TARGET=armv7-webos-linux-gnueabi
SYSROOT="$WEBOS_SDK/arm-webos-linux-gnueabi/sysroot"

export PATH="$WEBOS_SDK/bin:$PATH"
export CC_armv7_webos_linux_gnueabi=arm-webos-linux-gnueabi-gcc
export CXX_armv7_webos_linux_gnueabi=arm-webos-linux-gnueabi-g++
export AR_armv7_webos_linux_gnueabi=arm-webos-linux-gnueabi-ar
# The toolchain already defaults to -mfloat-abi=softfp -mfpu=neon; be explicit
# so C dependencies match the Rust side.
export CFLAGS_armv7_webos_linux_gnueabi="-march=armv7-a -mfpu=neon-vfpv4 -mfloat-abi=softfp -O2"
export CXXFLAGS_armv7_webos_linux_gnueabi="$CFLAGS_armv7_webos_linux_gnueabi"
export PKG_CONFIG_SYSROOT_DIR="$SYSROOT"
export PKG_CONFIG_PATH="$SYSROOT/usr/lib/pkgconfig:$SYSROOT/usr/share/pkgconfig"
export PKG_CONFIG_ALLOW_CROSS=1
export RUSTFLAGS="${RUSTFLAGS:-} -L $SYSROOT/usr/lib"

(cd "$CRATE" && cargo +nightly build --release \
  -Zjson-target-spec -Zbuild-std=std,panic_abort \
  --target "$TARGET_JSON")

BIN="$(find "$CRATE/target/$TARGET/release" -maxdepth 1 -type f -executable -name 'spotifast*' | head -1)"
OUT="$HERE/out/pkg"
rm -rf "$OUT" && mkdir -p "$OUT/lib"
cp "$HERE/package/appinfo.json" "$HERE/package/run.sh" "$OUT/"
cp "$BIN" "$OUT/spotifast"
chmod +x "$OUT/run.sh" "$OUT/spotifast"
ICON_SRC="$HERE/../packaging/macos/icon-1024.png"
if command -v convert >/dev/null; then
  convert "$ICON_SRC" -resize 80x80 "$OUT/icon.png"
  convert "$ICON_SRC" -resize 130x130 "$OUT/icon_large.png"
else
  cp "$ICON_SRC" "$OUT/icon.png"; cp "$ICON_SRC" "$OUT/icon_large.png"
fi
# Bundle the SDL2 backport if provided, for older TVs whose SDL2 is too old.
if [ -n "${SDL2_LIB:-}" ]; then cp -L "$SDL2_LIB" "$OUT/lib/libSDL2-2.0.so.0"; fi

ares-package "$OUT" -o "$HERE/out"
echo "IPK in $HERE/out. Install: ares-install -d tv $HERE/out/*.ipk  (or drop it in Homebrew Channel / Dev Manager)"

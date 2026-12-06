#!/usr/bin/env bash
# Build and package an IPK for webOS TVs.
#
#   WEBOS_SDK=/opt/arm-webos-linux-gnueabi_sdk-buildroot ./webos/build.sh
#   WEBOS_SDK=... TARGET=spike ./webos/build.sh     # the M1 host spike instead
#
# Needs: the webosbrew native toolchain (buildroot-nc4), a nightly Rust with
# rust-src (for -Zbuild-std on the custom softfp+NEON target), ares-cli for
# `ares-package`, and for Spotifast fastframe with the webOS changes:
# FASTFRAME=/path/to/checkout, or by default the pinned commit below,
# cloned into webos/out (see PORTING.md).
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
: "${WEBOS_SDK:?point WEBOS_SDK at the extracted arm-webos-linux-gnueabi_sdk-buildroot}"
TRIPLE=armv7-webos-linux-gnueabi
FASTFRAME_REPO=https://github.com/bandiniluca/fastframe-webos
FASTFRAME_REV=dddfe35

case "${TARGET:-spotifast}" in
  spotifast)
    if [ -z "${FASTFRAME:-}" ]; then
      FASTFRAME="$HERE/out/fastframe"
      [ -d "$FASTFRAME/.git" ] || git clone --quiet "$FASTFRAME_REPO" "$FASTFRAME"
      git -C "$FASTFRAME" fetch --quiet origin
      git -C "$FASTFRAME" checkout --quiet --detach "$FASTFRAME_REV"
      export FASTFRAME
    fi
    (cd "$HERE/.." && "$HERE/cargo.sh" build --release --no-default-features --bin spotifast)
    BIN="$HERE/../target/webos/$TRIPLE/release/spotifast"
    ;;
  spike)
    (cd "$HERE/host-spike" && FASTFRAME= "$HERE/cargo.sh" build --release)
    BIN="$HERE/host-spike/target/webos/$TRIPLE/release/spotifast-webos-host-spike"
    ;;
  *) echo "TARGET is spotifast or spike" >&2; exit 1 ;;
esac

OUT="$HERE/out/pkg"
rm -rf "$OUT" && mkdir -p "$OUT/lib"
cp "$HERE/package/appinfo.json" "$HERE/package/run.sh" "$OUT/"
# MIT asks for the notice in every copy, binaries included.
cp "$HERE/../LICENSE" "$OUT/LICENSE"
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

#!/usr/bin/env bash
# Run cargo for the webOS target with the SDK's toolchain and sysroot.
#
#   WEBOS_SDK=/opt/arm-webos-linux-gnueabi_sdk-buildroot FASTFRAME=/fastframe \
#     ./webos/cargo.sh check --no-default-features
#
# Run it from the crate to build (the repository root for Spotifast, or
# webos/host-spike). Output goes to that crate's target/webos, apart from
# the host's own builds (AGENTS.md, Disk use).
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
: "${WEBOS_SDK:?point WEBOS_SDK at the extracted arm-webos-linux-gnueabi_sdk-buildroot}"
SYSROOT="$WEBOS_SDK/arm-webos-linux-gnueabi/sysroot"

export PATH="$WEBOS_SDK/bin:$PATH"
export CC_armv7_webos_linux_gnueabi=arm-webos-linux-gnueabi-gcc
export CXX_armv7_webos_linux_gnueabi=arm-webos-linux-gnueabi-g++
export AR_armv7_webos_linux_gnueabi=arm-webos-linux-gnueabi-ar
# The toolchain already defaults to softfp and NEON; be explicit so C
# dependencies match the Rust side.
export CFLAGS_armv7_webos_linux_gnueabi="-march=armv7-a -mfpu=neon-vfpv4 -mfloat-abi=softfp -O2"
export CXXFLAGS_armv7_webos_linux_gnueabi="$CFLAGS_armv7_webos_linux_gnueabi"
export PKG_CONFIG_SYSROOT_DIR="$SYSROOT"
export PKG_CONFIG_PATH="$SYSROOT/usr/lib/pkgconfig:$SYSROOT/usr/share/pkgconfig"
export PKG_CONFIG_ALLOW_CROSS=1
export RUSTFLAGS="${RUSTFLAGS:-} -L $SYSROOT/usr/lib"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target/webos}"

# FASTFRAME=/path/to/fastframe builds against a local fastframe checkout
# carrying the webOS changes not yet upstream. Every fastframe crate is
# patched together, through --config and a lockfile of its own under the
# target dir, so Cargo.toml and Cargo.lock keep the policy-clean sources.
extra=()
if [ -n "${FASTFRAME:-}" ]; then
  for dir in "$FASTFRAME"/crates/*/; do
    name="$(basename "$dir")"
    extra+=(--config "patch.\"https://github.com/crmne/fastframe\".$name.path=\"${dir%/}\"")
  done
  lock="$CARGO_TARGET_DIR/Cargo.lock"
  mkdir -p "$CARGO_TARGET_DIR"
  [ -f "$lock" ] || cp Cargo.lock "$lock"
  extra+=(-Zlockfile-path --config "resolver.lockfile-path=\"$lock\"")
fi

cmd="$1"; shift
exec cargo +nightly "$cmd" -Zjson-target-spec -Zbuild-std=std,panic_abort \
  --target "$HERE/targets/armv7-webos-linux-gnueabi.json" "${extra[@]}" "$@"

#!/bin/sh
# Launcher: prefer the libraries bundled in the IPK (newer SDL2 backport),
# fall back to the TV's own. Logs go to the app's data dir for debugging.
APP_DIR="$(cd "$(dirname "$0")" && pwd)"
APP_ID=rocks.spotifast.tv
export LD_LIBRARY_PATH="$APP_DIR/lib:$LD_LIBRARY_PATH"
DATA="/media/developer/apps/usr/palm/data/$APP_ID"
# A jailed launch may not be allowed to create the data dir; use /tmp then.
mkdir -p "$DATA/config" "$DATA/cache" 2>/dev/null || DATA="/tmp/$APP_ID"
export XDG_CONFIG_HOME="${XDG_CONFIG_HOME:-$DATA/config}"
export XDG_CACHE_HOME="${XDG_CACHE_HOME:-$DATA/cache}"
mkdir -p "$XDG_CONFIG_HOME" "$XDG_CACHE_HOME"
export RUST_LOG="${RUST_LOG:-info}"
echo "--- launch $(date) uid=$(id -u) data=$DATA" >>"$XDG_CACHE_HOME/spotifast.log"
exec "$APP_DIR/spotifast" "$@" >>"$XDG_CACHE_HOME/spotifast.log" 2>&1

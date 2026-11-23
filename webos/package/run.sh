#!/bin/sh
# Launcher: prefer the libraries bundled in the IPK (newer SDL2 backport),
# fall back to the TV's own. Logs go next to the app's data for debugging.
APP_DIR="$(cd "$(dirname "$0")" && pwd)"
APP_ID=rocks.spotifast.tv
export LD_LIBRARY_PATH="$APP_DIR/lib:$LD_LIBRARY_PATH"
# webOS runs the app as an unprivileged user whose HOME is the app's own
# folder: writable, and kept across reboots (a reinstall replaces it). The
# usual data dir under /media/developer/apps/usr/palm/data is not
# writable for that user, and /tmp is lost at every restart.
DATA="${HOME:-$APP_DIR}/.spotifast"
mkdir -p "$DATA" 2>/dev/null || DATA="/tmp/$APP_ID"
export XDG_CONFIG_HOME="$DATA/config"
export XDG_CACHE_HOME="$DATA/cache"
export XDG_STATE_HOME="$DATA/state"
export XDG_DATA_HOME="$DATA/data"
mkdir -p "$XDG_CONFIG_HOME" "$XDG_CACHE_HOME" "$XDG_STATE_HOME" "$XDG_DATA_HOME"
LOG="$DATA/spotifast.log"
# webos/deploy.sh signin: links go to a file for another computer's browser.
[ -f "$DATA/open-elsewhere" ] && export SPOTIFAST_TV_OPEN_ELSEWHERE="$DATA/link"
# Keep the last run's log beside this one's.
[ -f "$LOG" ] && mv -f "$LOG" "$LOG.1"
# The TV's PulseAudio, which follows its audio routing (speakers, eARC,
# Bluetooth). webOS points XDG_RUNTIME_DIR at a root-owned /tmp/xdg, so
# clients would not find the socket on their own.
[ -S /var/run/pulse/native ] && export PULSE_SERVER="unix:/var/run/pulse/native"
export RUST_LOG="${RUST_LOG:-info}"
echo "--- launch $(date) uid=$(id -u) data=$DATA" >"$LOG"
# The launcher passes its launch parameters as JSON in the first argument
# ({"@system_native_app":true,...}), which Spotifast would take for a link.
case "${1:-}" in "{"*) shift ;; esac
exec "$APP_DIR/spotifast" "$@" >>"$LOG" 2>&1

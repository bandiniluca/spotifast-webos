#!/usr/bin/env bash
# Deploy Spotifast to the TV over SSH (rooted, Homebrew Channel).
#
#   ./webos/deploy.sh install   # copy + install the IPK, launch, follow the log
#   ./webos/deploy.sh quick     # swap only the binary (no reinstall), relaunch, follow the log
#   ./webos/deploy.sh up        # install + launch, no log follow (scripts, agents)
#   ./webos/deploy.sh launch | close | log | remove
#
# TV=other.ip ./webos/deploy.sh ...  to target another set.
set -euo pipefail

TV="${TV:-192.168.20.230}"
APP_ID=rocks.spotifast.tv
APPDIR=/media/developer/apps/usr/palm/applications/$APP_ID
LOG=/media/developer/apps/usr/palm/data/$APP_ID/cache/spotifast.log
HERE="$(cd "$(dirname "$0")" && pwd)"
SSH=(ssh -o ConnectTimeout=5 "root@$TV")
SCP=(scp -O -o ConnectTimeout=5)   # -O: the TV's Dropbear has no SFTP

# On webOS 5, `luna-send -n 1` can exit with no output and `-i` may never
# print the reply although the call is made (seen with launch). Give `-i`
# two seconds, print what arrived, and move on.
luna() { "${SSH[@]}" "luna-send -i '$1' '$2' & p=\$!; sleep 2; kill \$p 2>/dev/null; true"; }
launch() { luna luna://com.webos.applicationManager/launch "{\"id\":\"$APP_ID\"}"; }
close() { luna luna://com.webos.applicationManager/closeByAppId "{\"id\":\"$APP_ID\"}" || true; }
log() { "${SSH[@]}" "touch $LOG 2>/dev/null; tail -n 50 -f $LOG"; }

install() {
  local ipk
  ipk="$(ls -t "$HERE"/out/*.ipk 2>/dev/null | head -1)"
  [ -n "$ipk" ] || { echo "no IPK in $HERE/out; run webos/build.sh first" >&2; exit 1; }
  echo "installing $(basename "$ipk") on $TV"
  "${SCP[@]}" "$ipk" "root@$TV:/tmp/spotifast.ipk"
  # Waits for "installed" or "failed", then stops listening.
  "${SSH[@]}" "luna-send -w 60000 -i 'luna://com.webos.appInstallService/dev/install' \
    '{\"id\":\"com.ares.defaultName\",\"ipkUrl\":\"/tmp/spotifast.ipk\",\"subscribe\":true}' \
    | while read -r line; do echo \"\$line\"; case \"\$line\" in *'\"installed\"'*) exit 0;; *failed*|*FAILED*) exit 1;; esac; done; \
    rc=\$?; rm -f /tmp/spotifast.ipk; exit \$rc"
}

quick() {
  local bin="$HERE/out/pkg/spotifast"
  [ -x "$bin" ] || { echo "no $bin; run webos/build.sh first" >&2; exit 1; }
  close
  "${SCP[@]}" "$bin" "root@$TV:$APPDIR/spotifast"
  "${SSH[@]}" "chmod +x $APPDIR/spotifast"
}

remove() {
  "${SSH[@]}" "luna-send -w 30000 -i 'luna://com.webos.appInstallService/dev/remove' '{\"id\":\"$APP_ID\"}' \
    | while read -r line; do echo \"\$line\"; case \"\$line\" in *removed*|*failed*) exit 0;; esac; done"
}

case "${1:-install}" in
  install) install; launch; log ;;
  up) install; launch ;;
  quick) quick; launch; log ;;
  launch) launch ;;
  close) close ;;
  log) log ;;
  remove) close; remove ;;
  *) sed -n 2,10p "$0"; exit 1 ;;
esac

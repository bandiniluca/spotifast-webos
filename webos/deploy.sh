#!/usr/bin/env bash
# Deploy Spotifast to the TV over SSH (rooted, Homebrew Channel).
#
#   TV=<tv-ip> ./webos/deploy.sh install   # copy + install the IPK, launch, follow the log
#   TV=<tv-ip> ./webos/deploy.sh quick     # swap only the binary (no reinstall), relaunch, follow the log
#   TV=<tv-ip> ./webos/deploy.sh up        # install + launch, no log follow (scripts, agents)
#   TV=<tv-ip> ./webos/deploy.sh signin    # sign in through this computer's browser
#   TV=<tv-ip> ./webos/deploy.sh launch | close | log | remove
#
# Set TV to the TV's address, for example TV=192.168.1.50 ./webos/deploy.sh install
set -euo pipefail

TV="${TV:?set TV to the IP address of the TV, for example TV=192.168.1.50}"
APP_ID=rocks.spotifast.tv
APPDIR=/media/developer/apps/usr/palm/applications/$APP_ID
LOG=$APPDIR/.spotifast/spotifast.log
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
  # Polls the installer's replies in a file for "installed" or "failed":
  # piping `luna-send -i` (or using -w) can print nothing on webOS 5 while
  # the call is still made, which once passed for a successful install.
  "${SSH[@]}" "luna-send -i luna://com.webos.appInstallService/dev/install \
    '{\"id\":\"com.ares.defaultName\",\"ipkUrl\":\"/tmp/spotifast.ipk\",\"subscribe\":true}' \
    >/tmp/spotifast-install.log 2>&1 & p=\$!; rc=1; \
    for i in \$(seq 1 90); do \
      if grep -q '\"installed\"' /tmp/spotifast-install.log; then rc=0; break; fi; \
      if grep -q -i 'failed' /tmp/spotifast-install.log; then break; fi; sleep 1; done; \
    kill \$p 2>/dev/null; grep -o '\"state\":\"[^\"]*\"\\|errorText[^,]*' /tmp/spotifast-install.log | uniq | tail -3; \
    rm -f /tmp/spotifast-install.log /tmp/spotifast.ipk; \
    [ \$rc = 0 ] || echo 'install did not report success' >&2; exit \$rc"
}

quick() {
  local bin="$HERE/out/pkg/spotifast"
  [ -x "$bin" ] || { echo "no $bin; run webos/build.sh first" >&2; exit 1; }
  close
  "${SCP[@]}" "$bin" "root@$TV:$APPDIR/spotifast"
  "${SSH[@]}" "chmod +x $APPDIR/spotifast"
}

# Spotify's login page does not work in webOS 5's browser, and its sign-in
# redirects to 127.0.0.1 (always the device running the browser). So the
# TV hands the link to this computer, whose browser opens it, and ports 8989
# (Web API sign-in) and 8898 (playback approval) are forwarded to the TV, so
# the redirect reaches Spotifast there. Nothing else leaves the network.
signin() {
  local data=$APPDIR/.spotifast
  "${SSH[@]}" "touch $data/open-elsewhere; rm -f $data/link"
  close; sleep 1; "${SSH[@]}" "p=\$(pidof spotifast); [ -n \"\$p\" ] && kill \$p; true"; sleep 1
  launch
  "${SSH[@]}" -N -o ExitOnForwardFailure=yes \
    -L 8989:127.0.0.1:8989 -L 8898:127.0.0.1:8898 &
  local tunnel=$!
  trap 'kill $tunnel 2>/dev/null; "${SSH[@]}" "rm -f $data/open-elsewhere $data/link"' EXIT
  echo "Choose Sign in on the TV (and later Set up playback); each link opens here."
  local last="" link
  while kill -0 "$tunnel" 2>/dev/null; do
    link="$("${SSH[@]}" "cat $data/link 2>/dev/null; rm -f $data/link")"
    if [ -n "$link" ] && [ "$link" != "$last" ]; then
      last="$link"
      echo "opening a sign-in link in this computer's browser"
      open "$link" 2>/dev/null || xdg-open "$link"
    fi
    sleep 2
  done
}

remove() {
  "${SSH[@]}" "luna-send -w 30000 -i 'luna://com.webos.appInstallService/dev/remove' '{\"id\":\"$APP_ID\"}' \
    | while read -r line; do echo \"\$line\"; case \"\$line\" in *removed*|*failed*) exit 0;; esac; done"
}

case "${1:-install}" in
  install) install; launch; log ;;
  up) install; launch ;;
  signin) signin ;;
  quick) quick; launch; log ;;
  launch) launch ;;
  close) close ;;
  log) log ;;
  remove) close; remove ;;
  *) sed -n 2,11p "$0"; exit 1 ;;
esac

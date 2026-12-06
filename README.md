# Spotifast for webOS (unofficial)

An unofficial port of [Spotifast](https://github.com/crmne/spotifast), the
native Spotify client by Carmine Paolino, to LG webOS TVs.

**Not affiliated with or endorsed by Spotifast's author.** Please report
problems with the TV version [here](https://github.com/bandiniluca/spotifast-webos/issues),
not upstream. Spotifast is MIT licensed (see [LICENSE](LICENSE)); this port
keeps that licence. Spotify is a trademark of Spotify AB.

## What it is

Spotifast's own interface and player, running natively on the TV: Rust and
egui drawn with OpenGL ES 2 through LG's SDL2, playback through
[librespot](https://github.com/librespot-org/librespot). No browser engine,
no web app, no server in between. It uses about 44 MB of memory and next
to no CPU while idle.

Tested on an LG CX (webOS 5). The build targets webOS 4 and later on 32-bit
ARM TVs, but other models have not been tried yet.

## Status

Works:

- the full Spotifast interface, driven by the Magic Remote pointer and the
  remote's arrow, OK, Back and play/pause buttons;
- signing in, and staying signed in after a restart;
- playback through the TV's speakers or whatever audio output it uses.

Not yet:

- **typing**: LG's on-screen keyboard does not reach the app, so search
  does not work from the TV;
- **background playback**: after Home, reopening Spotifast from the
  launcher starts a fresh copy instead of returning to the running one;
- **a TV layout**: it is the desktop layout scaled up, without focus
  navigation by arrow keys;
- **signing in from the TV alone**: Spotify's login page does not work in
  webOS 5's browser, so sign-in currently goes through a computer (below).

## Requirements

- A **rooted** LG TV with [Homebrew Channel](https://github.com/webosbrew/webos-homebrew-channel)
  and its SSH server enabled.
- A **Spotify Premium** account.
- Your own **Spotify app Client ID**, as for desktop Spotifast (see
  [Getting started](https://spotifast.rocks/getting-started/)).
- To build: Docker or Linux, nightly Rust with `rust-src`, the
  [webosbrew native toolchain](https://github.com/openlgtv/buildroot-nc4),
  and `ares-cli` (`npm install -g @webos-tools/cli`).

## Build and install

```sh
WEBOS_SDK=/opt/arm-webos-linux-gnueabi_sdk-buildroot ./webos/build.sh
TV=<tv-ip> ./webos/deploy.sh install
```

`build.sh` produces `webos/out/rocks.spotifast.tv_0.1.0_all.ipk`, which you
can also install with webOS Dev Manager or Homebrew Channel. It fetches the
fastframe changes the TV needs from
[bandiniluca/fastframe-webos](https://github.com/bandiniluca/fastframe-webos).

## Sign in

1. Put your Client ID in the TV's settings, since it cannot be typed on the
   TV yet: add `"web_client_id": "<your id>"` to
   `/media/developer/apps/usr/palm/applications/rocks.spotifast.tv/.spotifast/config/spotifast/settings.json`.
2. On a computer on the same network, run `TV=<tv-ip> ./webos/deploy.sh signin`.
3. Choose **Sign in** on the TV. Spotify's login opens in the computer's
   browser; once you approve, the TV is signed in.

## More

- [`webos/PORTING.md`](webos/PORTING.md): how the port works, what was
  measured on the TV, and the remaining milestones.
- [`README.upstream.md`](README.upstream.md): the original Spotifast README,
  for the desktop app this is based on.

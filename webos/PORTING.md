# Spotifast on webOS (LG CX and later)

Goal: a native Spotifast IPK for rooted LG TVs running Homebrew Channel,
built to run on as many webOS releases as possible (4.x through current)
and to be fast on 32-bit TV SoCs.

## Decisions

| Area | Choice | Why |
|---|---|---|
| CPU target | Custom `armv7-webos-linux-gnueabi` (in `targets/`): soft-float **calling convention**, hardware **VFPv4 + NEON** | webOS userland is 32-bit ARMv7 softfp. Rust's stock `armv7-unknown-linux-gnueabi` links correctly but disables the FPU (`+soft-float,-neon`), so every `f32` op in Vorbis decode, resampling, EQ, visualisers and egui tessellation would be a libcall. The custom target keeps the ABI and turns the FPU on. Needs nightly `-Zbuild-std`. |
| `cfg` | `target_vendor = "webos"` (set by the target JSON) | `target_os` is still `linux`, so Cargo needs another way to tell the TV from desktop Linux. Desktop-Linux deps move under `cfg(all(target_os = "linux", not(target_vendor = "webos")))`. |
| Toolchain | webosbrew native toolchain (`arm-webos-linux-gnueabi_sdk-buildroot`) | Its glibc and sysroot match what the TVs ship; the same SDK carries cross-gdb and gdbserver. |
| Window/GL/input | **SDL2** with LG's webOS video driver, GLES 2.0 context, `egui_glow` with `Es100` shaders | webOS's Wayland shell extensions change between releases and aren't compatible across them, so winit (xdg-shell) won't open a window. Moonlight, ScummVM and the chiaki port all use SDL2. Using GLES2 and not GLES3 is what keeps old SoCs working. |
| Audio out | SDL2 audio, behind the `fastframe_audio::Render` pull API that `src/sink.rs` already uses | SDL goes through LG's audio policy (volume, eARC, BT routing). Open the stream at 44.1 kHz stereo f32, Spotify's native format, so there's no resample. |
| Credentials | File store in the app's data dir (0600), behind `keyring-core` | The TV has no Secret Service or keychain. |
| Sign-in | Existing PKCE flow, with the URL opened in the TV browser through `luna://com.webos.applicationManager/launch` | The redirect goes to `127.0.0.1` and the browser runs on the TV, so the current listener works unchanged. Later option: sign in from the phone using librespot discovery (check against `docs/_reference/what-spotify-allows.md` first). |
| Updates | Homebrew Channel repository, not `fastframe-update` | IPKs get replaced through the HBC. |

## Build findings

- The SDK sysroot is **glibc 2.12**. That is what makes one binary load on
  every webOS release, but Rust std assumes 2.17+ and calls `getauxval`
  (glibc 2.16) directly. `host-spike/src/glibc_compat.rs` supplies it from
  `/proc/self/auxv`. The spike binary needs only `GLIBC_2.4` symbols.
- The SDK's own `libSDL2` (2.32) only has the dummy and evdev video drivers.
  Link against it, but never ship it: at runtime the binary must load the
  TV's LG SDL2 or the webosbrew SDL2 backport (`SDL2_LIB=` in `build.sh`).
- Current nightly needs `-Zjson-target-spec` for a custom target JSON, and
  `panic_immediate_abort` is now a panic strategy, not a build-std feature;
  the spike uses plain `panic = "abort"` so panics still reach the log.
- `ares-cli` 3.x needs Node 20 or newer (bookworm ships 18).

## Measured on the LG CX (webOS 5.6.2, M1 spike)

- **System:** 32-bit userland on an aarch64 kernel, glibc 2.28, LG SDL
  2.0.10, about 300 MB of memory available with other apps resident.
- **GL:** `Mali-G51 | ARM | OpenGL ES 3.2`, drawable 1920x1080; SDL reports
  the refresh rate as 0 Hz (unknown).
- **Launch:** apps run as an unprivileged user (uid 6050) that cannot create
  `/media/developer/apps/usr/palm/data/<id>`; `run.sh` falls back to `/tmp`.
  M2 needs a persistent writable location for settings and credentials.
- **Remote:** keys arrive with the raw button number in the keycode and no
  scancode (map in `host-spike/src/main.rs`, `lg_raw`). OK is a mouse click
  while the pointer shows and key 40 once it hides. Play/pause is one button
  that alternates Play (450) and Pause (72). Stop, fast-forward, rewind,
  settings, input, microphone and "..." are taken by the system or absent.
- **Back:** without `SDL_WEBOS_ACCESS_POLICY_KEYS_BACK=true` the system
  minimises the app; with it, Back arrives as key 482.
- **Home / background:** the app is minimised and LG's SDL then sends
  `SDL_QUIT`. Ignoring it keeps the process alive in the background, but
  reopening from the launcher starts a new process and the old one is gone.
  Background playback (M5) needs SAM's relaunch to reach the running process.
- **Frame time:** about 8 ms mean while the pointer moves (input to swap),
  20 to 30 ms worst; 270 to 430 ms stalls while system overlays (microphone,
  input bar) open. Idle draws nothing.

## Building Spotifast for the TV (M2)

```
WEBOS_SDK=/opt/arm-webos-linux-gnueabi_sdk-buildroot FASTFRAME=/fastframe \
  ./webos/cargo.sh build --release --no-default-features --bin spotifast
```

`FASTFRAME` is a local fastframe checkout (branch `webos`) with two changes
that are not upstream yet; `cargo.sh` patches every fastframe crate to it
through `--config` and a lockfile under `target/webos`, so `Cargo.toml` and
`Cargo.lock` keep their policy-clean sources. `webos/build.sh` needs no
`FASTFRAME`: without one it clones the `webos` branch of
[bandiniluca/fastframe-webos](https://github.com/bandiniluca/fastframe-webos) at a
pinned commit into `webos/out/fastframe`. The changes are:

- fastframe-audio builds cpal with only the PulseAudio host on webOS. The TV
  runs PulseAudio (`/var/run/pulse/native`, open to every user) and has no
  PipeWire; the SDK has no libpipewire to build against.
- fastframe-audio's `RLIMIT_RTTIME` code assumed a 64-bit `rlim_t`; it is
  `u32` on 32-bit ARM (also Raspberry Pi OS).

In Spotifast: `build.rs` sets `desktop_linux` for Linux other than webOS,
and only the Soloist PipeWire bridge and its thread-priority helper use it,
so on webOS Soloist takes the no-bridge path macOS and Windows builds take
without native audio. `pipewire` is a desktop-Linux-only dependency.
`src/webos.rs` carries `getauxval` and `gettid` for the glibc 2.12 sysroot.

The release binary is 40 MB and needs only glibc 2.12 and `libasound`. On
the CX it starts, finds no D-Bus session (no tray, media controls or desktop
theme), cannot open the credential store, and stops where winit finds no
Wayland or X11 display. The next step is the SDL host in place of
`eframe::run_native` (M4) and a credential store that works there.

## Spotifast on the TV (M4 started)

Spotifast's own interface runs on the CX: `src/webos/host.rs` is the TV's
`open_window` for `fastframe_shell::Shell`, in place of
`eframe::run_native`. It opens one full-screen SDL2 window with a GLES 2
context, runs the app's `background_frame` and `frame_ui` in one egui pass
as eframe does, and keeps the logic ticking without drawing while the TV
shows something else. The mini player and skin windows are embedded.
Measured: about 44 MB resident, idle CPU near zero.

- **Sign-in:** Spotify's login page does not work in webOS 5's browser (it
  reloads on submit), and its redirect goes to 127.0.0.1, the device running
  the browser. `./webos/deploy.sh signin` hands each sign-in link to this
  computer's browser and forwards ports 8989 and 8898 to the TV. Without it,
  links open in the TV's browser through `luna-send-pub`.
- **Credentials:** files only the app's sandboxed user can read
  (`state/spotifast/credential-storage`, mode 0600), not encrypted: the TV has
  no credential service or per-user key. Verified to survive a restart.
- **Data:** webOS sets `HOME` to the app's folder, writable by its user and
  kept across reboots; `run.sh` keeps settings, state and cache in
  `$HOME/.spotifast`. A reinstall replaces the folder, `deploy.sh quick` keeps
  it.
- **Launch:** the launcher passes JSON launch parameters as the first
  argument; `run.sh` drops it.
- **Audio:** librespot plays locally. `run.sh` sets `PULSE_SERVER` to the TV's
  `/var/run/pulse/native`, since webOS points `XDG_RUNTIME_DIR` at a
  root-owned `/tmp/xdg`.
- **Text input:** LG's on-screen keyboard reaches SDL 2.0.10 as U+0008 for
  every character, so typing in Spotifast's fields does not work yet; control
  characters are dropped so nothing invisible is inserted.

## Milestones

**M1: host spike (`host-spike/`, done; needs building)**
SDL2 + GLES2 + egui_glow + Magic Remote on the TV, with a frame-time readout.
It validates the hardest platform layer before any of the 180k lines are touched.
Run it and record:
- the `GL:` log line, the drawable size and the refresh rate;
- the "unmapped remote key" scancodes for the colour, number and media buttons (add them to `map_key`);
- frame time while idle, while scrolling, and with the wheel;
- whether Back and Home behave (Back at the root must exit; Home must background, not kill).

**M2: Spotifast builds for the target (headless)**
- `Cargo.toml`: a `webos` feature; build with `--no-default-features --features webos` (no MilkDrop, no Soloist).
- Move `pipewire`, `zbus-secret-service-keyring-store`, `zbus` and `x11rb` to the desktop-Linux cfg.
- `build.rs`: emit `cargo:rustc-cfg=desktop_linux` for non-webOS Linux, then switch the 68 `cfg(target_os = "linux")` sites to `desktop_linux` where they're about the desktop (most are).
- Stub or `cfg` out fastframe tray, autostart, update, titlebar, instance, now-playing and power. Prefer webOS no-op backends inside fastframe, pinned forks under crmne/ per AGENTS.md.
- Success test: `spotifast --verbose` over SSH signs in and plays to another Connect device.

**M3: Local playback**
- An SDL audio backend for `fastframe_audio::Output`: an SDL callback pulls `Render::render`, `pause` and `resume` map to `SDL_PauseAudioDevice`, and `clock` comes from frames rendered.
- Check CPU use during Vorbis 320 playback; that's where the NEON target earns its keep.

**M4: UI on the TV**
- Move the spike's host into `src/webos/host.rs`, in place of `eframe::run_native`.
- Refactor `Shell::run_logic` so it doesn't need `eframe::Frame` (it's only used for screen Hz and off-screen recovery).
- Allow the root viewport only: secondary viewports (mini player, skin windows) are forced inline or off.
- D-pad navigation: turn arrows into `ctx.memory_mut(|m| m.move_focus(FocusDirection::…))`, and give the focused widget a large, visible ring.
- 10-foot layout: scale about 2.0 on the 1080p UI plane, a larger player bar, and the sidebar hidden behind Left.
- Media keys go to the existing play/next/previous actions.

**M5: TV integration**
- Background playback when the user switches input or app (see open questions).
- Sign-in through the TV browser via luna. The opener (`src/opener.rs`) gets a webOS branch.
- An HBC repository manifest and CI with the webosbrew toolchain container.

**M6: Optional**
MilkDrop through projectM on GLES (libprojectM supports GLES 3), and Winamp skins as a full-screen "now playing" view.

## Open questions to answer on the CX
1. **Background audio:** does webOS suspend or kill a native app when it leaves the foreground? If it does, playback needs a luna activity or keep-alive, or a split into a headless service plus a UI app.
2. **Which SDL2:** the TV's own SDL2, or the webosbrew backport bundled in `lib/`? Pick per webOS release by testing; `run.sh` already prefers the bundled one.
3. **Remote scancodes:** do they differ between webOS 5 (CX) and newer releases?
4. **GPU limits:** `GL_MAX_TEXTURE_SIZE`, and whether cover-art uploads stall frames (if so, decode on a worker, which `images.rs` mostly does already).
5. **Memory:** RSS while browsing a large library. Cap the image cache for the TV.

## Build
```
WEBOS_SDK=/opt/arm-webos-linux-gnueabi_sdk-buildroot ./webos/build.sh
ares-install -d tv webos/out/*.ipk
ssh root@tv 'tail -f /media/developer/apps/usr/palm/data/rocks.spotifast.tv/cache/spotifast.log'
```
Prerequisites: `rustup toolchain install nightly --component rust-src`, the SDK extracted, and `ares-cli` (npm `@webos-tools/cli`) or webOS Dev Manager.

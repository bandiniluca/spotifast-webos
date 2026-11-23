//! webOS host spike: everything Spotifast needs from the platform except
//! audio and storage, on one SDL2 surface.
//!
//! What it proves on the TV:
//! - SDL2's webOS driver gives us a fullscreen GLES2 surface and egui_glow
//!   draws into it (Es100 shaders, so it also runs on GLES2-only GPUs).
//! - Magic Remote pointer, wheel, D-pad, OK, Back and media keys reach egui.
//!   Unknown keys are logged with their scancode so the map can be finished
//!   on real hardware (`journalctl`/stderr via `ares-shell` or SSH).
//! - Frame pacing: repaint only on input or egui's request, vsync otherwise,
//!   and an on-screen frame-time readout to judge performance.

#[cfg(target_vendor = "webos")]
mod glibc_compat;

use std::{sync::Arc, time::Instant};

use egui::{Event, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2, ViewportId};
use glow::HasContext;
use sdl2::{
    event::{Event as SdlEvent, WindowEvent},
    keyboard::{Keycode, Scancode},
    mouse::MouseButton,
    video::{GLProfile, SwapInterval},
};

/// The TV's UI plane is usually 1920x1080 even on a 4K panel; egui is laid
/// out in points, so this scale is what makes it readable from the couch.
/// Tune on the set. `SPOTIFAST_TV_SCALE` overrides it without a rebuild.
const DEFAULT_TV_SCALE: f32 = 2.0;

/// What a remote key means to the app. `Back` is not Escape: at the root it
/// exits (webOS expects that), elsewhere it navigates back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Remote {
    Key(Key),
    Back,
    PlayPause,
    Play,
    Pause,
    Stop,
    Next,
    Previous,
    FastForward,
    Rewind,
    /// Red, green, yellow, blue as 0..=3.
    Colour(u8),
    Digit(u8),
}

/// Buttons the capture screen asks for, in order, to pin down what LG's SDL
/// driver sends for each one on this TV.
const CAPTURE_PROMPTS: &[&str] = &[
    "OK (press an arrow first so the pointer hides)", "Up", "Down", "Left", "Right", "Back",
    "Play/Pause (press once)", "Play/Pause (press again)",
    "Stop", "Fast forward", "Rewind",
    "Red", "Green", "Yellow", "Blue",
    "1", "0", "Channel up", "Channel down",
    "Settings (gear)", "Input", "Microphone", "\"...\" / More",
];

/// `SDLK_AUDIOREWIND` and `SDLK_AUDIOFASTFORWARD`: scancode | (1 << 30).
const SDLK_AUDIOREWIND: i32 = 0x4000_011B;
const SDLK_AUDIOFASTFORWARD: i32 = 0x4000_011C;

fn map_key(keycode: Option<Keycode>, scancode: Option<Scancode>) -> Option<Remote> {
    use Remote as R;
    if let (Some(code), None) = (keycode, scancode)
        && let Some(remote) = lg_raw(code.into_i32())
    {
        return Some(remote);
    }
    if let Some(code) = keycode {
        let mapped = match code {
            Keycode::Up => Some(R::Key(Key::ArrowUp)),
            Keycode::Down => Some(R::Key(Key::ArrowDown)),
            Keycode::Left => Some(R::Key(Key::ArrowLeft)),
            Keycode::Right => Some(R::Key(Key::ArrowRight)),
            // OK on the remote.
            Keycode::Return | Keycode::KpEnter | Keycode::Select => Some(R::Key(Key::Enter)),
            Keycode::AcBack | Keycode::Escape => Some(R::Back),
            Keycode::AudioPlay => Some(R::PlayPause),
            Keycode::AudioStop => Some(R::Stop),
            Keycode::AudioNext => Some(R::Next),
            Keycode::AudioPrev => Some(R::Previous),
            // sdl2 0.37 has no constants for these (SDL 2.0.6+ keycodes).
            _ if code.into_i32() == SDLK_AUDIOFASTFORWARD => Some(R::FastForward),
            _ if code.into_i32() == SDLK_AUDIOREWIND => Some(R::Rewind),
            Keycode::PageUp | Keycode::PageDown => Some(R::Key(if code == Keycode::PageUp {
                Key::PageUp
            } else {
                Key::PageDown
            })),
            _ => None,
        };
        if mapped.is_some() {
            return mapped;
        }
    }
    // LG's SDL driver reports some remote buttons only as scancodes, and the
    // numbers differ between webOS releases. Log them; add them here.
    log::info!("unmapped remote key: keycode={keycode:?} scancode={scancode:?}");
    None
}

/// LG's SDL 2.0.10 (webOS 5) reports remote buttons with the raw button
/// number in the keycode and no scancode: arrows arrive as 79..=82 (SDL's
/// arrow *scancodes*), not SDLK_RIGHT etc. A real keyboard always has a
/// scancode, so callers only use this when the scancode is missing, which
/// keeps a USB keyboard's '(' (40) or '\'' (39) from turning into OK or 0.
/// Measured on an LG CX, webOS 5.6, Magic Remote MR20.
fn lg_raw(raw: i32) -> Option<Remote> {
    use Remote as R;
    Some(match raw {
        40 => R::Key(Key::Enter), // OK, when the pointer is hidden
        79 => R::Key(Key::ArrowRight),
        80 => R::Key(Key::ArrowLeft),
        81 => R::Key(Key::ArrowDown),
        82 => R::Key(Key::ArrowUp),
        482 => R::Back, // needs SDL_WEBOS_ACCESS_POLICY_KEYS_BACK
        // One play/pause button: the TV tracks state and alternates them.
        450 => R::Play,
        72 => R::Pause,
        486..=489 => R::Colour((raw - 486) as u8),
        // Digits use SDL's scancode order: 30 is 1, ..., 38 is 9, 39 is 0.
        30..=38 => R::Digit((raw - 29) as u8),
        39 => R::Digit(0),
        480 => R::Key(Key::PageUp),   // channel up
        481 => R::Key(Key::PageDown), // channel down
        _ => return None,
    })
}

struct Host {
    scale: f32,
    size_px: [u32; 2],
    start: Instant,
    events: Vec<Event>,
    pointer: Pos2,
    focused: bool,
    /// False between entering the background and returning: draw nothing.
    visible: bool,
}

impl Host {
    fn raw_input(&mut self) -> RawInput {
        let mut raw = RawInput {
            screen_rect: Some(Rect::from_min_size(
                Pos2::ZERO,
                Vec2::new(self.size_px[0] as f32, self.size_px[1] as f32) / self.scale,
            )),
            time: Some(self.start.elapsed().as_secs_f64()),
            focused: self.focused,
            events: std::mem::take(&mut self.events),
            ..Default::default()
        };
        raw.viewports
            .entry(ViewportId::ROOT)
            .or_default()
            .native_pixels_per_point = Some(self.scale);
        raw
    }

    fn to_points(&self, x: i32, y: i32) -> Pos2 {
        Pos2::new(x as f32, y as f32) / self.scale
    }

    fn key(&mut self, key: Key, pressed: bool, repeat: bool) {
        self.events.push(Event::Key {
            key,
            physical_key: Some(key),
            pressed,
            repeat,
            modifiers: Modifiers::NONE,
        });
    }
}

/// Stand-in for Spotifast's UI: a 10-foot "now playing" layout plus focusable
/// rows, enough to judge legibility, D-pad focus travel and frame time.
struct Demo {
    log: Vec<String>,
    frame_ms: f32,
    playing: bool,
    selected: usize,
    /// Index into `CAPTURE_PROMPTS` while the capture screen is up.
    capture: Option<usize>,
}

impl Demo {
    fn ui(&mut self, ui: &mut egui::Ui) {
        egui::CentralPanel::default().show(ui, |ui| {
            ui.heading("Spotifast for webOS: host spike");
            ui.label(format!(
                "frame {:.1} ms  |  {} points wide",
                self.frame_ms,
                ui.ctx().content_rect().width() as u32
            ));
            ui.separator();
            if let Some(index) = self.capture {
                ui.label(egui::RichText::new(format!(
                    "Key capture {}/{}: press",
                    index + 1,
                    CAPTURE_PROMPTS.len()
                )));
                ui.label(egui::RichText::new(CAPTURE_PROMPTS[index]).size(56.0).strong());
                ui.horizontal(|ui| {
                    if ui.button(egui::RichText::new("Skip (no such button)").size(24.0)).clicked() {
                        log::info!("capture {:?}: skipped", CAPTURE_PROMPTS[index]);
                        self.advance_capture();
                    }
                    if ui.button(egui::RichText::new("Stop capture").size(24.0)).clicked() {
                        log::info!("capture: stopped");
                        self.capture = None;
                    }
                });
                ui.separator();
            } else if ui.button("Start key capture").clicked() {
                self.capture = Some(0);
            }
            ui.horizontal(|ui| {
                for (label, play) in [
                    ("⏮", false),
                    (if self.playing { "⏸" } else { "▶" }, true),
                    ("⏭", false),
                ] {
                    let button = egui::Button::new(egui::RichText::new(label).size(36.0))
                        .min_size(Vec2::splat(72.0));
                    if ui.add(button).clicked() && play {
                        self.playing = !self.playing;
                    }
                }
            });
            ui.separator();
            egui::ScrollArea::vertical()
                .max_height(260.0)
                .show(ui, |ui| {
                    for index in 0..40 {
                        let row = ui
                            .selectable_label(self.selected == index, format!("Track {index:02}"));
                        if row.clicked() {
                            self.selected = index;
                        }
                    }
                });
            ui.separator();
            ui.label("Remote events:");
            for line in self.log.iter().rev().take(6) {
                ui.monospace(line);
            }
        });
    }

    fn advance_capture(&mut self) {
        self.capture = self
            .capture
            .map(|index| index + 1)
            .filter(|index| *index < CAPTURE_PROMPTS.len());
        if self.capture.is_none() {
            log::info!("capture: done");
        }
    }

    fn remote(&mut self, remote: Remote) {
        match remote {
            Remote::PlayPause | Remote::Play | Remote::Pause => self.playing = !self.playing,
            _ => {}
        }
        self.log.push(format!("{remote:?}"));
        if self.log.len() > 64 {
            self.log.drain(..32);
        }
    }
}

fn main() -> Result<(), String> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    // LG's SDL driver keeps Back and Exit for the system (Back minimises the
    // app, which then gets SDL_QUIT) unless the app asks for them.
    for hint in ["SDL_WEBOS_ACCESS_POLICY_KEYS_BACK", "SDL_WEBOS_ACCESS_POLICY_KEYS_EXIT"] {
        let set = sdl2::hint::set(hint, "true");
        log::info!("hint {hint}=true: {set}");
    }
    let sdl = sdl2::init()?;
    let video = sdl.video()?;
    {
        let gl_attr = video.gl_attr();
        gl_attr.set_context_profile(GLProfile::GLES);
        gl_attr.set_context_version(2, 0);
        gl_attr.set_double_buffer(true);
        gl_attr.set_red_size(8);
        gl_attr.set_green_size(8);
        gl_attr.set_blue_size(8);
        gl_attr.set_alpha_size(8);
    }

    let mode = video.current_display_mode(0)?;
    log::info!(
        "display mode {}x{} @ {} Hz",
        mode.w,
        mode.h,
        mode.refresh_rate
    );
    // The webOS driver sizes the surface to the UI plane whatever we ask for;
    // ask for the display mode and read back the real drawable size.
    let window = video
        .window("Spotifast", mode.w as u32, mode.h as u32)
        .opengl()
        .fullscreen_desktop()
        .build()
        .map_err(|error| error.to_string())?;
    let gl_context = window.gl_create_context()?;
    window.gl_make_current(&gl_context)?;
    if let Err(error) = video.gl_set_swap_interval(SwapInterval::VSync) {
        log::warn!("no vsync: {error}");
    }

    let gl = Arc::new(unsafe {
        glow::Context::from_loader_function(|name| video.gl_get_proc_address(name) as *const _)
    });
    unsafe {
        log::info!(
            "GL: {} | {} | {}",
            gl.get_parameter_string(glow::RENDERER),
            gl.get_parameter_string(glow::VENDOR),
            gl.get_parameter_string(glow::VERSION)
        );
    }
    let mut painter =
        egui_glow::Painter::new(gl.clone(), "", Some(egui_glow::ShaderVersion::Es100), false)
            .map_err(|error| error.to_string())?;

    let ctx = egui::Context::default();
    let (w, h) = window.drawable_size();
    let scale = std::env::var("SPOTIFAST_TV_SCALE")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(DEFAULT_TV_SCALE);
    log::info!("drawable {w}x{h}, scale {scale}");
    let mut host = Host {
        scale,
        size_px: [w, h],
        start: Instant::now(),
        events: Vec::new(),
        pointer: Pos2::ZERO,
        focused: true,
        visible: true,
    };
    let mut demo = Demo {
        log: Vec::new(),
        frame_ms: 0.0,
        playing: false,
        selected: 0,
        // "Start key capture" maps a new set; the CX's map is in `lg_raw`.
        capture: None,
    };
    let mut stats = FrameStats::new();

    let mut pump = sdl.event_pump()?;
    let mut needs_frame = true;
    let mut next_repaint: Option<Instant> = None;

    'run: loop {
        // Sleep until input or egui's next requested repaint: an idle TV
        // app should cost nothing.
        let first = if needs_frame {
            pump.poll_event()
        } else {
            let wait = next_repaint
                .map(|at| at.saturating_duration_since(Instant::now()).as_millis() as u32)
                .unwrap_or(1000)
                .max(1);
            pump.wait_event_timeout(wait)
        };
        let mut pending: Vec<SdlEvent> = first.into_iter().collect();
        pending.extend(pump.poll_iter());

        for event in pending {
            needs_frame = true;
            // While capturing, every key press is recorded, not acted on, so
            // Back does not exit and arrows do not move focus.
            if let (Some(index), SdlEvent::KeyDown { keycode, scancode, repeat: false, keymod, .. }) =
                (demo.capture, &event)
            {
                log::info!(
                    "capture {:?}: keycode={:?} raw={} scancode={:?} mod={:?}",
                    CAPTURE_PROMPTS[index],
                    keycode,
                    keycode.map_or(0, |code| code.into_i32()),
                    scancode,
                    keymod
                );
                demo.advance_capture();
                continue;
            }
            if let (Some(index), SdlEvent::MouseButtonDown { mouse_btn, x, y, .. }) = (demo.capture, &event) {
                log::info!("capture {:?}: mouse {mouse_btn:?} at {x},{y}", CAPTURE_PROMPTS[index]);
            }
            if demo.capture.is_some() && matches!(event, SdlEvent::KeyDown { .. } | SdlEvent::KeyUp { .. }) {
                continue;
            }
            match event {
                // LG's driver sends Quit right after the app goes to the
                // background (Home, or Back without the access-policy hint).
                // Exiting then would kill playback, so stay alive and see
                // whether webOS kills us some other way.
                SdlEvent::Quit { .. } if !host.focused => {
                    log::info!("lifecycle: quit while in background, staying alive");
                }
                SdlEvent::Quit { .. } => {
                    log::info!("lifecycle: quit");
                    break 'run;
                }
                SdlEvent::Window { win_event, .. } => match win_event {
                    WindowEvent::FocusGained => host.focused = true,
                    WindowEvent::FocusLost => host.focused = false,
                    WindowEvent::SizeChanged(..) | WindowEvent::Resized(..) => {
                        let (w, h) = window.drawable_size();
                        host.size_px = [w, h];
                    }
                    other => log::info!("lifecycle: window {other:?}"),
                },
                SdlEvent::MouseMotion { x, y, .. } => {
                    host.pointer = host.to_points(x, y);
                    host.events.push(Event::PointerMoved(host.pointer));
                }
                SdlEvent::MouseButtonDown {
                    mouse_btn, x, y, ..
                }
                | SdlEvent::MouseButtonUp {
                    mouse_btn, x, y, ..
                } => {
                    let pressed = matches!(event, SdlEvent::MouseButtonDown { .. });
                    let button = match mouse_btn {
                        MouseButton::Left => PointerButton::Primary,
                        MouseButton::Right => PointerButton::Secondary,
                        MouseButton::Middle => PointerButton::Middle,
                        _ => continue,
                    };
                    host.events.push(Event::PointerButton {
                        pos: host.to_points(x, y),
                        button,
                        pressed,
                        modifiers: Modifiers::NONE,
                    });
                }
                SdlEvent::MouseWheel { x, y, .. } => host.events.push(Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Line,
                    delta: Vec2::new(x as f32, y as f32),
                    phase: egui::TouchPhase::Move,
                    modifiers: Modifiers::NONE,
                }),
                SdlEvent::KeyDown {
                    keycode,
                    scancode,
                    repeat,
                    ..
                } => match map_key(keycode, scancode) {
                    Some(Remote::Key(key)) => {
                        log::info!("key down {key:?} repeat={repeat} raw={:?}", keycode.map(|c| c.into_i32()));
                        host.key(key, true, repeat);
                    }
                    Some(Remote::Back) if !repeat => {
                        log::info!("lifecycle: Back at root, exiting");
                        break 'run;
                    }
                    Some(remote) if !repeat => {
                        log::info!("remote: {remote:?}");
                        demo.remote(remote);
                    }
                    _ => {}
                },
                SdlEvent::KeyUp {
                    keycode, scancode, ..
                } => {
                    if let Some(Remote::Key(key)) = map_key(keycode, scancode) {
                        log::info!("key up {key:?} raw={:?}", keycode.map(|c| c.into_i32()));
                        host.key(key, false, false);
                    }
                }
                // The TV backgrounds us when another input or app takes the
                // screen. Stop drawing; playback (later) keeps running.
                SdlEvent::AppWillEnterBackground { .. } => {
                    log::info!("lifecycle: will enter background");
                    host.focused = false;
                    host.visible = false;
                }
                SdlEvent::AppDidEnterForeground { .. } => {
                    log::info!("lifecycle: did enter foreground");
                    host.focused = true;
                    host.visible = true;
                }
                SdlEvent::AppTerminating { .. }
                | SdlEvent::AppLowMemory { .. }
                | SdlEvent::AppDidEnterBackground { .. }
                | SdlEvent::AppWillEnterForeground { .. } => log::info!("lifecycle: {event:?}"),
                _ => {}
            }
        }

        let due = next_repaint.is_some_and(|at| Instant::now() >= at);
        if !host.visible {
            // Hidden: drawing would only burn the TV's CPU and GPU.
            needs_frame = false;
            next_repaint = None;
            continue;
        }
        if !(needs_frame || due) {
            continue;
        }
        needs_frame = false;

        let frame_start = Instant::now();
        let full = ctx.run_ui(host.raw_input(), |ui| demo.ui(ui));
        let primitives = ctx.tessellate(full.shapes, full.pixels_per_point);
        unsafe {
            gl.viewport(0, 0, host.size_px[0] as i32, host.size_px[1] as i32);
            gl.clear_color(0.05, 0.05, 0.05, 1.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
        }
        let mut textures = full.textures_delta;
        painter.paint_and_update_textures(
            host.size_px,
            full.pixels_per_point,
            &primitives,
            &mut textures,
        );
        window.gl_swap_window();
        let frame = frame_start.elapsed();
        demo.frame_ms = demo.frame_ms * 0.9 + frame.as_secs_f32() * 1000.0 * 0.1;
        stats.record(frame);

        next_repaint = full
            .viewport_output
            .get(&ViewportId::ROOT)
            .map(|viewport| viewport.repaint_delay)
            .filter(|delay| *delay < std::time::Duration::from_secs(3600))
            .map(|delay| Instant::now() + delay);
    }

    log::info!("lifecycle: exiting main loop");
    painter.destroy();
    Ok(())
}

/// Logs frame cost every 5 s while frames are drawn: count, mean and worst
/// time from input to swap. Swap includes the wait for vsync, so a mean near
/// 16.7 ms is a vsync-bound 60 Hz, not a slow frame.
struct FrameStats {
    since: Instant,
    frames: u32,
    total: std::time::Duration,
    worst: std::time::Duration,
}

impl FrameStats {
    fn new() -> Self {
        Self {
            since: Instant::now(),
            frames: 0,
            total: Default::default(),
            worst: Default::default(),
        }
    }

    fn record(&mut self, frame: std::time::Duration) {
        self.frames += 1;
        self.total += frame;
        self.worst = self.worst.max(frame);
        if self.since.elapsed().as_secs() >= 5 {
            log::info!(
                "frames: {} in {:.1}s, mean {:.2} ms, worst {:.2} ms",
                self.frames,
                self.since.elapsed().as_secs_f32(),
                self.total.as_secs_f32() * 1000.0 / self.frames as f32,
                self.worst.as_secs_f32() * 1000.0
            );
            *self = Self::new();
        }
    }
}

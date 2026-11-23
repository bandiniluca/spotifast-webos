//! The window on a webOS TV: SDL2 with LG's webOS video driver, a GLES 2.0
//! context and egui_glow, in place of eframe and winit (which find no
//! display on the TV). One full-screen window for the whole session.
//!
//! [`open_window`] is the TV's `open_window` for [`fastframe_shell::Shell`],
//! as `eframe::run_native` is on the desktop: it takes the app from the
//! lease, runs it until the window closes, and hands it back.
//!
//! What it was built from is in `webos/PORTING.md` (measured on an LG CX,
//! webOS 5.6.2): the remote's key numbers, Back and Home behaviour, and the
//! `SDL_QUIT` that follows going to the background.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use egui::{Event, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2, ViewportId};
use egui_glow::glow::{self, HasContext};
use sdl2::event::{Event as SdlEvent, EventSender, WindowEvent};
use sdl2::keyboard::{Keycode, Scancode};
use sdl2::mouse::MouseButton;
use sdl2::video::{GLProfile, SwapInterval};

use crate::app::App;
use crate::model::Action;

/// Pixels per point. The TV's UI plane is 1920x1080 even on a 4K panel;
/// 1.5 lays Spotifast out as a 1280x720 window, read from the couch.
/// `SPOTIFAST_TV_SCALE` tunes it while the 10-foot layout is worked out.
const DEFAULT_SCALE: f32 = 1.5;

/// How often the app's logic ticks while the TV shows something else, as
/// the desktop's headless loop does (`fastframe_shell::HEADLESS_TICK`).
const BACKGROUND_TICK: Duration = fastframe_shell::HEADLESS_TICK;

/// A remote button that is not an egui key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Remote {
    Key(Key),
    Back,
    Play,
    Pause,
}

/// LG's SDL 2.0.10 (webOS 5) reports remote buttons with the raw button
/// number in the keycode and no scancode. A real keyboard always has a
/// scancode, so this only applies when it is missing, which keeps a USB
/// keyboard's '(' (40) from turning into OK.
fn lg_raw(raw: i32) -> Option<Remote> {
    Some(match raw {
        40 => Remote::Key(Key::Enter),     // OK, when the pointer is hidden
        42 => Remote::Key(Key::Backspace), // the on-screen keyboard's delete
        79 => Remote::Key(Key::ArrowRight),
        80 => Remote::Key(Key::ArrowLeft),
        81 => Remote::Key(Key::ArrowDown),
        82 => Remote::Key(Key::ArrowUp),
        482 => Remote::Back, // with SDL_WEBOS_ACCESS_POLICY_KEYS_BACK
        // One play/pause button: the TV tracks the state and alternates.
        450 => Remote::Play,
        72 => Remote::Pause,
        480 => Remote::Key(Key::PageUp),   // channel up
        481 => Remote::Key(Key::PageDown), // channel down
        _ => return None,
    })
}

/// What typed text holds, without the text itself (it may be a password):
/// letters and digits as a class, anything else as its code point.
fn describe_text(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_ascii_digit() {
                "digit".to_owned()
            } else if c.is_alphabetic() {
                "letter".to_owned()
            } else {
                format!("U+{:04X}", u32::from(c))
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn map_key(keycode: Option<Keycode>, scancode: Option<Scancode>) -> Option<Remote> {
    let code = keycode?;
    if scancode.is_none()
        && let Some(remote) = lg_raw(code.into_i32())
    {
        return Some(remote);
    }
    let key = match code {
        Keycode::Up => Key::ArrowUp,
        Keycode::Down => Key::ArrowDown,
        Keycode::Left => Key::ArrowLeft,
        Keycode::Right => Key::ArrowRight,
        Keycode::Return | Keycode::KpEnter | Keycode::Select => Key::Enter,
        Keycode::Escape | Keycode::AcBack => return Some(Remote::Back),
        Keycode::Backspace => Key::Backspace,
        Keycode::Delete => Key::Delete,
        Keycode::Tab => Key::Tab,
        Keycode::Space => Key::Space,
        Keycode::Home => Key::Home,
        Keycode::End => Key::End,
        Keycode::PageUp => Key::PageUp,
        Keycode::PageDown => Key::PageDown,
        Keycode::AudioPlay => return Some(Remote::Play),
        _ => {
            log::debug!("TV: unmapped key: keycode={keycode:?} scancode={scancode:?}");
            return None;
        }
    };
    Some(Remote::Key(key))
}

/// Turns egui's repaint requests, which the backend makes from its own
/// threads, into a wake-up for the SDL loop, and remembers when a delayed
/// one falls due.
struct Repaint {
    sender: Mutex<EventSender>,
    wake: u32,
    due: Mutex<Option<Instant>>,
}

impl Repaint {
    fn request(&self, delay: Duration) {
        let at = Instant::now() + delay;
        let mut due = self.due.lock().unwrap_or_else(|p| p.into_inner());
        if due.is_none_or(|current| at < current) {
            *due = Some(at);
        }
        drop(due);
        if delay.is_zero() {
            let sender = self.sender.lock().unwrap_or_else(|p| p.into_inner());
            // A full queue already holds a wake-up.
            let _ = sender.push_event(SdlEvent::User {
                timestamp: 0,
                window_id: 0,
                type_: self.wake,
                code: 0,
                data1: std::ptr::null_mut(),
                data2: std::ptr::null_mut(),
            });
        }
    }

    /// When the next frame is due, if one is.
    fn due(&self) -> Option<Instant> {
        *self.due.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn take_if_due(&self, now: Instant) -> bool {
        let mut due = self.due.lock().unwrap_or_else(|p| p.into_inner());
        if due.is_some_and(|at| at <= now) {
            *due = None;
            true
        } else {
            false
        }
    }
}

/// Opens the TV's window, runs the app in it until the window closes, and
/// returns the app to the shell.
///
/// # Errors
///
/// When SDL, the GL context or egui's painter cannot be set up.
pub fn open_window(lease: fastframe_shell::Lease<App>) -> Result<(), String> {
    // LG's driver keeps Back for the system (it minimises the app, which
    // then gets SDL_QUIT) unless the app asks for it.
    for hint in [
        "SDL_WEBOS_ACCESS_POLICY_KEYS_BACK",
        "SDL_WEBOS_ACCESS_POLICY_KEYS_EXIT",
    ] {
        sdl2::hint::set(hint, "true");
    }
    let sdl = sdl2::init()?;
    let video = sdl.video()?;
    {
        let attr = video.gl_attr();
        // GLES 2 rather than 3 keeps older TV GPUs working.
        attr.set_context_profile(GLProfile::GLES);
        attr.set_context_version(2, 0);
        attr.set_double_buffer(true);
        attr.set_red_size(8);
        attr.set_green_size(8);
        attr.set_blue_size(8);
        attr.set_alpha_size(8);
    }
    let mode = video.current_display_mode(0)?;
    // The webOS driver sizes the surface to the UI plane whatever is asked;
    // the drawable size below is the real one.
    let window = video
        .window("Spotifast", mode.w.max(1) as u32, mode.h.max(1) as u32)
        .opengl()
        .fullscreen_desktop()
        .build()
        .map_err(|error| error.to_string())?;
    let gl_context = window.gl_create_context()?;
    window.gl_make_current(&gl_context)?;
    if let Err(error) = video.gl_set_swap_interval(SwapInterval::VSync) {
        log::warn!("no vsync: {error}");
    }
    // SAFETY: the context made current above stays current on this thread
    // for as long as `gl` is used.
    let gl = Arc::new(unsafe {
        glow::Context::from_loader_function(|name| video.gl_get_proc_address(name).cast())
    });
    // SAFETY: plain queries on the current context.
    unsafe {
        log::info!(
            "OpenGL renderer: {}; vendor: {}; version: {}",
            gl.get_parameter_string(glow::RENDERER),
            gl.get_parameter_string(glow::VENDOR),
            gl.get_parameter_string(glow::VERSION)
        );
    }
    let mut painter =
        egui_glow::Painter::new(gl.clone(), "", Some(egui_glow::ShaderVersion::Es100), false)
            .map_err(|error| error.to_string())?;

    let scale = std::env::var("SPOTIFAST_TV_SCALE")
        .ok()
        .and_then(|value| value.parse::<f32>().ok())
        .filter(|scale| *scale >= 0.5)
        .unwrap_or(DEFAULT_SCALE);
    let (width, height) = window.drawable_size();
    log::info!(
        "TV window {width}x{height} at {} Hz, {scale} pixels per point",
        mode.refresh_rate
    );

    let events = sdl.event()?;
    // SAFETY: registers one user event type, before any is pushed.
    let wake = unsafe { events.register_event()? };
    let repaint = Arc::new(Repaint {
        sender: Mutex::new(events.event_sender()),
        wake,
        due: Mutex::new(Some(Instant::now())),
    });
    let ctx = egui::Context::default();
    {
        let repaint = repaint.clone();
        ctx.set_request_repaint_callback(move |info| repaint.request(info.delay));
    }
    // The mini player and the skin windows are drawn inside the one window.
    ctx.set_embed_viewports(true);

    let mut app = lease.take(&ctx);
    app.attach(&ctx);
    // SDL often reports 0 Hz here; the visualisers then fall back.
    app.screen_hz = u32::try_from(mode.refresh_rate).unwrap_or(0);

    let mut host = Host {
        scale,
        size: [width, height],
        start: Instant::now(),
        events: Vec::new(),
        focused: true,
        visible: true,
    };
    let mut pump = sdl.event_pump()?;
    let text = video.text_input();
    let mut typing = false;
    let mut stalls = fastframe_shell::StallWatch::default();

    'run: loop {
        let wait = if host.visible {
            repaint.due().map_or(Duration::from_secs(1), |at| {
                at.saturating_duration_since(Instant::now())
            })
        } else {
            BACKGROUND_TICK
        };
        let first = if wait.is_zero() {
            pump.poll_event()
        } else {
            pump.wait_event_timeout(u32::try_from(wait.as_millis().max(1)).unwrap_or(u32::MAX))
        };
        for event in first.into_iter().chain(pump.poll_iter()) {
            match host.handle(&event, &mut app) {
                Flow::Continue => {}
                Flow::Quit => break 'run,
            }
            if !matches!(event, SdlEvent::User { .. }) {
                // Input repaints at once, as winit's does.
                repaint.request(Duration::ZERO);
            }
        }

        if !host.visible {
            // The TV shows another app or input: keep the player, Connect
            // and timers going, draw nothing.
            let input = host.raw_input();
            let output = stalls.logic(|| ctx.run_logic(&input, |ctx| app.background_frame(ctx)));
            platform(&output.platform_output, &video);
            continue;
        }
        if !repaint.take_if_due(Instant::now()) {
            continue;
        }

        let input = host.raw_input();
        let output = ctx.run_ui(input, |ui| {
            stalls.logic(|| app.background_frame(ui.ctx()));
            stalls.ui(|| app.frame_ui(ui));
        });
        platform(&output.platform_output, &video);
        // The TV's on-screen keyboard follows egui's text focus.
        let wants_text = output.platform_output.ime.is_some();
        if wants_text != typing {
            typing = wants_text;
            if typing {
                text.start();
            } else {
                text.stop();
            }
        }
        let closing = output
            .viewport_output
            .get(&ViewportId::ROOT)
            .is_some_and(|viewport| viewport.commands.contains(&egui::ViewportCommand::Close));

        let primitives = ctx.tessellate(output.shapes, output.pixels_per_point);
        // SAFETY: drawing on the current context.
        unsafe {
            gl.viewport(0, 0, host.size[0] as i32, host.size[1] as i32);
            gl.clear_color(0.047, 0.047, 0.047, 1.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
        }
        let mut textures = output.textures_delta;
        painter.paint_and_update_textures(
            host.size,
            output.pixels_per_point,
            &primitives,
            &mut textures,
        );
        window.gl_swap_window();

        if let Some(viewport) = output.viewport_output.get(&ViewportId::ROOT)
            && viewport.repaint_delay < Duration::from_secs(3600)
        {
            repaint.request(viewport.repaint_delay);
        }
        if closing {
            break;
        }
    }

    app.save_state();
    app.flush_files();
    painter.destroy();
    // Dropping `app` hands it back to the shell, which asks it whether to
    // quit or keep playing without a window.
    Ok(())
}

/// Does what a pass asked of the platform: open links, fill the clipboard.
fn platform(output: &egui::PlatformOutput, video: &sdl2::VideoSubsystem) {
    for command in &output.commands {
        match command {
            egui::OutputCommand::OpenUrl(open) => {
                if let Err(error) = crate::opener::open(&open.url) {
                    log::warn!("could not open a link: {error}");
                }
            }
            egui::OutputCommand::CopyText(copied) => {
                if let Err(error) = video.clipboard().set_clipboard_text(copied) {
                    log::debug!("no clipboard: {error}");
                }
            }
            egui::OutputCommand::CopyImage(_) => {}
        }
    }
}

enum Flow {
    Continue,
    Quit,
}

struct Host {
    scale: f32,
    size: [u32; 2],
    start: Instant,
    events: Vec<Event>,
    focused: bool,
    /// False while the TV shows another app or input.
    visible: bool,
}

impl Host {
    fn raw_input(&mut self) -> RawInput {
        let mut raw = RawInput {
            screen_rect: Some(Rect::from_min_size(
                Pos2::ZERO,
                Vec2::new(self.size[0] as f32, self.size[1] as f32) / self.scale,
            )),
            time: Some(self.start.elapsed().as_secs_f64()),
            focused: self.focused,
            events: std::mem::take(&mut self.events),
            ..RawInput::default()
        };
        let viewport = raw.viewports.entry(ViewportId::ROOT).or_default();
        viewport.native_pixels_per_point = Some(self.scale);
        viewport.focused = Some(self.focused);
        viewport.fullscreen = Some(true);
        raw
    }

    fn point(&self, x: i32, y: i32) -> Pos2 {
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

    fn handle(&mut self, event: &SdlEvent, app: &mut App) -> Flow {
        match event {
            // LG's driver sends Quit right after the app goes to the
            // background (Home). Ending then would stop the music.
            SdlEvent::Quit { .. } if !self.visible => {
                log::info!("TV: quit while in the background, kept running");
            }
            SdlEvent::Quit { .. } => return Flow::Quit,
            SdlEvent::AppWillEnterBackground { .. } => {
                log::info!("TV: in the background");
                self.visible = false;
                self.focused = false;
            }
            SdlEvent::AppDidEnterForeground { .. } => {
                log::info!("TV: in the foreground");
                self.visible = true;
                self.focused = true;
            }
            SdlEvent::Window { win_event, .. } => match win_event {
                WindowEvent::FocusGained => self.focused = true,
                WindowEvent::FocusLost => self.focused = false,
                WindowEvent::SizeChanged(..) | WindowEvent::Resized(..) => {
                    // Read again on the next frame from the window.
                    log::info!("TV window resized: {win_event:?}");
                }
                WindowEvent::Leave => self.events.push(Event::PointerGone),
                _ => {}
            },
            SdlEvent::MouseMotion { x, y, .. } => {
                let at = self.point(*x, *y);
                self.events.push(Event::PointerMoved(at));
            }
            SdlEvent::MouseButtonDown {
                mouse_btn, x, y, ..
            }
            | SdlEvent::MouseButtonUp {
                mouse_btn, x, y, ..
            } => {
                let button = match mouse_btn {
                    MouseButton::Left => PointerButton::Primary,
                    MouseButton::Right => PointerButton::Secondary,
                    MouseButton::Middle => PointerButton::Middle,
                    _ => return Flow::Continue,
                };
                self.events.push(Event::PointerButton {
                    pos: self.point(*x, *y),
                    button,
                    pressed: matches!(event, SdlEvent::MouseButtonDown { .. }),
                    modifiers: Modifiers::NONE,
                });
            }
            SdlEvent::MouseWheel { x, y, .. } => self.events.push(Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: Vec2::new(*x as f32, *y as f32),
                phase: egui::TouchPhase::Move,
                modifiers: Modifiers::NONE,
            }),
            SdlEvent::TextInput { text, .. } => {
                // LG's on-screen keyboard (webOS 5, SDL 2.0.10) sends each
                // typed character as U+0008, which would insert invisible
                // characters; desktop backends drop control characters too.
                let printable: String = text.chars().filter(|c| !c.is_control()).collect();
                if printable.is_empty() {
                    log::debug!("TV text input dropped: {}", describe_text(text));
                } else {
                    self.events.push(Event::Text(printable));
                }
            }
            SdlEvent::TextEditing { text, .. } => {
                log::debug!("TV text editing: {}", describe_text(text));
            }
            SdlEvent::KeyDown {
                keycode,
                scancode,
                repeat,
                ..
            } => match map_key(*keycode, *scancode) {
                Some(Remote::Key(key)) => self.key(key, true, *repeat),
                Some(remote) if !*repeat => self.remote(remote, app),
                _ => {}
            },
            SdlEvent::KeyUp {
                keycode, scancode, ..
            } => {
                if let Some(Remote::Key(key)) = map_key(*keycode, *scancode) {
                    self.key(key, false, false);
                }
            }
            _ => {}
        }
        Flow::Continue
    }

    fn remote(&mut self, remote: Remote, app: &mut App) {
        let playing = app.now_playing().is_some_and(|now| now.playing);
        let action = match remote {
            Remote::Key(_) => None,
            Remote::Back => Some(Action::Back),
            // The TV decides which of the two the button sends; follow it
            // without toggling into the other state.
            Remote::Play => (!playing).then_some(Action::TogglePlay),
            Remote::Pause => playing.then_some(Action::TogglePlay),
        };
        if let Some(action) = action {
            app.actions.push(action);
        }
    }
}

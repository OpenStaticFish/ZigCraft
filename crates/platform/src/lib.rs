//! SDL is owned by the application thread. The Vulkan surface must be torn
//! down before the window. Offscreen runs may omit the window entirely.
#![deny(unsafe_code)]

pub mod audio;
pub mod diagnostics;
mod display;
mod input;
pub use input::*;
pub use sdl3::keyboard::Keycode;
pub use sdl3::video::Window;

use anyhow::{Context, Result};
use glam::Vec2;
use sdl3::{
    EventPump, GamepadSubsystem, Sdl, VideoSubsystem, gamepad::Gamepad, video::WindowFlags,
};

#[derive(Default, Clone, Debug)]
pub struct WindowOptions {
    pub width: u32,
    pub height: u32,
    pub fullscreen: bool,
    pub no_focus: bool,
    pub hidden: bool,
    pub monitor_index: Option<usize>,
    pub monitor_name: Option<String>,
    pub video_driver: Option<String>,
}

pub struct Platform {
    pub audio: audio::Audio,
    pub window: Option<Window>,
    pub input: InputFrame,
    event_pump: EventPump,
    controller: Option<Gamepad>,
    gamepads: Option<GamepadSubsystem>,
    video: Option<VideoSubsystem>,
    sdl: Sdl,
    capture: bool,
    composing: bool,
    no_focus: bool,
}

impl Platform {
    pub fn new(options: Option<&WindowOptions>, sound: bool) -> Result<Self> {
        if let Some(driver) = options.and_then(|o| o.video_driver.as_deref()) {
            anyhow::ensure!(
                !driver.is_empty() && !driver.contains('\0'),
                "invalid SDL video driver"
            );
            anyhow::ensure!(
                sdl3::hint::set_with_priority(
                    "SDL_VIDEO_DRIVER",
                    driver,
                    &sdl3::hint::Hint::Override
                ),
                "SDL rejected video driver {driver}"
            );
        }
        let sdl = sdl3::init().context("initialize SDL3")?;
        let video = options
            .map(|_| sdl.video())
            .transpose()
            .context("SDL video")?;
        let window = match (options, &video) {
            (Some(o), Some(video)) => Some(display::create_window(video, o)?),
            _ => None,
        };
        let audio = audio::Audio::new(&sdl, sound);
        let event_pump = sdl.event_pump().context("SDL events")?;
        let gamepads = window.as_ref().and_then(|_| sdl.gamepad().ok());
        let controller = gamepads.as_ref().and_then(open_controller);
        Ok(Self {
            window,
            audio,
            video,
            sdl,
            event_pump,
            controller,
            gamepads,
            input: InputFrame::default(),
            capture: false,
            composing: false,
            no_focus: options.is_some_and(|o| o.no_focus || o.hidden),
        })
    }

    pub fn poll(&mut self) -> &InputFrame {
        self.input.begin();
        let scale = self.window.as_ref().map_or(Vec2::ONE, |window| {
            let (w, h) = window.size();
            let (px, py) = window.size_in_pixels();
            Vec2::new(px as f32 / w.max(1) as f32, py as f32 / h.max(1) as f32)
        });
        for event in self.event_pump.poll_iter() {
            if let sdl3::event::Event::AudioDeviceRemoved {
                which,
                iscapture: false,
                ..
            } = event
            {
                self.audio.device_removed(which);
            }
            if matches!(
                event,
                sdl3::event::Event::GamepadAdded { .. } | sdl3::event::Event::GamepadRemoved { .. }
            ) && self.controller.as_ref().is_none_or(|p| !p.connected())
            {
                self.controller = self.gamepads.as_ref().and_then(open_controller);
            }
            self.input.translate(event, scale);
        }
        self.input.controller(self.controller.as_ref());
        &self.input
    }

    pub fn update_cursor(&mut self, capture: bool, text_entry: bool) {
        let (Some(window), Some(video)) = (&self.window, &self.video) else {
            return;
        };
        let capture = capture && self.input.focused && !self.no_focus;
        if self.capture != capture {
            self.sdl.mouse().set_relative_mouse_mode(window, capture);
            self.capture = capture;
            self.input.delta = Vec2::ZERO;
        }
        if self.composing != text_entry {
            let text = video.text_input();
            if text_entry {
                text.start(window);
            } else {
                text.stop(window);
            }
            self.composing = text_entry;
        }
    }
    pub fn clipboard(&self) -> Option<String> {
        self.video.as_ref()?.clipboard().clipboard_text().ok()
    }
    pub fn copy(&self, text: &str) {
        if let Some(video) = &self.video {
            if text.contains('\0') {
                return;
            }
            if let Err(e) = video.clipboard().set_clipboard_text(text) {
                tracing::warn!("clipboard write failed: {e}");
            }
        }
    }
    pub fn display_scale(&self) -> f32 {
        self.window
            .as_ref()
            .map_or(1., |window| window.display_scale().clamp(0.75, 4.))
    }
    pub fn size(&self) -> Option<(u32, u32)> {
        self.window.as_ref().map(Window::size_in_pixels)
    }
    pub fn change_mode(&mut self, width: u32, height: u32, fullscreen: bool) -> Result<()> {
        if let Some(window) = self.window.as_mut() {
            window.set_fullscreen(fullscreen)?;
            if !fullscreen {
                window.set_size(width, height)?;
            }
        }
        Ok(())
    }
}

fn open_controller(pads: &GamepadSubsystem) -> Option<Gamepad> {
    pads.gamepads()
        .ok()?
        .into_iter()
        .find_map(|id| pads.open(id).ok())
}

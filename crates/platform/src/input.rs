//! Key values follow SDL keycodes, including the scancode bit for function keys.
//! Pointer positions are in framebuffer pixels. Relative look uses device deltas.
use glam::Vec2;
use sdl3::event::{Event, WindowEvent};
use sdl3::gamepad::{Axis, Button, Gamepad};
use sdl3::mouse::MouseWheelDirection;
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub enum ButtonId {
    Key(u32),
    Mouse(u8),
    Pad(PadButton),
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub enum PadButton {
    South,
    East,
    West,
    North,
    Start,
    Back,
    LeftShoulder,
    RightShoulder,
    LeftTrigger,
    RightTrigger,
    LeftStick,
    RightStick,
    Up,
    Down,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ButtonModifiers {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub cmd: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum InputEvent {
    Button {
        button: ButtonId,
        down: bool,
        repeat: bool,
        pointer: Vec2,
        /// Captured by `InputFrame::push` before subsequent events or remapping.
        modifiers: ButtonModifiers,
    },
    Pointer(Vec2),
    Scroll(Vec2),
    Text(String),
    Composition(String),
    Focus(bool),
    PointerGone,
}

#[derive(Debug, Clone)]
pub struct InputFrame {
    pub events: Vec<InputEvent>,
    pointer_times: Vec<Option<u64>>,
    pointer_scale: Vec2,
    pub framebuffer_size: Option<(u32, u32)>,
    pub pointer: Vec2,
    pub delta: Vec2,
    pub scroll: Vec2,
    pub left_stick: Vec2,
    pub right_stick: Vec2,
    pub focused: bool,
    pub minimized: bool,
    pub quit: bool,
    held: HashSet<ButtonId>,
    muted: HashSet<ButtonId>,
    mute_stick: bool,
    mute_look: bool,
    resync_pad: bool,
    interrupted: bool,
}

impl Default for InputFrame {
    fn default() -> Self {
        Self {
            events: Vec::new(),
            pointer_times: Vec::new(),
            pointer_scale: Vec2::ONE,
            framebuffer_size: None,
            pointer: Vec2::ZERO,
            delta: Vec2::ZERO,
            scroll: Vec2::ZERO,
            left_stick: Vec2::ZERO,
            right_stick: Vec2::ZERO,
            focused: true,
            minimized: false,
            quit: false,
            held: HashSet::new(),
            muted: HashSet::new(),
            mute_stick: false,
            mute_look: false,
            resync_pad: false,
            interrupted: false,
        }
    }
}

impl InputFrame {
    /// Logical window units to framebuffer pixels for this entire poll.
    pub fn pointer_scale(&self) -> Vec2 {
        self.pointer_scale
    }

    pub fn set_pointer_scale(&mut self, scale: Vec2) {
        // Minimized windows can temporarily report a zero framebuffer.
        if scale.is_finite() && scale.min_element() > 0. && scale != self.pointer_scale {
            self.pointer = self.pointer / self.pointer_scale * scale;
            for event in &mut self.events {
                if let InputEvent::Pointer(p) | InputEvent::Button { pointer: p, .. } = event {
                    *p = *p / self.pointer_scale * scale;
                }
            }
            self.pointer_scale = scale;
        }
    }

    /// SDL pumps window changes while draining events. Collect positions
    /// in logical units until we know the final framebuffer for this poll.
    pub fn begin_window_poll(&mut self) {
        self.begin();
        self.set_pointer_scale(Vec2::ONE);
    }

    pub fn finish_window_poll(&mut self, logical: (u32, u32), pixels: (u32, u32)) {
        self.framebuffer_size = Some(pixels);
        self.set_pointer_scale(Vec2::new(
            pixels.0 as f32 / logical.0.max(1) as f32,
            pixels.1 as f32 / logical.1.max(1) as f32,
        ));
    }

    pub fn begin(&mut self) {
        self.framebuffer_size = None;
        self.events.clear();
        self.pointer_times.clear();
        // A failed save can veto a close. Wait for a fresh request to retry.
        self.quit = false;
        self.interrupted = false;
        self.delta = Vec2::ZERO;
        self.scroll = Vec2::ZERO;
        self.left_stick = Vec2::ZERO;
        self.right_stick = Vec2::ZERO;
    }
    /// A focus loss followed by a gain in the same poll still invalidates
    /// any gameplay commands waiting for the next fixed simulation tick.
    pub fn interrupted(&self) -> bool {
        self.interrupted || !self.focused || self.minimized
    }
    fn interrupt(&mut self) {
        self.interrupted = true;
        self.held.clear();
        self.muted.clear();
        self.resync_pad = true;
        self.events.clear();
        self.pointer_times.clear();
        self.scroll = Vec2::ZERO;
        self.delta = Vec2::ZERO;
        self.left_stick = Vec2::ZERO;
        self.right_stick = Vec2::ZERO;
    }
    pub fn held(&self, button: ButtonId) -> bool {
        self.held.contains(&button) && !self.muted.contains(&button)
    }
    /// Returning from a modal map must not turn a held pan into walking,
    /// or recenter into jumping. Preserve physical state for pad edge detection.
    pub fn consume_held(&mut self) {
        self.muted.extend(&self.held);
        self.mute_stick |= self.left_stick != Vec2::ZERO;
        self.mute_look |= self.right_stick != Vec2::ZERO;
        self.left_stick = Vec2::ZERO;
        self.right_stick = Vec2::ZERO;
    }
    pub fn pressed(&self, key: ButtonId) -> bool {
        self.presses().any(|b| b == key)
    }
    pub fn presses(&self) -> impl Iterator<Item = ButtonId> + '_ {
        self.events.iter().filter_map(|e| match e {
            InputEvent::Button {
                button,
                down: true,
                repeat: false,
                ..
            } => Some(*button),
            _ => None,
        })
    }
    pub fn key(&self, code: u32) -> bool {
        self.held(ButtonId::Key(code))
    }
    pub fn ctrl(&self) -> bool {
        self.key(0x400000e0) || self.key(0x400000e4)
    }
    pub fn shift(&self) -> bool {
        self.key(0x400000e1) || self.key(0x400000e5)
    }
    pub fn alt(&self) -> bool {
        self.key(0x400000e2) || self.key(0x400000e6)
    }
    pub fn cmd(&self) -> bool {
        self.key(0x400000e3) || self.key(0x400000e7)
    }

    /// Nanoseconds on SDL's monotonic clock, indexed by original event
    /// order before UI routing filters the frame. Untimed replays use None.
    pub fn pointer_time(&self, index: usize) -> Option<u64> {
        self.pointer_times.get(index).copied().flatten()
    }

    pub fn push_timed(&mut self, event: InputEvent, nanos: u64) {
        self.push(event);
        self.pointer_times.resize(self.events.len() - 1, None);
        self.pointer_times.push(Some(nanos));
    }

    pub fn modifiers(&self) -> ButtonModifiers {
        ButtonModifiers {
            shift: self.shift(),
            ctrl: self.ctrl(),
            alt: self.alt(),
            cmd: self.cmd(),
        }
    }

    /// Public for deterministic input replays and platform tests.
    pub fn push(&mut self, mut event: InputEvent) {
        match &mut event {
            InputEvent::Button {
                button,
                down,
                pointer,
                repeat,
                modifiers,
            } => {
                if !*down {
                    self.held.remove(button);
                    self.muted.remove(button);
                } else if !*repeat {
                    // Repeats still reach text/UI consumers, but must not
                    // recreate a held key discarded on focus loss.
                    self.held.insert(*button);
                }
                self.pointer = *pointer;
                *modifiers = self.modifiers();
            }
            InputEvent::Scroll(lines) => self.scroll += *lines,
            InputEvent::Pointer(pos) => self.pointer = *pos,
            InputEvent::Focus(focused) => {
                self.focused = *focused;
                if !*focused {
                    self.interrupt();
                }
            }
            _ => {}
        }
        self.events.push(event);
    }
    pub fn button(&mut self, button: ButtonId, down: bool) {
        self.push(InputEvent::Button {
            button,
            down,
            repeat: false,
            pointer: self.pointer,
            modifiers: Default::default(),
        });
    }

    pub(crate) fn translate(&mut self, event: Event) {
        match event {
            Event::Quit { .. } => self.quit = true,
            Event::Window { win_event, .. } => match win_event {
                WindowEvent::CloseRequested => self.quit = true,
                WindowEvent::Minimized => {
                    self.minimized = true;
                    self.interrupt();
                }
                WindowEvent::Restored | WindowEvent::Maximized | WindowEvent::Shown => {
                    self.minimized = false
                }
                WindowEvent::FocusLost => self.push(InputEvent::Focus(false)),
                WindowEvent::FocusGained => self.push(InputEvent::Focus(true)),
                WindowEvent::MouseLeave => self.push(InputEvent::PointerGone),
                _ => {}
            },
            _ if !self.focused || self.minimized => {}
            Event::KeyDown {
                keycode: Some(code),
                repeat,
                ..
            } => {
                self.push(InputEvent::Button {
                    button: ButtonId::Key(code as u32),
                    down: true,
                    repeat,
                    pointer: self.pointer,
                    modifiers: Default::default(),
                });
            }
            Event::KeyUp {
                keycode: Some(code),
                ..
            } => self.button(ButtonId::Key(code as u32), false),
            Event::TextInput { text, .. } => self.push(InputEvent::Text(text)),
            Event::TextEditing { text, .. } => self.push(InputEvent::Composition(text)),
            Event::MouseMotion {
                timestamp,
                x,
                y,
                xrel,
                yrel,
                ..
            } => {
                self.delta += Vec2::new(xrel, yrel);
                self.push_timed(InputEvent::Pointer(Vec2::new(x, y)), timestamp);
            }
            Event::MouseButtonDown {
                timestamp,
                mouse_btn,
                x,
                y,
                ..
            }
            | Event::MouseButtonUp {
                timestamp,
                mouse_btn,
                x,
                y,
                ..
            } => {
                self.push_timed(
                    InputEvent::Button {
                        button: ButtonId::Mouse(mouse_btn as u8),
                        down: matches!(event, Event::MouseButtonDown { .. }),
                        repeat: false,
                        pointer: Vec2::new(x, y),
                        modifiers: Default::default(),
                    },
                    timestamp,
                );
            }
            Event::MouseWheel {
                timestamp,
                x,
                y,
                direction,
                mouse_x,
                mouse_y,
                ..
            } => {
                let factor = if direction == MouseWheelDirection::Flipped {
                    -1.
                } else {
                    1.
                };
                self.push_timed(InputEvent::Pointer(Vec2::new(mouse_x, mouse_y)), timestamp);
                self.push(InputEvent::Scroll(Vec2::new(x, y) * factor));
            }
            _ => {}
        }
    }

    pub(crate) fn controller(&mut self, pad: Option<&Gamepad>) {
        use PadButton as P;
        if !self.focused || self.minimized {
            return;
        }
        let axis = |a| pad.map_or(0., |p| p.axis(a) as f32 / 32767.);
        let buttons = [
            (Button::South, P::South),
            (Button::East, P::East),
            (Button::West, P::West),
            (Button::North, P::North),
            (Button::Start, P::Start),
            (Button::Back, P::Back),
            (Button::LeftShoulder, P::LeftShoulder),
            (Button::RightShoulder, P::RightShoulder),
            (Button::LeftStick, P::LeftStick),
            (Button::RightStick, P::RightStick),
            (Button::DPadUp, P::Up),
            (Button::DPadDown, P::Down),
            (Button::DPadLeft, P::Left),
            (Button::DPadRight, P::Right),
        ]
        .into_iter()
        .map(|(button, mapped)| (mapped, pad.is_some_and(|p| p.button(button))));
        self.sample_controller(
            Vec2::new(axis(Axis::LeftX), -axis(Axis::LeftY)),
            Vec2::new(axis(Axis::RightX), axis(Axis::RightY)),
            buttons.chain([
                (P::LeftTrigger, axis(Axis::TriggerLeft) > 0.4),
                (P::RightTrigger, axis(Axis::TriggerRight) > 0.4),
            ]),
        );
    }

    /// Apply a physical pad snapshot (also used by deterministic replays).
    /// The first focused sample establishes a baseline, not fresh presses.
    pub fn sample_controller(
        &mut self,
        left: Vec2,
        right: Vec2,
        buttons: impl IntoIterator<Item = (PadButton, bool)>,
    ) {
        if !self.focused || self.minimized {
            return;
        }
        self.left_stick = deadzone(left);
        self.mute_stick = (self.resync_pad || self.mute_stick) && self.left_stick != Vec2::ZERO;
        if self.mute_stick {
            self.left_stick = Vec2::ZERO;
        }
        self.right_stick = deadzone(right);
        self.mute_look = (self.resync_pad || self.mute_look) && self.right_stick != Vec2::ZERO;
        if self.mute_look {
            self.right_stick = Vec2::ZERO;
        }
        for (pad, active) in buttons {
            let id = ButtonId::Pad(pad);
            if self.resync_pad && active {
                self.held.insert(id);
                self.muted.insert(id);
            } else if active != self.held.contains(&id) {
                self.button(id, active);
            }
        }
        self.resync_pad = false;
    }
}

fn deadzone(value: Vec2) -> Vec2 {
    const DEAD: f32 = 0.16;
    value.normalize_or_zero() * ((value.length() - DEAD) / (1. - DEAD)).clamp(0., 1.)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn key_repeat_focus_and_quick_click() {
        let mut f = InputFrame::default();
        let key = ButtonId::Key(119);
        f.button(key, true);
        f.begin();
        f.push(InputEvent::Button {
            button: key,
            down: true,
            repeat: true,
            pointer: Vec2::ZERO,
            modifiers: Default::default(),
        });
        assert!(f.held(key));
        assert!(!f.pressed(key));
        let click = ButtonId::Mouse(1);
        f.button(click, true);
        f.button(click, false);
        assert!(f.pressed(click));
        assert!(!f.held(click));
        f.push(InputEvent::Focus(false));
        assert!(!f.held(key));
        assert!(!f.pressed(click));
        f.push(InputEvent::Focus(true));
        assert!(f.interrupted());
        f.quit = true;
        f.begin();
        assert!(!f.interrupted());
        assert!(!f.quit);
    }
    #[test]
    fn minimize_and_restore_in_one_poll_discard_stale_controls() {
        let mut f = InputFrame::default();
        let key = ButtonId::Key(119);
        let window = |win_event| Event::Window {
            timestamp: 0,
            window_id: 1,
            win_event,
        };
        f.button(key, true);
        f.delta = Vec2::ONE;
        f.translate(window(WindowEvent::Minimized));
        f.translate(Event::TextInput {
            timestamp: 0,
            window_id: 1,
            text: "old".into(),
        });
        f.translate(window(WindowEvent::Restored));
        assert!(f.interrupted() && !f.minimized);
        assert!(!f.held(key) && f.events.is_empty());
        assert_eq!(f.delta, Vec2::ZERO);
        f.begin();
        assert!(!f.interrupted());
    }
    #[test]
    fn radial_dead_zone_never_speeds_up_diagonals() {
        assert_eq!(deadzone(Vec2::splat(0.1)), Vec2::ZERO);
        assert!((deadzone(Vec2::ONE).length() - 1.).abs() < 0.00001);
    }
}

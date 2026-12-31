//! Translate public input events into synchronous bridge calls. The bridge
//! accepts SDL logical coordinates, while the client model uses framebuffer
//! pixels. Mouse-button events also carry the target position in replays.

use super::{Frame, ffi};
use crate::{Action, HOME, Page};
use anyhow::Result;
use sdl3::sys::{events::*, keycode::*};
use std::{ffi::CString, ptr::null_mut};
use zc_platform::{ButtonId, InputEvent, InputFrame, PadButton, Window};

impl Frame<'_> {
    fn event(&mut self, event: SDL_Event) {
        // SAFETY: all event constructors are private to this module and
        // initialize the union member matching its SDL type tag. The bridge
        // consumes it synchronously and Frame retains the optional window.
        unsafe {
            ffi::zigcraft_rmlui_process_sdl_event(
                self.runtime.engine.as_ptr(),
                self.context(),
                self.window.map_or(null_mut(), Window::raw),
                &event,
            );
        }
    }

    pub(super) fn update_scale(&mut self, multiplier: f32) {
        let [w, h] = self.runtime.extent;
        let scale = (self.window.map_or(1., Window::display_scale) * multiplier)
            .min(w as f32 / 320.)
            .min(h as f32 / 180.)
            .max(0.1);
        if self.runtime.scale != scale {
            // SAFETY: this frame exclusively borrows a live context. No
            // callback or native pointer outlives the synchronous update.
            unsafe {
                ffi::zigcraft_rmlui_context_scale(self.context(), scale);
            }
            self.runtime.scale = scale;
        }
    }

    fn pointer(&mut self, x: f32, y: f32) {
        let density = self.window.map_or(1., Window::pixel_density).max(0.01);
        if !x.is_finite() || !y.is_finite() {
            return;
        }
        self.event(SDL_Event {
            motion: SDL_MouseMotionEvent {
                r#type: SDL_EVENT_MOUSE_MOTION,
                x: x.clamp(-1e7, 1e7) / density,
                y: y.clamp(-1e7, 1e7) / density,
                ..Default::default()
            },
        });
    }

    // Pointer presses can change native focus even when a drag cancels the
    // click. Query it at keydown rather than tracking a second selection.
    fn home_focus(&self) -> Result<usize> {
        for (index, (id, ..)) in HOME.iter().enumerate() {
            let id = CString::new(*id)?;
            // SAFETY: the frame owns the live context; the ID remains valid
            // for this synchronous comparison and no element pointer escapes.
            if unsafe { ffi::zigcraft_rmlui_context_has_focus(self.context(), id.as_ptr()) } {
                return Ok(index);
            }
        }
        Ok(0)
    }

    fn confirm(&mut self, page: &Page, actions: &mut Vec<Action>) {
        // SAFETY: the live context synchronously dispatches to the same
        // document listener as a pointer click. No Drawing borrow is held.
        if unsafe { ffi::zigcraft_rmlui_activate_focused_button(self.context()) } {
            let start = actions.len();
            self.drain_clicks(page, actions);
            // Pointer clicks remain selection-only. A preceding click in
            // this poll takes effect before Enter, even on the same snapshot.
            if let [Action::Select(index)] = &actions[start..] {
                actions[start] = page.confirm_row(*index, &actions[..start]);
            }
        } else {
            actions.extend(page.enter());
        }
    }

    fn drain_clicks(&self, page: &Page, actions: &mut Vec<Action>) {
        actions.extend(
            self.runtime
                .drawing
                .borrow_mut()
                .clicks
                .drain(..)
                .filter_map(|id| page.click(&id)),
        );
    }

    pub fn input(&mut self, page: &Page, input: &InputFrame) -> Result<Vec<Action>> {
        let mut actions = Vec::new();
        for event in &input.events {
            // The generic Enter shortcut activates the page default. Home
            // instead activates the same item as Tab and the directional pad.
            if matches!(page, Page::Home)
                && let InputEvent::Button {
                    button,
                    down,
                    repeat,
                    modifiers,
                    ..
                } = event
            {
                let delta = match button {
                    ButtonId::Key(9) if modifiers.shift => Some(HOME.len() - 1),
                    ButtonId::Key(0x4000_0052) | ButtonId::Pad(PadButton::Up) => {
                        Some(HOME.len() - 1)
                    }
                    ButtonId::Key(9 | 0x4000_0051) | ButtonId::Pad(PadButton::Down) => Some(1),
                    ButtonId::Key(13 | 32 | 0x4000_0058) | ButtonId::Pad(PadButton::South) => {
                        Some(0)
                    }
                    _ => None,
                };
                if let Some(delta) = delta {
                    if *down && !repeat {
                        let next = (self.home_focus()? + delta) % HOME.len();
                        self.focus(HOME[next].0)?;
                        if delta == 0 {
                            actions.push(HOME[next].2.clone());
                        }
                    }
                    continue;
                }
            }
            match event {
                InputEvent::Button {
                    button: ButtonId::Key(code),
                    down,
                    repeat,
                    modifiers,
                    ..
                } => {
                    let key = SDL_Keycode(*code);
                    if key == SDLK_RETURN || key == SDLK_KP_ENTER {
                        if *down && !repeat {
                            self.confirm(page, &mut actions);
                        }
                        continue;
                    }
                    if key == SDLK_ESCAPE {
                        if *down && !repeat {
                            actions.extend(page.escape());
                        }
                        continue;
                    }
                    let modifiers = [
                        (modifiers.ctrl, SDL_KMOD_CTRL),
                        (modifiers.shift, SDL_KMOD_SHIFT),
                        (modifiers.alt, SDL_KMOD_ALT),
                        (modifiers.cmd, SDL_KMOD_GUI),
                    ]
                    .into_iter()
                    .fold(
                        0,
                        |bits, (active, flag)| if active { bits | flag.0 } else { bits },
                    );
                    self.event(SDL_Event {
                        key: SDL_KeyboardEvent {
                            r#type: if *down {
                                SDL_EVENT_KEY_DOWN
                            } else {
                                SDL_EVENT_KEY_UP
                            },
                            key,
                            r#mod: SDL_Keymod(modifiers),
                            down: *down,
                            repeat: *repeat,
                            ..Default::default()
                        },
                    });
                }
                InputEvent::Button {
                    button: ButtonId::Mouse(button),
                    down,
                    pointer,
                    ..
                } => {
                    self.pointer(pointer.x, pointer.y);
                    self.event(SDL_Event {
                        button: SDL_MouseButtonEvent {
                            r#type: if *down {
                                SDL_EVENT_MOUSE_BUTTON_DOWN
                            } else {
                                SDL_EVENT_MOUSE_BUTTON_UP
                            },
                            button: *button,
                            down: *down,
                            clicks: 1,
                            ..Default::default()
                        },
                    });
                }
                InputEvent::Button {
                    button: ButtonId::Pad(button),
                    down: true,
                    repeat: false,
                    ..
                } => match button {
                    PadButton::South => self.confirm(page, &mut actions),
                    PadButton::Up | PadButton::Down => {
                        // The client handles selection in the library. On other
                        // pages traverse native focus just like Shift+Tab / Tab.
                        let modifiers = if *button == PadButton::Up {
                            SDL_KMOD_SHIFT
                        } else {
                            SDL_KMOD_NONE
                        };
                        for down in [true, false] {
                            self.event(SDL_Event {
                                key: SDL_KeyboardEvent {
                                    r#type: if down {
                                        SDL_EVENT_KEY_DOWN
                                    } else {
                                        SDL_EVENT_KEY_UP
                                    },
                                    key: SDLK_TAB,
                                    r#mod: modifiers,
                                    down,
                                    ..Default::default()
                                },
                            });
                        }
                    }
                    PadButton::East | PadButton::Back | PadButton::Start => {
                        actions.extend(page.escape())
                    }
                    _ => {}
                },
                InputEvent::Pointer(p) => self.pointer(p.x, p.y),
                InputEvent::Scroll(lines) if lines.is_finite() => self.event(SDL_Event {
                    wheel: SDL_MouseWheelEvent {
                        r#type: SDL_EVENT_MOUSE_WHEEL,
                        x: lines.x,
                        y: lines.y,
                        ..Default::default()
                    },
                }),
                InputEvent::Text(text) => {
                    let text = CString::new(text.as_str())?;
                    self.event(SDL_Event {
                        text: SDL_TextInputEvent {
                            r#type: SDL_EVENT_TEXT_INPUT,
                            text: text.as_ptr(),
                            ..Default::default()
                        },
                    });
                }
                InputEvent::PointerGone | InputEvent::Focus(false) => self.event(SDL_Event {
                    window: SDL_WindowEvent {
                        r#type: SDL_EVENT_WINDOW_MOUSE_LEAVE,
                        ..Default::default()
                    },
                }),
                // SDL emits a separate committed Text event for IME input.
                _ => {}
            }
            self.drain_clicks(page, &mut actions);
        }
        // The entire poll targets one document. Once a different tab opens,
        // later row indices no longer describe the controls on that tab.
        if let Page::Settings { tab, .. } = page {
            let mut active = *tab;
            actions.retain(|action| {
                if let Action::Tab(next) = action {
                    active = *next;
                }
                active == *tab || !matches!(action, Action::Adjust(..))
            });
        }
        Ok(actions)
    }
}

//! The immediate UI uses the same renderer command stream as the HUD and
//! RmlUi. Native input, font atlas updates, DPI and clipping live here.
use anyhow::{Context, Result, ensure};
use egui::{
    Color32, Event, ImeEvent, Key, Modifiers, PointerButton, Pos2, RawInput, Rect,
    TextureId as EguiId, pos2, vec2,
};
use std::collections::HashMap;
use zc_assets::Assets;
use zc_platform::{ButtonId, InputEvent, InputFrame, Keycode, PadButton, Platform};
use zc_renderer::{Backend, Renderer, TextureId, Ui, UiVertex};

/// Logical points and opaque surface roles shared by player-facing widgets.
pub(crate) mod theme {
    use egui::Color32 as Color;
    pub const INK: Color = Color::from_rgb(17, 27, 34);
    pub const PANEL: Color = Color::from_rgb(23, 34, 42);
    pub const ROW: Color = Color::from_rgb(36, 49, 57);
    pub const MINT: Color = Color::from_rgb(162, 233, 174);
    pub const MUTED: Color = Color::from_rgb(175, 194, 199);
    pub const TEXT: Color = Color::from_rgb(245, 248, 244);
    pub const WARN: Color = Color::from_rgb(255, 174, 150);
    pub const SELECT: Color = Color::from_rgb(45, 83, 73);
    pub const DETAIL: f32 = 14.;
    pub const BODY: f32 = 16.;
    pub const ICON: f32 = 20.;
    pub const GAP: f32 = 10.;
    pub const TARGET: f32 = 40.;
}

pub struct Gui {
    context: egui::Context,
    textures: HashMap<EguiId, Pixels>,
    pending_free: Vec<EguiId>,
    composing: bool,
    pub wants_text: bool,
}

#[derive(Default)]
struct Pixels {
    width: usize,
    height: usize,
    rgba: Vec<u8>,
}

impl Pixels {
    fn patch(&mut self, delta: &egui::epaint::ImageDelta) -> Result<()> {
        let egui::ImageData::Color(image) = &delta.image;
        let [w, h] = image.size;
        let [x, y] = if let Some(pos) = delta.pos {
            pos
        } else {
            self.width = w;
            self.height = h;
            self.rgba.resize(w * h * 4, 0);
            [0, 0]
        };
        ensure!(
            x + w <= self.width && y + h <= self.height,
            "UI texture patch exceeds bounds"
        );
        for (i, row) in image.pixels.chunks_exact(w).enumerate() {
            let start = ((y + i) * self.width + x) * 4;
            let output = &mut self.rgba[start..start + w * 4];
            for (bytes, pixel) in output.as_chunks_mut::<4>().0.iter_mut().zip(row) {
                bytes.copy_from_slice(&pixel.to_srgba_unmultiplied());
            }
        }
        Ok(())
    }
}

fn key(button: ButtonId) -> Option<Key> {
    Some(match button {
        ButtonId::Key(8) => Key::Backspace,
        ButtonId::Key(9) => Key::Tab,
        ButtonId::Key(13 | 0x40000058) => Key::Enter,
        ButtonId::Key(27) => Key::Escape,
        ButtonId::Key(127) => Key::Delete,
        ButtonId::Key(code) => Key::from_name(&Keycode::from_u32(code)?.name())?,
        ButtonId::Pad(PadButton::South) => Key::Enter,
        ButtonId::Pad(PadButton::East | PadButton::Start) => Key::Escape,
        ButtonId::Pad(PadButton::Up | PadButton::Down) => Key::Tab,
        ButtonId::Pad(PadButton::Left) => Key::ArrowLeft,
        ButtonId::Pad(PadButton::Right) => Key::ArrowRight,
        _ => return None,
    })
}

pub(crate) fn events(
    frame: &InputFrame,
    scale: f32,
    composing: &mut bool,
    clipboard: impl Fn() -> Option<String>,
) -> RawInput {
    let translate = |state: zc_platform::ButtonModifiers| Modifiers {
        alt: state.alt,
        ctrl: state.ctrl,
        shift: state.shift,
        mac_cmd: cfg!(target_os = "macos") && state.cmd,
        command: if cfg!(target_os = "macos") {
            state.cmd
        } else {
            state.ctrl
        },
    };
    let modifiers = translate(frame.modifiers());
    let mut raw = RawInput {
        modifiers,
        focused: frame.focused,
        ..Default::default()
    };
    let position = |v: glam::Vec2| pos2(v.x / scale, v.y / scale);
    for event in &frame.events {
        let modifiers = match event {
            InputEvent::Button {
                button, modifiers, ..
            } => Modifiers {
                shift: modifiers.shift || *button == ButtonId::Pad(PadButton::Up),
                ..translate(*modifiers)
            },
            _ => modifiers,
        };
        let e = match event {
            InputEvent::Focus(focused) => Event::WindowFocused(*focused),
            InputEvent::Pointer(p) => Event::PointerMoved(position(*p)),
            InputEvent::PointerGone => Event::PointerGone,
            InputEvent::Scroll(d) => Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: vec2(d.x, d.y),
                modifiers,
            },
            InputEvent::Text(text) if *composing => {
                *composing = false;
                raw.events.push(Event::Ime(ImeEvent::Commit(text.clone())));
                Event::Ime(ImeEvent::Disabled)
            }
            InputEvent::Text(text) => Event::Text(text.clone()),
            InputEvent::Composition(text) => {
                if text.is_empty() {
                    *composing = false;
                    Event::Ime(ImeEvent::Disabled)
                } else {
                    if !*composing {
                        raw.events.push(Event::Ime(ImeEvent::Enabled));
                    }
                    *composing = true;
                    Event::Ime(ImeEvent::Preedit(text.clone()))
                }
            }
            InputEvent::Button {
                button: ButtonId::Mouse(button),
                down,
                pointer,
                ..
            } => {
                let button = match button {
                    1 => PointerButton::Primary,
                    2 => PointerButton::Middle,
                    3 => PointerButton::Secondary,
                    4 => PointerButton::Extra1,
                    5 => PointerButton::Extra2,
                    _ => continue,
                };
                let pos = position(*pointer);
                raw.events.push(Event::PointerMoved(pos));
                Event::PointerButton {
                    pos,
                    button,
                    pressed: *down,
                    modifiers,
                }
            }
            InputEvent::Button {
                button,
                down,
                repeat,
                ..
            } => {
                let Some(key) = key(*button) else {
                    continue;
                };
                if *down && modifiers.command {
                    match key {
                        Key::X => {
                            raw.events.push(Event::Cut);
                            continue;
                        }
                        Key::C => {
                            raw.events.push(Event::Copy);
                            continue;
                        }
                        Key::V => {
                            if let Some(text) = clipboard() {
                                raw.events.push(Event::Paste(text));
                            }
                            continue;
                        }
                        _ => {}
                    }
                }
                Event::Key {
                    key,
                    physical_key: None,
                    pressed: *down,
                    repeat: *repeat,
                    modifiers,
                }
            }
        };
        raw.events.push(e);
    }
    raw
}

fn texture(id: EguiId) -> Result<TextureId> {
    Ok(TextureId(match id {
        EguiId::Managed(i) => u32::try_from(i)?
            .checked_add(4096)
            .context("UI texture id overflow")?,
        EguiId::User(i) => u32::try_from(i)?,
    }))
}

fn color(c: Color32) -> [f32; 4] {
    egui::Rgba::from(c).to_rgba_unmultiplied()
}

pub fn scale_for([w, h]: [u32; 2], desired: f32) -> f32 {
    desired.min(w as f32 / 760.).min(h as f32 / 490.).max(0.1)
}

impl Gui {
    pub fn new(assets: &Assets) -> Result<Self> {
        let context = egui::Context::default();
        context.options_mut(|o| o.zoom_with_keyboard = false);
        let mut fonts = egui::FontDefinitions::default();
        let inter = std::fs::read(assets.path().join("fonts/Inter-Regular.ttf"))?;
        fonts
            .font_data
            .insert("Inter".into(), egui::FontData::from_owned(inter).into());
        fonts
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default()
            .insert(0, "Inter".into());
        context.set_fonts(fonts);
        context.style_mut(|style| {
            use theme::*;
            style.spacing.item_spacing = egui::Vec2::splat(GAP);
            style.spacing.button_padding = vec2(16., 10.);
            style.spacing.interact_size.y = 34.;
            style.visuals = egui::Visuals::dark();
            style.visuals.extreme_bg_color = INK;
            style.visuals.error_fg_color = WARN;
            style.visuals.selection.bg_fill = SELECT;
            style.visuals.selection.stroke = egui::Stroke::new(2_f32, MINT);
            style.visuals.widgets.active.bg_stroke = egui::Stroke::new(2_f32, TEXT);
            style.visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1_f32, MINT);
            style.visuals.override_text_color = Some(TEXT);
            style.animation_time = 0.1;
        });
        Ok(Self {
            context,
            textures: HashMap::new(),
            pending_free: Vec::new(),
            composing: false,
            wants_text: false,
        })
    }

    /// Passive overlays have no input source. The game or the inspector
    /// owns keyboard focus, pointer events and the clipboard in that case.
    pub fn draw<B: Backend>(
        &mut self,
        renderer: &mut Renderer<B>,
        platform: Option<&Platform>,
        ui: &mut Ui,
        scale: f32,
        time: f64,
        layout: impl FnMut(&egui::Context),
    ) -> Result<()> {
        let extent = renderer.extent();
        let scale = scale_for(extent, scale);
        let size = vec2(extent[0] as f32, extent[1] as f32) / scale;
        let mut input = if let Some(platform) = platform {
            events(&platform.input, scale, &mut self.composing, || {
                platform.clipboard()
            })
        } else {
            self.composing = false;
            RawInput {
                focused: false,
                ..Default::default()
            }
        };
        input.screen_rect = Some(Rect::from_min_size(Pos2::ZERO, size));
        input.time = Some(time);
        input.max_texture_side = Some(renderer.capabilities().max_texture_size as usize);
        input
            .viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .native_pixels_per_point = Some(scale);
        let output = self.context.run(input, layout);
        self.wants_text = platform.is_some() && output.platform_output.ime.is_some();
        for cmd in output.platform_output.commands {
            if let Some(platform) = platform
                && let egui::OutputCommand::CopyText(text) = cmd
            {
                platform.copy(&text);
            }
        }
        // An image may still be referenced by this frame's paint commands.
        for id in self.pending_free.drain(..) {
            if self.textures.remove(&id).is_some() {
                renderer.remove_texture(texture(id)?);
            }
        }
        self.pending_free = output.textures_delta.free;
        for (id, update) in output.textures_delta.set {
            let pixels = self.textures.entry(id).or_default();
            pixels.patch(&update)?;
            renderer.set_texture(
                texture(id)?,
                pixels.width as u32,
                pixels.height as u32,
                &pixels.rgba,
            )?;
        }
        let p = output.pixels_per_point;
        let shapes = self.context.tessellate(output.shapes, p);
        let mut vertices = Vec::new();
        for shape in shapes {
            let egui::epaint::Primitive::Mesh(mesh) = shape.primitive else {
                continue;
            };
            let clip = shape.clip_rect;
            let x = ((clip.min.x * p).round() as u32).min(extent[0]);
            let y = ((clip.min.y * p).round() as u32).min(extent[1]);
            let w = ((clip.max.x * p).round() as u32)
                .min(extent[0])
                .saturating_sub(x);
            let h = ((clip.max.y * p).round() as u32)
                .min(extent[1])
                .saturating_sub(y);
            if w == 0 || h == 0 {
                continue;
            }
            vertices.clear();
            vertices.extend(mesh.indices.iter().map(|&index| {
                let v = mesh.vertices[index as usize];
                UiVertex {
                    position: [v.pos.x * p, v.pos.y * p],
                    uv: [v.uv.x, v.uv.y],
                    color: color(v.color),
                }
            }));
            ui.draw(texture(mesh.texture_id)?, &vertices, Some([x, y, w, h]));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn home_tab_uses_shift_at_keydown() {
        use crate::menu::{self, Action, Page};
        for (reverse, expected) in [(true, Action::Exit), (false, Action::Settings)] {
            let ctx = egui::Context::default();
            let draw = |frame: &InputFrame| {
                let mut actions = vec![];
                let input = events(frame, 1., &mut false, || None);
                let _ = ctx.run(input, |ctx| menu::draw(ctx, &Page::Home, &mut actions));
                actions
            };
            let mut frame = InputFrame::default();
            draw(&frame);
            let shift = ButtonId::Key(0x4000_00e1);
            if reverse {
                frame.button(shift, true);
            }
            frame.button(ButtonId::Key(9), true);
            frame.button(ButtonId::Key(9), false);
            frame.button(shift, !reverse);
            draw(&frame);
            frame.begin();
            frame.button(ButtonId::Key(13), true);
            assert_eq!(draw(&frame), [expected]);
        }
    }

    #[test]
    fn patch_updates_only_the_requested_rectangle() -> Result<()> {
        let mut px = Pixels::default();
        let options = egui::TextureOptions::LINEAR;
        px.patch(&egui::epaint::ImageDelta::full(
            egui::ColorImage::filled([4, 3], Color32::BLACK),
            options,
        ))?;
        px.patch(&egui::epaint::ImageDelta::partial(
            [2, 1],
            egui::ColorImage::filled([1, 2], Color32::WHITE),
            options,
        ))?;
        let mut expected = [Color32::BLACK; 12];
        expected[6] = Color32::WHITE;
        expected[10] = Color32::WHITE;
        assert_eq!(
            px.rgba,
            expected
                .iter()
                .flat_map(Color32::to_srgba_unmultiplied)
                .collect::<Vec<_>>()
        );
        Ok(())
    }

    #[test]
    fn clipboard_gestures_and_pixel_scaled_clicks_survive_translation() {
        let mut frame = InputFrame::default();
        frame.button(ButtonId::Key(0x400000e0), true);
        frame.button(ButtonId::Key(118), true);
        frame.push(InputEvent::Pointer(glam::vec2(120., 60.)));
        frame.button(ButtonId::Mouse(1), true);
        let input = events(&frame, 2., &mut false, || Some("terrain".to_string()));
        assert!(input.events.contains(&Event::Paste("terrain".to_string())));
        assert!(
            matches!(input.events.last(),Some(Event::PointerButton{pos,..}) if *pos==pos2(60.,30.))
        );
    }
}

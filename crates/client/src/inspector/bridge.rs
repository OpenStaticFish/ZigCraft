use anyhow::{Context, Result, bail};
use imgui::{DrawCmd, DrawData, Io, Key, MouseButton};
use zc_platform::{ButtonId, InputEvent, InputFrame, Keycode, PadButton};
use zc_renderer::{TextureId, Ui, UiVertex};

fn key(button: ButtonId) -> Option<Key> {
    use Keycode as S;
    use PadButton as P;
    Some(match button {
        ButtonId::Mouse(_) => return None,
        ButtonId::Pad(p) => match p {
            P::Up => Key::GamepadDpadUp,
            P::Down => Key::GamepadDpadDown,
            P::Left => Key::GamepadDpadLeft,
            P::Right => Key::GamepadDpadRight,
            P::South => Key::GamepadFaceDown,
            P::East => Key::GamepadFaceRight,
            P::West => Key::GamepadFaceLeft,
            P::North => Key::GamepadFaceUp,
            P::Start => Key::GamepadStart,
            P::Back => Key::GamepadBack,
            P::LeftShoulder => Key::GamepadL1,
            P::RightShoulder => Key::GamepadR1,
            P::LeftStick => Key::GamepadL3,
            P::RightStick => Key::GamepadR3,
            P::LeftTrigger => Key::GamepadL2,
            P::RightTrigger => Key::GamepadR2,
        },
        ButtonId::Key(code) => match S::from_u32(code)? {
            S::Tab => Key::Tab,
            S::Return => Key::Enter,
            S::KpEnter => Key::KeypadEnter,
            S::Space => Key::Space,
            S::Escape => Key::Escape,
            S::Home => Key::Home,
            S::End => Key::End,
            S::PageUp => Key::PageUp,
            S::PageDown => Key::PageDown,
            S::Delete => Key::Delete,
            S::Backspace => Key::Backspace,
            S::Insert => Key::Insert,
            S::Left => Key::LeftArrow,
            S::Right => Key::RightArrow,
            S::Up => Key::UpArrow,
            S::Down => Key::DownArrow,
            S::A => Key::A,
            S::C => Key::C,
            S::V => Key::V,
            S::X => Key::X,
            S::Y => Key::Y,
            S::Z => Key::Z,
            _ => return None,
        },
    })
}

pub(super) fn input(io: &mut Io, frame: &InputFrame, interactive: bool, scale: f32) {
    if !interactive {
        io.app_focus_lost = true;
        return;
    }
    for (key, down) in [
        (Key::ModCtrl, frame.ctrl()),
        (Key::ModShift, frame.shift()),
        (Key::ModAlt, frame.alt()),
        (Key::ModSuper, frame.cmd()),
    ] {
        io.add_key_event(key, down);
    }
    for event in &frame.events {
        match event {
            InputEvent::Pointer(pos) => io.add_mouse_pos_event((*pos / scale).to_array()),
            InputEvent::PointerGone => io.add_mouse_pos_event([-f32::MAX; 2]),
            InputEvent::Scroll(lines) => io.add_mouse_wheel_event(lines.to_array()),
            InputEvent::Text(text) => {
                for c in text.chars().filter(|c| !c.is_control()) {
                    io.add_input_character(c);
                }
            }
            InputEvent::Button {
                button: ButtonId::Mouse(n),
                down,
                pointer,
                ..
            } => {
                let button = match n {
                    1 => MouseButton::Left,
                    2 => MouseButton::Middle,
                    3 => MouseButton::Right,
                    4 => MouseButton::Extra1,
                    5 => MouseButton::Extra2,
                    _ => continue,
                };
                io.add_mouse_pos_event((*pointer / scale).to_array());
                io.add_mouse_button_event(button, *down);
            }
            InputEvent::Button {
                button,
                down,
                repeat: false,
                ..
            } => {
                if let Some(key) = key(*button) {
                    io.add_key_event(key, *down);
                }
            }
            InputEvent::Focus(false) => io.app_focus_lost = true,
            _ => {}
        }
    }
}

fn clip([l, t, r, b]: [f32; 4], [w, h]: [u32; 2]) -> Option<[u32; 4]> {
    let x = (l.floor() as u32).min(w);
    let y = (t.floor() as u32).min(h);
    let right = (r.ceil() as u32).min(w);
    let bottom = (b.ceil() as u32).min(h);
    (x < right && y < bottom).then(|| [x, y, right - x, bottom - y])
}

pub(super) fn append(
    data: &DrawData,
    size: [u32; 2],
    output: &mut Ui,
    scratch: &mut Vec<UiVertex>,
) -> Result<()> {
    if data.draw_lists_count() == 0 {
        return Ok(());
    }
    let [sx, sy] = data.framebuffer_scale;
    let [dx, dy] = data.display_pos;
    let project = |[x, y]: [f32; 2]| [(x - dx) * sx, (y - dy) * sy];
    for list in data.draw_lists() {
        for command in list.commands() {
            let (count, params) = match command {
                DrawCmd::Elements { count, cmd_params } => (count, cmd_params),
                DrawCmd::ResetRenderState => continue,
                DrawCmd::RawCallback { .. } => {
                    bail!("ImGui callbacks cannot cross the renderer boundary")
                }
            };
            let [l, t, r, b] = params.clip_rect;
            let [l, t] = project([l, t]);
            let [r, b] = project([r, b]);
            let Some(scissor) = clip([l, t, r, b], size) else {
                continue;
            };
            let indices = list
                .idx_buffer()
                .get(params.idx_offset..)
                .and_then(|tail| tail.get(..count))
                .context("invalid ImGui index range")?;
            let vertices = list
                .vtx_buffer()
                .get(params.vtx_offset..)
                .context("invalid ImGui vertex offset")?;
            scratch.clear();
            scratch.reserve(count);
            for idx in indices {
                let vertex = vertices
                    .get(*idx as usize)
                    .context("invalid ImGui vertex index")?;
                scratch.push(UiVertex {
                    position: project(vertex.pos),
                    uv: vertex.uv,
                    color: UiVertex::linear_rgba(vertex.col),
                });
            }
            output.draw(
                TextureId(params.texture_id.id().try_into()?),
                scratch,
                Some(scissor),
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fractional_scissors_expand_outwards_and_clip_to_target() {
        assert_eq!(
            clip([-4., 2.7, 40.1, 110.], [100, 60]),
            Some([0, 2, 41, 58])
        );
        assert_eq!(clip([40., 2., 123., 84.], [32, 48]), None);
        assert_eq!(clip([4., 5., 3., 2.], [32, 48]), None);
    }
}

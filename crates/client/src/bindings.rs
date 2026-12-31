//! Stable v3 action names and the v1/v2 positional migration. The ordering
//! below follows the serialized enum, which differs from the old settings UI.
use crate::config_file::{read_json, write_json};
use anyhow::{Context, Result, bail, ensure};
use glam::Vec2;
use serde_json::{Value, json};
use std::path::Path;
use zc_game::{Command, Controls, Input};
use zc_platform::{ButtonId, InputEvent, InputFrame, Keycode, PadButton};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Binding {
    pub primary: Option<ButtonId>,
    pub alternate: Option<ButtonId>,
}

macro_rules! actions {
    ($( $variant:ident => ($name:literal, $primary:expr,$alternate:expr,$pad:expr) ),+ $(,)?) => {
        #[derive(Debug,Clone,Copy,PartialEq,Eq,Hash)]
        #[repr(usize)]
        pub enum Action { $($variant),+ }
        impl Action {
            pub const ALL:&'static [Self]=&[$(Self::$variant),+];
            pub fn name(self) -> &'static str { match self { $(Self::$variant=>$name),+ } }
            pub fn defaults(self) -> Binding { match self { $(Self::$variant=>Binding{primary:$primary,alternate:$alternate}),+ } }
            fn controller(self) -> Option<PadButton> { match self { $(Self::$variant=>$pad),+ } }
        }
    }
}

actions! {
    MoveForward => ("move_forward",Some(ButtonId::Key(119)),None,None),
    MoveBackward => ("move_backward",Some(ButtonId::Key(115)),None,None),
    MoveLeft => ("move_left",Some(ButtonId::Key(97)),None,None),
    MoveRight => ("move_right",Some(ButtonId::Key(100)),None,None),
    Jump => ("jump",Some(ButtonId::Key(32)),None,Some(PadButton::South)),
    Crouch => ("crouch",Some(ButtonId::Key(0x400000e1)),None,Some(PadButton::East)),
    Sprint => ("sprint",Some(ButtonId::Key(0x400000e0)),None,Some(PadButton::LeftStick)),
    Fly => ("fly",None,None,Some(PadButton::RightStick)),
    InteractPrimary => ("interact_primary",Some(ButtonId::Mouse(1)),None,Some(PadButton::RightTrigger)),
    InteractSecondary => ("interact_secondary",Some(ButtonId::Mouse(3)),None,Some(PadButton::LeftTrigger)),
    Inventory => ("inventory",Some(ButtonId::Key(105)),None,Some(PadButton::North)),
    TabMenu => ("tab_menu",Some(ButtonId::Key(9)),None,None),
    Pause => ("pause",Some(ButtonId::Key(27)),None,Some(PadButton::Start)),
    Slot1 => ("slot_1",Some(ButtonId::Key(49)),None,None),
    Slot2 => ("slot_2",Some(ButtonId::Key(50)),None,None),
    Slot3 => ("slot_3",Some(ButtonId::Key(51)),None,None),
    Slot4 => ("slot_4",Some(ButtonId::Key(52)),None,None),
    Slot5 => ("slot_5",Some(ButtonId::Key(53)),None,None),
    Slot6 => ("slot_6",Some(ButtonId::Key(54)),None,None),
    Slot7 => ("slot_7",Some(ButtonId::Key(55)),None,None),
    Slot8 => ("slot_8",Some(ButtonId::Key(56)),None,None),
    Slot9 => ("slot_9",Some(ButtonId::Key(57)),None,None),
    ToggleWireframe => ("toggle_wireframe",Some(ButtonId::Key(102)),None,None),
    ToggleTextures => ("toggle_textures",Some(ButtonId::Key(116)),None,None),
    ToggleVsync => ("toggle_vsync",Some(ButtonId::Key(118)),None,None),
    ToggleFps => ("toggle_fps",Some(ButtonId::Key(0x4000003b)),None,None),
    ToggleBlockInfo => ("toggle_block_info",Some(ButtonId::Key(0x4000003e)),None,None),
    ToggleShadows => ("toggle_shadows",Some(ButtonId::Key(117)),None,None),
    CycleCascade => ("cycle_cascade",Some(ButtonId::Key(107)),None,None),
    ToggleTimeScale => ("toggle_time_scale",Some(ButtonId::Key(110)),None,None),
    ToggleCreative => ("toggle_creative",Some(ButtonId::Key(0x40000045)),None,None),
    ToggleDebugMenu => ("toggle_debug_menu",Some(ButtonId::Key(0x4000003c)),None,None),
    ToggleMap => ("toggle_map",Some(ButtonId::Key(109)),None,Some(PadButton::Back)),
    MapZoomIn => ("map_zoom_in",Some(ButtonId::Key(61)),Some(ButtonId::Key(0x40000057)),Some(PadButton::RightShoulder)),
    MapZoomOut => ("map_zoom_out",Some(ButtonId::Key(45)),Some(ButtonId::Key(0x40000056)),Some(PadButton::LeftShoulder)),
    MapCenter => ("map_center",Some(ButtonId::Key(32)),None,Some(PadButton::South)),
    UiConfirm => ("ui_confirm",Some(ButtonId::Key(13)),None,Some(PadButton::South)),
    UiBack => ("ui_back",Some(ButtonId::Key(27)),None,Some(PadButton::East)),
    ToggleShadowDebugVis => ("toggle_shadow_debug_vis",Some(ButtonId::Key(103)),None,None),
    ToggleTimingOverlay => ("toggle_timing_overlay",Some(ButtonId::Key(0x4000003d)),None,None),
    ToggleGpassRender => ("toggle_gpass_render",Some(ButtonId::Key(0x40000040)),None,None),
    ToggleSsao => ("toggle_ssao",Some(ButtonId::Key(0x40000041)),None,None),
    ToggleFog => ("toggle_fog",Some(ButtonId::Key(0x40000043)),None,None),
    ToggleLpvOverlay => ("toggle_lpv_overlay",Some(ButtonId::Key(0x40000044)),None,None),
    ToggleFrustumDebug => ("toggle_frustum_debug",Some(ButtonId::Key(104)),None,None),
    ToggleChunkInspector => ("toggle_chunk_inspector",Some(ButtonId::Key(106)),None,None),
    ToggleShadowProbe => ("toggle_shadow_probe",Some(ButtonId::Key(0x4000003f)),None,None),
}

fn legacy_key(name: &str) -> Option<u32> {
    Some(match name {
        "unknown" => 0,
        "space" => 32,
        "escape" => 27,
        "enter" => 13,
        "tab" => 9,
        "backspace" => 8,
        "plus" => 61,
        "minus" => 45,
        "kp_plus" => 0x40000057,
        "kp_minus" => 0x40000056,
        "up" => 0x40000052,
        "down" => 0x40000051,
        "left_arrow" => 0x40000050,
        "right_arrow" => 0x4000004f,
        "left_shift" => 0x400000e1,
        "right_shift" => 0x400000e5,
        "left_ctrl" => 0x400000e0,
        "right_ctrl" => 0x400000e4,
        "f1" => 0x4000003a,
        "f2" => 0x4000003b,
        "f3" => 0x4000003c,
        "f4" => 0x4000003d,
        "f5" => 0x4000003e,
        "f6" => 0x4000003f,
        "f7" => 0x40000040,
        "f8" => 0x40000041,
        "f9" => 0x40000042,
        "f10" => 0x40000043,
        "f11" => 0x40000044,
        "f12" => 0x40000045,
        s if s.len() == 1 && s.is_ascii() => s.as_bytes()[0] as u32,
        _ => return None,
    })
}

pub fn button_name(id: Option<ButtonId>) -> String {
    match id {
        Some(ButtonId::Key(code)) => Keycode::from_u32(code)
            .map(|k| k.name())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("Key {code}")),
        Some(ButtonId::Mouse(1)) => "Left click".into(),
        Some(ButtonId::Mouse(2)) => "Middle click".into(),
        Some(ButtonId::Mouse(3)) => "Right click".into(),
        Some(ButtonId::Mouse(index)) => format!("Mouse {index}"),
        Some(ButtonId::Pad(pad)) => format!("{pad:?}"),
        None => "Unbound".into(),
    }
}

fn parse_button(value: &Value) -> Result<Option<ButtonId>> {
    if value.is_null() || value.get("none").is_some() {
        return Ok(None);
    }
    if let Some(key) = value.get("key").or_else(|| value.get("key_alt")) {
        let code = key
            .as_u64()
            .and_then(|v| u32::try_from(v).ok())
            .or_else(|| key.as_str().and_then(legacy_key))
            .context("unknown key")?;
        return Ok(Some(ButtonId::Key(code)));
    }
    if let Some(mouse) = value.get("mouse_button") {
        let index = match mouse.as_str() {
            Some("left") => 1,
            Some("middle") => 2,
            Some("right") => 3,
            _ => u8::try_from(mouse.as_u64().context("unknown mouse button")?)?,
        };
        return Ok(Some(ButtonId::Mouse(index)));
    }
    bail!("invalid control binding")
}

fn encode(id: Option<ButtonId>, alternate: bool) -> Value {
    match id {
        Some(ButtonId::Key(code)) if alternate => json!({"key_alt":code}),
        Some(ButtonId::Key(code)) => json!({"key":code}),
        Some(ButtonId::Mouse(id)) => json!({"mouse_button":id}),
        _ => json!({"none":{}}),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bindings {
    actions: [Binding; Action::ALL.len()],
    // Other tools can add named actions without losing them when the
    // player changes an unrelated control in this version of the game.
    extensions: serde_json::Map<String, Value>,
    extra_actions: serde_json::Map<String, Value>,
}
impl Default for Bindings {
    fn default() -> Self {
        Self {
            actions: std::array::from_fn(|i| Action::ALL[i].defaults()),
            extensions: Default::default(),
            extra_actions: Default::default(),
        }
    }
}
impl Bindings {
    pub fn load(path: &Path) -> Result<Self> {
        let Some(data) = read_json(path)? else {
            return Ok(Self::default());
        };
        Self::parse(&data)
    }
    pub fn parse(data: &Value) -> Result<Self> {
        let mut extensions = data
            .as_object()
            .context("expected a bindings file")?
            .clone();
        let version = match extensions.remove("version") {
            None => 1,
            Some(v) => v.as_u64().context("invalid bindings version")?,
        };
        ensure!(
            (1..=3).contains(&version),
            "unsupported bindings version {version}"
        );
        let entries = extensions.remove("bindings").context("missing bindings")?;
        ensure!(
            if version < 3 {
                entries.is_array()
            } else {
                entries.is_object()
            },
            "invalid binding collection"
        );
        let mut bindings = Self {
            extensions,
            ..Self::default()
        };
        for &action in Action::ALL {
            let item = if version < 3 {
                let index = action as usize;
                // New shortcuts have no position in the old arrays.
                if index > Action::ToggleChunkInspector as usize {
                    break;
                }
                // The removed LOD toggle occupied index 40.
                entries.get(index + usize::from(index >= 40))
            } else {
                entries.get(action.name())
            };
            if let Some(item) = item {
                let primary =
                    parse_button(item.get("primary").context("missing primary binding")?)?;
                bindings.actions[action as usize] = Binding {
                    primary,
                    alternate: parse_button(&item["alternate"])?,
                };
            }
        }
        if let Value::Object(mut map) = entries {
            for &action in Action::ALL {
                map.remove(action.name());
            }
            bindings.extra_actions = map;
        }
        Ok(bindings)
    }
    pub(crate) fn serialized(&self) -> Value {
        let mut map = self.extra_actions.clone();
        for &action in Action::ALL {
            let binding = self.get(action);
            map.insert(
                action.name().to_owned(),
                json!({
                    "primary":encode(binding.primary,false),
                    "alternate":encode(binding.alternate,true)
                }),
            );
        }
        let mut data = self.extensions.clone();
        data.insert("version".to_owned(), 3.into());
        data.insert("bindings".to_owned(), Value::Object(map));
        Value::Object(data)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        write_json(path, &self.serialized())
    }

    pub fn get(&self, action: Action) -> Binding {
        self.actions[action as usize]
    }
    pub fn set(&mut self, action: Action, alternate: bool, id: Option<ButtonId>) {
        if matches!(id, Some(ButtonId::Pad(_))) {
            return;
        }
        let pair = &mut self.actions[action as usize];
        if alternate {
            pair.alternate = id;
        } else {
            pair.primary = id;
        }
    }
    pub fn reset(&mut self, action: Action) {
        self.actions[action as usize] = action.defaults();
    }
    pub(crate) fn buttons(&self, action: Action) -> impl Iterator<Item = ButtonId> {
        let pair = self.get(action);
        [
            pair.primary,
            pair.alternate,
            action.controller().map(ButtonId::Pad),
        ]
        .into_iter()
        .flatten()
    }
    pub fn pressed(&self, frame: &InputFrame, action: Action) -> bool {
        self.buttons(action).any(|key| frame.pressed(key))
    }
    pub fn held(&self, frame: &InputFrame, action: Action) -> bool {
        self.buttons(action).any(|key| frame.held(key))
    }
    /// Normalize menu buttons only after binding capture. Both UI adapters
    /// consume Enter and Escape. Held-state tracking stays in device space.
    pub(crate) fn route_menu(&self, frame: &mut InputFrame, editing: bool) {
        frame.events.retain_mut(|event| {
            let InputEvent::Button { button, .. } = event else {
                return true;
            };
            // Text entry takes priority over printable shortcuts.
            if editing && matches!(*button, ButtonId::Key(32..=126)) {
                return true;
            }
            let enter = ButtonId::Key(13);
            let escape = ButtonId::Key(27);
            if self.buttons(Action::UiBack).any(|key| key == *button) {
                *button = escape;
            } else if self.buttons(Action::UiConfirm).any(|key| key == *button) {
                *button = enter;
            } else if matches!(*button, ButtonId::Key(0x40000058)) {
                return self.buttons(Action::UiConfirm).any(|key| key == enter) || editing;
            } else if *button == enter || *button == escape {
                return editing;
            }
            true
        });
    }
    pub fn movement(&self, frame: &InputFrame) -> Vec2 {
        use Action::*;
        let held = |a| if self.held(frame, a) { 1. } else { 0. };
        Vec2::new(
            held(MoveRight) - held(MoveLeft),
            held(MoveForward) - held(MoveBackward),
        ) + frame.left_stick
    }

    pub fn game_input(&self, frame: &InputFrame, sensitivity: f32, seconds: f32) -> Input {
        use Action::*;
        if !frame.focused {
            return Input::default();
        }
        let mut commands = Vec::new();
        for key in frame.presses() {
            match key {
                ButtonId::Pad(PadButton::LeftShoulder) => commands.push(Command::Scroll(1)),
                ButtonId::Pad(PadButton::RightShoulder) => commands.push(Command::Scroll(-1)),
                _ => {}
            }
            for &action in Action::ALL {
                if !self.buttons(action).any(|b| b == key) {
                    continue;
                }
                let command = match action {
                    Jump => Command::Jump,
                    ToggleTimeScale => Command::ToggleClock,
                    ToggleCreative => Command::ToggleCreative,
                    Fly => Command::ToggleFlight,
                    InteractPrimary => Command::Break,
                    InteractSecondary => Command::Place,
                    a if (Slot1 as usize..=Slot9 as usize).contains(&(a as usize)) => {
                        Command::Select(a as usize - Slot1 as usize)
                    }
                    _ => continue,
                };
                commands.push(command);
            }
        }
        if frame.scroll.y.abs() >= 1. {
            commands.push(Command::Scroll(frame.scroll.y as i32));
        }
        Input {
            controls: Controls {
                movement: self.movement(frame),
                look: frame.delta * sensitivity * 0.00004
                    + frame.right_stick * seconds.min(0.1) * 2.7,
                jump: self.held(frame, Jump),
                crouch: self.held(frame, Crouch),
                sprint: self.held(frame, Sprint),
            },
            commands,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_array_skips_obsolete_lod_entry() {
        let mut entries = vec![json!({"primary":{"key":119},"alternate":{"none":{}}}); 48];
        entries[40] = json!({"primary":{"key":123}});
        entries[41] = json!({"primary":{"key":456},"alternate":{"key_alt":"a"}});
        let bindings = Bindings::parse(&json!({"version":2,"bindings":entries})).unwrap();
        assert_eq!(
            bindings.get(Action::ToggleGpassRender).primary,
            Some(ButtonId::Key(456))
        );
        assert_eq!(
            bindings.get(Action::ToggleGpassRender).alternate,
            Some(ButtonId::Key(97))
        );
        assert_eq!(
            bindings.get(Action::ToggleShadowProbe),
            Action::ToggleShadowProbe.defaults()
        );
    }
    #[test]
    fn rebinding_preserves_external_named_controls_and_metadata() -> Result<()> {
        let data = json!({"version":3,"layout":"left-handed","bindings":{
            "toggle_shadow_probe":{"primary":{"key":"f6"}},
            "extension.action":{"device":"other","key":34}
        }});
        let mut controls = Bindings::parse(&data)?;
        assert_eq!(
            controls.get(Action::ToggleShadowProbe),
            Action::ToggleShadowProbe.defaults()
        );
        controls.set(Action::Jump, false, Some(ButtonId::Key(98)));
        let saved = controls.serialized();
        assert_eq!(saved["layout"], "left-handed");
        assert_eq!(
            saved["bindings"]["extension.action"],
            data["bindings"]["extension.action"]
        );
        assert_eq!(Bindings::parse(&saved)?, controls);
        assert!(Bindings::parse(&json!({"version":"3","bindings":[]})).is_err());
        Ok(())
    }
    #[test]
    fn round_trip_and_rebind_gameplay() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data/settings.json");
        let mut b = Bindings::default();
        b.set(Action::Jump, false, Some(ButtonId::Key(118)));
        b.set(Action::MoveRight, true, Some(ButtonId::Mouse(4)));
        b.save(&path).unwrap();
        assert_eq!(Bindings::load(&path).unwrap(), b);
        let mut frame = InputFrame::default();
        frame.button(ButtonId::Key(118), true);
        frame.button(ButtonId::Mouse(4), true);
        frame.button(ButtonId::Key(57), true);
        frame.button(ButtonId::Mouse(3), true);
        frame.button(ButtonId::Key(0x400000e0), true);
        let result = b.game_input(&frame, 50., 0.016);
        assert_eq!(
            result.commands,
            vec![Command::Jump, Command::Select(8), Command::Place]
        );
        assert_eq!(result.controls.movement, Vec2::X);
        assert!(result.controls.sprint);
        assert!(result.controls.jump);
    }
    #[test]
    fn remapped_shortcuts_preserve_typing_and_physical_release_state() {
        let mut bindings = Bindings::default();
        let key = ButtonId::Key(113);
        let mouse = ButtonId::Mouse(4);
        bindings.set(Action::UiConfirm, false, Some(key));
        bindings.set(Action::UiBack, false, Some(mouse));
        let mut raw = InputFrame::default();
        for b in [key, mouse, ButtonId::Key(13), ButtonId::Key(27)] {
            raw.button(b, true);
        }
        let mut menu = raw.clone();
        bindings.route_menu(&mut menu, false);
        assert_eq!(
            menu.presses().collect::<Vec<_>>(),
            [ButtonId::Key(13), ButtonId::Key(27)]
        );
        assert!(menu.held(key) && menu.held(mouse));
        bindings.route_menu(&mut raw, true);
        assert!(raw.pressed(key));
    }
    #[test]
    fn omitted_named_actions_keep_defaults() {
        let b = Bindings::parse(
            &json!({"version":3,"bindings":{"move_left":{"primary":{"key":"left_arrow"}}}}),
        )
        .unwrap();
        assert_eq!(
            b.get(Action::MoveLeft).primary,
            Some(ButtonId::Key(0x40000050))
        );
        assert_eq!(b.get(Action::Jump), Action::Jump.defaults());
        assert!(Bindings::parse(&json!({"version":99,"bindings":{}})).is_err());
    }
}

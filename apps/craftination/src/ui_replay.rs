//! Recorded platform events exercise hit testing, text input, screen changes,
//! save identity and GPU uploads in the shipped application. Always create a
//! fresh library, even when the invoking environment points at a real save.
use crate::options::Options;
use anyhow::{Context, Result, ensure};
use glam::Vec2;
use serde::Deserialize;
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use zc_client::{
    Play, Settings,
    interface::Interface,
    menu::{Modal, Page, Screen},
};
use zc_platform::{ButtonId, InputEvent, InputFrame};

#[derive(Default, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Step {
    screen: Option<Screen>,
    tab: Option<usize>,
    stage: Option<usize>,
    entries: Option<usize>,
    selection: Option<String>,
    dialog: Option<String>,
    seed: Option<u64>,
    generator: Option<String>,
    world: Option<String>,
    held: Option<u8>,
    /// Zero-based slot, block ID and exact count.
    stacks: Vec<(usize, u8, u8)>,
    edits: Option<usize>,
    focus: Option<bool>,
    hour: Option<u8>,
    frozen: Option<bool>,
    creative: Option<bool>,
    inspector: Option<bool>,
    target_id: Option<u8>,
    fov: Option<f32>,
    shadow_probe: Option<bool>,
    lpv: Option<bool>,
    lpv_slice: Option<bool>,
    frozen_frustum: Option<bool>,
    target: Option<bool>,
    map_ready: bool,
    click: Option<[f32; 2]>,
    pointer: Option<[f32; 2]>,
    mouse_down: Option<u8>,
    mouse_up: Option<u8>,
    key: Option<u32>,
    down: Option<u32>,
    up: Option<u32>,
    text: Option<String>,
    wheel: Option<f32>,
    wait: u32,
    capture: Option<String>,
}

pub fn isolate(args: &mut Options) -> Result<Option<tempfile::TempDir>> {
    if args.ui_replay.is_none() {
        return Ok(None);
    }
    ensure!(
        args.mode.is_none()
            && args.replay.is_none()
            && args.screenshot_path.is_none()
            && args.fixture().is_none(),
        "UI recordings require a dedicated run"
    );
    let data = tempfile::tempdir()?;
    args.data_dir = Some(data.path().to_owned());
    args.save_dir = None;
    args.defaults = true;
    // Recordings default to offscreen rendering. An explicit SDL window
    // can exercise the swapchain too, unless --skip-present was requested.
    args.skip_present |= !args.window;
    args.frames = None;
    args.startup_diagnostic_seconds = 0;
    args.smoke_test = false;
    args.settle = true;
    Ok(Some(data))
}

pub struct Recording {
    pub(super) edits: usize,
    focused: bool,
    steps: VecDeque<Step>,
    index: usize,
    start: Instant,
    output: PathBuf,
}

impl Recording {
    pub fn read(file: &Path, output: &Path) -> Result<Self> {
        ensure!(
            file.metadata()?.len() <= 1024 * 1024,
            "UI recording exceeds 1 MiB"
        );
        let raw: Vec<Step> = serde_json::from_slice(&std::fs::read(file)?)
            .with_context(|| file.display().to_string())?;
        ensure!(!raw.is_empty(), "empty UI recording");
        let mut steps = VecDeque::new();
        for mut step in raw {
            if let Some(name) = &step.capture {
                ensure!(
                    !name.is_empty()
                        && name.len() <= 96
                        && name
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')),
                    "invalid capture name"
                );
            }
            if let Some([x, y]) = step.click.take() {
                steps.push_back(Step {
                    pointer: Some([x, y]),
                    ..Step::default()
                });
                steps.push_back(Step {
                    mouse_down: Some(1),
                    ..Step::default()
                });
                step.mouse_up = Some(1);
            }
            let key = step.key.take();
            if let Some(key) = key {
                step.down = Some(key);
            }
            steps.push_back(step);
            if let Some(key) = key {
                steps.push_back(Step {
                    up: Some(key),
                    ..Step::default()
                });
            }
        }
        Ok(Self {
            edits: 0,
            focused: true,
            steps,
            index: 0,
            start: Instant::now(),
            output: output.to_owned(),
        })
    }

    pub fn complete(&self) -> bool {
        self.steps.is_empty()
    }

    pub fn next(
        &mut self,
        ui: &mut Interface,
        play: &Play,
        settings: &Settings,
        frame: &mut InputFrame,
    ) -> Result<Option<PathBuf>> {
        let index = self.index + 1;
        // The full menu journey takes over 200 frames on a software GPU.
        // Keep this wall-clock limit independent of the simulated UI time.
        ensure!(
            self.start.elapsed() < Duration::from_secs(300),
            "UI replay exceeded five minutes on step {index}"
        );
        // Ignore ambient mouse and controller state when using a real window.
        frame.begin();
        frame.focused = self.focused;
        let step = self.steps.front_mut().context("recording is complete")?;
        if step.wait != 0 {
            step.wait -= 1;
            return Ok(None);
        }
        if step.map_ready && !ui.map.ready() {
            ensure!(
                ui.menu.screen == Screen::Map,
                "map must be open before waiting for its texture"
            );
            return Ok(None);
        }
        let s = self.steps.pop_front().unwrap();
        self.index = index;
        macro_rules! check {
            ($field:ident,$actual:expr) => {
                if let Some(expected) = s.$field {
                    let actual = $actual;
                    ensure!(
                        actual == expected,
                        "step {index} {} expected {expected:?}, got {actual:?}",
                        stringify!($field)
                    );
                }
            };
        }
        check!(screen, ui.menu.screen);
        check!(fov, settings.fov);
        check!(shadow_probe, settings.shadow_probe_enabled);
        check!(lpv, settings.lpv_enabled);
        check!(lpv_slice, settings.debug_lpv_overlay_active);
        check!(frozen_frustum, settings.debug_frustum_active);
        check!(target, play.game.target.is_some());
        check!(held, play.game.inventory.held().block.0);
        check!(edits, self.edits);
        for (slot, block, count) in s.stacks {
            let stack = play
                .game
                .inventory
                .slots()
                .get(slot)
                .with_context(|| format!("step {index}: invalid slot {slot}"))?;
            ensure!(
                (stack.block.0, stack.count) == (block, count),
                "step {index}: slot {slot} expected block {block} × {count}, got {stack:?}"
            );
        }
        check!(hour, play.game.environment.clock.hours() as u8);
        check!(frozen, play.game.environment.clock.frozen);
        check!(creative, play.game.player.creative);
        check!(inspector, ui.inspector_open());
        check!(
            target_id,
            play.game
                .target
                .context("expected a block in reach")?
                .block
                .raw()
        );
        check!(
            seed,
            play.world.level().context("expected a saved world")?.seed
        );
        check!(generator, play.world.generator().id().as_str());
        check!(
            world,
            play.world
                .level()
                .context("expected a saved world")?
                .name
                .as_str()
        );
        if s.entries.is_some() || s.selection.is_some() || s.dialog.is_some() {
            let Some(Page::Library {
                worlds,
                selected,
                modal,
            }) = ui.menu.page()?
            else {
                anyhow::bail!("step {index} expected a library page");
            };
            check!(entries, worlds.len());
            check!(
                selection,
                selected
                    .and_then(|i| worlds.get(i))
                    .context("expected a selected world")?
                    .name
                    .as_str()
            );
            check!(
                dialog,
                match modal {
                    None => "none",
                    Some(Modal::Rename(_)) => "rename",
                    Some(Modal::Delete) => "delete",
                    Some(Modal::Clear) => "clear",
                    Some(Modal::Error(_)) => "error",
                }
            );
        }
        check!(
            stage,
            match ui.menu.page()? {
                Some(Page::Create { step, .. }) => step,
                _ => anyhow::bail!("expected a creation page"),
            }
        );
        check!(
            tab,
            match ui.menu.page()? {
                Some(Page::Settings { tab, .. }) => tab,
                _ => anyhow::bail!("expected a settings page"),
            }
        );
        if let Some(focused) = s.focus {
            self.focused = focused;
            frame.push(InputEvent::Focus(focused));
        }
        if let Some(xy) = s.pointer {
            frame.push(InputEvent::Pointer(Vec2::from(xy)));
        }
        if let Some(id) = s.mouse_down {
            frame.button(ButtonId::Mouse(id), true);
        }
        if let Some(id) = s.mouse_up {
            frame.button(ButtonId::Mouse(id), false);
        }
        if let Some(code) = s.down {
            frame.button(ButtonId::Key(code), true);
        }
        if let Some(code) = s.up {
            frame.button(ButtonId::Key(code), false);
        }
        if let Some(text) = s.text {
            frame.push(InputEvent::Text(text));
        }
        if let Some(dy) = s.wheel {
            frame.push(InputEvent::Scroll(Vec2::new(0., dy)));
        }
        Ok(s.capture
            .map(|name| self.output.join(format!("{name}.png"))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[test]
    fn only_an_explicit_window_can_present_a_recording() -> Result<()> {
        for (flags, expected_skip) in [
            (&[][..], true),
            (&["--window"][..], false),
            (&["--window", "--skip-present"][..], true),
        ] {
            let mut args = Options::parse_from(
                ["craftination", "--ui-replay", "x"]
                    .into_iter()
                    .chain(flags.iter().copied()),
            );
            let temp = isolate(&mut args)?.unwrap();
            assert_eq!(args.data_dir.as_deref(), Some(temp.path()));
            assert_eq!(args.skip_present, expected_skip);
        }
        Ok(())
    }

    #[test]
    fn replay_is_always_isolated_and_only_writes_named_captures() -> Result<()> {
        let mut args = Options::parse_from([
            "craftination",
            "--ui-replay",
            "x",
            "--save-dir",
            "my-world",
            "--data-dir",
            "my-data",
        ]);
        let temp = isolate(&mut args)?.unwrap();
        assert_eq!(args.data_dir.as_deref(), Some(temp.path()));
        assert!(args.save_dir.is_none() && args.skip_present && args.defaults);
        let input = temp.path().join("x");
        std::fs::write(&input, r#"[{"capture":"../escape"}]"#)?;
        assert!(Recording::read(&input, temp.path()).is_err());
        Ok(())
    }
}

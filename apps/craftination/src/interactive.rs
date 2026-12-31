//! Interactive session lifecycle and device changes. World transitions occur
//! between submitted frames, after all pending edits have reached storage.
use crate::{
    Host, capture,
    options::{Options, Ui, enabled},
};
use anyhow::{Context, Result};
use std::time::{Duration, Instant};
use zc_assets::Assets;
use zc_client::{
    Paths, Play, Presets, Scene, Settings,
    bindings::Bindings,
    interface::{Interface, Presentation},
    menu::{Action, Menu, Screen, Transition},
};
use zc_platform::audio::{Category, Cue};
use zc_renderer::Stats;
use zc_voxel::GeneratorId;
use zc_world::WorldConfig;
use zc_worldgen::parse_seed;

mod soundscape;

pub(super) const FRAME_UPLOAD_BYTES: usize = 16 << 20;

pub(super) fn preview_config(args: &Options, settings: &Settings) -> WorldConfig {
    WorldConfig {
        seed: args.seed.as_deref().map(parse_seed).unwrap_or(12345),
        generator: GeneratorId::OverworldV2,
        render_distance: settings.render_distance.clamp(6, 10),
        workers: args.worker_count().min(4),
        ..Default::default()
    }
}

fn preview_camera(play: &mut Play) {
    play.game.player.yaw = (-60_f32).to_radians();
    play.game.player.pitch = (-19_f32).to_radians();
    play.game.environment.clock.set(0.375);
}

struct FrameClock {
    start: Instant,
    last: Instant,
    replay_frame: Option<u64>,
}

impl FrameClock {
    fn new(start: Instant, replay: bool) -> Self {
        Self {
            start,
            last: start,
            replay_frame: replay.then_some(0),
        }
    }

    fn tick(&mut self, now: Instant) -> (f64, f64) {
        // Replay sends press and release on separate frames. Give UI gestures
        // the same clock as simulation, including frames spent waiting.
        if let Some(frame) = &mut self.replay_frame {
            let elapsed = *frame as f64 * zc_game::TICK;
            *frame += 1;
            return (zc_game::TICK, elapsed);
        }
        let dt = now.duration_since(self.last).as_secs_f64();
        self.last = now;
        (dt, now.duration_since(self.start).as_secs_f64())
    }
}

struct Session<'a> {
    args: &'a Options,
    host: &'a mut Host,
    play: &'a mut Play,
    scene: &'a mut Scene,
    assets: &'a Assets,
    paths: &'a Paths,
    ui: Interface,
    preview: bool,
    stats: Stats,
    soundscape: soundscape::Soundscape,
}

pub(super) fn run(
    args: &Options,
    host: &mut Host,
    play: &mut Play,
    scene: &mut Scene,
    assets: &Assets,
    paths: &Paths,
    presets: &Presets,
) -> Result<()> {
    let preview = !args.direct();
    let bindings = if args.defaults {
        Bindings::default()
    } else {
        Bindings::load(&paths.bindings).unwrap_or_else(|error| {
            tracing::warn!("using default key bindings: {error:#}");
            Bindings::default()
        })
    };
    let menu = Menu::new(assets, paths, presets, &host.settings, bindings, !preview);
    let ui = Interface::new(menu, assets, args.ui == Ui::Rmlui)?;
    let mut session = Session {
        args,
        host,
        play,
        scene,
        assets,
        paths,
        ui,
        preview,
        stats: Stats::default(),
        soundscape: Default::default(),
    };
    session.run()
}

impl Session<'_> {
    fn set_volumes(&mut self) {
        let s = &self.host.settings;
        for (channel, gain) in [
            (Category::Master, s.master_volume),
            (Category::Effects, s.effects_volume),
            (Category::Ambient, s.ambient_volume),
            (Category::Music, s.music_volume),
        ] {
            self.host.platform.audio.set_volume(channel, gain);
        }
    }

    fn change_world(&mut self, config: WorldConfig, preview: bool) -> Result<()> {
        self.play
            .prepare_close()
            .context("Could not save. Your world is still open. Check disk space and retry")?;
        let mut next = Play::open(config, &self.host.settings, self.host.materials.tiles, None)?;
        if preview {
            preview_camera(&mut next);
        }
        if self.args.settle || preview {
            next.settle()?;
        }
        self.host.platform.audio.stop_all();
        self.soundscape = Default::default();
        self.scene.clear(&mut self.host.renderer);
        *self.play = next;
        self.preview = preview;
        self.ui.reset(if preview {
            Screen::Home
        } else {
            Screen::Playing
        });
        self.stats = Stats::default();
        self.stream(usize::MAX)?;
        tracing::info!(preview,screen=?self.ui.menu.screen,"world changed");
        Ok(())
    }

    fn apply(&mut self) -> Result<()> {
        let draft = &mut self.ui.menu.draft;
        draft.settings.sanitize();
        let next = &draft.settings;
        let result = self.paths.apply_changes(
            (next != &self.host.settings).then_some(next),
            (draft.bindings != self.ui.menu.bindings).then_some(&draft.bindings),
            || self.host.change_video(next, self.assets),
        );
        let materials = match result {
            Ok(materials) => materials,
            Err(error) => {
                if matches!(
                    self.ui.menu.screen,
                    Screen::ResourcePacks | Screen::Environment
                ) {
                    draft.settings.clone_from(&self.host.settings);
                }
                return Err(error);
            }
        };
        if let Some(materials) = materials {
            self.play.world.set_tiles(materials.tiles);
            self.host.materials = materials;
            self.scene.clear_items(&mut self.host.renderer);
        }
        let distance = if self.preview {
            preview_config(self.args, next).render_distance
        } else {
            next.render_distance
        };
        self.play.world.set_render_distance(distance);
        self.play.game.environment.profile = next.weather();
        self.play.refresh_climate();
        self.scene.reset_history = true;
        self.host.settings.clone_from(next);
        self.ui.menu.applied();
        self.set_volumes();
        Ok(())
    }

    fn action(&mut self, action: Action) -> Result<bool> {
        let cue = match self.ui.menu.act(action, &self.host.settings)? {
            Transition::Exit => return Ok(true),
            Transition::None => return Ok(false),
            Transition::Forward => Cue::Confirm,
            Transition::Back => Cue::Back,
            Transition::Title => {
                self.change_world(preview_config(self.args, &self.host.settings), true)
                    .context("Could not return to the menu")?;
                Cue::Back
            }
            Transition::Open(entry) => {
                let config = WorldConfig {
                    seed: entry.level.seed,
                    name: entry.level.name,
                    generator: entry.level.generator,
                    save_dir: Some(entry.dir),
                    render_distance: self.host.settings.render_distance,
                    memory_budget_bytes: self.args.world_budget_bytes()?,
                    workers: self.args.worker_count(),
                    ..WorldConfig::default()
                };
                self.change_world(config, false)
                    .context("Could not open world")?;
                Cue::Confirm
            }
            Transition::Apply => {
                self.apply()?;
                Cue::Confirm
            }
        };
        self.host.platform.audio.cue(cue);
        Ok(false)
    }

    fn update(
        &mut self,
        dt: f64,
        freeze: bool,
        recording: Option<&mut crate::ui_replay::Recording>,
    ) -> Result<()> {
        let h = &mut self.host;
        let input = self.ui.input(
            &mut h.renderer,
            &mut h.platform,
            self.play,
            &mut h.settings,
            dt,
        )?;
        if !freeze {
            if self.preview {
                let game = &mut self.play.game;
                game.player.yaw += dt.min(0.1) as f32 * 0.023;
                game.environment.advance(dt.min(0.1));
                self.play.world.tick(game.center())?;
            } else if self.ui.menu.screen == Screen::Playing {
                self.play.advance(dt, input)?;
            } else if self.ui.menu.screen.in_world() {
                self.play.advance_without_player(dt)?;
            } else {
                self.play.world.tick(self.play.game.center())?;
            }
        }
        // Soundscape drains the events even in silent offscreen runs.
        if let Some(recording) = recording {
            recording.edits += self.play.game.pending_edits();
        }
        self.soundscape.update(
            &mut h.platform.audio,
            self.play,
            !self.preview && self.ui.menu.screen.in_world(),
        );
        self.stream(FRAME_UPLOAD_BYTES)?;
        Ok(())
    }

    fn stream(&mut self, budget: usize) -> Result<()> {
        let renderer = &mut self.host.renderer;
        let world = &mut self.play.world;
        if self.args.screenshot_path.is_some()
            || self.args.ui_replay.is_some()
            || self.args.fixture().is_some()
        {
            self.scene.sync(renderer, world, budget)?;
        } else {
            self.scene.stream(renderer, world, budget)?;
        }
        Ok(())
    }

    fn run(&mut self) -> Result<()> {
        let args = self.args;
        if self.preview {
            preview_camera(self.play);
        }
        if args.settle || self.preview || args.fixture().is_some() {
            self.play.settle()?;
        }
        self.stream(usize::MAX)?;
        self.set_volumes();
        let start = Instant::now();
        let mut frames = 0;
        let mut next_diagnostic = 0.;
        let mut recording = args
            .ui_replay
            .as_deref()
            .map(|path| crate::ui_replay::Recording::read(path, &args.replay_output))
            .transpose()?;
        let mut clock = FrameClock::new(start, recording.is_some());
        let limit = args.frames.or_else(|| args.smoke_test.then_some(120));
        let mut ready = None;
        let mut last_rendered = start;
        let mut captured = false;
        let bounded = limit.is_some()
            || args.screenshot_path.is_some()
            || args.startup_diagnostic_seconds > 0
            || recording.is_some();
        let no_hud = args.no_hud || args.fixture().is_some();
        let freeze = args.skip_world_update
            || enabled("ZIGCRAFT_SKIP_WORLD_UPDATE")
            || args.fixture().is_some();
        let safe = args.safe_render || enabled("ZIGCRAFT_SAFE_RENDER");
        // Once the arrival has been published, traversal and edits must
        // not put the loading message back over normal gameplay.
        let mut loading = args.auto_world.is_some() && !no_hud && !freeze;
        tracing::info!(direct=args.direct(),chunks=self.scene.chunks(),screen=?self.ui.menu.screen,"world ready");
        loop {
            if bounded {
                anyhow::ensure!(
                    last_rendered.elapsed() < Duration::from_secs(90),
                    "no rendered frame within 90 seconds"
                );
                if args.startup_diagnostic_seconds > 0
                    && start.elapsed().as_secs() >= args.startup_diagnostic_seconds
                {
                    break;
                }
            }
            let h = &mut self.host;
            let events = h.platform.poll();
            let blocked = !events.focused || events.minimized;
            if events.interrupted() && !blocked {
                // Lost and regained focus in one poll. Drop old commands,
                // but accept fresh input generated after focus returned.
                self.play.game.release_input();
            }
            self.ui.interrupt_if_needed(events);
            self.play.game.set_input_interrupted(blocked);
            if events.quit {
                if bounded
                    || h.platform.window.is_none()
                    || self
                        .ui
                        .request_close(self.play, &mut h.renderer, &mut h.platform.input)
                {
                    break;
                }
                clock.last = Instant::now();
                continue;
            }
            if let Some((w, hgt)) = events.framebuffer_size {
                if w == 0 || hgt == 0 || events.minimized {
                    std::thread::sleep(Duration::from_millis(16));
                    clock.last = Instant::now();
                    continue;
                }
                if [w, hgt] != h.renderer.extent() {
                    h.renderer.resize(w, hgt)?;
                }
            }
            let now = Instant::now();
            let recorded_shot = if let Some(recording) = &mut recording {
                if recording.complete() {
                    break;
                }
                recording.next(&mut self.ui, self.play, &h.settings, &mut h.platform.input)?
            } else {
                None
            };
            let (dt, elapsed) = clock.tick(now);
            self.update(dt, freeze, recording.as_mut())?;
            loading = loading && !self.preview && self.play.world.terrain_pending();
            let h = &mut self.host;
            let mut frame = self.scene.frame(
                &mut h.renderer,
                self.play,
                &h.materials,
                &h.settings,
                !no_hud && self.ui.menu.screen == Screen::Playing,
            )?;
            if args.legacy_lighting {
                frame.settings.projection_mode = zc_renderer::ProjectionMode::Reference;
            }
            if safe {
                frame.draws.clear();
                frame.settings.sky = false;
            }
            let actions = self.ui.draw(
                &mut h.renderer,
                &mut frame,
                Presentation {
                    platform: &h.platform,
                    settings: &mut h.settings,
                    materials: &h.materials,
                    play: self.play,
                    elapsed,
                    dt,
                    stats: &self.stats,
                    hide_hud: no_hud,
                    loading,
                },
            )?;
            if args.screenshot_path.is_some() && frames + 1 >= args.screenshot_frame {
                let target = ready.get_or_insert(now);
                frame.capture =
                    now.duration_since(*target).as_secs() >= args.screenshot_delay_seconds;
            }
            frame.capture |= recorded_shot.is_some();
            let result = h.renderer.render(&frame)?;
            if let Some(path) = recorded_shot {
                capture::write(
                    &path,
                    result.capture.as_ref().context("missing replay capture")?,
                )?;
            }
            if result.rendered {
                if h.platform.window.is_some() && !args.skip_present {
                    self.ui.presented(&mut self.play.world, elapsed);
                }
                last_rendered = Instant::now();
                frames += 1;
                self.stats = result.stats;
                if (args.startup_diagnostic_seconds > 0
                    || self.play.world.diagnostic_region().is_some())
                    && elapsed >= next_diagnostic
                {
                    self.scene
                        .trace_visibility(&self.play.world, &h.renderer, &frame, frames);
                    next_diagnostic = elapsed + 1.;
                }
            }
            if let Some(capture) = result.capture
                && let Some(path) = &args.screenshot_path
            {
                capture::write(path, &capture)?;
                captured = true;
                break;
            }
            for action in actions {
                let before = self.ui.menu.screen;
                match self.action(action) {
                    Ok(true) => return Ok(()),
                    Ok(false) => {}
                    Err(err) => {
                        if recording.is_some() {
                            return Err(err);
                        }
                        tracing::error!("{err:#}");
                        if self.ui.menu.screen == Screen::Library {
                            self.ui.menu.library_error(&err);
                        } else {
                            self.ui.warning(format!("{err:#}"), elapsed);
                        }
                        break;
                    }
                }
                if before != self.ui.menu.screen {
                    if matches!(before, Screen::Library | Screen::Create)
                        && self.ui.menu.screen == Screen::Playing
                    {
                        loading = !no_hud && !freeze;
                    }
                    tracing::debug!(screen=?self.ui.menu.screen,"screen changed");
                    clock.last = Instant::now();
                    break;
                }
            }
            if limit.is_some_and(|n| frames >= n)
                || (args.startup_diagnostic_seconds > 0
                    && start.elapsed().as_secs() >= args.startup_diagnostic_seconds)
            {
                break;
            }
        }
        anyhow::ensure!(
            !bounded || frames > 0,
            "diagnostic ended without a rendered frame"
        );
        anyhow::ensure!(
            args.screenshot_path.is_none() || captured,
            "diagnostic ended before the requested screenshot"
        );
        anyhow::ensure!(
            recording.is_none_or(|r| r.complete()),
            "UI replay interrupted"
        );
        tracing::info!(
            frames,
            presented = !args.skip_present && self.host.platform.window.is_some(),
            elapsed=?start.elapsed(),world=?self.play.world.stats(),"session ended"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slow_rendering_only_lengthens_live_clicks() {
        let start = Instant::now();
        let press = start + Duration::from_secs(2);
        let release = press + Duration::from_secs(3);
        let mut replay = FrameClock::new(start, true);
        assert_eq!(replay.tick(press), (zc_game::TICK, 0.));
        assert_eq!(replay.tick(release), (zc_game::TICK, zc_game::TICK));

        let mut live = FrameClock::new(start, false);
        assert_eq!(live.tick(press), (2., 2.));
        assert_eq!(live.tick(release), (3., 5.));
    }
}

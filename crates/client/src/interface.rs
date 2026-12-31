//! UI ownership and input routing. Only a focused world may receive block
//! interactions. The host enacts transitions after submitting the current frame.
use crate::{
    Materials, Play, Settings,
    bindings::Action as Key,
    gui::{Gui, scale_for},
    hud,
    inventory::Backpack,
    map::Map,
    menu::{self, Action, Menu, Screen},
};
use anyhow::Result;
use zc_assets::Assets;
use zc_game::Input;
use zc_platform::{InputFrame, Platform};
use zc_renderer::{Backend, Frame, Renderer, Stats};
use zc_world::World;

/// Remains visible for the entire visit, including after a successful retry.
/// The on-disk warning survives a crash or a frame skipped during resize.
#[derive(Default)]
struct SaveAlert {
    shown: usize,
    retry_at: f64,
}

impl SaveAlert {
    fn count(&self, world: &World) -> usize {
        self.shown.saturating_add(world.save_failures())
    }

    fn presented(&mut self, world: &mut World, elapsed: f64) {
        if world.save_failures() == 0 || world.saving() || elapsed < self.retry_at {
            return;
        }
        match world.acknowledge_save_failures() {
            Ok(count) => {
                self.shown = self.shown.saturating_add(count);
                tracing::warn!(count, "world reported failed chunk writes");
            }
            Err(error) => {
                self.retry_at = elapsed + 5.;
                tracing::warn!(%error, "could not acknowledge save warning");
            }
        }
    }
}

#[derive(Default)]
struct Overlays {
    fps: bool,
    timings: bool,
    block: bool,
    chunks: bool,
    interactive: bool,
    preview: Option<u8>,
    #[cfg(not(feature = "imgui"))]
    spatial: hud::spatial::Spatial,
}

#[cfg(not(feature = "imgui"))]
mod basic;

pub struct Interface {
    pub menu: Menu,
    pub map: Map,
    map_from_inventory: bool,
    bag: Backpack,
    gui: Gui,
    #[cfg(feature = "rmlui")]
    rml: Option<zc_rmlui::RmlUi>,
    #[cfg(feature = "imgui")]
    inspector: Option<crate::inspector::Inspector>,
    overlays: Overlays,
    free_cursor: bool,
    wants_text: bool,
    warning: Option<(String, f64)>,
    save_alert: SaveAlert,
}

pub struct Presentation<'a> {
    pub platform: &'a Platform,
    pub settings: &'a mut Settings,
    pub materials: &'a Materials,
    pub play: &'a mut Play,
    pub elapsed: f64,
    pub dt: f64,
    pub stats: &'a Stats,
    pub hide_hud: bool,
    pub loading: bool,
}

impl Interface {
    pub fn new(menu: Menu, assets: &Assets, rml: bool) -> Result<Self> {
        #[cfg(not(feature = "rmlui"))]
        anyhow::ensure!(!rml, "rebuild with --features rmlui to enable RmlUi");
        Ok(Self {
            menu,
            map: Map::default(),
            map_from_inventory: false,
            bag: Backpack::default(),
            gui: Gui::new(assets)?,
            #[cfg(feature = "rmlui")]
            rml: if rml {
                Some(zc_rmlui::RmlUi::new(assets.path())?)
            } else {
                None
            },
            #[cfg(feature = "imgui")]
            inspector: None,
            overlays: Overlays::default(),
            free_cursor: false,
            wants_text: false,
            warning: None,
            save_alert: SaveAlert::default(),
        })
    }

    pub fn reset(&mut self, screen: Screen) {
        self.menu.screen = screen;
        self.map = Map::default();
        self.map_from_inventory = false;
        self.bag = Backpack::default();
        self.free_cursor = false;
        self.overlays = Overlays::default();
        self.save_alert = SaveAlert::default();
        self.warning = None;
        self.wants_text = false;
    }

    fn exit_map<B: Backend>(
        &mut self,
        play: &mut Play,
        renderer: &mut Renderer<B>,
        input: &mut InputFrame,
    ) {
        self.map.close(&mut play.world, renderer);
        input.consume_held();
        input.events.clear();
    }

    /// Allow the window to close only after all edits and metadata are
    /// durable. Keep the session and the writer lock available for a retry.
    pub fn request_close<B: Backend>(
        &mut self,
        play: &mut Play,
        renderer: &mut Renderer<B>,
        input: &mut InputFrame,
    ) -> bool {
        let Err(error) = play.prepare_close() else {
            return true;
        };
        tracing::error!("window close cancelled after save failure: {error:#}");
        play.game.release_input();
        if self.menu.screen == Screen::Map {
            self.exit_map(play, renderer, input);
        }
        if self.menu.screen.in_world() {
            self.menu.screen = Screen::Paused;
        }
        self.overlays.interactive = false;
        self.warning = Some((
            format!(
                "Could not save. The world is still open. Fix the storage problem and close again to retry. {error:#}"
            ),
            f64::INFINITY,
        ));
        false
    }

    pub fn warning(&mut self, message: String, elapsed: f64) {
        self.warning = Some((message, elapsed + 6.));
    }

    pub fn presented(&mut self, world: &mut World, elapsed: f64) {
        self.save_alert.presented(world, elapsed);
    }

    fn capture(&self) -> bool {
        self.menu.screen == Screen::Playing && !self.free_cursor && !self.overlays.interactive
    }

    pub fn inspector_open(&self) -> bool {
        self.overlays.interactive
    }

    /// A minimized window can skip input routing until after focus returns.
    pub fn interrupt_if_needed(&mut self, events: &InputFrame) {
        if events.interrupted() {
            self.map.interrupt();
            self.bag = Backpack::default();
        }
    }

    fn toggle(&mut self, frame: &InputFrame, settings: &mut Settings) {
        use Key::*;
        let pressed = |action| self.menu.bindings.pressed(frame, action);
        macro_rules! toggle {
            ($action:ident,$field:expr) => {
                if pressed($action) {
                    $field = !$field;
                }
            };
        }
        toggle!(ToggleFps, self.overlays.fps);
        toggle!(ToggleBlockInfo, self.overlays.block);
        toggle!(ToggleTimingOverlay, self.overlays.timings);
        toggle!(ToggleChunkInspector, self.overlays.chunks);
        if pressed(ToggleShadows) {
            self.overlays.preview = if self.overlays.preview.is_some() {
                None
            } else {
                Some(0)
            };
        }
        if pressed(CycleCascade)
            && let Some(cascade) = &mut self.overlays.preview
        {
            *cascade = (*cascade + 1) % 4;
        }
        if self.menu.screen != Screen::Playing {
            return;
        }
        toggle!(TabMenu, self.free_cursor);
        toggle!(ToggleTextures, settings.textures_enabled);
        toggle!(ToggleWireframe, settings.wireframe_enabled);
        toggle!(ToggleVsync, settings.vsync);
        toggle!(ToggleSsao, settings.ssao_enabled);
        toggle!(ToggleGpassRender, settings.geometry_prepass);
        toggle!(ToggleFog, settings.fog_enabled);
        toggle!(ToggleLpvOverlay, settings.debug_lpv_overlay_active);
        if pressed(ToggleShadowProbe) {
            settings.shadow_probe_enabled ^= true;
            settings.shadow_sandbox_enabled |= settings.shadow_probe_enabled;
        }
        toggle!(ToggleFrustumDebug, settings.debug_frustum_active);
        #[cfg(feature = "imgui")]
        if pressed(ToggleFrustumDebug)
            && let Some(inspector) = &mut self.inspector
        {
            inspector.reset_frustum();
        }
        #[cfg(not(feature = "imgui"))]
        if pressed(ToggleFrustumDebug) {
            self.overlays.spatial.reset_frustum();
        }
        if pressed(ToggleShadowDebugVis) {
            let enable = settings.debug_channel != 1;
            settings.set_debug_channel(u8::from(enable));
            settings.shadow_sandbox_enabled |= enable;
        }
    }

    /// Screen changes consume the initiating edge. An Escape that opens the
    /// pause menu must never also dismiss it or reach a newly focused field.
    pub fn input<B: Backend>(
        &mut self,
        renderer: &mut Renderer<B>,
        platform: &mut Platform,
        play: &mut Play,
        settings: &mut Settings,
        dt: f64,
    ) -> Result<Input> {
        let frame = &platform.input;
        let pressed = |key| self.menu.bindings.pressed(frame, key);
        let before = self.menu.screen;
        let captured = self.capture();
        let mut consume = false;
        let extent = renderer.extent();
        let map_scale = scale_for(extent, settings.ui_scale * platform.display_scale());
        match before {
            Screen::Playing => {
                let pause = pressed(Key::Pause);
                if pressed(Key::ToggleDebugMenu) || (self.overlays.interactive && pause) {
                    self.overlays.interactive = !self.overlays.interactive;
                    consume = true;
                } else if !self.overlays.interactive {
                    if pause {
                        self.menu.screen = Screen::Paused;
                    } else if pressed(Key::Inventory) {
                        self.bag = Backpack::default();
                        self.menu.screen = Screen::Inventory;
                    } else if pressed(Key::ToggleMap) {
                        self.map_from_inventory = false;
                        self.map.open(play.game.eye());
                        self.menu.screen = Screen::Map;
                    }
                }
            }
            Screen::Map => {
                let inventory = pressed(Key::Inventory);
                self.map.resize(extent, map_scale);
                if pressed(Key::ToggleMap)
                    || pressed(Key::UiBack)
                    || pressed(Key::Pause)
                    || inventory
                    || self.map.input(
                        frame,
                        &self.menu.bindings,
                        play.game.eye(),
                        extent,
                        dt as f32,
                    )
                {
                    self.menu.screen = if inventory || self.map_from_inventory {
                        self.bag = Backpack::default();
                        Screen::Inventory
                    } else {
                        Screen::Playing
                    };
                }
            }
            Screen::Inventory => {
                if pressed(Key::Inventory) || pressed(Key::UiBack) || pressed(Key::Pause) {
                    self.menu.screen = Screen::Playing;
                } else if pressed(Key::ToggleMap) {
                    self.map_from_inventory = true;
                    self.map.open(play.game.eye());
                    self.menu.screen = Screen::Map;
                } else if let Some(time) = self.bag.input(
                    frame,
                    &mut play.game.inventory,
                    renderer.extent(),
                    scale_for(
                        renderer.extent(),
                        settings.ui_scale * platform.display_scale(),
                    ),
                    &self.menu.bindings,
                ) {
                    play.game.environment.clock.set(time);
                }
            }
            Screen::Settings => {
                consume = self.menu.draft.bind(frame);
            }
            _ => {}
        }
        if frame.focused
            && before.in_world()
            && before == self.menu.screen
            && !consume
            && !self.overlays.interactive
        {
            // Captured input goes through the fixed-step command queue below.
            // Only handle global actions here while the pointer is released.
            if !captured {
                if pressed(Key::ToggleTimeScale) {
                    play.game.toggle_clock();
                }
                if pressed(Key::ToggleCreative) {
                    play.game.toggle_creative();
                }
            }
            let vsync = settings.vsync;
            self.toggle(frame, settings);
            if vsync != settings.vsync {
                renderer.set_vsync(settings.vsync)?;
            }
        }
        if before != self.menu.screen || consume || captured != self.capture() {
            play.game.release_input();
            if before != Screen::Map && self.menu.screen == Screen::Map {
                self.map.resize(extent, map_scale);
                // The opening edge is consumed, but the next poll's chord
                // must start with the controls already held on entry.
                self.map.seed_navigation(frame, &self.menu.bindings);
            }
            if before == Screen::Map {
                self.exit_map(play, renderer, &mut platform.input);
            }
            platform.input.events.clear();
            self.wants_text = false;
            consume = true;
        } else if !self.menu.screen.in_world() {
            self.menu.route_input(&mut platform.input, self.wants_text);
        }
        platform.update_cursor(self.capture() && platform.input.focused, self.wants_text);
        if self.capture() && !consume {
            Ok(self.menu.bindings.game_input(
                &platform.input,
                settings.mouse_sensitivity,
                dt as f32,
            ))
        } else {
            Ok(Input::default())
        }
    }

    pub fn draw<B: Backend>(
        &mut self,
        renderer: &mut Renderer<B>,
        frame: &mut Frame,
        view: Presentation<'_>,
    ) -> Result<Vec<Action>> {
        let Presentation {
            platform,
            materials,
            elapsed,
            hide_hud,
            ..
        } = view;
        let scale = view.settings.ui_scale * platform.display_scale();
        let mut actions = Vec::new();
        self.wants_text = false;
        let gameplay_hud = self.menu.screen == Screen::Playing && !hide_hud;
        let readouts = gameplay_hud || (self.menu.screen == Screen::Inventory && !hide_hud);
        if self.menu.screen == Screen::Map {
            self.map.update(&mut view.play.world, renderer)?;
        }
        let page = self.menu.page()?;
        #[cfg(feature = "rmlui")]
        let page = if let Some(rml) = self.rml.as_mut()
            && let Some(page) = page.as_ref()
        {
            self.wants_text = matches!(
                page,
                menu::Page::Create { step: 0, .. }
                    | menu::Page::Library {
                        modal: Some(menu::Modal::Rename(_)),
                        ..
                    }
            );
            rml.set_scale(view.settings.ui_scale);
            actions = rml.render(
                page,
                &platform.input,
                platform.window.as_ref(),
                renderer,
                &mut frame.ui,
            )?;
            None
        } else {
            if let Some(rml) = self.rml.as_mut() {
                rml.leave_menu();
            }
            page
        };
        if self
            .warning
            .as_ref()
            .is_some_and(|(_, expires)| *expires < elapsed)
        {
            self.warning = None;
        }
        let failures = self.save_alert.count(&view.play.world);
        let feedback = self.menu.feedback(view.dt);
        if readouts {
            frame.settings.shadow_map_preview = self.overlays.preview;
        }
        // Passive diagnostics sit behind inventory controls and warnings.
        // The interactive inspector retains its own foreground and input.
        #[cfg(feature = "imgui")]
        let mut view = view;
        #[cfg(feature = "imgui")]
        if readouts && !self.overlays.interactive {
            self.draw_inspector(renderer, frame, &mut view, scale)?;
        }
        if gameplay_hud
            || page.is_some()
            || feedback.is_some()
            || failures > 0
            || self.warning.is_some()
            || matches!(self.menu.screen, Screen::Inventory | Screen::Map)
        {
            let wants_input = self.menu.screen != Screen::Playing
                || (cfg!(not(feature = "imgui")) && self.overlays.interactive);
            #[cfg(not(feature = "imgui"))]
            let (timestamps, wireframe, vsync) = {
                if readouts
                    && (view.settings.debug_frustum_active
                        || view.settings.debug_lpv_overlay_active
                        || view.settings.shadow_probe_enabled)
                {
                    self.overlays.spatial.observe(frame);
                }
                (
                    renderer.capabilities().timestamps,
                    renderer.capabilities().wireframe,
                    view.settings.vsync,
                )
            };
            let input = wants_input.then_some(platform);
            self.gui
                .draw(renderer, input, &mut frame.ui, scale, elapsed, |ctx| {
                    let play = &*view.play;
                    match self.menu.screen {
                        Screen::Playing if gameplay_hud => {
                            hud::hotbar(ctx, materials, &play.game.inventory, &self.menu.bindings);
                            hud::status(
                                ctx,
                                &play.game.player,
                                self.overlays.timings,
                                self.overlays.preview.is_some(),
                            );
                            if view.loading {
                                hud::loading(ctx);
                            }
                        }
                        Screen::Inventory => {
                            self.bag.draw(
                                ctx,
                                &play.game.inventory,
                                materials,
                                &self.menu.bindings,
                            );
                            if !hide_hud {
                                hud::status(
                                    ctx,
                                    &play.game.player,
                                    self.overlays.timings,
                                    self.overlays.preview.is_some(),
                                );
                            }
                        }
                        Screen::Map => {
                            self.map
                                .draw(ctx, play.game.eye(), play.game.player.forward())
                        }
                        _ => {
                            if let Some(page) = &page {
                                menu::draw(ctx, page, &mut actions);
                            }
                        }
                    }
                    #[cfg(not(feature = "imgui"))]
                    if readouts {
                        self.overlays.draw(ctx, &view, timestamps);
                        if self.overlays.interactive {
                            self.overlays.menu(ctx, view.settings, view.play, wireframe);
                        }
                    }
                    if let Some(message) = feedback {
                        let painter = ctx.layer_painter(egui::LayerId::new(
                            egui::Order::Foreground,
                            "menu-feedback".into(),
                        ));
                        let center = ctx.content_rect().center_bottom() - egui::vec2(0., 28.);
                        painter.rect_filled(
                            egui::Rect::from_center_size(center, egui::vec2(220., 40.)),
                            6,
                            crate::gui::theme::PANEL,
                        );
                        painter.text(
                            center,
                            egui::Align2::CENTER_CENTER,
                            message,
                            egui::FontId::proportional(crate::gui::theme::BODY),
                            crate::gui::theme::MINT,
                        );
                    }
                    if failures > 0 || self.warning.is_some() {
                        hud::alert(
                            ctx,
                            failures,
                            self.warning.as_ref().map(|(text, _)| text.as_str()),
                        );
                    }
                })?;
            self.wants_text |= self.gui.wants_text;
            #[cfg(not(feature = "imgui"))]
            if vsync != view.settings.vsync
                && let Err(err) = renderer.set_vsync(view.settings.vsync)
            {
                view.settings.vsync = vsync;
                return Err(err.into());
            }
        }
        #[cfg(feature = "imgui")]
        if readouts && self.overlays.interactive {
            self.draw_inspector(renderer, frame, &mut view, scale)?;
        }
        Ok(actions)
    }

    #[cfg(feature = "imgui")]
    fn draw_inspector<B: Backend>(
        &mut self,
        renderer: &mut Renderer<B>,
        frame: &mut Frame,
        view: &mut Presentation<'_>,
        scale: f32,
    ) -> Result<()> {
        let Presentation {
            platform,
            settings,
            materials,
            play,
            dt,
            stats,
            ..
        } = view;
        let flags = &mut self.overlays;
        if flags.fps
            || flags.timings
            || flags.block
            || flags.chunks
            || flags.interactive
            || settings.debug_lpv_overlay_active
            || settings.shadow_probe_enabled
            || settings.debug_frustum_active
        {
            if self.inspector.is_none() {
                self.inspector = Some(crate::inspector::Inspector::new()?);
            }
            let inspector = self.inspector.as_mut().unwrap();
            inspector.observe(frame);
            let result = inspector.render(
                renderer,
                &mut frame.ui,
                crate::inspector::Inspection {
                    input: &platform.input,
                    seconds: *dt,
                    stats,
                    tiles: &materials.tiles,
                    play,
                    settings,
                    fps: flags.fps,
                    timings: flags.timings,
                    block: flags.block,
                    chunks: flags.chunks,
                    interactive: flags.interactive,
                    scale,
                },
            )?;
            flags.interactive &= !result.close;
            flags.preview = result.preview;
            flags.fps = result.fps;
            flags.timings = result.timings;
            flags.block = result.block;
            flags.chunks = result.chunks;
            self.wants_text = result.text;
            if result.settings_changed {
                play.game.environment.profile = settings.weather();
                play.refresh_climate();
                play.world.set_render_distance(settings.render_distance);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zc_renderer::recording::Recorder;

    #[test]
    fn minimized_poll_cancels_inventory_before_input_routing() -> Result<()> {
        use crate::{Paths, Presets, bindings::Bindings};
        use zc_platform::{ButtonId, InputEvent};

        let root = tempfile::tempdir()?;
        let assets =
            Assets::new(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets"));
        let menu = Menu::new(
            &assets,
            &Paths::discover(Some(root.path())),
            &Presets::load(assets.path())?,
            &Settings::default(),
            Bindings::default(),
            true,
        );
        let mut ui = Interface::new(menu, &assets, false)?;
        ui.menu.screen = Screen::Inventory;
        let mut inv = zc_game::Inventory::default();
        let before = *inv.slots();
        let mut frame = InputFrame::default();
        let click =
            |ui: &mut Interface, frame: &mut InputFrame, inv: &mut zc_game::Inventory, x| {
                frame.begin();
                frame.push(InputEvent::Pointer(glam::Vec2::new(x, 473.)));
                frame.button(ButtonId::Mouse(1), true);
                frame.button(ButtonId::Mouse(1), false);
                ui.bag.input(frame, inv, [1280, 720], 1., &ui.menu.bindings);
            };
        click(&mut ui, &mut frame, &mut inv, 467.);
        assert_eq!(inv.selected(), 1);
        // This poll exits before normal input. The next poll only sees restore.
        frame.begin();
        frame.minimized = true;
        ui.interrupt_if_needed(&frame);
        frame.minimized = false;
        click(&mut ui, &mut frame, &mut inv, 524.);
        assert_eq!(inv.selected(), 2);
        assert_eq!(*inv.slots(), before);
        Ok(())
    }

    #[test]
    fn map_input_never_reaches_gameplay_on_close_or_focus_loss() -> Result<()> {
        use crate::{Paths, Presets, bindings::Bindings};
        use zc_platform::{ButtonId, InputEvent};
        use zc_world::WorldConfig;

        let root = tempfile::tempdir()?;
        let assets =
            Assets::new(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets"));
        let paths = Paths::discover(Some(root.path()));
        let mut settings = Settings::default();
        let presets = Presets::load(assets.path())?;
        let menu = Menu::new(
            &assets,
            &paths,
            &presets,
            &settings,
            Bindings::default(),
            true,
        );
        let mut ui = Interface::new(menu, &assets, false)?;
        ui.menu.screen = Screen::Playing;
        let mut renderer = Renderer::new(Recorder {
            size: [1280, 720],
            ..Default::default()
        });
        let mut play = Play::open(
            WorldConfig {
                workers: 1,
                render_distance: 1,
                ..Default::default()
            },
            &settings,
            [[0; 3]; 256],
            None,
        )?;
        let mut platform = Platform::new(None, false)?;
        let toggle = ButtonId::Key(109);
        let pan = ButtonId::Key(100);
        let shared = ButtonId::Key(113);
        for action in [Key::MoveLeft, Key::MoveRight] {
            ui.menu.bindings.set(action, true, Some(shared));
        }
        for screen in [Screen::Playing, Screen::Inventory] {
            for empty_poll in [false, true] {
                ui.menu.screen = screen;
                platform.input.button(shared, true);
                platform.input.button(toggle, true);
                platform.input.button(toggle, false);
                ui.input(&mut renderer, &mut platform, &mut play, &mut settings, 0.05)?;
                assert_eq!(ui.menu.screen, Screen::Map);
                let initial = ui.map.view();
                platform.input.begin();
                if empty_poll {
                    ui.input(&mut renderer, &mut platform, &mut play, &mut settings, 0.05)?;
                    platform.input.begin();
                }
                platform.input.button(pan, true);
                platform.input.button(pan, false);
                platform.input.button(shared, false);
                ui.input(&mut renderer, &mut platform, &mut play, &mut settings, 0.05)?;
                assert_eq!(ui.map.view(), initial);
                platform.input.begin();
                if empty_poll {
                    platform
                        .input
                        .push(InputEvent::Pointer(glam::Vec2::new(1230., 28.)));
                    platform.input.button(ButtonId::Mouse(1), true);
                    platform.input.button(ButtonId::Mouse(1), false);
                } else {
                    platform.input.button(toggle, true);
                    platform.input.button(toggle, false);
                }
                ui.input(&mut renderer, &mut platform, &mut play, &mut settings, 0.05)?;
                assert_eq!(ui.menu.screen, screen);
                platform.input.begin();
            }
        }
        ui.menu.screen = Screen::Playing;
        ui.menu.bindings = Bindings::default();
        let sample = |f: &mut InputFrame, active| {
            use zc_platform::PadButton::{LeftTrigger, RightTrigger};
            f.sample_controller(
                if active {
                    glam::Vec2::X
                } else {
                    glam::Vec2::ZERO
                },
                if active {
                    glam::Vec2::Y
                } else {
                    glam::Vec2::ZERO
                },
                [(RightTrigger, active), (LeftTrigger, active)],
            );
        };
        for hz in [20, 144] {
            let mut tick = |platform: &mut Platform| -> Result<Input> {
                let input = ui.input(
                    &mut renderer,
                    platform,
                    &mut play,
                    &mut settings,
                    1. / hz as f64,
                )?;
                platform.input.begin();
                Ok(input)
            };
            for frame in 0..10 {
                let f = &mut platform.input;
                match frame {
                    0 | 4 => {
                        f.button(toggle, true);
                        f.button(toggle, false);
                    }
                    1 | 3 => {
                        f.button(pan, true);
                        f.push(InputEvent::Pointer(glam::Vec2::new(640., 360.)));
                        f.button(ButtonId::Mouse(1), true);
                        f.button(ButtonId::Mouse(3), true);
                    }
                    2 => {
                        f.push(InputEvent::Focus(false));
                        f.push(InputEvent::Focus(true));
                    }
                    6 => f.push(InputEvent::Focus(false)),
                    7 => f.push(InputEvent::Focus(true)),
                    8 => f.push(InputEvent::Button {
                        button: pan,
                        down: true,
                        repeat: true,
                        pointer: f.pointer,
                        modifiers: Default::default(),
                    }),
                    _ => {}
                }
                sample(f, matches!(frame, 3..=5 | 7..=8));
                let input = tick(&mut platform)?;
                assert_eq!(input.controls.movement, glam::Vec2::ZERO);
                assert_eq!(input.controls.look, glam::Vec2::ZERO);
                assert!(input.commands.is_empty());
            }
            for button in [pan, ButtonId::Mouse(1), ButtonId::Mouse(3)] {
                platform.input.button(button, false);
            }
            sample(&mut platform.input, true);
            let fresh = tick(&mut platform)?;
            assert_eq!(fresh.controls.movement, glam::Vec2::X);
            assert!(fresh.controls.look.y > 0.);
            assert!(matches!(
                fresh.commands.as_slice(),
                [zc_game::Command::Break, zc_game::Command::Place]
            ));
            sample(&mut platform.input, false);
            platform.input.button(pan, true);
            platform.input.button(ButtonId::Mouse(1), true);
            let resumed = tick(&mut platform)?;
            assert_eq!(resumed.controls.movement, glam::Vec2::X);
            assert!(matches!(
                resumed.commands.as_slice(),
                [zc_game::Command::Break]
            ));
            platform.input.button(pan, false);
            platform.input.button(ButtonId::Mouse(1), false);
        }
        Ok(())
    }

    #[test]
    fn close_request_retains_the_session_until_a_failed_save_can_be_retried() -> Result<()> {
        use crate::{Paths, Presets, bindings::Bindings};
        use zc_voxel::{BlockId, ChunkPos, GeneratorId};
        use zc_world::WorldConfig;
        use zc_world_store::region;
        let root = tempfile::tempdir()?;
        let assets =
            Assets::new(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets"));
        let paths = Paths::discover(Some(root.path()));
        let settings = Settings::default();
        let presets = Presets::load(assets.path())?;
        let menu = Menu::new(
            &assets,
            &paths,
            &presets,
            &settings,
            Bindings::default(),
            true,
        );
        let mut ui = Interface::new(menu, &assets, false)?;
        let mut renderer = Renderer::new(Recorder::default());
        let world_dir = root.path().join("saved");
        let config = WorldConfig {
            save_dir: Some(world_dir.clone()),
            workers: 1,
            generator: GeneratorId::Flat,
            render_distance: 1,
            ..Default::default()
        };
        let mut play = Play::open(config.clone(), &settings, [[0; 3]; 256], None)?;
        let center = ChunkPos::new(0, 0);
        let file = world_dir.join("regions").join(region::filename(center));
        assert!(play.world.set_block(1, 79, 1, BlockId::GLASS)?);
        // The writer must preserve a damaged destination for recovery.
        std::fs::write(&file, b"broken region")?;
        ui.menu.screen = Screen::Map;
        ui.map.open(play.game.eye());
        let mut input = InputFrame::default();
        let pan = zc_platform::ButtonId::Key(100);
        input.button(pan, true);
        input.sample_controller(glam::Vec2::Y, glam::Vec2::ZERO, []);
        assert!(!ui.request_close(&mut play, &mut renderer, &mut input));
        assert_eq!(ui.menu.screen, Screen::Paused);
        ui.menu.screen = Screen::Playing;
        assert!(ui.capture());
        let movement = |f: &InputFrame| ui.menu.bindings.game_input(f, 1., 0.016).controls.movement;
        input.begin();
        input.sample_controller(glam::Vec2::Y, glam::Vec2::ZERO, []);
        assert_eq!(movement(&input), glam::Vec2::ZERO);
        input.button(pan, false);
        input.sample_controller(glam::Vec2::ZERO, glam::Vec2::ZERO, []);
        input.begin();
        input.button(pan, true);
        input.sample_controller(glam::Vec2::Y, glam::Vec2::ZERO, []);
        assert_eq!(movement(&input), glam::Vec2::ONE);
        assert!(ui.warning.is_some());
        assert_eq!(std::fs::read(&file)?, b"broken region");
        assert!(play.world.chunk_state(center).unwrap().unsaved);
        assert!(
            World::new(config.clone()).is_err(),
            "writer lock released early"
        );
        std::fs::rename(&file, file.with_extension("backup"))?;
        assert!(ui.request_close(&mut play, &mut renderer, &mut input));
        drop(play);
        let reopened = Play::open(config, &settings, [[0; 3]; 256], None)?;
        assert_eq!(reopened.world.block(1, 79, 1), BlockId::GLASS);
        Ok(())
    }

    #[test]
    fn save_alert_only_acknowledges_displayed_failures_and_stays_visible() {
        let root = tempfile::tempdir().unwrap();
        let marker = root.path().join("save_failures.dat");
        std::fs::write(&marker, "3\n").unwrap();
        let mut world = World::new(zc_world::WorldConfig {
            save_dir: Some(root.path().to_owned()),
            workers: 1,
            ..Default::default()
        })
        .unwrap();
        let mut alert = SaveAlert::default();
        assert_eq!(alert.count(&world), 3);
        assert!(marker.is_file());
        alert.presented(&mut world, 0.);
        assert!(!marker.exists());
        assert_eq!(world.save_failures(), 0);
        alert.presented(&mut world, 9.);
        assert_eq!(alert.count(&world), 3);
    }
}

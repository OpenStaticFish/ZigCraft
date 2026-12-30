use super::{Capture, Inspection, timings::History, world::Chunks};
use crate::{
    Play, Settings,
    hud::{diagnostics, spatial::Spatial},
};
use imgui::{Condition, SliderFlags, Ui, internal::DataTypeKind};
use zc_renderer::Capabilities;

#[derive(Default)]
pub(super) struct Panels {
    pub(super) spatial: Spatial,
    history: History,
    chunks: Chunks,
}

pub(super) fn slider<T: DataTypeKind>(ui: &Ui, label: &str, min: T, max: T, value: &mut T) -> bool {
    ui.slider_config(label, min, max)
        .flags(SliderFlags::ALWAYS_CLAMP)
        .build(value)
}

fn readout(ui: &Ui, id: &str, anchor: [f32; 2], content: impl FnOnce()) {
    let [w, h] = ui.io().display_size;
    ui.window(id)
        .no_inputs()
        .no_decoration()
        .always_auto_resize(true)
        .focus_on_appearing(false)
        .movable(false)
        .position(
            [8. + anchor[0] * (w - 16.), 8. + anchor[1] * (h - 16.)],
            Condition::Always,
        )
        .position_pivot(anchor)
        .bg_alpha(0.8)
        .build(content);
}

impl Panels {
    pub(super) fn draw(
        &mut self,
        ui: &Ui,
        frame: &mut Inspection<'_>,
        device: &Capabilities,
        capture: &mut Capture,
    ) {
        self.history.sample(frame.seconds, frame.stats);
        self.spatial.draw(ui, frame.settings);
        if capture.fps || capture.chunks || capture.timings {
            let world = frame.play.world.stats();
            if capture.fps || capture.chunks {
                readout(ui, "##world", [0., 0.], || {
                    if capture.fps {
                        self.history.fps(ui);
                        ui.text(diagnostics::player(frame.play));
                        if !capture.chunks {
                            ui.text(diagnostics::streaming(&world, frame.stats));
                        }
                    }
                    if capture.chunks {
                        self.chunks.readout(ui, frame.play, frame.stats, &world);
                    }
                });
            }
            if capture.timings {
                readout(ui, "##timing", [1., 0.], || {
                    self.history.overlay(ui, frame.stats, device, &world)
                });
            }
        }
        if capture.block || frame.settings.shadow_probe_enabled {
            readout(ui, "##block", [1., 1.], || {
                if capture.block {
                    target(ui, frame, false);
                    if frame.settings.shadow_probe_enabled {
                        ui.separator();
                    }
                }
                if frame.settings.shadow_probe_enabled {
                    self.spatial.draw_shadow_probe(ui, frame.play);
                }
            });
        }
        if !frame.interactive {
            return;
        }
        let mut open = true;
        let [w, h] = ui.io().display_size;
        ui.window("Craftination inspector")
            .opened(&mut open)
            .position([w * 0.5, h * 0.5], Condition::FirstUseEver)
            .position_pivot([0.5, 0.5])
            .size(
                [(w - 24.).clamp(200., 488.), (h - 24.).clamp(132., 492.)],
                Condition::FirstUseEver,
            )
            .size_constraints([200., 132.], [w.max(200.), h.max(132.)])
            .build(|| {
                self.history.fps(ui);
                ui.same_line();
                ui.text_disabled(format!(
                    "  tick {}  /  {} actors",
                    frame.play.game.ticks,
                    frame.play.game.actors.0.len()
                ));
                let Some(_bar) = ui.tab_bar("##developer") else {
                    return;
                };
                let _width = ui.push_item_width(ui.content_region_avail()[0] * 0.54);
                if let Some(_tab) = ui.tab_item("Inspect") {
                    ui.checkbox("FPS (F2)", &mut capture.fps);
                    ui.same_line();
                    ui.checkbox("Time (F4)", &mut capture.timings);
                    ui.same_line();
                    ui.checkbox("Block (F5)", &mut capture.block);
                    ui.same_line();
                    ui.checkbox("Chunks (J)", &mut capture.chunks);
                    ui.separator();
                    player(ui, frame.play);
                    ui.separator();
                    target(ui, frame, true);
                }
                if let Some(_tab) = ui.tab_item("Chunks") {
                    self.chunks.controls(ui, frame, capture);
                }
                if let Some(_tab) = ui.tab_item("Render") {
                    self.render_controls(ui, frame.settings, device, capture);
                }
                if let Some(_tab) = ui.tab_item("Light") {
                    self.lighting(ui, frame, capture);
                }
                if let Some(_tab) = ui.tab_item("Weather") {
                    weather(ui, frame, capture);
                }
                if let Some(_tab) = ui.tab_item("Timing") {
                    self.history.details(ui, frame.stats, device);
                }
            });
        capture.close = !open;
    }

    fn render_controls(
        &mut self,
        ui: &Ui,
        s: &mut Settings,
        caps: &Capabilities,
        capture: &mut Capture,
    ) {
        let changed = &mut capture.settings_changed;
        *changed |= ui.checkbox("Vsync", &mut s.vsync);
        ui.same_line();
        *changed |= ui.checkbox("Textures", &mut s.textures_enabled);
        ui.same_line();
        {
            let _disabled = ui.begin_disabled(!caps.wireframe);
            *changed |= ui.checkbox("Wireframe", &mut s.wireframe_enabled);
        }
        *changed |= ui.checkbox("Geometry prepass", &mut s.geometry_prepass);
        ui.same_line();
        *changed |= ui.checkbox("SSAO", &mut s.ssao_enabled);
        *changed |= ui.checkbox("Draw water", &mut s.water_enabled);
        ui.same_line();
        *changed |= ui.checkbox("Sky", &mut s.sky_enabled);
        ui.same_line();
        *changed |= ui.checkbox("Fog", &mut s.fog_enabled);
        *changed |= slider(ui, "FOV", 30., 120., &mut s.fov);
        *changed |= slider(ui, "Exposure", 0.1, 4., &mut s.exposure);
        *changed |= slider(ui, "Saturation", 0., 2., &mut s.saturation);
        ui.separator();
        *changed |= ui.checkbox("Dynamic resolution", &mut s.dynamic_resolution_enabled);
        if s.dynamic_resolution_enabled {
            *changed |= slider(ui, "Target FPS", 10, 500, &mut s.target_fps);
        } else {
            *changed |= slider(ui, "Resolution scale", 0.25, 1., &mut s.resolution_scale);
        }
        {
            let _disabled = ui.begin_disabled(!caps.indirect);
            *changed |= ui.checkbox("Indirect draws", &mut s.indirect);
            ui.same_line();
            let _disabled = ui.begin_disabled(!caps.compute || !s.indirect);
            *changed |= ui.checkbox("GPU culling", &mut s.gpu_culling);
        }
        *changed |= ui.checkbox("TAA", &mut s.taa_enabled);
        if s.taa_enabled {
            s.fxaa_enabled = false;
        }
        ui.same_line();
        {
            let _disabled = ui.begin_disabled(s.taa_enabled);
            *changed |= ui.checkbox("FXAA", &mut s.fxaa_enabled);
        }
        ui.same_line();
        *changed |= ui.checkbox("Bloom", &mut s.bloom_enabled);
        ui.separator();
        *changed |= ui.checkbox("Frozen camera frustum (H)", &mut s.debug_frustum_active);
        ui.same_line();
        if ui.small_button("Recapture") {
            self.spatial.reset_frustum();
            s.debug_frustum_active = true;
            *changed = true;
        }
        ui.text_wrapped("Move after capture to see the previous camera's clip volume.");
    }

    fn lighting(&mut self, ui: &Ui, frame: &mut Inspection<'_>, capture: &mut Capture) {
        let s = &mut *frame.settings;
        let changed = &mut capture.settings_changed;
        let active = Settings::TERRAIN_VIEWS
            .iter()
            .find(|(id, _)| *id == s.debug_channel)
            .map_or("Unknown", |(_, name)| *name);
        if let Some(_combo) = ui.begin_combo("Terrain view", active) {
            for (id, label) in Settings::TERRAIN_VIEWS {
                if ui
                    .selectable_config(label)
                    .selected(s.debug_channel == id)
                    .build()
                {
                    s.set_debug_channel(id);
                    s.shadow_sandbox_enabled |= (1..=4).contains(&id);
                    *changed = true;
                }
            }
        }
        let mut index = capture.preview.map_or(0, |c| usize::from(c.min(3)) + 1);
        if ui.combo_simple_string(
            "Shadow preview",
            &mut index,
            &["Off", "Cascade 0", "Cascade 1", "Cascade 2", "Cascade 3"],
        ) {
            capture.preview = index.checked_sub(1).map(|n| n as u8);
            if capture.preview.is_some() && !s.shadow_sandbox_enabled {
                s.shadow_sandbox_enabled = true;
                *changed = true;
            }
        }
        *changed |= ui.checkbox("Shadow pass", &mut s.shadow_sandbox_enabled);
        ui.same_line();
        *changed |= ui.checkbox("Apply to scene", &mut s.shadow_beauty_enabled);
        if ui.checkbox("Shadow probe (F6)", &mut s.shadow_probe_enabled) {
            s.shadow_sandbox_enabled |= s.shadow_probe_enabled;
            *changed = true;
        }
        *changed |= slider(ui, "Shadow range", 1., 512., &mut s.shadow_distance);
        *changed |= slider(ui, "Caster range", 1., 512., &mut s.shadow_caster_distance);
        *changed |= ui.checkbox("Cascade blending", &mut s.shadow_cascade_blend);
        ui.separator();
        *changed |= ui.checkbox("LPV", &mut s.lpv_enabled);
        ui.same_line();
        *changed |= ui.checkbox("Show input slice (F11)", &mut s.debug_lpv_overlay_active);
        if s.lpv_enabled {
            let quality = s.lpv_quality();
            if let Some(_combo) = ui.begin_combo(
                "Light volume quality",
                quality.map_or("Custom", |i| Settings::LPV_NAMES[i]),
            ) {
                for (index, label) in Settings::LPV_NAMES.into_iter().enumerate() {
                    if ui
                        .selectable_config(label)
                        .selected(quality == Some(index))
                        .build()
                    {
                        s.set_lpv_quality(index as u32);
                        *changed = true;
                    }
                }
            }
            *changed |= slider(ui, "Intensity", 0., 8., &mut s.lpv_intensity);
            *changed |= slider(ui, "Grid size", 8, 64, &mut s.lpv_grid_size);
            *changed |= slider(ui, "Cell size", 0.25, 4., &mut s.lpv_cell_size);
            *changed |= slider(ui, "Iterations", 1, 32, &mut s.lpv_propagation_iterations);
            *changed |= slider(
                ui,
                "Update interval",
                1,
                120,
                &mut s.lpv_update_interval_frames,
            );
            if s.debug_lpv_overlay_active {
                let half = (s.lpv_grid_size / 2) as i32;
                slider(
                    ui,
                    "Slice offset",
                    -half,
                    half,
                    &mut self.spatial.layer_offset,
                );
                ui.text_wrapped("Blue cells block light. Colored points emit light. The white ring marks the eye.");
            }
            ui.text_disabled(if frame.stats.lpv_updated {
                "Last submission updated LPV"
            } else {
                "LPV held last submission"
            });
        }
        *changed |= ui.checkbox("Volumetric lighting", &mut s.volumetric_lighting_enabled);
    }
}

fn weather(ui: &Ui, frame: &mut Inspection<'_>, capture: &mut Capture) {
    let env = &mut frame.play.game.environment;
    let mut hours = env.clock.hours();
    if slider(ui, "Time of day", 0., 24., &mut hours) {
        env.clock.set(hours / 24.);
    }
    ui.checkbox("Freeze sun", &mut env.clock.frozen);
    for (time, label) in crate::inventory::TIMES {
        ui.same_line();
        if ui.small_button(label) {
            env.clock.set(time);
        }
    }
    ui.separator();
    let s = &mut *frame.settings;
    let changed = &mut capture.settings_changed;
    *changed |= ui.checkbox("Dynamic weather", &mut s.dynamic_weather);
    *changed |= ui.checkbox("Clouds", &mut s.clouds_enabled);
    ui.same_line();
    *changed |= ui.checkbox("3D clouds", &mut s.clouds_3d_enabled);
    *changed |= slider(ui, "Density", 0., 1., &mut s.cloud_density);
    *changed |= slider(ui, "Altitude", 1., 1024., &mut s.cloud_height);
    *changed |= slider(ui, "Thickness", 0.1, 128., &mut s.cloud_thickness);
    *changed |= slider(ui, "Wind X", -16., 16., &mut s.cloud_speed_x);
    *changed |= slider(ui, "Wind Z", -16., 16., &mut s.cloud_speed_z);
    let snapshot = env.snapshot();
    let w = snapshot.weather;
    ui.separator();
    ui.text(format!(
        "Coverage {:.0}%   Visibility {:.0}%   Sun {:.0}%",
        100. * w.coverage,
        100. * w.visibility,
        100. * w.sunlight
    ));
    ui.text(format!(
        "Wind {:.2}, {:.2} blocks/s   Drift {:.2}, {:.2}",
        w.wind.x, w.wind.y, snapshot.drift.x, snapshot.drift.y
    ));
}

fn player(ui: &Ui, play: &mut Play) {
    let p = &mut play.game.player;
    ui.text(format!(
        "Feet    {:.2}   {:.2}   {:.2}",
        p.position.x, p.position.y, p.position.z
    ));
    ui.text(format!(
        "Speed   {:.2}   {:.2}   {:.2}",
        p.velocity.x, p.velocity.y, p.velocity.z
    ));
    ui.text(format!(
        "Yaw {:.1}   Pitch {:.1}   {}",
        p.yaw.to_degrees(),
        p.pitch.to_degrees(),
        if p.grounded { "Grounded" } else { "Airborne" }
    ));
    let mut creative = p.creative;
    if ui.checkbox("Creative", &mut creative) {
        p.set_creative(creative);
    }
    ui.same_line();
    let _disabled = ui.begin_disabled(!p.creative);
    let mut flying = p.flying;
    if ui.checkbox("Flying", &mut flying) {
        p.set_flying(flying);
    }
    ui.same_line();
    let _disabled = ui.begin_disabled(!p.flying);
    ui.checkbox("Noclip", &mut p.noclip);
}

fn target(ui: &Ui, frame: &Inspection<'_>, details: bool) {
    let play = &*frame.play;
    let Some(hit) = play.game.target else {
        ui.text_disabled("No block in reach");
        return;
    };
    let block = hit.block.def();
    let pos = hit.pos;
    ui.text_colored(
        [0.5, 0.86, 1., 1.],
        format!(
            "{}  #{}   {:.2} blocks",
            block.name,
            hit.block.raw(),
            hit.distance
        ),
    );
    ui.text(diagnostics::target(
        play,
        hit,
        frame.tiles,
        &frame.settings.texture_pack,
    ));
    if let Some(local) = pos.local()
        && let Some(chunk) = play.world.chunk(pos.chunk())
    {
        ui.text(format!(
            "Chunk {}, {}   {}",
            chunk.pos.x,
            chunk.pos.z,
            chunk.biome(local.x as usize, local.z as usize).name()
        ));
        if details {
            ui.text(format!(
                "Local   {} {} {}   index {}",
                local.x,
                local.y,
                local.z,
                local.index()
            ));
            ui.text(format!(
                "Render  {:?} / {:?}",
                block.render_pass, block.render_shape
            ));
            ui.text(format!(
                "Solid {}   Transparent {}   Fluid {}",
                block.is_solid, block.is_transparent, block.is_fluid
            ));
            ui.text(format!(
                "Emission {:?}   Attenuation {}",
                block.light_emission,
                hit.block.light_attenuation()
            ));
        }
    }
}

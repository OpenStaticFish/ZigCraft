//! A single list of controls for both menu implementations. Each row owns its
//! behavior and formatting, keeping displayed values and edits in sync.
use crate::{
    Presets, Settings,
    bindings::{Action, Bindings, button_name},
};
use anyhow::Result;
use zc_platform::{ButtonId, InputFrame};
use zc_rmlui::Setting;

pub const TABS: [&str; 6] = [
    "Display", "Camera", "World", "Graphics", "Sound", "Controls",
];
const SIZES: [(u32, u32); 7] = [
    (1280, 720),
    (1600, 900),
    (1920, 1080),
    (2560, 1080),
    (2560, 1440),
    (3440, 1440),
    (3840, 2160),
];

pub struct Preferences {
    pub settings: Settings,
    pub bindings: Bindings,
    pub tab: usize,
    pub capture: Option<(Action, bool)>,
    preset: Option<usize>,
}

fn cycle(index: usize, count: usize, step: i32) -> usize {
    (index as i64 + i64::from(step.signum())).rem_euclid(count as i64) as usize
}

impl Preferences {
    pub fn new(settings: &Settings, bindings: &Bindings) -> Self {
        Self {
            settings: settings.clone(),
            bindings: bindings.clone(),
            tab: 0,
            capture: None,
            preset: None,
        }
    }

    pub fn bind(&mut self, frame: &InputFrame) -> bool {
        let Some((action, alternate)) = self.capture else {
            return false;
        };
        if let Some(id) = frame.presses().find(|id| !matches!(id, ButtonId::Pad(_))) {
            match id {
                ButtonId::Key(27) => {}
                ButtonId::Key(8 | 127) => self.bindings.set(action, alternate, None),
                _ => self.bindings.set(action, alternate, Some(id)),
            }
            self.capture = None;
        }
        true
    }

    pub fn rows(
        &mut self,
        presets: &Presets,
        change: Option<(usize, i32)>,
    ) -> Result<Vec<Setting>> {
        self.rows_with_active(presets, change, None)
    }

    pub(super) fn rows_with_active(
        &mut self,
        presets: &Presets,
        change: Option<(usize, i32)>,
        active: Option<&Settings>,
    ) -> Result<Vec<Setting>> {
        let mut rows = Vec::new();
        let s = &mut self.settings;
        macro_rules! direction {
            () => {
                change
                    .filter(|(index, _)| *index == rows.len())
                    .map_or(0, |(_, amount)| amount.signum())
            };
        }
        macro_rules! row {
            ($title:expr,$detail:expr,$value:expr,$toggle:expr) => {
                rows.push(Setting {
                    title: $title.into(),
                    detail: $detail.into(),
                    value: $value.into(),
                    toggle: $toggle,
                    active: None,
                })
            };
        }
        macro_rules! toggle {
            ($title:expr,$field:ident,$detail:expr) => {{
                if direction!() != 0 {
                    s.$field = !s.$field;
                }
                row!($title, $detail, if s.$field { "On" } else { "Off" }, true);
            }};
        }
        // Opposite floating-point steps need not cancel exactly. When the
        // display returns to the active value, restore its stored precision.
        macro_rules! restore_active {
            ($field:ident, $fmt:literal) => {
                if let Some(original) = active
                    && format!($fmt, s.$field) == format!($fmt, original.$field)
                {
                    s.$field = original.$field;
                }
            };
        }
        macro_rules! range {
            ($title:expr,$field:ident,$min:expr,$max:expr,$step:expr,$fmt:literal,$detail:expr) => {{
                let direction = direction!();
                if direction != 0 {
                    s.$field = ((s.$field as f64 + f64::from(direction) * $step as f64)
                        .clamp($min as f64, $max as f64)) as _;
                    restore_active!($field, $fmt);
                }
                let limits = if ($max as f64) == i32::MAX as f64 {
                    format!("{}+", $min)
                } else {
                    format!("{}–{}", $min, $max)
                };
                row!(
                    $title,
                    format!("{}   ·   {limits}", $detail),
                    format!($fmt, s.$field),
                    false
                );
            }};
        }
        macro_rules! choice {
            ($title:expr,$field:ident,$options:expr,$detail:expr) => {{
                let items = $options;
                let selected = items.iter().position(|(value, _)| *value == s.$field);
                let step = direction!();
                let label = if step != 0 {
                    let idx = selected.map_or(if step > 0 { 0 } else { items.len() - 1 }, |i| {
                        cycle(i, items.len(), step)
                    });
                    s.$field = items[idx].0;
                    items[idx].1
                } else {
                    selected.map_or("Custom", |i| items[i].1)
                };
                row!($title, $detail, label, false);
            }};
        }
        if change.is_some() && !(self.tab == 0 && change.is_some_and(|(i, _)| i == 0)) {
            self.preset = None;
        }
        match self.tab {
            0 => {
                let names: Vec<_> = presets.names().collect();
                if !names.is_empty() {
                    let direction = direction!();
                    if direction != 0 {
                        let i = self
                            .preset
                            .map_or(if direction > 0 { 0 } else { names.len() - 1 }, |index| {
                                cycle(index, names.len(), direction)
                            });
                        presets.apply(s, names[i])?;
                        self.preset = Some(i);
                    }
                    row!(
                        "Quality preset",
                        "Apply a group of graphics options",
                        self.preset
                            .and_then(|i| names.get(i).copied())
                            .unwrap_or("Custom"),
                        false
                    );
                }
                let direction = direction!();
                if direction != 0 {
                    let index = SIZES
                        .iter()
                        .position(|&size| size == (s.window_width, s.window_height))
                        .unwrap_or(2);
                    (s.window_width, s.window_height) = SIZES[cycle(index, SIZES.len(), direction)];
                }
                row!(
                    "Window size",
                    "Windowed display resolution",
                    format!("{} × {}", s.window_width, s.window_height),
                    false
                );
                toggle!("Fullscreen", fullscreen, "Use the entire display");
                toggle!(
                    "VSync",
                    vsync,
                    "Synchronize frame presentation to the display"
                );
                range!(
                    "Interface size",
                    ui_scale,
                    0.5,
                    2.,
                    0.1,
                    "{:.1}×",
                    "Multiplies the display scale"
                );
                range!(
                    "Render scale",
                    resolution_scale,
                    0.25,
                    1.,
                    0.05,
                    "{:.2}×",
                    "Scene only, interface stays sharp"
                );
                toggle!(
                    "Dynamic resolution",
                    dynamic_resolution_enabled,
                    "Adapt the scene resolution to GPU time"
                );
                range!(
                    "Minimum scale",
                    dynamic_resolution_min_scale,
                    0.25,
                    1.,
                    0.05,
                    "{:.2}×",
                    "Lowest dynamic resolution"
                );
                // Raising the minimum can also raise the maximum. Reflect the
                // same bound as Settings::sanitize before formatting either edit.
                let min = s.dynamic_resolution_min_scale;
                let step = direction!();
                if change.is_some() {
                    s.dynamic_resolution_max_scale =
                        (s.dynamic_resolution_max_scale + step as f32 * 0.05).clamp(min, 1.);
                    if step != 0 && active.is_some_and(|a| a.dynamic_resolution_max_scale >= min) {
                        restore_active!(dynamic_resolution_max_scale, "{:.2}×");
                    }
                }
                row!(
                    "Maximum scale",
                    format!("Highest dynamic resolution   ·   {min:.2}–1"),
                    format!("{:.2}×", s.dynamic_resolution_max_scale),
                    false
                );
                range!(
                    "Target frame rate",
                    target_fps,
                    15,
                    480,
                    5,
                    "{} fps",
                    "Dynamic resolution target"
                );
            }
            1 => {
                range!(
                    "Field of view",
                    fov,
                    30.,
                    120.,
                    5.,
                    "{:.0}°",
                    "Vertical viewing angle"
                );
                range!(
                    "Look sensitivity",
                    mouse_sensitivity,
                    1.,
                    200.,
                    5.,
                    "{:.0}",
                    "Mouse speed in the world"
                );
                toggle!("Vignette", vignette_enabled, "Shade the edges of the view");
                range!(
                    "Vignette strength",
                    vignette_intensity,
                    0.,
                    1.,
                    0.05,
                    "{:.2}",
                    "Edge shading"
                );
                toggle!("Film grain", film_grain_enabled, "Apply subtle film noise");
                range!(
                    "Film grain strength",
                    film_grain_intensity,
                    0.,
                    1.,
                    0.05,
                    "{:.2}",
                    "Film noise amount"
                );
            }
            2 => {
                range!(
                    "Render distance",
                    render_distance,
                    1,
                    i32::MAX,
                    1,
                    "{} chunks",
                    "Requested radius, limited by world and mesh memory"
                );
                toggle!("Day and night sky", sky_enabled, "Draw the atmospheric sky");
                toggle!(
                    "Distance fog",
                    fog_enabled,
                    "Blend distant blocks into the horizon"
                );
                toggle!(
                    "Dynamic weather",
                    dynamic_weather,
                    "Seeded wind and coverage transitions"
                );
                toggle!("Clouds", clouds_enabled, "Draw moving cloud cover");
                toggle!(
                    "Volumetric clouds",
                    clouds_3d_enabled,
                    "Use solid cloud volumes"
                );
                range!(
                    "Cloud cover",
                    cloud_density,
                    0.,
                    1.,
                    0.05,
                    "{:.2}",
                    "Amount of cloud cover"
                );
                range!(
                    "Cloud radius",
                    cloud_radius,
                    8,
                    62,
                    1,
                    "{} cells",
                    "Volumetric clouds use up to 25 cells"
                );
                range!(
                    "Cloud altitude",
                    cloud_height,
                    16.,
                    512.,
                    8.,
                    "{:.0}",
                    "Base height in world blocks"
                );
                range!(
                    "Cloud thickness",
                    cloud_thickness,
                    1.,
                    96.,
                    1.,
                    "{:.0}",
                    "Height of a cloud cell"
                );
                range!(
                    "Eastward wind",
                    cloud_speed_x,
                    -32.,
                    32.,
                    0.5,
                    "{:.1}",
                    "Blocks per second"
                );
                range!(
                    "Southward wind",
                    cloud_speed_z,
                    -32.,
                    32.,
                    0.5,
                    "{:.1}",
                    "Blocks per second"
                );
                toggle!("Water", water_enabled, "Draw water surfaces");
                choice!(
                    "Water quality",
                    water_quality,
                    [(0, "Low"), (1, "Medium"), (2, "High")],
                    "Reflection quality"
                );
            }
            3 => {
                toggle!(
                    "Block textures",
                    textures_enabled,
                    "Show the selected texture pack"
                );
                choice!(
                    "Texture resolution",
                    max_texture_resolution,
                    [
                        (16, "16"),
                        (32, "32"),
                        (64, "64"),
                        (128, "128"),
                        (256, "256"),
                        (512, "512")
                    ],
                    "Maximum pixels per block face"
                );
                choice!(
                    "Anisotropy",
                    anisotropic_filtering,
                    [(1, "Off"), (2, "2×"), (4, "4×"), (8, "8×"), (16, "16×")],
                    "Improve oblique texture detail"
                );
                toggle!(
                    "Mipmaps",
                    atlas_mipmaps,
                    "Use lower resolutions at distance"
                );
                choice!(
                    "MSAA",
                    msaa_samples,
                    [(1, "Off"), (2, "2×"), (4, "4×"), (8, "8×")],
                    "Multisample geometry edges"
                );
                toggle!(
                    "TAA",
                    taa_enabled,
                    "Smooth edges using history (requires geometry prepass)"
                );
                range!(
                    "TAA blend",
                    taa_blend_factor,
                    0.,
                    1.,
                    0.05,
                    "{:.2}",
                    "Temporal history weight"
                );
                range!(
                    "TAA motion rejection",
                    taa_velocity_rejection,
                    0.,
                    0.2,
                    0.005,
                    "{:.3}",
                    "Reject history across motion"
                );
                toggle!("FXAA", fxaa_enabled, "Smooth edges when TAA is inactive");
                toggle!(
                    "Physical materials",
                    pbr_enabled,
                    "Requires a pack with material maps"
                );
                choice!(
                    "Material quality",
                    pbr_quality,
                    [(0, "Off"), (1, "Low"), (2, "Full")],
                    "Full enables surface normals"
                );
                range!(
                    "Exposure",
                    exposure,
                    0.2,
                    4.,
                    0.05,
                    "{:.2}",
                    "Scene brightness"
                );
                range!(
                    "Saturation",
                    saturation,
                    0.,
                    2.,
                    0.05,
                    "{:.2}",
                    "Color intensity"
                );
                toggle!(
                    "Shadows",
                    shadow_sandbox_enabled,
                    "Render four shadow cascades"
                );
                toggle!(
                    "Apply shadows",
                    shadow_beauty_enabled,
                    "Use shadows in the final frame"
                );
                choice!(
                    "Shadow resolution",
                    shadow_quality,
                    [(0, "1024"), (1, "1536"), (2, "2048"), (3, "4096")],
                    "Pixels per cascade"
                );
                range!(
                    "Shadow distance",
                    shadow_distance,
                    20.,
                    1024.,
                    10.,
                    "{:.0}",
                    "Blocks receiving shadows"
                );
                range!(
                    "Caster distance",
                    shadow_caster_distance,
                    20.,
                    1024.,
                    10.,
                    "{:.0}",
                    "Blocks casting shadows"
                );
                choice!(
                    "Shadow filtering",
                    shadow_pcf_samples,
                    [(1, "Hard"), (4, "4 taps"), (9, "9 taps"), (16, "16 taps")],
                    "Soft shadow samples"
                );
                toggle!(
                    "Blend cascades",
                    shadow_cascade_blend,
                    "Smooth transitions at cascade boundaries"
                );
                toggle!(
                    "Geometry prepass",
                    geometry_prepass,
                    "Depth and motion for water, TAA and occlusion"
                );
                toggle!(
                    "Ambient occlusion",
                    ssao_enabled,
                    "Screen-space shading at corners"
                );
                toggle!(
                    "Volumetric light",
                    volumetric_lighting_enabled,
                    "Scatter sunlight through the atmosphere"
                );
                range!(
                    "Fog density",
                    volumetric_density,
                    0.,
                    0.2,
                    0.002,
                    "{:.3}",
                    "Volumetric density"
                );
                range!(
                    "Light steps",
                    volumetric_steps,
                    4,
                    128,
                    4,
                    "{}",
                    "Samples per ray"
                );
                range!(
                    "Forward scattering",
                    volumetric_scattering,
                    0.,
                    0.98,
                    0.05,
                    "{:.2}",
                    "Strength of sun-facing shafts"
                );
                toggle!(
                    "Light propagation",
                    lpv_enabled,
                    "Voxel light scattering near the camera"
                );
                let step = direction!();
                if step != 0 {
                    let index = cycle(
                        s.lpv_quality().unwrap_or(1),
                        Settings::LPV_NAMES.len(),
                        step,
                    );
                    s.set_lpv_quality(index as u32);
                }
                row!(
                    "Light volume quality",
                    "Sets the grid, propagation steps and update interval",
                    s.lpv_quality().map_or("Custom", |i| Settings::LPV_NAMES[i]),
                    false
                );
                range!(
                    "Bounce intensity",
                    lpv_intensity,
                    0.,
                    2.,
                    0.1,
                    "{:.1}",
                    "Indirect light strength"
                );
                choice!(
                    "Propagation grid",
                    lpv_grid_size,
                    [(16, "16³"), (32, "32³"), (64, "64³")],
                    "Grid dimensions"
                );
                range!(
                    "Cell width",
                    lpv_cell_size,
                    0.5,
                    8.,
                    0.5,
                    "{:.1}",
                    "World blocks per cell"
                );
                range!(
                    "Propagation steps",
                    lpv_propagation_iterations,
                    1,
                    16,
                    1,
                    "{}",
                    "Iterations per light update"
                );
                range!(
                    "Update interval",
                    lpv_update_interval_frames,
                    1,
                    120,
                    1,
                    "{} frames",
                    "Frames per propagation update"
                );
                toggle!("Bloom", bloom_enabled, "Soft glow around bright areas");
                range!(
                    "Bloom strength",
                    bloom_intensity,
                    0.,
                    2.,
                    0.05,
                    "{:.2}",
                    "Glow amount"
                );
                toggle!("Indirect draws", indirect, "Submit terrain in batches");
                toggle!(
                    "GPU culling",
                    gpu_culling,
                    "Filter indirect draws with a compute pass"
                );
                toggle!("Indirect shadows", shadow_indirect, "Batch shadow casters");
                toggle!("Wireframe", wireframe_enabled, "Inspect terrain triangles");
            }
            4 => {
                range!(
                    "Master volume",
                    master_volume,
                    0.,
                    1.,
                    0.05,
                    "{:.2}",
                    "All sounds"
                );
                range!(
                    "Effects",
                    effects_volume,
                    0.,
                    1.,
                    0.05,
                    "{:.2}",
                    "Movement and interaction"
                );
                range!(
                    "Ambience",
                    ambient_volume,
                    0.,
                    1.,
                    0.05,
                    "{:.2}",
                    "Environmental sound"
                );
                range!(
                    "Music",
                    music_volume,
                    0.,
                    1.,
                    0.05,
                    "{:.2}",
                    "Music channel"
                );
            }
            _ => {
                for &action in Action::ALL {
                    let dir = direction!();
                    if dir != 0 {
                        self.capture = Some((action, dir < 0));
                    }
                    let binding = self.bindings.get(action);
                    let title = action.name().replace('_', " ");
                    let pending = self.capture.is_some_and(|(a, _)| a == action);
                    let value = if pending {
                        "Press a key".to_owned()
                    } else if binding.alternate.is_some() {
                        format!(
                            "{} / {}",
                            button_name(binding.primary),
                            button_name(binding.alternate)
                        )
                    } else {
                        button_name(binding.primary)
                    };
                    let detail = if pending {
                        "Esc cancels, Backspace clears"
                    } else {
                        "− alternate    + primary"
                    };
                    row!(title, detail, value, false);
                }
            }
        }
        if change.is_some() {
            s.sanitize();
        }
        Ok(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maximum_scale_tracks_minimum_through_edits_and_reload() -> Result<()> {
        let presets = Presets::default();
        let mut draft = Preferences::new(&Settings::default(), &Bindings::default());
        let rows = draft.rows(&presets, None)?;
        let index = |title| rows.iter().position(|r| r.title == title).unwrap();
        let min = index("Minimum scale");
        let max = index("Maximum scale");
        for _ in 0..12 {
            draft.rows(&presets, Some((max, -1)))?;
        }
        let at_floor = draft.rows(&presets, None)?;
        assert_eq!(at_floor[max].value, "0.50×");
        assert!(at_floor[max].detail.ends_with("0.50–1"));
        let raised = draft.rows(&presets, Some((min, 1)))?;
        assert_eq!(raised[max].value, "0.55×");
        assert!(raised[max].detail.ends_with("0.55–1"));
        let blocked = draft.rows(&presets, Some((max, -1)))?;
        assert_eq!(blocked[max], raised[max]);
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("settings.json");
        draft.settings.save(&path)?;
        let mut reopened = Preferences::new(&Settings::load(&path)?, &Bindings::default());
        let loaded = reopened.rows(&presets, None)?;
        assert_eq!(loaded[min], raised[min]);
        assert_eq!(loaded[max], raised[max]);
        Ok(())
    }

    #[test]
    fn distance_can_cross_sixty_four_without_wrapping_at_the_numeric_limit() -> Result<()> {
        let mut draft = Preferences::new(&Settings::default(), &Bindings::default());
        draft.tab = 2;
        for (distance, expected) in [(64, 65), (i32::MAX, i32::MAX)] {
            draft.settings.render_distance = distance;
            draft.rows(&Presets::default(), Some((0, 1)))?;
            draft.settings.sanitize();
            assert_eq!(draft.settings.render_distance, expected);
        }
        Ok(())
    }

    #[test]
    fn light_profile_and_individual_settings_have_a_shared_source_of_truth() -> Result<()> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
        let presets = Presets::load(&root)?;
        let mut draft = Preferences::new(&Settings::default(), &Bindings::default());
        draft.tab = 3;
        let rows = draft.rows(&presets, None)?;
        let index = |title| rows.iter().position(|r| r.title == title).unwrap();
        let quality = index("Light volume quality");
        let grid = index("Propagation grid");
        let interval = index("Update interval");
        assert_eq!(rows[quality].value, "Balanced");
        let updated = draft.rows(&presets, Some((quality, 1)))?;
        assert_eq!(updated[quality].value, "Quality");
        assert_eq!(updated[grid].value, "64³");
        assert_eq!(updated[interval].value, "3 frames");
        draft.rows(&presets, Some((interval, 1)))?;
        assert_eq!(draft.rows(&presets, None)?[quality].value, "Custom");
        // The inspector also supports grid sizes between menu choices.
        draft.settings.lpv_grid_size = 40;
        assert_eq!(draft.rows(&presets, None)?[grid].value, "Custom");
        assert_eq!(draft.settings.lpv_grid_size, 40);
        draft.rows(&presets, Some((grid, -1)))?;
        assert_eq!(draft.settings.lpv_grid_size, 64);
        Ok(())
    }
}

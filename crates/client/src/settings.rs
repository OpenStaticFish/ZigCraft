//! Persistent settings and conversion to a per-frame graphics policy.
//! The flat JSON keys are shared with existing installations.
use crate::config_file::{read_json, write_json};
use anyhow::{Context, Result, ensure};
use glam::Vec2;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};
use zc_environment::weather::WeatherProfile;
use zc_renderer::Settings as RenderSettings;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub render_distance: i32,
    pub mouse_sensitivity: f32,
    pub vsync: bool,
    pub fov: f32,
    pub textures_enabled: bool,
    pub wireframe_enabled: bool,
    pub debug_shadows_active: bool,
    pub debug_shadow_cascade_index: bool,
    pub debug_shadow_caster_coverage: bool,
    pub debug_shadow_seam_diag: bool,
    pub shadow_sandbox_enabled: bool,
    pub shadow_beauty_enabled: bool,
    pub shadow_probe_enabled: bool,
    pub debug_direct_key_active: bool,
    pub debug_sky_fill_active: bool,
    pub debug_block_light_active: bool,
    pub debug_outdoor_factor_active: bool,
    pub debug_lpv_overlay_active: bool,
    pub debug_frustum_active: bool,
    pub debug_occlusion_active: bool,
    pub shadow_quality: u32,
    pub shadow_distance: f32,
    pub csm_split_lambda: f32,
    pub csm_overlap: f32,
    pub csm_max_caster_reach: f32,
    pub anisotropic_filtering: u8,
    pub msaa_samples: u8,
    pub taa_enabled: bool,
    pub taa_blend_factor: f32,
    pub taa_velocity_rejection: f32,
    pub ui_scale: f32,
    pub window_width: u32,
    pub window_height: u32,
    pub texture_pack: String,
    pub environment_map: String,
    pub pbr_enabled: bool,
    pub pbr_quality: u8,
    pub exposure: f32,
    pub saturation: f32,
    pub shadow_pcf_samples: u8,
    pub shadow_cascade_blend: bool,
    pub shadow_caster_distance: f32,
    pub volumetric_lighting_enabled: bool,
    pub volumetric_density: f32,
    pub volumetric_steps: u32,
    pub volumetric_scattering: f32,
    pub ssao_enabled: bool,
    pub geometry_prepass: bool,
    pub lpv_enabled: bool,
    pub lpv_quality_preset: u32,
    pub lpv_intensity: f32,
    pub lpv_cell_size: f32,
    pub lpv_grid_size: u32,
    pub lpv_propagation_iterations: u32,
    pub lpv_update_interval_frames: u32,
    pub fxaa_enabled: bool,
    pub bloom_enabled: bool,
    pub bloom_intensity: f32,
    pub vignette_enabled: bool,
    pub vignette_intensity: f32,
    pub film_grain_enabled: bool,
    pub film_grain_intensity: f32,
    pub max_texture_resolution: u32,
    pub water_quality: u8,
    pub clouds_enabled: bool,
    pub clouds_3d_enabled: bool,
    pub cloud_radius: u16,
    pub cloud_density: f32,
    pub cloud_height: f32,
    pub cloud_thickness: f32,
    pub cloud_speed_x: f32,
    pub cloud_speed_z: f32,
    pub dynamic_resolution_enabled: bool,
    pub dynamic_resolution_min_scale: f32,
    pub dynamic_resolution_max_scale: f32,
    pub target_fps: u32,
    pub dynamic_weather: bool,
    pub fog_enabled: bool,
    pub sky_enabled: bool,
    pub water_enabled: bool,
    pub fullscreen: bool,
    pub master_volume: f32,
    pub effects_volume: f32,
    pub ambient_volume: f32,
    pub music_volume: f32,
    pub indirect: bool,
    pub gpu_culling: bool,
    pub shadow_indirect: bool,
    pub atlas_mipmaps: bool,
    pub resolution_scale: f32,
    pub debug_channel: u8,
    #[serde(flatten)]
    pub extensions: BTreeMap<String, Value>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            render_distance: 15,
            mouse_sensitivity: 50.0,
            vsync: true,
            fov: 70.,
            textures_enabled: true,
            wireframe_enabled: false,
            debug_shadows_active: false,
            debug_shadow_cascade_index: false,
            debug_shadow_caster_coverage: false,
            debug_shadow_seam_diag: false,
            shadow_sandbox_enabled: true,
            shadow_beauty_enabled: true,
            shadow_probe_enabled: false,
            debug_direct_key_active: false,
            debug_sky_fill_active: false,
            debug_block_light_active: false,
            debug_outdoor_factor_active: false,
            debug_lpv_overlay_active: false,
            debug_frustum_active: false,
            debug_occlusion_active: false,
            shadow_quality: 2,
            shadow_distance: 250.0,
            csm_split_lambda: 0.75,
            csm_overlap: 0.1,
            csm_max_caster_reach: 500.,
            anisotropic_filtering: 16,
            msaa_samples: 4,
            taa_enabled: false,
            taa_blend_factor: 0.9,
            taa_velocity_rejection: 0.02,
            ui_scale: 1.0,
            window_width: 1920,
            window_height: 1080,
            texture_pack: "default".into(),
            environment_map: "default".into(),
            pbr_enabled: false,
            pbr_quality: 0,
            exposure: 1.0,
            saturation: 1.08,
            shadow_pcf_samples: 4,
            shadow_cascade_blend: true,
            shadow_caster_distance: 250.0,
            volumetric_lighting_enabled: false,
            volumetric_density: 0.05,
            volumetric_steps: 16,
            volumetric_scattering: 0.8,
            ssao_enabled: false,
            geometry_prepass: true,
            lpv_enabled: false,
            lpv_quality_preset: 1,
            lpv_intensity: 0.5,
            lpv_cell_size: 2.0,
            lpv_grid_size: 32,
            lpv_propagation_iterations: 3,
            lpv_update_interval_frames: 6,
            fxaa_enabled: true,
            bloom_enabled: false,
            bloom_intensity: 0.5,
            vignette_enabled: false,
            vignette_intensity: 0.3,
            film_grain_enabled: false,
            film_grain_intensity: 0.15,
            max_texture_resolution: 512,
            water_quality: 2,
            clouds_enabled: true,
            clouds_3d_enabled: true,
            cloud_radius: 25,
            cloud_density: 0.42,
            cloud_height: 192.0,
            cloud_thickness: 16.0,
            cloud_speed_x: 0.0,
            cloud_speed_z: -2.0,
            dynamic_resolution_enabled: false,
            dynamic_resolution_min_scale: 0.5,
            dynamic_resolution_max_scale: 1.0,
            target_fps: 60,
            dynamic_weather: false,
            fog_enabled: true,
            sky_enabled: true,
            water_enabled: true,
            fullscreen: false,
            master_volume: 0.8,
            effects_volume: 0.8,
            ambient_volume: 1.,
            music_volume: 0.5,
            indirect: false,
            gpu_culling: false,
            shadow_indirect: true,
            atlas_mipmaps: true,
            resolution_scale: 1.,
            debug_channel: 0,
            extensions: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Paths {
    pub graphics: PathBuf,
    pub bindings: PathBuf,
    pub saves: PathBuf,
}
impl Paths {
    /// Running with a supplied data root keeps all three locations isolated.
    pub fn discover(root: Option<&Path>) -> Self {
        if let Some(root) = root {
            return Self {
                graphics: root.join("config/settings.json"),
                bindings: root.join("data/settings.json"),
                saves: root.join("saves"),
            };
        }
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from("."));
        let data = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| home.join(".local/share"))
            .join("zigcraft");
        Self {
            graphics: home.join(".config/zigcraft/settings.json"),
            bindings: data.join("settings.json"),
            saves: home.join(".local/share/zigcraft/saves"),
        }
    }
}

#[derive(Default, Clone, Debug)]
pub struct Presets(Vec<Value>);

impl Presets {
    pub fn load(dir: &Path) -> Result<Self> {
        let mut values =
            read_json(&dir.join("config/presets.json"))?.context("missing graphics presets")?;
        let presets = values
            .as_array_mut()
            .context("graphics presets must be an array")?;
        for value in &*presets {
            ensure!(
                value
                    .get("name")
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.is_empty()),
                "preset missing name"
            );
        }
        Ok(Self(std::mem::take(presets)))
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.0.iter().filter_map(|p| p["name"].as_str())
    }

    pub fn apply(&self, settings: &mut Settings, name: &str) -> Result<()> {
        let entry = self
            .0
            .iter()
            .find(|p| {
                p["name"]
                    .as_str()
                    .is_some_and(|n| n.eq_ignore_ascii_case(name))
            })
            .with_context(|| format!("unknown graphics preset '{name}'"))?;
        let mut patch = serde_json::json!({
            "shadow_caster_distance":250., "taa_enabled":false, "taa_blend_factor":0.9, "taa_velocity_rejection":0.02,
            "lpv_enabled":false,"lpv_intensity":0.5,"lpv_cell_size":2.,
            "clouds_enabled":true,"clouds_3d_enabled":true,
        });
        let shadows = entry["shadows_enabled"].as_bool().unwrap_or(true);
        patch["shadow_sandbox_enabled"] = Value::Bool(shadows);
        patch["shadow_beauty_enabled"] = Value::Bool(shadows);
        let mut defaults = settings.clone();
        defaults.set_lpv_quality(
            entry["lpv_quality_preset"]
                .as_u64()
                .and_then(|v| u32::try_from(v).ok())
                .unwrap_or(1),
        );
        let mut base = serde_json::to_value(defaults)?;
        for (key, value) in patch
            .as_object()
            .unwrap()
            .iter()
            .chain(entry.as_object().unwrap())
        {
            if base.get(key).is_some() && !value.is_null() {
                base[key] = value.clone();
            }
        }
        let mut replacement: Settings = serde_json::from_value(base)?;
        replacement.sanitize();
        *settings = replacement;
        Ok(())
    }
}

impl Settings {
    // Keep the non-contiguous constants in lockstep with terrain.frag.
    pub(crate) const TERRAIN_VIEWS: [(u8, &'static str); 16] = [
        (0, "Shaded"),
        (1, "Shadow factor"),
        (2, "Cascade index"),
        (3, "Caster coverage"),
        (4, "Cascade seams"),
        (5, "Tile ID"),
        (6, "Texture color"),
        (7, "Direct key"),
        (8, "Sky fill"),
        (9, "Block light"),
        (10, "Outdoor factor"),
        (12, "Skylight"),
        (13, "Vertex AO"),
        (14, "LPV bounce"),
        (15, "SSAO visibility"),
        (16, "Block light on surface"),
    ];

    // Grid dimension, propagation passes, and frames between injections.
    const LPV_PROFILES: [(u32, u32, u32); 3] = [(16, 2, 8), (32, 3, 6), (64, 5, 3)];
    pub const LPV_NAMES: [&str; 3] = ["Fast", "Balanced", "Quality"];

    pub fn set_lpv_quality(&mut self, preset: u32) {
        self.lpv_quality_preset = if preset < Self::LPV_PROFILES.len() as u32 {
            preset
        } else {
            1
        };
        (
            self.lpv_grid_size,
            self.lpv_propagation_iterations,
            self.lpv_update_interval_frames,
        ) = Self::LPV_PROFILES[self.lpv_quality_preset as usize];
    }

    /// Hand-tuned settings have no matching profile.
    pub fn lpv_quality(&self) -> Option<usize> {
        let values = (
            self.lpv_grid_size,
            self.lpv_propagation_iterations,
            self.lpv_update_interval_frames,
        );
        Self::LPV_PROFILES.iter().position(|p| *p == values)
    }

    pub fn load(path: &Path) -> Result<Self> {
        let mut settings = match read_json(path)? {
            Some(value) => {
                let has_channel = value.get("debug_channel").is_some();
                // Files predating the unified debug channel stored stale LPV
                // parameters. The old game always derived all three at runtime.
                let import_lpv = !has_channel && value.get("lpv_quality_preset").is_some();
                let mut settings = serde_json::from_value::<Self>(value)?;
                if import_lpv {
                    settings.set_lpv_quality(settings.lpv_quality_preset);
                }
                // The original settings file allowed several toggles at once.
                // Resolve those in the same order as the shader selection did.
                if !has_channel {
                    settings.debug_channel = [
                        (settings.debug_direct_key_active, 7),
                        (settings.debug_sky_fill_active, 8),
                        (settings.debug_block_light_active, 9),
                        (settings.debug_outdoor_factor_active, 10),
                        (settings.debug_shadow_seam_diag, 4),
                        (settings.debug_shadow_caster_coverage, 3),
                        (settings.debug_shadow_cascade_index, 2),
                        (settings.debug_shadows_active, 1),
                    ]
                    .into_iter()
                    .find_map(|(enabled, id)| enabled.then_some(id))
                    .unwrap_or(0);
                }
                settings
            }
            None => Self::default(),
        };
        settings.sanitize();
        Ok(settings)
    }
    pub fn save(&self, path: &Path) -> Result<()> {
        write_json(path, self)
    }

    /// Keep the serialized legacy flags consistent with the single active view.
    pub fn set_debug_channel(&mut self, channel: u8) {
        self.debug_channel = channel.min(16);
        self.debug_shadows_active = channel == 1;
        self.debug_shadow_cascade_index = channel == 2;
        self.debug_shadow_caster_coverage = channel == 3;
        self.debug_shadow_seam_diag = channel == 4;
        self.debug_direct_key_active = channel == 7;
        self.debug_sky_fill_active = channel == 8;
        self.debug_block_light_active = channel == 9;
        self.debug_outdoor_factor_active = channel == 10;
    }

    pub fn sanitize(&mut self) {
        self.window_width = self.window_width.clamp(320, 16384);
        self.window_height = self.window_height.clamp(180, 16384);
        self.render_distance = self.render_distance.max(1);
        self.mouse_sensitivity = self.mouse_sensitivity.clamp(1., 200.);
        self.fov = self.fov.clamp(30., 120.);
        self.ui_scale = self.ui_scale.clamp(0.5, 2.);
        self.shadow_quality = self.shadow_quality.min(3);
        self.shadow_distance = self.shadow_distance.clamp(1., 4096.);
        self.shadow_caster_distance = self.shadow_caster_distance.clamp(1., 4096.);
        if !matches!(self.shadow_pcf_samples, 1 | 4 | 9 | 16) {
            self.shadow_pcf_samples = 4;
        }
        self.max_texture_resolution = self.max_texture_resolution.clamp(16, 512);
        if !matches!(self.msaa_samples, 1 | 2 | 4 | 8) {
            self.msaa_samples = 1;
        }
        self.anisotropic_filtering = self.anisotropic_filtering.clamp(1, 16);
        self.pbr_quality = self.pbr_quality.min(2);
        self.water_quality = self.water_quality.min(2);
        self.cloud_radius = self.cloud_radius.clamp(1, 128);
        self.cloud_density = self.cloud_density.clamp(0., 1.);
        self.cloud_thickness = self.cloud_thickness.clamp(0.1, 128.);
        self.cloud_height = self.cloud_height.clamp(1., 2048.);
        self.cloud_speed_x = self.cloud_speed_x.clamp(-128., 128.);
        self.cloud_speed_z = self.cloud_speed_z.clamp(-128., 128.);
        self.lpv_grid_size = self.lpv_grid_size.clamp(8, 64);
        self.lpv_cell_size = self.lpv_cell_size.clamp(0.25, 16.);
        self.lpv_propagation_iterations = self.lpv_propagation_iterations.clamp(1, 32);
        self.lpv_update_interval_frames = self.lpv_update_interval_frames.clamp(1, 120);
        self.lpv_quality_preset = self
            .lpv_quality()
            .map_or(self.lpv_quality_preset.min(2), |i| i as u32);
        self.taa_blend_factor = self.taa_blend_factor.clamp(0., 1.);
        self.taa_velocity_rejection = self.taa_velocity_rejection.clamp(0., 1.);
        self.volumetric_steps = self.volumetric_steps.clamp(1, 128);
        self.dynamic_resolution_min_scale = self.dynamic_resolution_min_scale.clamp(0.25, 1.);
        self.dynamic_resolution_max_scale = self
            .dynamic_resolution_max_scale
            .clamp(self.dynamic_resolution_min_scale, 1.);
        self.resolution_scale = self.resolution_scale.clamp(0.25, 1.);
        self.target_fps = self.target_fps.clamp(10, 500);
        self.set_debug_channel(self.debug_channel);
        self.csm_split_lambda = self.csm_split_lambda.clamp(0., 1.);
        self.csm_overlap = self.csm_overlap.clamp(0., 0.25);
        self.csm_max_caster_reach = self.csm_max_caster_reach.clamp(0., 4096.);
        self.master_volume = self.master_volume.clamp(0., 1.);
        self.effects_volume = self.effects_volume.clamp(0., 1.);
        self.music_volume = self.music_volume.clamp(0., 1.);
        self.ambient_volume = self.ambient_volume.clamp(0., 1.);
        self.exposure = self.exposure.clamp(0.01, 16.);
        self.saturation = self.saturation.clamp(0., 4.);
        self.bloom_intensity = self.bloom_intensity.clamp(0., 10.);
        self.vignette_intensity = self.vignette_intensity.clamp(0., 1.);
        self.film_grain_intensity = self.film_grain_intensity.clamp(0., 1.);
        self.volumetric_scattering = self.volumetric_scattering.clamp(-0.98, 0.98);
        self.volumetric_density = self.volumetric_density.clamp(0., 1.);
        self.lpv_intensity = self.lpv_intensity.clamp(0., 10.);
    }
    pub fn apply_safe_mode(&mut self) {
        self.shadow_probe_enabled = false;
        self.shadow_sandbox_enabled = false;
        self.shadow_beauty_enabled = false;
        self.volumetric_lighting_enabled = false;
        self.lpv_enabled = false;
        self.ssao_enabled = false;
        self.msaa_samples = 1;
        self.pbr_enabled = false;
        self.bloom_enabled = false;
        self.taa_enabled = false;
        self.indirect = false;
        self.gpu_culling = false;
        self.shadow_indirect = false;
        self.max_texture_resolution = self.max_texture_resolution.min(128);
        self.water_quality = 0;
    }
    pub fn lighting_fixture(&mut self) {
        self.atlas_mipmaps = false;
        self.window_width = 1920;
        self.window_height = 1080;
        self.render_distance = 4;
        self.fov = 70.;
        self.msaa_samples = 1;
        self.max_texture_resolution = 64;
        self.shadow_sandbox_enabled = true;
        self.shadow_beauty_enabled = true;
        self.shadow_quality = 2;
        self.shadow_distance = 120.;
        self.shadow_caster_distance = 120.;
        self.shadow_pcf_samples = 1;
        self.shadow_cascade_blend = false;
        self.clouds_enabled = false;
        self.pbr_enabled = false;
        self.volumetric_lighting_enabled = false;
        self.ssao_enabled = false;
        self.lpv_enabled = false;
        self.taa_enabled = false;
        self.fxaa_enabled = false;
        self.bloom_enabled = false;
        self.vignette_enabled = false;
        self.film_grain_enabled = false;
    }
    pub fn weather(&self) -> WeatherProfile {
        WeatherProfile {
            wind: Vec2::new(self.cloud_speed_x, self.cloud_speed_z),
            coverage: self.cloud_density,
            dynamic: self.dynamic_weather,
        }
    }
    pub fn render(&self, has_materials: bool) -> RenderSettings {
        RenderSettings {
            sky: self.sky_enabled,
            fog: self.fog_enabled,
            textures: self.textures_enabled,
            clouds: self.clouds_enabled,
            water: self.water_enabled,
            reflections: self.water_quality > 0,
            wireframe: self.wireframe_enabled,
            shadows: self.shadow_sandbox_enabled,
            shadow_resolution: [1024, 1536, 2048, 4096][self.shadow_quality.min(3) as usize],
            shadow_distance: self.shadow_distance,
            csm_split_lambda: self.csm_split_lambda,
            csm_overlap: self.csm_overlap,
            csm_max_caster_reach: self.csm_max_caster_reach,
            shadow_caster_distance: self.shadow_caster_distance,
            shadow_pcf_samples: self.shadow_pcf_samples,
            shadow_cascade_blend: self.shadow_cascade_blend,
            shadow_strength: if self.shadow_beauty_enabled {
                RenderSettings::default().shadow_strength
            } else {
                0.
            },
            geometry_prepass: self.geometry_prepass,
            ssao: self.ssao_enabled,
            pbr: self.pbr_enabled && has_materials,
            pbr_quality: self.pbr_quality,
            exposure: self.exposure,
            saturation: self.saturation,
            volumetric: self.volumetric_lighting_enabled,
            volumetric_density: self.volumetric_density,
            volumetric_steps: self.volumetric_steps,
            volumetric_scattering: self.volumetric_scattering,
            lpv: self.lpv_enabled,
            lpv_grid_size: self.lpv_grid_size,
            lpv_cell_size: self.lpv_cell_size,
            lpv_intensity: self.lpv_intensity,
            lpv_iterations: self.lpv_propagation_iterations,
            lpv_update_interval_frames: self.lpv_update_interval_frames,
            msaa_samples: self.msaa_samples,
            resolution_scale: self.resolution_scale,
            dynamic_resolution_enabled: self.dynamic_resolution_enabled,
            dynamic_resolution_min_scale: self.dynamic_resolution_min_scale,
            dynamic_resolution_max_scale: self.dynamic_resolution_max_scale,
            target_fps: self.target_fps,
            taa: self.taa_enabled,
            taa_blend_factor: self.taa_blend_factor,
            taa_velocity_rejection: self.taa_velocity_rejection,
            anisotropic_filtering: self.anisotropic_filtering,
            atlas_mipmaps: self.atlas_mipmaps,
            // The pass graph gives active TAA priority. Retain the user's
            // fallback if the geometry prepass is unavailable.
            fxaa: self.fxaa_enabled,
            bloom: self.bloom_enabled,
            bloom_intensity: self.bloom_intensity,
            vignette: if self.vignette_enabled {
                self.vignette_intensity
            } else {
                0.
            },
            film_grain: if self.film_grain_enabled {
                self.film_grain_intensity
            } else {
                0.
            },
            debug_channel: self.debug_channel,
            indirect: self.indirect,
            gpu_culling: self.gpu_culling,
            shadow_indirect: self.shadow_indirect,
            ..RenderSettings::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn saved_sampling_choices_survive_temporal_aa_and_prepass_changes() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("graphics.json");
        let mut settings = Settings {
            atlas_mipmaps: false,
            resolution_scale: 0.75,
            taa_enabled: true,
            fxaa_enabled: true,
            ..Default::default()
        };
        settings.save(&path)?;
        settings = Settings::load(&path)?;
        assert!(settings.render(false).taa_active());
        settings.geometry_prepass = false;
        let render = settings.render(false);
        assert!(!render.taa_active() && render.fxaa);
        assert!(!render.atlas_mipmaps);
        assert_eq!(render.resolution_scale, 0.75);
        settings.fxaa_enabled = false;
        assert!(!settings.render(false).fxaa);
        Ok(())
    }
    #[test]
    fn legacy_debug_flags_respect_priority_and_a_saved_off_selection() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("graphics.json");
        let mut data = serde_json::json!({
            "debug_shadow_seam_diag": true,
            "debug_sky_fill_active": true,
            "debug_block_light_active": true,
        });
        write_json(&path, &data)?;
        let mut settings = Settings::load(&path)?;
        assert_eq!(settings.render(false).debug_channel, 8);
        assert!(settings.debug_sky_fill_active);
        assert!(!settings.debug_block_light_active && !settings.debug_shadow_seam_diag);
        settings.set_debug_channel(3);
        assert!(settings.debug_shadow_caster_coverage && !settings.debug_sky_fill_active);
        settings.save(&path)?;
        assert_eq!(Settings::load(&path)?, settings);
        data["debug_channel"] = 0.into();
        write_json(&path, &data)?;
        let settings = Settings::load(&path)?;
        assert_eq!(settings.render(false).debug_channel, 0);
        assert!(!settings.debug_sky_fill_active);
        Ok(())
    }
    #[test]
    fn settings_legacy_load_save_extensions_and_invalid_values() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::discover(Some(dir.path()));
        assert_ne!(paths.graphics, paths.bindings);
        write_json(&paths.graphics,&serde_json::json!({"max_texture_resolution":128,"render_distance":-1,"future":52,"texture_pack":"custom"})).unwrap();
        let settings = Settings::load(&paths.graphics).unwrap();
        assert_eq!(settings.render_distance, 1);
        assert_eq!(settings.texture_pack, "custom");
        settings.save(&paths.graphics).unwrap();
        assert_eq!(Settings::load(&paths.graphics).unwrap(), settings);
        assert_eq!(settings.extensions["future"], 52);
    }
    #[test]
    fn legacy_light_profiles_override_stale_values_and_preserve_later_custom_edits() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("graphics.json");
        for (index, grid, passes, interval) in
            [(0, 16, 2, 8), (1, 32, 3, 6), (2, 64, 5, 3), (99, 32, 3, 6)]
        {
            write_json(
                &path,
                &serde_json::json!({
                    "lpv_quality_preset":index, "lpv_grid_size":8, "lpv_propagation_iterations":1, "lpv_update_interval_frames":2
                }),
            )?;
            let mut s = Settings::load(&path)?;
            let render = s.render(false);
            assert_eq!(
                (
                    render.lpv_grid_size,
                    render.lpv_iterations,
                    render.lpv_update_interval_frames
                ),
                (grid, passes, interval)
            );
            assert_eq!(s.lpv_quality(), Some(s.lpv_quality_preset as usize));
            s.lpv_update_interval_frames = 7;
            assert_eq!(s.lpv_quality(), None);
            s.save(&path)?;
            assert_eq!(Settings::load(&path)?, s);
        }
        Ok(())
    }
    #[test]
    fn presets_restore_optional_fields_and_leave_ui_settings_intact() {
        let presets = Presets::load(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../assets")
                .as_path(),
        )
        .unwrap();
        let mut s = Settings {
            ui_scale: 1.5,
            ..Default::default()
        };
        for name in presets.names() {
            presets.apply(&mut s, name).unwrap();
            assert_eq!(s.atlas_mipmaps, !name.eq_ignore_ascii_case("low"));
            assert_eq!(
                s.render(false).reflections,
                !name.eq_ignore_ascii_case("low")
            );
        }
        s.set_lpv_quality(2);
        presets.apply(&mut s, "low").unwrap();
        assert_eq!(s.lpv_quality(), Some(1));
        assert!(!s.clouds_enabled && !s.shadow_sandbox_enabled);
        assert_eq!(s.render_distance, 6);
        presets.apply(&mut s, "medium").unwrap();
        assert!(s.clouds_enabled && s.shadow_beauty_enabled);
        assert_eq!(s.ui_scale, 1.5);
        assert!(!s.vsync);
        assert!(presets.apply(&mut s, "unknown").is_err());
    }
}

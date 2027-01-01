use anyhow::{Context, Result, ensure};
use clap::Parser;
use std::path::PathBuf;
use zc_client::{Paths, Presets, Settings};
use zc_voxel::GeneratorId;
use zc_world::WorldConfig;
use zc_world_store::Level;
use zc_worldgen::{GeneratorOptions, ShadowVariant, parse_seed};

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum Ui {
    Immediate,
    Rmlui,
}

#[derive(Debug, clap::Subcommand)]
pub enum Mode {
    /// Measure a deterministic headless workload. Saves are disabled.
    Benchmark(crate::benchmark::Workload),
}
#[derive(Debug, Parser)]
#[command(version, about = "Craftination voxel game and Vulkan diagnostics")]
pub struct Options {
    #[command(subcommand)]
    pub mode: Option<Mode>,
    /// Choose the menu frontend. RmlUi needs the optional rmlui feature.
    #[arg(long, value_enum, default_value = "immediate", env = "ZIGCRAFT_UI")]
    pub ui: Ui,
    /// Open a generator directly (normal, flat, test, overworld-v2 or continents).
    #[arg(long, alias = "world")]
    pub auto_world: Option<String>,
    #[arg(long, alias = "preset")]
    pub auto_preset: Option<String>,
    /// Unsigned decimal or arbitrary text.
    #[arg(long)]
    pub seed: Option<String>,
    /// Select an existing world directory or create one for a direct launch.
    #[arg(long, env = "ZIGCRAFT_SAVE_DIR")]
    pub save_dir: Option<PathBuf>,
    /// Root containing settings and world library. Useful for isolated runs.
    #[arg(long, env = "ZIGCRAFT_DATA_DIR")]
    pub data_dir: Option<PathBuf>,
    #[arg(long, env = "ZIGCRAFT_ASSETS")]
    pub assets: Option<PathBuf>,
    /// Resolve resources and decode the selected pack without opening a device.
    #[arg(long)]
    pub check_assets: bool,
    #[arg(long)]
    pub texture_pack: Option<String>,
    #[arg(long)]
    pub environment_map: Option<String>,
    #[arg(long)]
    pub width: Option<u32>,
    #[arg(long)]
    pub height: Option<u32>,
    /// Scale the interface independently of physical display density.
    #[arg(long)]
    pub ui_scale: Option<f32>,
    #[arg(long)]
    pub render_distance: Option<i32>,
    /// Resident CPU terrain budget in MiB, independent of the GPU mesh budget.
    #[arg(long, env = "ZIGCRAFT_WORLD_BUDGET_MB", value_parser = clap::value_parser!(u16).range(1..))]
    pub world_budget_mb: Option<u16>,
    #[arg(long)]
    pub workers: Option<usize>,
    /// Mesh storage limit in MiB. Low and medium benchmarks default to 96, other runs to 512.
    #[arg(long, env = "ZIGCRAFT_VERTEX_CAPACITY_MB", value_parser = clap::value_parser!(u64).range(1..))]
    pub mesh_budget_mb: Option<u64>,
    #[arg(long)]
    pub monitor_index: Option<usize>,
    #[arg(long)]
    pub monitor_name: Option<String>,
    #[arg(long)]
    pub window_video_driver: Option<String>,
    #[arg(long)]
    pub window_no_focus: bool,
    #[arg(long)]
    pub hidden: bool,
    #[arg(long)]
    pub fullscreen: bool,
    /// Use offscreen rendering. Combine with --window to initialize SDL video.
    #[arg(long)]
    pub skip_present: bool,
    #[arg(long)]
    pub window: bool,
    #[arg(long)]
    pub validation: bool,
    #[arg(long)]
    pub no_audio: bool,
    #[arg(long)]
    pub no_hud: bool,
    #[arg(long)]
    pub safe_mode: bool,
    #[arg(long)]
    pub safe_render: bool,
    #[arg(long)]
    pub skip_world_update: bool,
    #[arg(long)]
    pub dynamic_weather: bool,
    #[arg(long)]
    pub no_clouds: bool,
    #[arg(long)]
    pub chunk_debug_mode: bool,
    #[arg(long, value_delimiter = ',')]
    pub chunk_debug_enable: Vec<String>,
    #[arg(long)]
    pub shadow_test_scene: bool,
    /// Reproduce the archived projection and direct shadow draws for comparisons.
    #[arg(long, requires = "skip_present")]
    pub legacy_lighting: bool,
    #[arg(long, alias = "scene")]
    pub shadow_test_variant: Option<String>,
    #[arg(long, env = "ZIGCRAFT_DEBUG_SHADER")]
    pub debug_shader: Option<u8>,
    #[arg(long)]
    pub smoke_test: bool,
    #[arg(long, env = "ZIGCRAFT_SMOKE_FRAMES")]
    pub frames: Option<u64>,
    #[arg(long, default_value_t = 0)]
    pub startup_diagnostic_seconds: u64,
    #[arg(long)]
    pub screenshot_path: Option<PathBuf>,
    #[arg(long, default_value_t = 120)]
    pub screenshot_frame: u64,
    #[arg(long, default_value_t = 0)]
    pub screenshot_delay_seconds: u64,
    /// Resolve streaming and upload the entire resident scene before rendering.
    #[arg(long)]
    pub settle: bool,
    /// Run a deterministic input recording and check block and mesh assertions.
    #[arg(long)]
    pub replay: Option<PathBuf>,
    /// Play recorded menu and HUD input in a fresh temporary world library.
    /// Runs offscreen unless --window is specified.
    #[arg(long)]
    pub ui_replay: Option<PathBuf>,
    #[arg(long, default_value = "screenshots/replay")]
    pub replay_output: PathBuf,
    /// Use stock settings, ignoring persisted user preferences.
    #[arg(long)]
    pub defaults: bool,
    /// Override the default logs/craftination.log text file.
    #[arg(long, env = "ZIGCRAFT_LOG_FILE")]
    pub log_file: Option<PathBuf>,
    /// Directory for local, metadata-only crash reports.
    #[arg(long, env = "ZIGCRAFT_MINIDUMP_DIR")]
    pub minidump_dir: Option<PathBuf>,
}

pub fn enabled(key: &str) -> bool {
    std::env::var(key).is_ok_and(|s| {
        !matches!(
            s.to_ascii_lowercase().as_str(),
            "" | "0" | "false" | "no" | "off"
        )
    })
}

impl Options {
    pub fn world_budget_bytes(&self) -> Result<usize> {
        match self.world_budget_mb {
            Some(mib) => usize::from(mib)
                .checked_mul(1 << 20)
                .context("world budget exceeds this platform's address space"),
            None => Ok(WorldConfig::default().memory_budget_bytes),
        }
    }

    pub fn mesh_budget(&self) -> u64 {
        self.mesh_budget_mb.unwrap_or_else(|| {
            use zc_benchmark::Preset;
            match &self.mode {
                Some(Mode::Benchmark(w)) if matches!(w.preset, Preset::Low | Preset::Medium) => 96,
                _ => 512,
            }
        })
    }

    pub fn fixture(&self) -> Option<&str> {
        self.shadow_test_variant
            .as_deref()
            .or(self.shadow_test_scene.then_some("cave-entrance"))
    }

    pub fn settings(&self, paths: &Paths, presets: &Presets) -> Result<Settings> {
        let mut settings = if self.defaults || self.fixture().is_some() || self.replay.is_some() {
            Settings::default()
        } else {
            Settings::load(&paths.graphics).unwrap_or_else(|err| {
                tracing::warn!("using default graphics settings: {err:#}");
                Settings::default()
            })
        };
        if let Some(preset) = &self.auto_preset {
            presets.apply(&mut settings, preset)?;
        }
        if self.fixture().is_some() {
            settings.lighting_fixture();
        }
        if let Some(width) = self.width {
            settings.window_width = width;
        }
        if let Some(height) = self.height {
            settings.window_height = height;
        }
        if let Some(scale) = self.ui_scale {
            ensure!(
                (0.5..=2.0).contains(&scale),
                "UI scale must be between 0.5 and 2"
            );
            settings.ui_scale = scale;
        }
        if let Some(distance) = self.render_distance {
            ensure!(distance > 0, "render distance must be positive");
            settings.render_distance = distance;
        }
        settings.fullscreen |= self.fullscreen;
        if let Some(name) = &self.texture_pack {
            settings.texture_pack.clone_from(name);
        }
        if let Some(name) = &self.environment_map {
            settings.environment_map.clone_from(name);
        }
        if let Some(channel) = self.debug_shader {
            settings.set_debug_channel(channel);
        }
        if self.safe_mode || enabled("ZIGCRAFT_SAFE_MODE") {
            settings.apply_safe_mode();
        }
        settings.dynamic_weather |= self.dynamic_weather;
        settings.clouds_enabled &= !self.no_clouds;
        settings.water_enabled &=
            !enabled("ZIGCRAFT_DISABLE_WATER") && self.restored(&["water", "waterrender"]);
        settings.shadow_sandbox_enabled &= !enabled("ZIGCRAFT_DISABLE_SHADOWS");
        settings.ssao_enabled &=
            !enabled("ZIGCRAFT_DISABLE_SSAO") && !enabled("ZIGCRAFT_DISABLE_GPASS");
        settings.geometry_prepass &= !enabled("ZIGCRAFT_DISABLE_GPASS");
        settings.bloom_enabled &= !enabled("ZIGCRAFT_DISABLE_BLOOM");
        settings.taa_enabled &= !enabled("ZIGCRAFT_DISABLE_TAA");
        settings.fxaa_enabled &= !enabled("ZIGCRAFT_DISABLE_FXAA");
        if enabled("ZIGCRAFT_ENABLE_GPU_CULLING") {
            settings.gpu_culling = true;
            settings.indirect = true;
        }
        // The archived reference used direct draws. Multiplying the model
        // matrix on the GPU instead can shift low-sun shadow edge pixels.
        if self.legacy_lighting {
            settings.shadow_indirect = false;
        }
        if std::env::var_os("ZIGCRAFT_ENABLE_SHADOW_MDI").is_some() {
            settings.shadow_indirect = enabled("ZIGCRAFT_ENABLE_SHADOW_MDI");
        }
        if enabled("ZIGCRAFT_FORCE_MDI_FALLBACK") {
            settings.indirect = false;
            settings.shadow_indirect = false;
            settings.gpu_culling = false;
        }
        for (name, field) in [
            ("ZIGCRAFT_CSM_SPLIT_LAMBDA", &mut settings.csm_split_lambda),
            ("ZIGCRAFT_CSM_OVERLAP", &mut settings.csm_overlap),
            (
                "ZIGCRAFT_CSM_MAX_CASTER_REACH",
                &mut settings.csm_max_caster_reach,
            ),
        ] {
            if let Ok(text) = std::env::var(name) {
                if let Ok(n) = text.trim().parse::<f32>()
                    && n.is_finite()
                {
                    *field = n;
                } else {
                    tracing::warn!(name, "invalid cascade override ignored");
                }
            }
        }
        settings.sanitize();
        Ok(settings)
    }

    fn restored(&self, features: &[&str]) -> bool {
        !self.chunk_debug_mode
            || self.chunk_debug_enable.iter().any(|flag| {
                features
                    .iter()
                    .any(|feature| flag.trim().eq_ignore_ascii_case(feature))
            })
    }

    pub fn direct(&self) -> bool {
        self.auto_world.is_some()
            || self.fixture().is_some()
            || self.save_dir.is_some()
            || self.smoke_test
            || self.replay.is_some()
            || self.startup_diagnostic_seconds > 0
    }

    pub fn worker_count(&self) -> usize {
        let value = |name| std::env::var(name).ok()?.parse::<usize>().ok();
        let generation = value("ZIGCRAFT_GEN_WORKERS");
        let meshing = value("ZIGCRAFT_MESH_WORKERS");
        self.workers
            .or_else(|| match (generation, meshing) {
                (None, None) => None,
                (a, b) => Some(a.unwrap_or_default().saturating_add(b.unwrap_or_default())),
            })
            .unwrap_or_else(|| WorldConfig::default().workers)
            .clamp(1, 32)
    }

    pub fn config(&self, settings: &Settings) -> Result<WorldConfig> {
        let generator = if self.fixture().is_some() {
            Some(GeneratorId::ShadowTest)
        } else {
            self.auto_world
                .as_deref()
                .map(|s| GeneratorId::parse(s).with_context(|| format!("unknown generator '{s}'")))
                .transpose()?
        };
        let mut config = WorldConfig {
            seed: self.seed.as_deref().map(parse_seed).unwrap_or(12345),
            generator: generator.unwrap_or(GeneratorId::Overworld),
            render_distance: settings.render_distance,
            memory_budget_bytes: self.world_budget_bytes()?,
            save_dir: self.save_dir.clone(),
            options: GeneratorOptions {
                water: self.restored(&["water", "watergen"]),
                caves: self.restored(&["caves"]),
                decorations: self.restored(&["decorations"]),
                shadow_variant: if matches!(self.fixture(), Some("dug-cave" | "dug")) {
                    ShadowVariant::DugCave
                } else {
                    ShadowVariant::Bend
                },
            },
            ..Default::default()
        };
        config.workers = self.worker_count();
        if let Some(dir) = &config.save_dir
            && dir.join("level.dat").try_exists()?
        {
            let level = Level::read(dir)?;
            ensure!(
                generator.is_none_or(|g| g == level.generator),
                "generator does not match selected save"
            );
            ensure!(
                self.seed.is_none() || config.seed == level.seed,
                "seed does not match selected save"
            );
            config.name = level.name;
            config.generator = level.generator;
            config.seed = level.seed;
        }
        Ok(config)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reference_capture_uses_direct_shadows_unless_explicitly_overridden() -> Result<()> {
        let args = Options::try_parse_from([
            "craftination",
            "--skip-present",
            "--legacy-lighting",
            "--scene",
            "low-sun",
        ])?;
        let settings = args.settings(&Paths::discover(None), &Presets::default())?;
        assert_eq!(
            settings.shadow_indirect,
            enabled("ZIGCRAFT_ENABLE_SHADOW_MDI") && !enabled("ZIGCRAFT_FORCE_MDI_FALLBACK")
        );
        Ok(())
    }

    #[test]
    fn requested_distance_and_cpu_budget_are_independent_of_gpu_storage() -> Result<()> {
        let paths = Paths::discover(None);
        let mut args = Options::try_parse_from([
            "craftination",
            "--defaults",
            "--render-distance",
            "96",
            "--world-budget-mb",
            "2048",
            "--mesh-budget-mb",
            "1024",
        ])?;
        let settings = args.settings(&paths, &Presets::default())?;
        let config = args.config(&settings)?;
        assert_eq!(config.render_distance, 96);
        assert_eq!(config.memory_budget_bytes, 2048 << 20);
        assert_eq!(args.mesh_budget(), 1024);
        args.render_distance = Some(0);
        assert!(args.settings(&paths, &Presets::default()).is_err());
        Ok(())
    }

    #[test]
    fn explicit_mesh_budget_applies_to_every_preset_without_affecting_defaults() -> Result<()> {
        for (name, default) in [
            ("low", 96),
            ("medium", 96),
            ("high", 512),
            ("ultra", 512),
            ("extreme", 512),
        ] {
            let mut args = Options::try_parse_from([
                "craftination",
                "--mesh-budget-mb",
                "1024",
                "benchmark",
                "--preset",
                name,
            ])?;
            args.prepare_workload()?;
            assert_eq!(args.mesh_budget(), 1024);
            args.mesh_budget_mb = None;
            assert_eq!(args.mesh_budget(), default);
        }
        assert!(Options::try_parse_from(["craftination", "--mesh-budget-mb", "0"]).is_err());
        Ok(())
    }

    #[test]
    fn chunk_debug_switches_render_and_generate_separately() {
        let args = Options::parse_from([
            "craftination",
            "--chunk-debug-mode",
            "--chunk-debug-enable=watergen,caves",
            "--defaults",
        ]);
        let settings = args
            .settings(&Paths::discover(None), &Presets::default())
            .unwrap();
        let config = args.config(&settings).unwrap();
        assert!(!settings.water_enabled);
        assert!(config.options.water && config.options.caves);
        assert!(!config.options.decorations);
    }
}

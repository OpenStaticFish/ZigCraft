//! Native application host. The simulation and rendering policy live in the
//! workspace libraries so the same code runs interactively and in recordings.
#![forbid(unsafe_code)]
mod benchmark;
mod capture;
mod diagnostics;
mod interactive;
mod options;
mod preferences;
mod replay;
mod ui_replay;

use anyhow::{Context, Result, ensure};
use clap::Parser;
use options::Options;
use zc_assets::Assets;
use zc_client::{Materials, Paths, Play, Presets, Scene, Settings};
use zc_platform::{Platform, WindowOptions};
use zc_renderer::Renderer;
use zc_vulkan::{Vulkan, VulkanOptions};

fn main() -> Result<()> {
    let mut args = Options::parse();
    args.prepare_workload()?;
    let _isolated = ui_replay::isolate(&mut args)?;
    diagnostics::init(&args)?;
    let result = launch(args);
    if let Err(error) = &result {
        tracing::error!("{error:#}");
    }
    result
}

fn launch(mut args: Options) -> Result<()> {
    let paths = Paths::discover(args.data_dir.as_deref());
    let assets = Assets::discover(args.assets.as_deref())?;
    let presets = Presets::load(assets.path())?;
    if args.check_assets {
        args.defaults = true;
        let settings = args.settings(&paths, &presets)?;
        return check_assets(&assets, &presets, &settings);
    }
    let settings = args.settings(&paths, &presets)?;
    let mut host = Host::open(&args, settings, &assets)?;
    let result = host.run(&args, &assets, &paths, &presets);
    host.renderer.wait_idle()?;
    let errors = host.renderer.backend().validation_errors();
    ensure!(errors == 0, "Vulkan reported {errors} validation errors");
    result
}

fn check_assets(assets: &Assets, presets: &Presets, settings: &Settings) -> Result<()> {
    let font = std::fs::read(assets.path().join("fonts/Inter-Regular.ttf"))?;
    ensure!(
        font.starts_with(&[0, 1, 0, 0]) || font.starts_with(b"OTTO"),
        "invalid interface font"
    );
    let mut count = 0;
    for name in presets.names() {
        presets.apply(&mut Settings::default(), name)?;
        count += 1;
    }
    ensure!(count > 0, "missing quality presets");
    let atlas = assets.atlas(
        &settings.texture_pack,
        settings.max_texture_resolution.min(64),
    )?;
    if settings.environment_map != "default" {
        assets.environment(&settings.environment_map)?;
    }
    #[cfg(feature = "rmlui")]
    for document in [
        "home.rml",
        "paused.rml",
        "create_world.rml",
        "world_library.rml",
        "settings.rml",
        "environment.rml",
        "resource_packs.rml",
        "menu.rcss",
        "home.rcss",
    ] {
        let file = assets.path().join("ui/rmlui").join(document);
        ensure!(
            file.metadata()
                .with_context(|| file.display().to_string())?
                .len()
                != 0,
            "empty RmlUi asset {document}"
        );
    }
    println!(
        "{}",
        serde_json::json!({
            "assets":assets.path(),"presets":count,"font_bytes":font.len(),
            "texture_pack":settings.texture_pack,"loaded_tiles":atlas.loaded,
            "fallback_tiles":atlas.fallback,"rmlui":cfg!(feature="rmlui")
        })
    );
    Ok(())
}

/// Declaration order matters. Window and SDL outlive the Vulkan surface.
struct Host {
    renderer: Renderer<Vulkan>,
    platform: Platform,
    settings: Settings,
    materials: Materials,
}

impl Host {
    fn open(args: &Options, settings: Settings, assets: &Assets) -> Result<Self> {
        let options = WindowOptions {
            width: settings.window_width,
            height: settings.window_height,
            fullscreen: settings.fullscreen,
            no_focus: args.window_no_focus,
            hidden: args.hidden,
            monitor_index: args.monitor_index,
            monitor_name: args.monitor_name.clone(),
            video_driver: args.window_video_driver.clone(),
        };
        let show_window = !args.skip_present || args.window;
        let platform = Platform::new(
            show_window.then_some(&options),
            show_window && !args.no_audio,
        )?;
        let (width, height) = platform.size().unwrap_or((options.width, options.height));
        let backend = Vulkan::new(
            platform.window.as_ref(),
            VulkanOptions {
                width,
                height,
                skip_present: args.skip_present,
                validation: args.validation,
                disable_sample_shading: false,
                vsync: settings.vsync,
                mesh_budget: args
                    .mesh_budget()
                    .checked_mul(1024 * 1024)
                    .context("vertex budget overflow")?,
            },
        )?;
        let mut renderer = Renderer::new(backend);
        tracing::info!(
            adapter = renderer.capabilities().device,
            width,
            height,
            "Vulkan initialized"
        );
        let materials = Materials::upload(&mut renderer, assets, &settings)?;
        Ok(Self {
            renderer,
            platform,
            settings,
            materials,
        })
    }

    fn run(
        &mut self,
        args: &Options,
        assets: &Assets,
        paths: &Paths,
        presets: &Presets,
    ) -> Result<()> {
        let config = if args.direct() {
            args.config(&self.settings)?
        } else {
            interactive::preview_config(args, &self.settings)
        };
        tracing::info!(seed=config.seed,generator=%config.generator,distance=config.render_distance,"opening world");
        let mut play = Play::open(config, &self.settings, self.materials.tiles, args.fixture())?;
        let mut scene = Scene::new();
        let result = if let Some(options::Mode::Benchmark(w)) = &args.mode {
            benchmark::run(self, &mut play, &mut scene, args, w)
        } else if let Some(src) = &args.replay {
            replay::run(
                &mut self.renderer,
                &mut play,
                &mut scene,
                &self.materials,
                &self.settings,
                src,
                &args.replay_output,
            )
        } else {
            interactive::run(args, self, &mut play, &mut scene, assets, paths, presets)
        };
        play.prepare_close().context("flush edited chunks")?;
        scene.clear(&mut self.renderer);
        result
    }
}

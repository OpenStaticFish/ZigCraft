//! Optional Dear ImGui diagnostics. The host owns hotkeys, persistence, cursor
//! capture and presentation. A readout alone never consumes gameplay input.
mod bridge;
mod panels;
mod spatial;
mod timings;
mod world;

use crate::{Play, Settings};
use anyhow::{Result, anyhow};
use imgui::{BackendFlags, ConfigFlags};
use std::sync::{Mutex, MutexGuard, TryLockError};
use zc_platform::InputFrame;
use zc_renderer::{Backend, Renderer, Stats, TextureId, Ui, UiVertex};

pub struct Inspection<'a> {
    pub input: &'a InputFrame,
    /// Wall-clock interval since the preceding game frame, in seconds.
    pub seconds: f64,
    pub stats: &'a Stats,
    pub tiles: &'a zc_meshing::Tiles,
    pub play: &'a mut Play,
    pub settings: &'a mut Settings,
    pub fps: bool,
    pub timings: bool,
    pub block: bool,
    pub chunks: bool,
    pub interactive: bool,
    /// Framebuffer pixels per logical UI point.
    pub scale: f32,
}

/// The readout flags include any changes made in the interactive window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Capture {
    pub keyboard: bool,
    pub mouse: bool,
    pub text: bool,
    pub close: bool,
    pub settings_changed: bool,
    pub preview: Option<u8>,
    pub fps: bool,
    pub timings: bool,
    pub block: bool,
    pub chunks: bool,
}

// imgui-rs stores its current context process-wide. Claim ownership before
// constructing even a suspended context so another thread cannot switch it.
static GLOBAL: Mutex<()> = Mutex::new(());

pub struct Inspector {
    context: imgui::Context,
    font_scale: u8,
    capture: Capture,
    scratch: Vec<UiVertex>,
    panels: panels::Panels,
    _exclusive: MutexGuard<'static, ()>,
}

impl Inspector {
    pub fn new() -> Result<Self> {
        let exclusive = match GLOBAL.try_lock() {
            Ok(guard) => guard,
            Err(TryLockError::Poisoned(error)) => error.into_inner(),
            Err(TryLockError::WouldBlock) => return Err(anyhow!("an inspector is already active")),
        };
        let mut context = imgui::SuspendedContext::create()
            .activate()
            .map_err(|_| anyhow!("a Dear ImGui context is already active"))?;
        context.set_ini_filename(None);
        context.set_log_filename(None);
        let io = context.io_mut();
        io.backend_flags |= BackendFlags::RENDERER_HAS_VTX_OFFSET | BackendFlags::HAS_GAMEPAD;
        io.config_flags |= ConfigFlags::NAV_ENABLE_KEYBOARD | ConfigFlags::NAV_ENABLE_GAMEPAD;
        let style = context.style_mut();
        style.window_rounding = 6.;
        style.frame_rounding = 3.;
        style.window_padding = [12., 10.];
        style.frame_padding = [5., 4.];
        Ok(Self {
            context,
            font_scale: 0,
            capture: Capture::default(),
            scratch: Vec::new(),
            panels: panels::Panels::default(),
            _exclusive: exclusive,
        })
    }

    pub fn capture(&self) -> Capture {
        self.capture
    }

    /// Sample the current scene before borrowing its UI for rendering. The
    /// LPV inspector retains one horizontal slice, never the whole volume.
    pub fn observe(&mut self, scene: &zc_renderer::Frame) {
        self.panels.spatial.observe(scene);
        self.capture.preview = scene.settings.shadow_map_preview;
    }

    /// Call when the frustum hotkey turns on, even if no diagnostics were
    /// drawn in between. The next rendered view becomes the frozen reference.
    pub fn reset_frustum(&mut self) {
        self.panels.spatial.reset_frustum();
    }

    pub fn render<B: Backend>(
        &mut self,
        renderer: &mut Renderer<B>,
        output: &mut Ui,
        mut frame: Inspection<'_>,
    ) -> Result<Capture> {
        let mut capture = Capture {
            preview: self.capture.preview,
            fps: frame.fps,
            timings: frame.timings,
            block: frame.block,
            chunks: frame.chunks,
            ..Capture::default()
        };
        let size = renderer.extent();
        if size.contains(&0) {
            self.capture = capture;
            return Ok(capture);
        }
        let scale = if frame.scale.is_finite() {
            frame.scale.clamp(0.25, 4.)
        } else {
            1.
        };
        let raster = scale.ceil() as u8;
        if self.font_scale != raster {
            let fonts = self.context.fonts();
            fonts.clear();
            fonts.add_font(&[imgui::FontSource::DefaultFontData {
                config: Some(imgui::FontConfig {
                    size_pixels: 13. * f32::from(raster),
                    ..Default::default()
                }),
            }]);
            let atlas = fonts.build_rgba32_texture();
            renderer.set_texture(TextureId::FONT, atlas.width, atlas.height, atlas.data)?;
            fonts.tex_id = imgui::TextureId::new(TextureId::FONT.0 as usize);
            self.font_scale = raster;
        }
        let io = self.context.io_mut();
        io.font_global_scale = 1. / f32::from(raster);
        io.display_size = size.map(|n| n as f32 / scale);
        io.display_framebuffer_scale = [scale; 2];
        io.delta_time = if frame.seconds.is_finite() && frame.seconds > 0. {
            frame.seconds.clamp(0.000001, 1.) as f32
        } else {
            1. / 60.
        };
        let interactive = frame.interactive && frame.input.focused;
        bridge::input(io, frame.input, interactive, scale);
        let vsync = frame.settings.vsync;
        self.panels.draw(
            self.context.frame(),
            &mut frame,
            renderer.capabilities(),
            &mut capture,
        );
        bridge::append(self.context.render(), size, output, &mut self.scratch)?;
        if vsync != frame.settings.vsync
            && let Err(error) = renderer.set_vsync(frame.settings.vsync)
        {
            frame.settings.vsync = vsync;
            return Err(error.into());
        }
        let io = self.context.io();
        capture.keyboard = interactive && io.want_capture_keyboard;
        capture.mouse = interactive && io.want_capture_mouse;
        capture.text = interactive && io.want_text_input;
        self.capture = capture;
        Ok(capture)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zc_platform::{ButtonId, InputEvent};
    use zc_renderer::{Frame, recording::Recorder};
    use zc_voxel::{BlockId, BlockPos, Face, GeneratorId, RayHit};
    use zc_world::WorldConfig;

    #[test]
    fn real_imgui_frames_route_input_only_to_interactive_windows() {
        let mut renderer = Renderer::new(Recorder {
            size: [1920, 1080],
            ..Default::default()
        });
        let mut settings = Settings {
            debug_frustum_active: true,
            debug_lpv_overlay_active: true,
            ..Default::default()
        };
        let config = WorldConfig {
            generator: GeneratorId::Flat,
            workers: 1,
            render_distance: 1,
            ..Default::default()
        };
        let mut play = Play::open(config, &settings, [[0; 3]; 256], None).unwrap();
        play.game.target = Some(RayHit {
            pos: BlockPos::new(0, 64, 0),
            face: Face::Top,
            block: BlockId::GRASS,
            distance: 2.5,
        });
        let mut inspector = Inspector::new().unwrap();
        assert!(Inspector::new().is_err());
        let mut scene = Frame::default();
        scene.settings.shadow_map_preview = Some(2);
        scene.settings.lpv = true;
        scene.settings.lpv_grid_size = 8;
        scene.lpv_occlusion = vec![1; 512];
        let mut input = InputFrame::default();
        let mut render = |input: &InputFrame, interactive: bool, scale: f32| {
            let mut ui = Ui::default();
            ui.rect([2., 2., 30., 30.], [1.; 4]);
            inspector.observe(&scene);
            let result = inspector
                .render(
                    &mut renderer,
                    &mut ui,
                    Inspection {
                        input,
                        seconds: 1. / 60.,
                        stats: &Stats::default(),
                        tiles: &[[0; 3]; 256],
                        play: &mut play,
                        settings: &mut settings,
                        interactive,
                        fps: false,
                        timings: true,
                        block: true,
                        chunks: true,
                        scale,
                    },
                )
                .unwrap();
            assert_eq!(result, inspector.capture());
            assert_eq!(result.preview, Some(2));
            assert_eq!(ui.batches[0].texture, TextureId::WHITE);
            assert!(
                ui.batches
                    .iter()
                    .skip(1)
                    .any(|b| b.texture == TextureId::FONT)
            );
            assert!(ui.batches.iter().skip(1).all(|b| {
                let [x, y, w, h] = b.scissor.unwrap();
                x + w <= 1920 && y + h <= 1080 && b.count % 3 == 0
            }));
            assert!(
                ui.vertices
                    .iter()
                    .all(|v| v.position.into_iter().all(f32::is_finite)
                        && v.color.iter().all(|n| (0.0..=1.0).contains(n)))
            );
            result
        };
        for scale in [1., 2., 1.5] {
            let passive = render(&input, false, scale);
            assert!(
                !passive.mouse && !passive.keyboard && !passive.text && !passive.settings_changed
            );
        }
        // The first checkbox sits at (420,200) in the initial 1280 x 720
        // logical window. Event coordinates come from the actual framebuffer.
        input.push(InputEvent::Pointer([630., 300.].into()));
        render(&input, true, 1.5);
        input.begin();
        assert!(render(&input, true, 1.5).mouse);
        input.button(ButtonId::Mouse(1), true);
        render(&input, true, 1.5);
        input.begin();
        input.button(ButtonId::Mouse(1), false);
        assert!(render(&input, true, 1.5).fps);
        input.begin();
        input.push(InputEvent::Focus(false));
        let lost = render(&input, true, 1.5);
        assert!(!lost.mouse && !lost.keyboard && !lost.text);
        drop(inspector);
        let _replacement = Inspector::new().unwrap();
    }
}

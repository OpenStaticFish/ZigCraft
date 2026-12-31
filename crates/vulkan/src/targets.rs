//! Size- and quality-dependent image set. Disabled features use neutral
//! single-texel resources so shaders always see valid bindings.
use super::*;
use ash::vk::{ImageUsageFlags as Usage, SampleCountFlags as Samples};
use zc_render_api::{Commands, Pass};

// Switching clouds off must retire their accumulators even when water
// still requests the same sampled depth format and sample count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SceneDepth {
    Attachment,
    Water,
    Clouds,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key {
    pub output: [u32; 2],
    pub size: [u32; 2],
    pub samples: Samples,
    depth: SceneDepth,
    pub shadows: u32,
    pub grid: u32,
    pub ssao: bool,
    pub taa: bool,
    pub geometry: bool,
    pub reflections: bool,
    pub fxaa: bool,
    pub bloom: bool,
}

fn scene_samples(requested: u8, scene: u8, clouds: Option<u8>) -> Samples {
    let mask = clouds.unwrap_or(scene);
    let count = [64, 32, 16, 8, 4, 2, 1]
        .into_iter()
        .find(|&n| n <= requested && mask & n != 0)
        .unwrap_or(1);
    Samples::from_raw(count.into())
}

#[test]
fn sampled_attachment_limits_only_apply_with_clouds() {
    let scene = 1 | 4 | 8 | 64;
    let clouds = 1 | 4;
    assert_eq!(scene_samples(8, scene, None), Samples::TYPE_8);
    assert_eq!(scene_samples(64, scene, None), Samples::TYPE_64);
    assert_eq!(scene_samples(8, scene, Some(clouds)), Samples::TYPE_4);
    assert_eq!(scene_samples(2, scene, Some(clouds)), Samples::TYPE_1);
}

impl Key {
    pub fn new(
        gpu: &Gpu,
        output: [u32; 2],
        cmd: &Commands<'_>,
        previous: Option<Key>,
    ) -> Result<Self> {
        let s = cmd.frame.settings;
        if ![1, 2, 4, 8, 16, 32, 64].contains(&s.msaa_samples) {
            return Err(RenderError::Invalid("invalid MSAA count"));
        }
        // A sample mask alone cannot evaluate gl_FragCoord.z at the
        // selected water sample. Keep both layers on the same single
        // sample on limited devices. Use settings, not transient visibility.
        let requested = if !gpu.sample_shading && s.clouds && s.water {
            1
        } else {
            s.msaa_samples
        };
        let shadows = if cmd.passes.contains(&Pass::Shadow(0)) {
            s.shadow_resolution
        } else {
            1
        };
        if s.shadow_map_preview.is_some_and(|index| index >= 4) {
            return Err(RenderError::Invalid("shadow preview cascade"));
        }
        if s.lpv && gpu.limits.max_per_stage_descriptor_storage_images < 6 {
            return Err(RenderError::Unsupported("six LPV storage images"));
        }
        if s.lpv && !(1..=128).contains(&s.lpv_grid_size) {
            return Err(RenderError::Invalid("invalid LPV grid size"));
        }
        if shadows == 0 || shadows > gpu.caps.max_texture_size {
            return Err(RenderError::Invalid("invalid shadow resolution"));
        }
        let samples = scene_samples(
            requested,
            gpu.caps.msaa_samples,
            s.clouds.then_some(gpu.cloud_samples),
        );
        Ok(Key {
            output,
            size: cmd.render_extent,
            samples,
            depth: if s.clouds {
                SceneDepth::Clouds
            } else if s.water
                && (samples != Samples::TYPE_1 || (gpu.store_none && s.water_uses_depth()))
            {
                SceneDepth::Water
            } else {
                SceneDepth::Attachment
            },
            shadows,
            grid: if s.lpv { s.lpv_grid_size } else { 1 },
            ssao: s.ssao_active(),
            taa: s.taa_active(),
            // Allocate the water inputs on first use, then keep them while
            // the option is on to avoid churn as water enters/leaves view.
            geometry: cmd.passes.contains(&Pass::Geometry)
                || (s.water && s.water_uses_depth() && previous.is_some_and(|key| key.geometry)),
            reflections: cmd.passes.contains(&Pass::Reflection)
                || (s.water && s.reflections && previous.is_some_and(|key| key.reflections)),
            fxaa: s.fxaa && !s.taa_active(),
            bloom: s.bloom,
        })
    }

    pub fn differs_only_in_scale(self, previous: Key) -> bool {
        self == Key {
            size: self.size,
            ..previous
        }
    }

    pub fn shares_fixed_targets(self, previous: Key) -> bool {
        self.output == previous.output
            && self.shadows == previous.shadows
            && self.grid == previous.grid
            && self.fxaa == previous.fxaa
            && self.reflections == previous.reflections
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LpvHistory {
    pub origin: [f32; 4],
    pub voxel_light_revision: Option<u64>,
    pub cell: f32,
    pub iterations: u32,
    pub interval: u32,
    pub count: usize,
    pub age: u32,
}

/// These resources are independent of render scale. A scale transition can
/// share them with the preceding frame on the same graphics queue while its
/// old scene attachments remain alive until their last fence.
pub struct FixedTargets {
    pub shadow: Image,
    pub reflection: Image,
    pub reflection_depth: Image,
    pub pre_fxaa: Image,
    pub output: Image,
    pub radiance: [[Image; 3]; 2],
    pub lpv_history: Cell<Option<LpvHistory>>,
    initialized: Cell<bool>,
}

impl FixedTargets {
    fn new(gpu: &Gpu, key: Key) -> Result<Self> {
        let reflection = if key.reflections {
            key.output.map(|v| (v / 2).max(1))
        } else {
            [1, 1]
        };
        let target = |size, format| Image::new(gpu, ImageInfo::target(size, format));
        let grid = || {
            Image::new(
                gpu,
                ImageInfo {
                    depth: Some(key.grid),
                    usage: Usage::SAMPLED | Usage::STORAGE | Usage::TRANSFER_DST,
                    ..ImageInfo::texture([key.grid; 2], FLOAT4)
                },
            )
        };
        let output = ImageInfo::target(key.output, output_format(gpu));
        Ok(Self {
            shadow: Image::new(
                gpu,
                ImageInfo {
                    layers: 4,
                    ..ImageInfo::target([key.shadows; 2], DEPTH)
                },
            )?,
            reflection: target(reflection, HDR)?,
            reflection_depth: Image::new(gpu, ImageInfo::disposable(reflection, DEPTH))?,
            pre_fxaa: target(
                if key.fxaa { key.output } else { [1, 1] },
                output_format(gpu),
            )?,
            output: Image::new(
                gpu,
                ImageInfo {
                    usage: output.usage | Usage::TRANSFER_SRC,
                    ..output
                },
            )?,
            radiance: [[grid()?, grid()?, grid()?], [grid()?, grid()?, grid()?]],
            lpv_history: Cell::new(None),
            initialized: Cell::new(false),
        })
    }
}

pub struct Targets {
    // Field order releases framebuffers before the attachment views. Both
    // are retained through the last fence that used this generation.
    pub framebuffers: compat::Framebuffers,
    pub key: Key,
    pub fixed: Rc<FixedTargets>,
    pub depth: Image,
    pub sampled_depth: bool,
    pub msaa: Option<Image>,
    pub hdr: Image,
    pub normals: Image,
    pub velocity: Image,
    pub geometry_depth: Image,
    // Allocate when water becomes visible and retain the view with the
    // generation's framebuffers without resetting temporal history.
    pub water_exit: Option<Image>,
    pub water_exit_failed: bool,
    // Lazy and retained with this extent's framebuffer cache. Visibility
    // changes must not replace the scene targets or reset temporal history.
    pub clouds: Option<CloudTargets>,
    // Cache failures independently for front-only and water-split requests.
    pub cloud_allocation_failed: [bool; 2],
    pub ao: Image,
    pub blur: Image,
    pub taa: [Image; 2],
    pub down: Vec<Image>,
    pub up: Vec<Image>,
    pub initialized: bool,
    pub history: Option<usize>,
}

pub struct CloudTargets {
    pub front: Image,
    pub water: Option<CloudWater>,
}

pub struct CloudWater {
    pub behind: Image,
    pub water_depth: Image,
}

#[derive(Clone, Copy, Debug)]
pub enum OptionalTarget {
    Clouds { water: bool },
    WaterExit,
}

impl Targets {
    pub fn allocation_failed(&mut self, target: OptionalTarget) -> &mut bool {
        match target {
            OptionalTarget::Clouds { water } => {
                &mut self.cloud_allocation_failed[usize::from(water)]
            }
            OptionalTarget::WaterExit => &mut self.water_exit_failed,
        }
    }

    pub fn ensure_optional(
        &mut self,
        gpu: &Gpu,
        target: OptionalTarget,
        options: &VulkanOptions,
    ) -> Result<()> {
        match target {
            OptionalTarget::Clouds { water } => {
                self.ensure_clouds(gpu, water, options.cloud_budget)
            }
            OptionalTarget::WaterExit => {
                if self.water_exit.is_none() {
                    // The compiled shaders expose one 32-bit sample mask.
                    // Keep 64x scene MSAA, but use local water shading.
                    if self.key.samples == Samples::TYPE_64 {
                        return Err(RenderError::Unsupported("water exit sample mask"));
                    }
                    let mut size = self.key.size;
                    let format = if self.key.samples == Samples::TYPE_1 {
                        DEPTH
                    } else {
                        // Four independent reverse-Z depths per texel. Keep
                        // higher sample groups in consecutive rows.
                        let rows = self.key.samples.as_raw().div_ceil(4);
                        let limit = gpu
                            .caps
                            .max_texture_size
                            .min(gpu.limits.max_framebuffer_height)
                            .min(gpu.limits.max_viewport_dimensions[1]);
                        if size[1] > limit / rows {
                            return Err(RenderError::Unsupported("water exit sample rows"));
                        }
                        size[1] *= rows;
                        FLOAT4
                    };
                    self.water_exit = Some(Image::new_with_limit(
                        gpu,
                        ImageInfo::target(size, format),
                        options.water_exit_budget,
                    )?);
                }
                Ok(())
            }
        }
    }

    fn ensure_clouds(&mut self, gpu: &Gpu, water: bool, budget: u64) -> Result<()> {
        let layer = |format, limit| {
            Image::new_with_limit(
                gpu,
                ImageInfo {
                    samples: self.key.samples,
                    ..ImageInfo::target(self.key.size, format)
                },
                limit,
            )
        };
        let split = |front: &Image| {
            let remaining = budget.saturating_sub(front.allocation_bytes());
            let behind = layer(HDR, remaining)?;
            let water_depth = layer(DEPTH, remaining - behind.allocation_bytes())?;
            Ok::<_, RenderError>(CloudWater {
                behind,
                water_depth,
            })
        };
        // Publish the set only after all requested images exist. Failed
        // additions drop their private images without disturbing in-flight views.
        if self.clouds.is_none() {
            let front = layer(HDR, budget)?;
            let water = water.then(|| split(&front)).transpose()?;
            self.clouds = Some(CloudTargets { front, water });
        } else if let Some(clouds) = &mut self.clouds
            && water
            && clouds.water.is_none()
        {
            clouds.water = Some(split(&clouds.front)?);
        }
        Ok(())
    }

    // Keep the requested key on fallback so a dry frame and subsequent
    // wet frames reuse this generation without retrying the failed usage.
    fn scene_depth(gpu: &Gpu, key: Key, water_budget: u64) -> Result<(Image, bool)> {
        let sampled = ImageInfo {
            samples: key.samples,
            ..ImageInfo::target(key.size, DEPTH)
        };
        if key.depth == SceneDepth::Clouds {
            return Ok((Image::new(gpu, sampled)?, false));
        }
        if key.depth == SceneDepth::Water && gpu.sampled_depth_counts.contains(key.samples) {
            match Image::new_with_limit(gpu, sampled, water_budget) {
                Ok(image) => return Ok((image, false)),
                Err(error @ (RenderError::OutOfMemory | RenderError::Unsupported(_))) => {
                    tracing::warn!(%error, "using attachment-only depth without water exits");
                }
                Err(error) => return Err(error),
            }
        }
        let depth = ImageInfo {
            samples: key.samples,
            ..ImageInfo::disposable(key.size, DEPTH)
        };
        Ok((Image::new(gpu, depth)?, key.depth == SceneDepth::Water))
    }

    pub fn new(
        gpu: &Gpu,
        key: Key,
        previous: Option<&Self>,
        water_depth_budget: u64,
    ) -> Result<Self> {
        let size = key.size;
        let single = |enabled: bool| if enabled { size } else { [1, 1] };
        let geometry = single(key.geometry);
        let fixed = match previous.filter(|t| key.shares_fixed_targets(t.key)) {
            Some(t) => Rc::clone(&t.fixed),
            None => Rc::new(FixedTargets::new(gpu, key)?),
        };
        let target = |size, format| Image::new(gpu, ImageInfo::target(size, format));
        let geometry_output = |format, sampled| {
            let info = if sampled {
                ImageInfo::target(geometry, format)
            } else {
                ImageInfo::disposable(geometry, format)
            };
            Image::new(gpu, info)
        };
        let msaa = if key.samples == Samples::TYPE_1 {
            None
        } else {
            Some(Image::new(
                gpu,
                ImageInfo {
                    samples: key.samples,
                    ..ImageInfo::disposable(size, HDR)
                },
            )?)
        };
        let mut down = Vec::new();
        let mut up = Vec::new();
        let mut mip = single(key.bloom);
        for _ in 0..5 {
            mip = mip.map(|v| (v / 2).max(1));
            down.push(target(mip, HDR)?);
            if mip == [1, 1] {
                break;
            }
        }
        for image in &down[..down.len() - 1] {
            up.push(target(image.size(), HDR)?);
        }
        // Allocate required images first, before trying optional depth usage.
        let hdr = target(size, HDR)?;
        let normals = geometry_output(UNORM, key.ssao)?;
        let velocity = geometry_output(VELOCITY, key.taa)?;
        let geometry_depth = target(geometry, DEPTH)?;
        let ao = target(single(key.ssao), AO)?;
        let blur = target(single(key.ssao), AO)?;
        let taa = [target(single(key.taa), HDR)?, target(single(key.taa), HDR)?];
        let (depth, depth_failed) = Self::scene_depth(gpu, key, water_depth_budget)?;
        Ok(Self {
            framebuffers: compat::Framebuffers::new(gpu),
            key,
            fixed,
            depth,
            sampled_depth: key.depth != SceneDepth::Attachment && !depth_failed,
            msaa,
            hdr,
            normals,
            velocity,
            geometry_depth,
            water_exit: None,
            // Only MSAA borrows scene depth to render outward crossings.
            water_exit_failed: depth_failed && key.samples != Samples::TYPE_1,
            clouds: None,
            cloud_allocation_failed: [false; 2],
            ao,
            blur,
            taa,
            down,
            up,
            initialized: false,
            history: None,
        })
    }

    pub fn initialize(&self, cmd: vk::CommandBuffer) {
        if !self.fixed.initialized.get() {
            // Enabled producers clear the complete attachment before its first
            // use. In particular, avoid clearing the full shadow array twice.
            if self.key.shadows == 1 {
                self.fixed.shadow.clear(cmd, [0.; 4]);
            }
            if !self.key.reflections {
                self.fixed.reflection.clear(cmd, [0.; 4]);
            }
            for image in &self.fixed.radiance[0] {
                image.clear(cmd, [0.; 4]);
            }
        }
        if !self.initialized {
            if !self.key.ssao {
                self.blur.clear(cmd, [1.; 4]);
            }
            if !self.key.geometry {
                self.geometry_depth.clear(cmd, [0.; 4]);
            }
            if self.key.taa {
                // The first frame writes one history image and binds the
                // other as a cleared history input, even on a temporal reset.
                self.taa[1 - self.history_write()].clear(cmd, [0.; 4]);
            }
            if !self.key.bloom {
                self.down[0].clear(cmd, [0.; 4]);
            }
        }
    }

    pub fn commit(&mut self) {
        self.fixed.initialized.set(true);
        self.initialized = true;
        self.history = self.key.taa.then(|| self.history_write());
    }

    pub fn history_write(&self) -> usize {
        1 - self.history.unwrap_or(1)
    }
    pub fn scene(&self) -> &Image {
        if self.key.taa {
            &self.taa[self.history_write()]
        } else {
            &self.hdr
        }
    }
    pub fn bloom(&self) -> &Image {
        self.up.first().unwrap_or(&self.down[0])
    }
}

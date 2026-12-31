//! Vulkan backend for Craftination.
use ash::vk;
use std::{cell::Cell, rc::Rc};
use zc_render_api::{RenderError, Result};
mod compat;
mod device;
mod diagnostics;
mod experimental;
mod memory;
mod profile;
mod record;
mod robustness;
mod sync;
mod targets;
use targets::{Key, OptionalTarget, Targets};
mod swapchain;
use swapchain::Swapchain;
mod frame;
use frame::{Binding, Slot};
mod resources;
use resources::{Meshes, Sampler, Samplers, Textures};
mod pipeline;
use device::{Device, Gpu, VkResult};
use memory::*;
use pipeline::{Pipeline, Pipelines, Program};
#[derive(Debug, Clone, Copy)]
pub struct VulkanOptions {
    pub width: u32,
    pub height: u32,
    pub skip_present: bool,
    pub vsync: bool,
    pub validation: bool,
    /// Exercise the compatibility path on devices with optional sample shading.
    pub disable_sample_shading: bool,
    /// Exercise Vulkan render passes even when dynamic rendering is available.
    pub force_legacy: bool,
    /// Maximum image allocation bytes for clouds in one target generation.
    pub cloud_budget: u64,
    /// Maximum image allocation bytes for water exits in one target generation.
    pub water_exit_budget: u64,
    /// Limit for sampled scene depth when only water requests sampling.
    pub water_sampled_depth_budget: u64,
    pub mesh_budget: u64,
}
impl Default for VulkanOptions {
    fn default() -> Self {
        Self {
            width: 1280,
            height: 720,
            skip_present: false,
            vsync: true,
            validation: false,
            disable_sample_shading: false,
            force_legacy: false,
            cloud_budget: u64::MAX,
            water_exit_budget: u64::MAX,
            water_sampled_depth_budget: u64::MAX,
            mesh_budget: 512 << 20,
        }
    }
}

use sdl3::video::Window;
use std::collections::VecDeque;
use zc_render_api::{
    Backend, Capabilities, Commands, FrameOutput, MeshId, Pass, TextureId, TextureUpdate, Timings,
    Vertex,
};

pub struct Vulkan {
    gpu: Gpu,
    options: VulkanOptions,
    chain: Option<Swapchain>,
    slots: [Slot; 2],
    meshes: Meshes,
    slices: Vec<resources::Slice>,
    streams: record::Streams,
    textures: Textures,
    atlas_selection: Option<([u32; 2], u32, u8)>,
    samplers: Samplers,
    pipelines: Pipelines,
    targets: Option<Box<Targets>>,
    retired_targets: [Option<Box<Targets>>; 2],
    frame: u64,
    timings: VecDeque<Timings>,
    timeline: profile::Timeline,
    profile: Option<profile::Profile>,
}

impl Vulkan {
    /// With skip_present enabled no SDL, surface or swapchain is required.
    /// A windowed device retains its own SDL window reference for WSI safety.
    pub fn new(window: Option<&Window>, options: VulkanOptions) -> Result<Self> {
        let window = if options.skip_present {
            None
        } else {
            Some(window.ok_or(RenderError::Invalid("missing presentation window"))?)
        };
        let profile = profile::Profile::from_env();
        let gpu = Device::new(
            window,
            options.validation,
            profile.is_some(),
            !options.disable_sample_shading,
            options.force_legacy,
        )?;
        let chain = if options.skip_present {
            None
        } else {
            Swapchain::new(&gpu, [options.width, options.height], options.vsync)?
        };
        Ok(Self {
            options,
            chain,
            slots: [Slot::new(&gpu)?, Slot::new(&gpu)?],
            meshes: Meshes::new(&gpu, options.mesh_budget),
            slices: Vec::new(),
            streams: record::Streams::default(),
            textures: Textures::new(&gpu)?,
            atlas_selection: None,
            samplers: Samplers::new(&gpu)?,
            pipelines: Pipelines::default(),
            targets: None,
            retired_targets: [None, None],
            frame: 0,
            timings: VecDeque::new(),
            timeline: profile::Timeline::default(),
            profile,
            gpu,
        })
    }

    pub fn supports_sample_shading(&self) -> bool {
        self.gpu.sample_shading
    }
    pub fn supports_read_only_contacts(&self) -> bool {
        self.gpu.store_none
    }
    pub fn standard_sample_locations(&self) -> bool {
        self.gpu.limits.standard_sample_locations != 0
    }
    pub fn sampled_depth_counts(&self) -> u8 {
        self.gpu.sampled_depth_counts.as_raw() as u8
    }
    pub fn dry_cloud_sample_mask(&self) -> u8 {
        self.gpu.cloud_samples
    }
    pub fn effective_samples(&self) -> Option<u32> {
        self.targets.as_ref().map(|t| t.key.samples.as_raw())
    }
    /// The current generation attempted exit depth but had to use local shading.
    pub fn water_exit_fallback(&self) -> bool {
        self.targets.as_ref().is_some_and(|t| t.water_exit_failed)
    }
    pub fn validation_errors(&self) -> u32 {
        self.gpu.validation_errors()
    }
    pub fn supports_robustness2(&self) -> bool {
        self.gpu.robust
    }
    /// Device loss is terminal for this backend instance. Report it once,
    /// preserving the operation which first observed the loss.
    pub fn device_lost(&self) -> bool {
        self.gpu.diagnostics.check().is_err()
    }

    fn checked<T>(&mut self, operation: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        self.gpu.diagnostics.check()?;
        operation(self).inspect_err(|error| {
            if let RenderError::DeviceLost(context) = error {
                self.gpu.diagnostics.report_loss(context);
            }
        })
    }

    fn retire(&mut self, slot: usize) -> Result<f64> {
        let Some(frame) = self.slots[slot].submitted else {
            return Ok(0.);
        };
        let (timings, wait_ms) = self.slots[slot].retire(&mut self.timeline)?;
        if let Some(profile) = &mut self.profile {
            profile.retire(frame, wait_ms, timings.as_ref());
            if profile.ready() {
                profile.flush(&self.gpu, &self.slots, &self.meshes);
            }
        }
        self.retired_targets[slot] = None;
        if let Some(t) = timings {
            self.timings.push_back(t);
        }
        self.meshes.reclaim(frame);
        self.textures.reclaim(frame);
        Ok(wait_ms)
    }

    fn drain(&mut self) -> Result<()> {
        self.gpu.idle()?;
        self.retire(self.frame as usize % 2)?;
        self.retire((self.frame as usize + 1) % 2)?;
        self.meshes.reclaim(self.frame);
        self.textures.reclaim(self.frame);
        if let Some(profile) = &mut self.profile {
            profile.flush(&self.gpu, &self.slots, &self.meshes);
        }
        Ok(())
    }

    fn recreate(&mut self) -> Result<()> {
        self.drain()?;
        self.targets = None;
        self.chain = None;
        let size = [self.options.width, self.options.height];
        if !self.options.skip_present && !size.contains(&0) {
            self.chain = Swapchain::new(&self.gpu, size, self.options.vsync)?;
        }
        Ok(())
    }

    fn abort(&mut self, slot: usize) -> Result<()> {
        // Recorded layouts are speculative until queue submission. Drop the
        // transient targets and retry texture uploads from UNDEFINED.
        self.textures.abort();
        self.recreate()?;
        self.slots[slot] = Slot::new(&self.gpu)?;
        Ok(())
    }

    fn failed_frame(&mut self, slot: usize, error: RenderError) -> Result<FrameOutput> {
        if !matches!(error, RenderError::DeviceLost(_)) {
            self.abort(slot)?;
        }
        Err(error)
    }

    fn validate(&mut self, commands: &Commands<'_>) -> Result<()> {
        let frame = commands.frame;
        let layers = &frame.draws;
        if commands.passes.len() > 24
            || commands.visible.len() > layers.len()
            || commands.reflected.len() > layers.len()
            || commands.candidates.len() > layers.len()
            || commands
                .casters
                .iter()
                .any(|list| list.len() > layers.len())
            || layers.len() > u32::MAX as usize
            || commands.render_extent.contains(&0)
            || commands
                .visible
                .iter()
                .chain(commands.reflected)
                .chain(commands.casters.into_iter().flatten())
                .chain(commands.candidates.iter().map(|(idx, _)| idx))
                .any(|&idx| idx >= layers.len())
        {
            return Err(RenderError::Invalid("frame command ranges"));
        }
        if frame
            .ui
            .batches
            .iter()
            .any(|batch| !batch.texture.ui_sampleable())
        {
            return Err(RenderError::Invalid("UI requires a public 2D texture"));
        }
        // Resolve each mesh generation once. Every pass then indexes the same
        // checked page range, including reflected geometry and all cascades.
        self.slices.clear();
        self.slices.reserve(layers.len());
        for draw in layers {
            self.slices.push(self.meshes.get(draw.mesh)?);
        }
        // Validate the untrusted safe command stream before issuing any
        // device commands. Guard resources, attachment scopes and layer indices.
        let expected = zc_render_api::graph::schedule(frame, commands.visible);
        if !expected.eq(commands.passes.iter().copied()) {
            return Err(RenderError::Invalid("incompatible pass graph"));
        }
        Ok(())
    }

    fn prepare_optional(&mut self, target: OptionalTarget, other: usize) -> Result<f64> {
        if *self.targets.as_mut().unwrap().allocation_failed(target) {
            return Ok(0.);
        }
        let allocate = |backend: &mut Self| {
            backend.targets.as_mut().unwrap().ensure_optional(
                &backend.gpu,
                target,
                &backend.options,
            )
        };
        let mut wait = 0.;
        let mut result = allocate(self);
        if matches!(result, Err(RenderError::OutOfMemory)) && self.retired_targets[other].is_some()
        {
            wait = self.retire(other)?;
            result = allocate(self);
        }
        match result {
            Err(error @ (RenderError::OutOfMemory | RenderError::Unsupported(_))) => {
                tracing::warn!(%error, ?target, "omitting optional target until scene targets change");
                *self.targets.as_mut().unwrap().allocation_failed(target) = true;
            }
            result => result?,
        }
        Ok(wait)
    }

    fn render(&mut self, commands: &Commands<'_>) -> Result<FrameOutput> {
        let start = std::time::Instant::now();
        let elapsed = || start.elapsed().as_secs_f64() * 1000.;
        self.validate(commands)?;
        if !self.options.skip_present && self.chain.as_ref().is_none_or(|c| c.dirty) {
            self.recreate()?;
        }
        let size = self.extent();
        if size.contains(&0) {
            return Ok(FrameOutput::default());
        }
        let previous = self.targets.as_ref().map(|t| t.key);
        let key = Key::new(&self.gpu, size, commands, previous)?;
        let index = self.frame as usize % 2;
        let mut fence_wait_ms = self.retire(index)?;
        if previous != Some(key) {
            let other = 1 - index;
            let scale_only = previous.is_some_and(|old| key.differs_only_in_scale(old));
            if !scale_only {
                // A quality change can be large. Reclaim attachments after
                // their last render fence without stalling presentation.
                fence_wait_ms += self.retire(other)?;
                self.targets = None;
            }
            let budget = self.options.water_sampled_depth_budget;
            let next = match Targets::new(&self.gpu, key, self.targets.as_deref(), budget) {
                Err(RenderError::OutOfMemory) if scale_only => {
                    // The old cloud images may leave too little room for even
                    // the new scene. Reclaim the old generation before retry.
                    fence_wait_ms += self.retire(other)?;
                    self.targets = None;
                    Targets::new(&self.gpu, key, None, budget)?
                }
                result => result?,
            };
            if !scale_only {
                tracing::info!(
                    display = ?key.output,
                    scene = ?key.size,
                    msaa = key.samples.as_raw(),
                    taa = key.taa,
                    fxaa = key.fxaa,
                    "Vulkan scene targets"
                );
            }
            if let Some(old) = self.targets.replace(Box::new(next))
                && old.initialized
                && self.slots[other].submitted.is_some()
            {
                // Scale changes may happen while the previous scene is in
                // flight. Its framebuffer attachments retire with that slot.
                debug_assert!(self.retired_targets[other].is_none());
                self.retired_targets[other] = Some(old);
            }
        }
        let settings = commands.frame.settings;
        let atlas = self.textures.get(TextureId::ATLAS);
        let tile = [atlas.extent.width / 16, atlas.extent.height / 16];
        let levels = atlas.range.level_count;
        let tap_limit = if settings.atlas_mipmaps && atlas.linear_filter && levels > 1 {
            settings.anisotropic_filtering.clamp(1, 16)
        } else {
            0
        };
        let selection = (tile, levels, tap_limit);
        if self.atlas_selection != Some(selection) {
            tracing::info!(?tile, levels, tap_limit, "Vulkan atlas sampling");
            self.atlas_selection = Some(selection);
        }
        self.samplers
            .ensure(Sampler::Anisotropic(settings.anisotropic_filtering))?;
        let clouds = commands.passes.contains(&Pass::CloudLayer);
        let water = commands.passes.contains(&Pass::Water);
        if clouds {
            fence_wait_ms += self.prepare_optional(OptionalTarget::Clouds { water }, 1 - index)?;
        }
        let exits = commands.passes.contains(&Pass::WaterExit);
        if exits {
            fence_wait_ms += self.prepare_optional(OptionalTarget::WaterExit, 1 - index)?;
        }
        let t = self.targets.as_mut().unwrap();
        let skip_clouds = clouds && t.cloud_allocation_failed[usize::from(water)];
        let skip_exits = exits && t.water_exit_failed;
        // Only change the backend's execution plan, after validating the
        // caller's full schedule. Keep water, UI, readback and preferences.
        let fallback;
        let mut passes = [Pass::Opaque; 24];
        let commands = if skip_clouds || skip_exits {
            let mut len = 0;
            for &pass in commands.passes {
                let omit = match pass {
                    Pass::CloudLayer | Pass::CloudBehindWater | Pass::Cloud => skip_clouds,
                    Pass::WaterExit => skip_exits,
                    _ => false,
                };
                if !omit {
                    passes[len] = pass;
                    len += 1;
                }
            }
            fallback = Commands {
                passes: &passes[..len],
                ..commands.clone()
            };
            &fallback
        } else {
            commands
        };
        record::prepare(&self.gpu, &mut self.pipelines, commands, t)?;
        self.meshes.compact_uploads();
        let slot = &mut self.slots[index];
        slot.begin()?;
        let recording = elapsed();
        let mut stats = match record::record(
            slot,
            commands,
            &mut self.streams,
            record::Resources {
                meshes: &self.meshes,
                slices: &self.slices,
                textures: &self.textures,
                samplers: &self.samplers,
                pipelines: &self.pipelines,
                targets: t,
            },
        ) {
            Ok(stats) => stats,
            Err(e) => return self.failed_frame(index, e),
        };
        let submitting = elapsed();
        let mut acquired = None;
        if let Some(chain) = &mut self.chain {
            match chain.acquire(slot, &t.fixed.output) {
                Ok(Some(i)) => acquired = Some(i),
                Ok(None) => {
                    self.abort(index)?;
                    return Ok(FrameOutput::default());
                }
                Err(e) => return self.failed_frame(index, e),
            }
        }
        let next = self.frame + 1;
        let complete = self.chain.as_ref().zip(acquired).map(|(c, i)| c.ready(i));
        if let Err(e) = slot.submit(next, complete) {
            return self.failed_frame(index, e);
        }
        self.frame = next;
        if let Some(profile) = &mut self.profile {
            profile.submitted(next, stats.uploaded_bytes);
        }
        self.meshes.commit(next);
        self.textures.commit(next);
        t.commit();
        if let Some((c, i)) = self.chain.as_mut().zip(acquired) {
            c.present(i)?;
        }
        stats.cpu = zc_render_api::CpuTimings {
            begin_frame_ms: (recording - fence_wait_ms).max(0.),
            fence_wait_ms,
            record_ms: submitting - recording,
            submit_ms: elapsed() - submitting,
        };
        let (capture, deferred_capture) = if !commands.frame.capture {
            (None, None)
        } else if commands.frame.defer_capture {
            (None, Some(slot.defer_capture(size)))
        } else {
            (Some(slot.capture(size)?), None)
        };
        stats.buffer_count = self.gpu.buffer_count.get();
        stats.texture_count = self.gpu.texture_count.get();
        stats.shader_count = self.pipelines.shader_count();
        stats.buffer_bytes = self.gpu.buffer_bytes.get();
        stats.texture_bytes = self.gpu.texture_bytes.get();
        stats.gpu = self.timings.pop_front();
        Ok(FrameOutput {
            rendered: true,
            frame: next,
            stats,
            capture,
            deferred_capture,
        })
    }
}

impl Backend for Vulkan {
    fn capabilities(&self) -> &Capabilities {
        &self.gpu.caps
    }
    fn extent(&self) -> [u32; 2] {
        if self.options.skip_present {
            [self.options.width, self.options.height]
        } else {
            self.chain.as_ref().map_or([0, 0], |c| c.size)
        }
    }
    fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        self.options.width = width;
        self.options.height = height;
        self.checked(Self::recreate)
    }
    fn set_vsync(&mut self, enabled: bool) -> Result<()> {
        if self.options.vsync != enabled {
            self.options.vsync = enabled;
            if !self.options.skip_present {
                self.checked(Self::recreate)?;
            }
        }
        Ok(())
    }
    fn update_textures(&mut self, changes: &[TextureUpdate<'_>]) -> Result<()> {
        self.checked(|this| this.textures.update(changes, this.frame))
    }
    fn remove_texture(&mut self, id: TextureId) {
        if id.replaceable() {
            self.textures.remove(id, self.frame);
        }
    }
    fn upload_mesh(&mut self, id: MeshId, vertices: &[Vertex]) -> Result<()> {
        self.checked(|this| this.meshes.upload(id, vertices))
    }
    fn remove_mesh(&mut self, id: MeshId) {
        self.meshes.remove(id, self.frame);
    }
    fn submit(&mut self, commands: &Commands<'_>) -> Result<FrameOutput> {
        self.checked(|this| this.render(commands))
    }
    fn wait_idle(&mut self) -> Result<()> {
        self.checked(Self::drain)
    }
    fn collect_pending_timings(&mut self) -> Result<Vec<Timings>> {
        self.checked(Self::drain)?;
        Ok(self.timings.drain(..).collect())
    }
}

impl Drop for Vulkan {
    fn drop(&mut self) {
        let result = if self.profile.is_some() {
            self.drain()
        } else {
            self.gpu.idle()
        };
        if let Err(e) = result {
            tracing::error!("waiting for renderer teardown: {e}");
        }
    }
}

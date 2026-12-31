//! Encode an immutable scene. Each recording references exactly one frame
//! slot. No descriptor set is updated after first use.
use super::*;
use ash::vk::{DescriptorBufferInfo as Buf, ImageLayout as Layout};
use glam::{Mat4, Vec3};
use zc_render_api::{
    Commands, Globals, Layer, Matrix, Pass, ProjectionMode, SkyPush, Stats, TextureId,
};

mod draws;
mod effects;
mod indirect;
use indirect::Batch;
pub(super) use indirect::Streams;

pub(super) struct Resources<'a> {
    pub meshes: &'a Meshes,
    pub slices: &'a [resources::Slice],
    pub textures: &'a Textures,
    pub samplers: &'a Samplers,
    pub pipelines: &'a Pipelines,
    pub targets: &'a Targets,
}

struct Uniforms {
    scene: Buf,
    reflection: Buf,
    hand: Buf,
    shadows: Buf,
    instances: Buf,
}

impl Uniforms {
    fn globals(&self, program: Program) -> Buf {
        match program {
            Program::Hand => self.hand,
            Program::Reflection => self.reflection,
            _ => self.scene,
        }
    }
}

fn world_to_view(basis: &SkyPush) -> Mat4 {
    Mat4::from_cols(
        basis.right.into(),
        basis.up.into(),
        -glam::Vec4::from(basis.forward),
        glam::Vec4::W,
    )
    .transpose()
}

struct Recording<'a> {
    gpu: Gpu,
    slot: &'a mut Slot,
    cmd: vk::CommandBuffer,
    commands: &'a Commands<'a>,
    resources: Resources<'a>,
    uniforms: Uniforms,
    stats: Stats,
    lpv: usize,
    batches: &'a [Batch],
    shadow_set: Option<vk::DescriptorSet>,
    terrain_set: Option<vk::DescriptorSet>,
}

fn sample_scene_depth(gpu: &Gpu, commands: &Commands<'_>, targets: &Targets) -> bool {
    gpu.store_none
        && targets.sampled_depth
        && commands.frame.settings.water_uses_depth()
        && commands.passes.contains(&Pass::Water)
        && (targets.msaa.is_none() || commands.passes.contains(&Pass::WaterExit))
}

fn water_program(gpu: &Gpu, commands: &Commands<'_>, targets: &Targets) -> Program {
    if targets.msaa.is_some() && sample_scene_depth(gpu, commands, targets) {
        Program::WaterMs
    } else {
        Program::Water
    }
}

pub(super) fn prepare(
    gpu: &Gpu,
    pipelines: &mut Pipelines,
    commands: &Commands<'_>,
    targets: &Targets,
) -> Result<()> {
    use Program::*;
    let key = targets.key;
    for &p in commands.passes {
        let programs: &[Program] = match p {
            Pass::Culling => &[Cull],
            Pass::Lpv => &[LpvInject, LpvPropagate],
            Pass::Shadow(_) => &[Shadow],
            Pass::Geometry => &[Geometry],
            Pass::Ssao => &[
                Ssao(commands.frame.settings.ssao_samples.clamp(1, 64) as u8),
                Blur,
            ],
            Pass::Reflection => &[Reflection],
            Pass::WaterExit if key.samples != vk::SampleCountFlags::TYPE_1 => {
                &[WaterExit, WaterExitResolve]
            }
            Pass::WaterExit => &[WaterExit],
            Pass::Sky => &[Sky],
            Pass::CloudLayer if commands.passes.contains(&Pass::Water) => &[WaterDepth, Cloud],
            Pass::CloudLayer => &[CloudDry],
            Pass::Cloud | Pass::CloudBehindWater => &[CloudComposite],
            Pass::Entity => &[Terrain],
            Pass::Opaque if commands.frame.settings.wireframe && gpu.caps.wireframe => &[Wireframe],
            Pass::Opaque => &[Terrain],
            Pass::Water => &[water_program(gpu, commands, targets)],
            Pass::Outline => &[Outline],
            Pass::Hand => &[Hand],
            Pass::Taa => &[Taa],
            Pass::Bloom => &[Down, Up],
            Pass::Compose => &[Compose],
            Pass::Fxaa => &[Fxaa],
            Pass::Ui if commands.frame.settings.shadow_map_preview.is_some() => {
                &[ShadowPreview, Ui]
            }
            Pass::Ui => &[Ui],
            Pass::Readback => &[],
        };
        for &kind in programs {
            pipelines.ensure(gpu, kind, key.samples)?;
        }
    }
    Ok(())
}

fn reflection_globals(scene: Globals, mode: ProjectionMode, mirror: Matrix) -> Globals {
    let mut reflected = scene;
    // Neither reflection path is immersed in the player's local water.
    // Reference keeps the original unmirrored projection.
    reflected.water_top = reflected.water_bottom;
    reflected.horizon_color[3] = 0.;
    if mode == ProjectionMode::Standard {
        reflected.view_proj = mirror;
        reflected.view_proj_prev = mirror;
        reflected.water_projection[3] = -scene.water_projection[3];
        reflected.sky_ray_offset = [0., 0., 0., -1.];
        reflected.pbr_params[3] = 0.;
    }
    reflected
}

#[test]
fn reflection_binds_a_dry_copy_in_both_projections() {
    let scene = Globals {
        water_top: [1.; 4],
        horizon_color: [0., 0., 0., 1.],
        ..Default::default()
    };
    let uniforms = Uniforms {
        scene: Buf::default(),
        reflection: Buf::default().offset(512),
        hand: Buf::default().offset(1024),
        shadows: Buf::default(),
        instances: Buf::default(),
    };
    let mirror = Mat4::IDENTITY.to_cols_array_2d();
    for mode in [ProjectionMode::Standard, ProjectionMode::Reference] {
        let reflected = reflection_globals(scene, mode, mirror);
        assert_eq!(reflected.water_top, reflected.water_bottom);
        assert_eq!(reflected.horizon_color[3], 0.);
        assert_eq!(
            reflected.view_proj == mirror,
            mode == ProjectionMode::Standard
        );
    }
    assert_eq!(
        uniforms.globals(Program::Reflection).offset,
        uniforms.reflection.offset
    );
    assert_eq!(
        uniforms.globals(Program::Terrain).offset,
        uniforms.scene.offset
    );
}

pub(super) fn record(
    slot: &mut Slot,
    commands: &Commands<'_>,
    streams: &mut Streams,
    resources: Resources<'_>,
) -> Result<Stats> {
    let cmd = slot.cmd;
    let gpu = slot.gpu.clone();
    let mut scene = commands.scene;
    // A clipped surface can leave a wet near plane without an exit pass.
    // Keep the scene sample grid separate from exit texture availability.
    let samples = resources.targets.key.samples.as_raw();
    let count = if samples <= 32 { samples as f32 } else { 1. };
    scene.cam_pos[3] = if gpu.limits.standard_sample_locations != 0 {
        count
    } else {
        -count
    };
    scene.horizon_color[3] = if commands.passes.contains(&Pass::WaterExit) {
        scene.cam_pos[3]
    } else {
        0.
    };
    let reflected = reflection_globals(
        scene,
        commands.frame.settings.projection_mode,
        commands.reflection,
    );
    let mut hand = scene;
    hand.water_top = hand.water_bottom;
    hand.horizon_color[3] = 0.;
    hand.view_proj = Mat4::perspective_rh(
        commands.frame.camera.fov_y,
        commands.render_extent[0] as f32 / commands.render_extent[1] as f32,
        100.,
        0.01,
    )
    .to_cols_array_2d();
    hand.view_proj_prev = hand.view_proj;
    if commands.frame.settings.projection_mode == ProjectionMode::Standard
        && commands.passes.contains(&Pass::Hand)
    {
        // Hand vertices already live in camera space. Rotate the world light
        // into that same basis before evaluating their material.
        hand.sun_dir = (world_to_view(&commands.sky) * glam::Vec4::from(scene.sun_dir)).to_array();
    }
    hand.shadow_params[2..].fill(0.);
    hand.volumetric_params[0] = 0.;
    hand.params[2] = 0.;
    hand.pbr_params[3] = 0.;
    let batches = streams.prepare(slot, commands, resources.slices)?;
    let instances = if batches.is_empty() {
        slot.upload(bytemuck::bytes_of(&Mat4::IDENTITY))?
    } else {
        let origin = commands.frame.camera.position.extend(0.);
        slot.upload_iter(commands.frame.draws.iter().map(|draw| {
            let mut model = draw.model;
            model.w_axis -= origin;
            model
        }))?
    };
    let mut shadows = commands.shadows;
    // One rasterizer subpixel in shadow texels. Keep at least the tested
    // 8-bit allowance for floating-point error on finer rasterizers.
    let bits = gpu.limits.sub_pixel_precision_bits.min(8);
    shadows.params[0] = 1. / (1_u32 << bits) as f32;
    let uniforms = Uniforms {
        scene: slot.upload(bytemuck::bytes_of(&scene))?,
        reflection: slot.upload(bytemuck::bytes_of(&reflected))?,
        hand: slot.upload(bytemuck::bytes_of(&hand))?,
        shadows: slot.upload(bytemuck::bytes_of(&shadows))?,
        instances,
    };
    slot.record_uploads(resources.meshes)?;
    let uploaded_bytes = resources.meshes.data().len() as u64 + resources.textures.record(cmd);
    resources.targets.initialize(cmd);
    slot.begin_passes();
    let stats = Stats {
        uploaded_bytes,
        meshes_visible: commands.visible.len() as u32,
        meshes_culled: (commands.frame.draws.len() - commands.visible.len()) as u32,
        ..Default::default()
    };
    let mut recorder = Recording {
        gpu,
        slot,
        cmd,
        commands,
        resources,
        uniforms,
        stats,
        lpv: 0,
        batches,
        shadow_set: None,
        terrain_set: None,
    };
    recorder.execute()?;
    Ok(recorder.stats)
}

impl Recording<'_> {
    fn execute(&mut self) -> Result<()> {
        let scene_pass = |pass: Pass| {
            matches!(
                pass,
                Pass::Sky
                    | Pass::Cloud
                    | Pass::Opaque
                    | Pass::Water
                    | Pass::CloudBehindWater
                    | Pass::Entity
                    | Pass::Outline
                    | Pass::Hand
            )
        };
        let mut scene_active = false;
        let mut resume_scene = false;
        let water = water_program(&self.gpu, self.commands, self.resources.targets);
        let sample_depth = sample_scene_depth(&self.gpu, self.commands, self.resources.targets);
        // Opaque and entity draws write depth. The water and cloud composites
        // and outline only read it. Hand clears it and needs write access again.
        let read_only = |pass: Pass| {
            sample_depth
                && matches!(
                    pass,
                    Pass::CloudBehindWater | Pass::Water | Pass::Cloud | Pass::Outline
                )
        };
        let mut passes = self.commands.passes.iter().copied().peekable();
        while let Some(pass) = passes.next() {
            self.gpu.diagnostics.mark(self.cmd, pass);
            if scene_pass(pass) && !scene_active {
                let t = self.resources.targets;
                let color = t.msaa.as_ref().unwrap_or(&t.hdr);
                self.begin_rendering(
                    &[color],
                    Some((&t.depth, None)),
                    t.msaa.as_ref().map(|_| &t.hdr),
                    resume_scene,
                    read_only(pass),
                )?;
                scene_active = true;
            }
            match pass {
                Pass::Shadow(i) => self.shadow(i as usize)?,
                Pass::Geometry => self.geometry()?,
                Pass::Reflection => self.reflection()?,
                Pass::WaterExit => self.water_exit()?,
                Pass::Sky => self.sky()?,
                Pass::CloudLayer => self.cloud_layer()?,
                Pass::Cloud | Pass::CloudBehindWater => self.composite_clouds(pass)?,
                Pass::Opaque => {
                    let wire = self.commands.frame.settings.wireframe && self.gpu.caps.wireframe;
                    self.draw(
                        if wire {
                            Program::Wireframe
                        } else {
                            Program::Terrain
                        },
                        Layer::Opaque,
                        None,
                    )?;
                }
                Pass::Entity => self.draw(Program::Terrain, Layer::Entity, None)?,
                Pass::Water => self.draw(water, Layer::Water, None)?,
                Pass::Outline => self.draw(Program::Outline, Layer::Outline, None)?,
                Pass::Hand => self.hand()?,
                Pass::Compose => self.compose()?,
                Pass::Ui => self.ui()?,
                Pass::Readback => self
                    .slot
                    .record_readback(&self.resources.targets.fixed.output)?,
                Pass::Taa => self.taa()?,
                Pass::Fxaa => self.fxaa()?,
                Pass::Bloom => self.bloom()?,
                Pass::Ssao => self.ssao()?,
                Pass::Lpv => self.lpv()?,
                Pass::Culling => self.cull()?,
            }
            if scene_active
                && !passes
                    .peek()
                    .is_some_and(|p| scene_pass(*p) && read_only(*p) == read_only(pass))
            {
                // Account for the multisample resolve with the scene which
                // produced it, before the subsequent post-processing pass.
                self.end();
                resume_scene = passes
                    .peek()
                    .is_some_and(|p| *p == Pass::CloudLayer || scene_pass(*p));
                if !resume_scene {
                    self.resources.targets.hdr.sampled(self.cmd);
                }
                scene_active = false;
            }
            self.slot.mark(pass);
        }
        Ok(())
    }

    fn pipeline(&self, kind: Program) -> &Pipeline {
        self.resources
            .pipelines
            .get(kind, self.resources.targets.key.samples)
    }

    fn begin(
        &self,
        colors: &[&Image],
        depth: Option<(&Image, Option<usize>)>,
        resolve: Option<&Image>,
        load: bool,
    ) -> Result<()> {
        self.begin_rendering(colors, depth, resolve, load, false)
    }

    fn begin_rendering(
        &self,
        colors: &[&Image],
        depth: Option<(&Image, Option<usize>)>,
        resolve: Option<&Image>,
        load: bool,
        read_only: bool,
    ) -> Result<()> {
        let primary = colors.first().copied().or(depth.map(|d| d.0)).unwrap();
        let [width, height] = primary.size();
        let area = vk::Rect2D::default().extent(vk::Extent2D { width, height });
        let viewport = vk::Viewport::default()
            .width(width as f32)
            .height(height as f32)
            .max_depth(1.);
        let mut bindings = [vk::RenderingAttachmentInfo::default(); 2];
        // The additive cloud targets start at zero optical thickness.
        let accumulating = self
            .resources
            .targets
            .clouds
            .as_ref()
            .is_some_and(|layer| layer.front.view == primary.view);
        // Reflection alpha marks opaque hits, including genuinely black ones.
        // The full clear also invalidates texels outside this frame's scissor.
        let reflection = primary.view == self.resources.targets.fixed.reflection.view;
        let clear_alpha = if accumulating || reflection { 0. } else { 1. };
        // Store disposable scene attachments across cloud and depth layout
        // changes, including color across the hand's return to writable depth.
        let sample_depth = sample_scene_depth(&self.gpu, self.commands, self.resources.targets);
        let preserve_scene = depth
            .is_some_and(|(d, _)| d.view == self.resources.targets.depth.view)
            && (self.commands.passes.contains(&Pass::CloudLayer) || sample_depth);
        let load_depth = preserve_scene && load && (read_only || !sample_depth);
        let store_scene =
            preserve_scene && (!load || (read_only && self.commands.passes.contains(&Pass::Hand)));
        for (&image, attachment) in colors.iter().zip(&mut bindings) {
            debug_assert!(
                !load || preserve_scene || image.store_op == vk::AttachmentStoreOp::STORE
            );
            image.transition(self.cmd, Layout::COLOR_ATTACHMENT_OPTIMAL);
            *attachment = vk::RenderingAttachmentInfo::default()
                .image_view(image.view)
                .image_layout(Layout::COLOR_ATTACHMENT_OPTIMAL)
                .load_op(if load {
                    vk::AttachmentLoadOp::LOAD
                } else {
                    vk::AttachmentLoadOp::CLEAR
                })
                .store_op(if store_scene {
                    vk::AttachmentStoreOp::STORE
                } else {
                    image.store_op
                })
                .clear_value(vk::ClearValue {
                    color: vk::ClearColorValue {
                        float32: [0., 0., 0., clear_alpha],
                    },
                });
            if let Some(target) = resolve {
                target.transition(self.cmd, Layout::COLOR_ATTACHMENT_OPTIMAL);
                *attachment = attachment
                    .resolve_image_view(target.view)
                    .resolve_image_layout(Layout::COLOR_ATTACHMENT_OPTIMAL)
                    .resolve_mode(vk::ResolveModeFlags::AVERAGE);
            }
        }
        let colors_info = &bindings[..colors.len()];
        let mut depth_attachment = None;
        if let Some((image, layer)) = depth {
            let layout = if read_only {
                Layout::DEPTH_STENCIL_READ_ONLY_OPTIMAL
            } else {
                Layout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL
            };
            // The validated graph emits 0..4 in order. The first cascade
            // transitions the whole array, subsequent cascades clear/write
            // disjoint layers, and the last publishes all four to samplers.
            // Ordinary depth targets still synchronize repeated writes.
            if layer.is_none_or(|index| index == 0) {
                image.transition(self.cmd, layout);
            }
            let view = layer.map_or(image.view, |i| image.slices[i]);
            depth_attachment = Some(
                vk::RenderingAttachmentInfo::default()
                    .image_view(view)
                    .image_layout(layout)
                    .load_op(if load_depth {
                        vk::AttachmentLoadOp::LOAD
                    } else {
                        vk::AttachmentLoadOp::CLEAR
                    })
                    // Even DONT_CARE can write and race the fragment fetch.
                    // The only subsequent depth user is the hand, which clears.
                    .store_op(if read_only {
                        debug_assert!(self.gpu.store_none);
                        vk::AttachmentStoreOp::NONE
                    } else if preserve_scene && !load {
                        vk::AttachmentStoreOp::STORE
                    } else {
                        image.store_op
                    })
                    .clear_value(vk::ClearValue {
                        depth_stencil: vk::ClearDepthStencilValue::default(),
                    }),
            );
        }
        if self.gpu.legacy.is_some() {
            self.resources.targets.framebuffers.begin(
                self.cmd,
                area,
                primary.samples,
                colors,
                colors_info,
                depth_attachment.as_ref(),
            )?;
        } else {
            let mut rendering = vk::RenderingInfo::default()
                .render_area(area)
                .layer_count(1)
                .color_attachments(colors_info);
            if let Some(depth) = depth_attachment.as_ref() {
                rendering = rendering.depth_attachment(depth);
            }
            // SAFETY: Attachments share extent and sample count. Optional resolve
            // points at single-sample HDR. Dynamic rendering is enabled.
            unsafe { self.gpu.raw.cmd_begin_rendering(self.cmd, &rendering) };
        }
        // SAFETY: Viewport and scissor cover this target in both modes.
        unsafe {
            self.gpu.raw.cmd_set_viewport(self.cmd, 0, &[viewport]);
            self.gpu.raw.cmd_set_scissor(self.cmd, 0, &[area]);
        }
        Ok(())
    }
    fn end(&self) {
        // SAFETY: Called once after a matching begin on this command buffer.
        unsafe {
            if self.gpu.legacy.is_some() {
                self.gpu.raw.cmd_end_render_pass(self.cmd);
            } else {
                self.gpu.raw.cmd_end_rendering(self.cmd);
            }
        }
    }

    fn sampled(&self, image: &Image, key: Sampler) -> Binding {
        let key = match key {
            // Float32 environment and lighting textures can be sampleable
            // without supporting linear filtering. Preserve compare samplers.
            Sampler::Linear | Sampler::Anisotropic(_) if !image.linear_filter => Sampler::Nearest,
            _ => key,
        };
        Binding::Image(image.descriptor(self.resources.samplers.get(key)))
    }
    fn tex(&self, id: TextureId, key: Sampler) -> Binding {
        self.sampled(self.resources.textures.get(id), key)
    }
    fn bind(&self, kind: Program, bindings: &[Binding]) -> Result<&Pipeline> {
        let p = self.pipeline(kind);
        let set = self.slot.set(p, bindings)?;
        p.bind(self.cmd, set);
        Ok(p)
    }
    fn fullscreen(
        &mut self,
        kind: Program,
        target: &Image,
        bindings: &[Binding],
        push: &[f32],
    ) -> Result<()> {
        self.begin(&[target], None, None, false)?;
        let p = self.bind(kind, bindings)?;
        assert!(push.len() <= 32);
        // SAFETY: The fullscreen shader synthesizes three vertices. Inputs
        // reference previously transitioned images and checked push ranges.
        unsafe {
            if !push.is_empty() {
                self.gpu.raw.cmd_push_constants(
                    self.cmd,
                    p.layout,
                    vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT,
                    0,
                    bytemuck::cast_slice(push),
                );
            }
            self.gpu.raw.cmd_draw(self.cmd, 3, 1, 0, 0);
        }
        self.stats.draw_calls += 1;
        self.end();
        target.sampled(self.cmd);
        Ok(())
    }
}

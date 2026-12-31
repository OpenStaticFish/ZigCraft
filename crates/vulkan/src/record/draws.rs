use super::*;
use Binding::Buffer as B;
use std::collections::HashMap;
use zc_render_api::UiVertex;

#[repr(C, align(16))]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct CloudResolve {
    index: u32,
    fog_end: f32,
    padding: [f32; 2],
    inverse_view_projection: zc_render_api::Matrix,
}

const _: () = {
    assert!(size_of::<CloudResolve>() == 80);
    assert!(std::mem::offset_of!(CloudResolve, fog_end) == 4);
    assert!(std::mem::offset_of!(CloudResolve, inverse_view_projection) == 16);
};

impl Recording<'_> {
    /// All four cascades address one instance array with separate push
    /// constants. Opaque terrain and entities likewise share a
    /// descriptor set. Reflection, water and hand retain their own bindings.
    fn bind_scene(&mut self, program: Program) -> Result<()> {
        let cached = match program {
            Program::Shadow => self.shadow_set,
            Program::Terrain => self.terrain_set,
            _ => None,
        };
        let set = if let Some(set) = cached {
            set
        } else {
            let set = self.scene_set(program)?;
            match program {
                Program::Shadow => self.shadow_set = Some(set),
                Program::Terrain => self.terrain_set = Some(set),
                _ => {}
            }
            set
        };
        self.pipeline(program).bind(self.cmd, set);
        Ok(())
    }

    fn scene_set(&self, program: Program) -> Result<vk::DescriptorSet> {
        let set = |bindings: &[Binding]| self.slot.set(self.pipeline(program), bindings);
        let t = self.resources.targets;
        let settings = self.commands.frame.settings;
        let reference = settings.projection_mode == ProjectionMode::Reference;
        let env = Sampler::Anisotropic(settings.anisotropic_filtering);
        let atlas = if settings.atlas_mipmaps {
            // Trilinear only: atlas.glsl wraps each directional tap inside
            // the tile. Hardware anisotropy would reach adjacent tiles.
            Sampler::Anisotropic(1)
        } else {
            Sampler::Nearest
        };
        // With texturing disabled terrain is solid, including cutout tiles.
        // Depth and shadow shaders still sample alpha, so give both the same
        // opaque mask. Archived comparisons retain the original atlas alpha.
        let diffuse = if !reference
            && !settings.textures
            && matches!(program, Program::Geometry | Program::Shadow)
        {
            self.tex(TextureId::WHITE, Sampler::Nearest)
        } else if matches!(program, Program::Water | Program::WaterMs) {
            self.tex(TextureId::ATLAS, atlas)
        } else {
            self.sampled(self.resources.textures.cutout_atlas(), atlas)
        };
        let instances = B(self.uniforms.instances);
        let globals = B(self.uniforms.globals(program));
        // Reflections are recorded before the main camera's exit depth.
        // Never bind a retained image unless this frame has written it.
        let water_exit = || {
            if !matches!(program, Program::Reflection | Program::Hand)
                && self.commands.passes.contains(&Pass::WaterExit)
            {
                self.sampled(t.water_exit.as_ref().unwrap(), Sampler::Nearest)
            } else {
                self.tex(TextureId::WHITE, Sampler::Nearest)
            }
        };
        let normal = self.tex(TextureId::NORMAL, atlas);
        let shadows = B(self.uniforms.shadows);
        let cmp = self.sampled(&t.fixed.shadow, Sampler::Shadow);
        let environment = self.tex(TextureId::ENVIRONMENT, env);
        match program {
            Program::Shadow => set(&[diffuse, instances]),
            Program::Sky => set(&[globals, shadows, cmp, water_exit()]),
            Program::Geometry => set(&[globals, diffuse, instances, normal]),
            Program::Outline | Program::WaterDepth | Program::WaterExit => {
                set(&[globals, instances])
            }
            Program::CloudDry => {
                set(&[globals, self.sampled(&t.depth, Sampler::Nearest), instances])
            }
            Program::Cloud => set(&[
                globals,
                self.sampled(
                    &t.clouds
                        .as_ref()
                        .unwrap()
                        .water
                        .as_ref()
                        .unwrap()
                        .water_depth,
                    Sampler::Nearest,
                ),
                self.sampled(&t.depth, Sampler::Nearest),
                instances,
            ]),
            Program::Water | Program::WaterMs => {
                let prepass = if !settings.water_uses_depth() {
                    self.tex(TextureId::WHITE, Sampler::Nearest)
                } else {
                    self.sampled(&t.geometry_depth, Sampler::Nearest)
                };
                let reflection = self.sampled(&t.fixed.reflection, Sampler::Linear);
                if program == Program::WaterMs {
                    let depth = t
                        .depth
                        .descriptor(self.resources.samplers.get(Sampler::Nearest))
                        .image_layout(Layout::DEPTH_STENCIL_READ_ONLY_OPTIMAL);
                    set(&[
                        globals,
                        diffuse,
                        instances,
                        reflection,
                        prepass,
                        water_exit(),
                        Binding::Image(depth),
                    ])
                } else {
                    set(&[
                        globals,
                        diffuse,
                        instances,
                        reflection,
                        prepass,
                        water_exit(),
                    ])
                }
            }
            _ => {
                let [r, g, b] = t.fixed.radiance[self.lpv]
                    .each_ref()
                    .map(|grid| self.sampled(grid, Sampler::Linear));
                set(&[
                    globals,
                    diffuse,
                    shadows,
                    cmp,
                    self.sampled(&t.fixed.shadow, Sampler::Nearest),
                    instances,
                    normal,
                    self.tex(TextureId::ROUGHNESS, atlas),
                    self.tex(TextureId::DISPLACEMENT, atlas),
                    environment,
                    self.sampled(&t.blur, Sampler::Linear),
                    r,
                    g,
                    b,
                    water_exit(),
                ])
            }
        }
    }

    pub(super) fn shadow(&mut self, index: usize) -> Result<()> {
        let shadow = &self.resources.targets.fixed.shadow;
        self.begin(&[], Some((shadow, Some(index))), None, false)?;
        self.draw(Program::Shadow, Layer::Opaque, Some(index))?;
        self.end();
        if index == 3 {
            shadow.sampled(self.cmd);
        }
        Ok(())
    }

    pub(super) fn geometry(&mut self) -> Result<()> {
        let t = self.resources.targets;
        self.begin(
            &[&t.normals, &t.velocity],
            Some((&t.geometry_depth, None)),
            None,
            false,
        )?;
        self.draw(Program::Geometry, Layer::Opaque, None)?;
        self.end();
        t.geometry_depth.sampled(self.cmd);
        if t.key.ssao {
            t.normals.sampled(self.cmd);
        }
        if t.key.taa {
            t.velocity.sampled(self.cmd);
        }
        Ok(())
    }

    pub(super) fn water_exit(&mut self) -> Result<()> {
        let t = self.resources.targets;
        let exit = t.water_exit.as_ref().unwrap();
        // The scene has not started yet. Borrow its matching sample grid
        // until the first sky/opaque pass clears depth again.
        let depth = if t.msaa.is_some() { &t.depth } else { exit };
        self.begin(&[], Some((depth, None)), None, false)?;
        self.draw(Program::WaterExit, Layer::Water, None)?;
        self.end();
        depth.sampled(self.cmd);
        if t.msaa.is_some() {
            self.fullscreen(
                Program::WaterExitResolve,
                exit,
                &[self.sampled(depth, Sampler::Nearest)],
                &[],
            )?;
        }
        Ok(())
    }

    pub(super) fn reflection(&mut self) -> Result<()> {
        let t = self.resources.targets;
        self.begin(
            &[&t.fixed.reflection],
            Some((&t.fixed.reflection_depth, None)),
            None,
            false,
        )?;
        let [x, y, width, height] = self
            .commands
            .reflection_bounds
            .scissor(t.fixed.reflection.size());
        let rect = vk::Rect2D {
            offset: vk::Offset2D {
                x: x as i32,
                y: y as i32,
            },
            extent: vk::Extent2D { width, height },
        };
        // SAFETY: The scissor is clamped to the reflection attachment.
        unsafe {
            self.gpu.raw.cmd_set_scissor(self.cmd, 0, &[rect]);
        }
        self.draw(Program::Reflection, Layer::Opaque, None)?;
        self.end();
        t.fixed.reflection.sampled(self.cmd);
        Ok(())
    }

    pub(super) fn cloud_layer(&mut self) -> Result<()> {
        let t = self.resources.targets.clouds.as_ref().unwrap();
        self.resources.targets.depth.sampled(self.cmd);
        if self.commands.passes.contains(&Pass::Water) {
            let water = t.water.as_ref().unwrap();
            self.begin(&[], Some((&water.water_depth, None)), None, false)?;
            self.draw(Program::WaterDepth, Layer::Water, None)?;
            self.end();
            water.water_depth.sampled(self.cmd);
            self.begin(&[&t.front, &water.behind], None, None, false)?;
            self.draw(Program::Cloud, Layer::Cloud, None)?;
            self.end();
            water.behind.sampled(self.cmd);
        } else {
            self.begin(&[&t.front], None, None, false)?;
            self.draw(Program::CloudDry, Layer::Cloud, None)?;
            self.end();
        }
        t.front.sampled(self.cmd);
        Ok(())
    }

    pub(super) fn composite_clouds(&mut self, pass: Pass) -> Result<()> {
        let t = self.resources.targets.clouds.as_ref().unwrap();
        let layer = if pass == Pass::CloudBehindWater {
            &t.water.as_ref().unwrap().behind
        } else {
            &t.front
        };
        let scene = &self.commands.scene;
        let mut push = CloudResolve::default();
        let split = t.water.as_ref().filter(|_| {
            pass == Pass::Cloud
                && self.commands.passes.contains(&Pass::Water)
                && scene.params[2] > 0.5
                && scene.fog_color[3] > 0.
        });
        let (rear, depth) = if let Some(water) = split {
            push.fog_end = scene.fog_color[3];
            push.inverse_view_projection = Mat4::from_cols_array_2d(&scene.view_proj)
                .inverse()
                .to_cols_array_2d();
            (&water.behind, &water.water_depth)
        } else {
            (layer, layer)
        };
        let p = self.bind(
            Program::CloudComposite,
            &[
                self.sampled(layer, Sampler::Nearest),
                self.sampled(rear, Sampler::Nearest),
                self.sampled(depth, Sampler::Nearest),
            ],
        )?;
        let count = if self.gpu.sample_shading {
            1
        } else {
            layer.samples.as_raw()
        };
        for sample in 0..count {
            push.index = sample;
            p.push(self.cmd, &push);
            // SAFETY: Fullscreen vertex shader uses only gl_VertexIndex.
            // Use gl_SampleID, or a draw per sample on devices without it.
            unsafe { self.gpu.raw.cmd_draw(self.cmd, 3, 1, 0, 0) };
        }
        self.stats.draw_calls += count;
        Ok(())
    }

    pub(super) fn sky(&mut self) -> Result<()> {
        self.bind_scene(Program::Sky)?;
        let p = self.pipeline(Program::Sky);
        p.push(self.cmd, &self.commands.sky);
        let instances = if self.commands.frame.settings.fog {
            self.water_samples(true)
        } else {
            1
        };
        // SAFETY: The sky shader uses gl_VertexIndex for a fullscreen triangle.
        unsafe {
            self.gpu.raw.cmd_draw(self.cmd, 3, instances, 0, 0);
        }
        self.stats.draw_calls += 1;
        Ok(())
    }

    pub(super) fn hand(&mut self) -> Result<()> {
        let [width, height] = self.commands.render_extent;
        let clear = vk::ClearAttachment::default()
            .aspect_mask(vk::ImageAspectFlags::DEPTH)
            .clear_value(vk::ClearValue {
                depth_stencil: vk::ClearDepthStencilValue::default(),
            });
        let region = vk::ClearRect::default()
            .layer_count(1)
            .rect(vk::Rect2D::default().extent(vk::Extent2D { width, height }));
        // SAFETY: Active main rendering scope has a matching depth attachment.
        unsafe {
            self.gpu
                .raw
                .cmd_clear_attachments(self.cmd, &[clear], &[region]);
        }
        self.draw(Program::Hand, Layer::Hand, None)
    }

    // Only entering surfaces need the exit grid when the near plane is dry.
    fn water_samples(&self, near_only: bool) -> u32 {
        let scene = &self.commands.scene;
        if self.commands.passes.contains(&Pass::WaterExit)
            && (!near_only || scene.water_top != scene.water_bottom)
        {
            self.resources.targets.key.samples.as_raw()
        } else {
            1
        }
    }

    pub(super) fn draw(
        &mut self,
        program: Program,
        layer: Layer,
        cascade: Option<usize>,
    ) -> Result<()> {
        let mut draws = 1;
        if matches!(program, Program::Terrain | Program::Wireframe) {
            // Without stream fade there are only wet and dry groups.
            draws = self.water_samples(true);
            if !self.commands.frame.settings.fog {
                draws = draws.min(2);
            }
        }
        for index in 0..draws {
            self.draw_masked(program, layer, cascade, index)?;
        }
        Ok(())
    }

    fn draw_masked(
        &mut self,
        program: Program,
        layer: Layer,
        cascade: Option<usize>,
        sample_index: u32,
    ) -> Result<()> {
        let commands = self.commands;
        let indices = if let Some(i) = cascade {
            commands.casters[i]
        } else if program == Program::Reflection {
            commands.reflected
        } else {
            commands.visible
        };
        self.bind_scene(program)?;
        let p = self.pipeline(program);
        // Clouds and water use direct draws, leaving the instance index
        // available for selecting a sample without sample-rate shading.
        let instances = if program == Program::CloudDry && !self.gpu.sample_shading {
            self.resources.targets.key.samples.as_raw()
        } else if matches!(program, Program::Water | Program::WaterMs) {
            self.water_samples(false)
        } else {
            1
        };
        let mut page = None;
        let batch = self
            .batches
            .iter()
            .find(|b| b.matches(program, layer, cascade));
        let (mut calls, mut vertices) = if let Some(batch) = batch {
            self.indirect(batch, p, sample_index)
        } else {
            (0, 0)
        };
        for &i in indices {
            let draw = &commands.frame.draws[i];
            if cascade.is_none() && draw.layer != layer {
                continue;
            }
            if batch.is_some() && (cascade.is_some() || draw.tint == Vec3::ONE) {
                continue;
            }
            let slice = self.resources.slices[i];
            let mut model = draw.model;
            if draw.layer != Layer::Hand {
                model.w_axis -= commands.frame.camera.position.extend(0.);
            }
            let color = if let Some(index) = cascade {
                model = Mat4::from_cols_array_2d(&commands.shadows.matrices[index]) * model;
                [0., 1., index as f32, commands.shadows.texel_size[index]]
            } else {
                // terrain.vert uses 2 for local normals and 1 for normals
                // already baked into the mesh's lighting coordinates.
                let local = matches!(draw.layer, Layer::Entity | Layer::Hand)
                    && commands.frame.settings.projection_mode == ProjectionMode::Standard;
                draw.tint.extend(if local { 2. } else { 1. }).to_array()
            };
            let mut push = [0f32; 21];
            push[..16].copy_from_slice(&model.to_cols_array());
            push[16..20].copy_from_slice(&color);
            push[20] = if program == Program::Water {
                // The prepass still supplies lava at every sample count, but
                // is only a valid bank contact at 1x, including on fallback.
                f32::from(
                    commands.frame.settings.water_uses_depth()
                        && self.resources.targets.msaa.is_none(),
                )
            } else {
                sample_index as f32
            };
            p.push(self.cmd, &push);
            // SAFETY: Every slice is exclusively allocated inside this page,
            // retained to frame retirement and encoded with the checked ABI.
            unsafe {
                if page != Some(slice.page) {
                    self.gpu.raw.cmd_bind_vertex_buffers(
                        self.cmd,
                        0,
                        &[self.resources.meshes.page(slice.page)],
                        &[0],
                    );
                    page = Some(slice.page);
                }
                self.gpu
                    .raw
                    .cmd_draw(self.cmd, slice.count, instances, slice.first, 0);
            }
            vertices += u64::from(slice.count) * u64::from(instances);
            calls += 1;
        }
        self.stats.draw_calls += calls;
        self.stats.vertices += vertices;
        Ok(())
    }

    fn shadow_preview(&mut self, cascade: u8) -> Result<()> {
        let t = self.resources.targets;
        let [w, h] = t.key.output;
        let edge = (w.min(h) / 3).clamp(1, 320) as f32;
        let width = w as f32;
        let height = h as f32;
        let left = width - edge;
        let quad = [
            [left, 0., 0., 0.],
            [width, 0., 1., 0.],
            [width, edge, 1., 1.],
            [left, 0., 0., 0.],
            [width, edge, 1., 1.],
            [left, edge, 0., 1.],
        ];
        let vertices = self.slot.upload(bytemuck::cast_slice(&quad))?;
        let depth = t
            .fixed
            .shadow
            .descriptor(self.resources.samplers.get(Sampler::Nearest))
            .image_view(t.fixed.shadow.slices[cascade as usize]);
        let projection = Mat4::orthographic_rh(0., width, height, 0., -1., 1.);
        self.begin(&[&t.fixed.output], None, None, true)?;
        let p = self.bind(Program::ShadowPreview, &[Binding::Image(depth)])?;
        p.push(self.cmd, &projection.to_cols_array());
        // SAFETY: This is the selected 2D view of a completed, sampleable
        // cascade. The six packed float4s match the preview pipeline.
        unsafe {
            self.gpu
                .raw
                .cmd_bind_vertex_buffers(self.cmd, 0, &[vertices.buffer], &[0]);
            self.gpu.raw.cmd_draw(self.cmd, 6, 1, 0, 0);
        }
        self.stats.draw_calls += 1;
        self.stats.vertices += 6;
        self.end();
        Ok(())
    }

    pub(super) fn ui(&mut self) -> Result<()> {
        if let Some(cascade) = self.commands.frame.settings.shadow_map_preview {
            self.shadow_preview(cascade)?;
        }
        let ui = &self.commands.frame.ui;
        if ui.vertices.is_empty() {
            return Ok(());
        }
        let vertices = self.slot.upload(bytemuck::cast_slice(&ui.vertices))?;
        let t = self.resources.targets;
        self.begin(&[&t.fixed.output], None, None, true)?;
        let [width, height] = t.key.output;
        let projection = Mat4::orthographic_rh(0., width as f32, height as f32, 0., -1., 1.);
        let mut push = [0f32; 18];
        push[..16].copy_from_slice(&projection.to_cols_array());
        let pipeline = self.pipeline(Program::Ui);
        pipeline.push(self.cmd, &push);
        const {
            assert!(std::mem::size_of::<UiVertex>() == 32);
        }
        // SAFETY: This slot owns the complete validated contiguous UI stream.
        unsafe {
            self.gpu
                .raw
                .cmd_bind_vertex_buffers(self.cmd, 0, &[vertices.buffer], &[0]);
        }
        let mut sets = HashMap::new();
        let mut calls = 0;
        for batch in &ui.batches {
            if batch
                .first
                .checked_add(batch.count)
                .is_none_or(|end| end as usize > ui.vertices.len())
            {
                return Err(RenderError::Invalid("UI batch outside vertex buffer"));
            }
            let [x, y, w, h] = batch.scissor.unwrap_or([0, 0, width, height]);
            if x >= width || y >= height || w == 0 || h == 0 {
                continue;
            }
            let set = if let Some(&set) = sets.get(&batch.texture) {
                set
            } else {
                let filter = if matches!(batch.texture, TextureId::ATLAS | TextureId::MAP) {
                    Sampler::Nearest
                } else {
                    Sampler::Linear
                };
                let set = self
                    .slot
                    .set(pipeline, &[self.tex(batch.texture, filter)])?;
                sets.insert(batch.texture, set);
                set
            };
            pipeline.bind(self.cmd, set);
            let area = vk::Rect2D {
                offset: vk::Offset2D {
                    x: x as i32,
                    y: y as i32,
                },
                extent: vk::Extent2D {
                    width: w.min(width - x),
                    height: h.min(height - y),
                },
            };
            // SAFETY: Scissor is intersected with the display and draw bounds
            // are checked above, including overflow.
            unsafe {
                self.gpu.raw.cmd_set_scissor(self.cmd, 0, &[area]);
                self.gpu
                    .raw
                    .cmd_draw(self.cmd, batch.count, 1, batch.first, 0);
            }
            calls += 1;
        }
        self.end();
        self.stats.draw_calls += calls;
        self.stats.vertices += ui.vertices.len() as u64;
        Ok(())
    }
}

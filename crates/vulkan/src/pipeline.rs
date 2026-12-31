//! Data-driven Vulkan pipeline cache. Each program declares the exact resource
//! signature used for a draw. Modules live only through pipeline creation.
use super::*;
use ash::vk::{DescriptorType as Desc, Format, ShaderStageFlags as Shader};
use std::{
    collections::{HashMap, HashSet},
    io::Cursor,
};
use zc_shaders::shader;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Program {
    Shadow,
    Geometry,
    Reflection,
    Sky,
    Cloud,
    CloudDry,
    CloudComposite,
    WaterDepth,
    WaterExit,
    WaterExitResolve,
    Terrain,
    Wireframe,
    Water,
    WaterMs,
    Outline,
    Hand,
    Ssao(u8),
    Blur,
    Taa,
    Down,
    Up,
    Compose,
    Fxaa,
    Ui,
    ShadowPreview,
    LpvInject,
    LpvPropagate,
    Cull,
    Robustness,
    Mesh,
    ReduceDepth,
}

const UBO: Desc = Desc::UNIFORM_BUFFER;
const SSBO: Desc = Desc::STORAGE_BUFFER;
const TEX: Desc = Desc::COMBINED_IMAGE_SAMPLER;
const STORAGE: Desc = Desc::STORAGE_IMAGE;

impl Program {
    pub fn bindings(self) -> &'static [(u32, Desc)] {
        use Program::*;
        match self {
            Shadow => &[(1, TEX), (5, SSBO)],
            Sky => &[(0, UBO), (2, UBO), (3, TEX), (14, TEX)],
            CloudComposite => &[(0, TEX), (1, TEX), (2, TEX)],
            Geometry => &[(0, UBO), (1, TEX), (5, SSBO), (6, TEX)],
            Outline | WaterDepth | WaterExit => &[(0, UBO), (5, SSBO)],
            CloudDry => &[(0, UBO), (2, TEX), (5, SSBO)],
            Cloud => &[(0, UBO), (1, TEX), (2, TEX), (5, SSBO)],
            Terrain | Reflection | Hand | Wireframe => &[
                (0, UBO),
                (1, TEX),
                (2, UBO),
                (3, TEX),
                (4, TEX),
                (5, SSBO),
                (6, TEX),
                (7, TEX),
                (8, TEX),
                (9, TEX),
                (10, TEX),
                (11, TEX),
                (12, TEX),
                (13, TEX),
                (14, TEX),
            ],
            Water => &[
                (0, UBO),
                (1, TEX),
                (5, SSBO),
                (14, TEX),
                (15, TEX),
                (16, TEX),
            ],
            WaterMs => &[
                (0, UBO),
                (1, TEX),
                (5, SSBO),
                (14, TEX),
                (15, TEX),
                (16, TEX),
                (17, TEX),
            ],
            Ssao(_) => &[(0, TEX), (1, TEX), (2, TEX), (3, UBO)],
            Blur | Down | Fxaa | Ui | ShadowPreview | WaterExitResolve => &[(0, TEX)],
            Up => &[(0, TEX), (1, TEX)],
            Taa => &[(0, TEX), (1, TEX), (2, TEX)],
            Compose => &[(0, TEX), (1, UBO), (2, TEX), (3, TEX)],
            LpvInject => &[(0, STORAGE), (1, STORAGE), (2, STORAGE), (3, SSBO)],
            LpvPropagate => &[
                (0, STORAGE),
                (1, STORAGE),
                (2, STORAGE),
                (3, STORAGE),
                (4, STORAGE),
                (5, STORAGE),
                (6, SSBO),
            ],
            Mesh => &[(0, SSBO), (1, SSBO), (2, SSBO), (3, SSBO)],
            ReduceDepth => &[(0, TEX), (1, STORAGE)],
            Cull | Robustness => &[(0, SSBO), (1, SSBO)],
        }
    }

    pub fn compute(self) -> bool {
        matches!(
            self,
            Self::LpvInject
                | Self::LpvPropagate
                | Self::Cull
                | Self::Robustness
                | Self::Mesh
                | Self::ReduceDepth
        )
    }

    fn stages(self) -> Shader {
        if self.compute() {
            Shader::COMPUTE
        } else {
            Shader::VERTEX | Shader::FRAGMENT
        }
    }

    fn code(self, gpu: &Gpu, samples: vk::SampleCountFlags) -> (&'static [u8], &'static [u8]) {
        use Program::*;
        match self {
            Cloud if samples != vk::SampleCountFlags::TYPE_1 => {
                debug_assert!(gpu.sample_shading);
                (shader!("cloud.vert"), shader!("cloud_sample.frag"))
            }
            CloudDry if samples != vk::SampleCountFlags::TYPE_1 && gpu.sample_shading => {
                (shader!("cloud.vert"), shader!("cloud_dry_sample.frag"))
            }
            CloudDry if samples != vk::SampleCountFlags::TYPE_1 => {
                (shader!("cloud.vert"), shader!("cloud_dry_ms.frag"))
            }
            CloudDry => (shader!("cloud.vert"), shader!("cloud_dry.frag")),
            Cloud => (shader!("cloud.vert"), shader!("cloud.frag")),
            Terrain | Wireframe | Hand | Reflection => {
                (shader!("terrain.vert"), shader!("terrain.frag"))
            }
            Geometry => (shader!("g_pass.vert"), shader!("g_pass.frag")),
            Outline => (shader!("outline.vert"), shader!("outline.frag")),
            Sky => (shader!("sky.vert"), shader!("sky.frag")),
            WaterDepth => (shader!("water_depth.vert"), shader!("water_depth.frag")),
            WaterExit => (shader!("water_exit.vert"), shader!("water_depth.frag")),
            WaterExitResolve => (
                shader!("post_process.vert"),
                shader!("water_exit_resolve.frag"),
            ),
            CloudComposite if samples != vk::SampleCountFlags::TYPE_1 && gpu.sample_shading => (
                shader!("post_process.vert"),
                shader!("cloud_composite_sample.frag"),
            ),
            CloudComposite if samples != vk::SampleCountFlags::TYPE_1 => (
                shader!("post_process.vert"),
                shader!("cloud_composite_ms.frag"),
            ),
            CloudComposite => (
                shader!("post_process.vert"),
                shader!("cloud_composite.frag"),
            ),
            Water => (shader!("water.vert"), shader!("water.frag")),
            WaterMs => (shader!("water.vert"), shader!("water_ms.frag")),
            Shadow => (shader!("shadow.vert"), shader!("shadow.frag")),
            ShadowPreview => (shader!("debug_shadow.vert"), shader!("debug_shadow.frag")),
            Ui => (shader!("ui_rml.vert"), shader!("ui_rml_tex.frag")),
            Compose => (shader!("post_process.vert"), shader!("post_process.frag")),
            Fxaa => (shader!("fxaa.vert"), shader!("fxaa.frag")),
            Taa => (shader!("taa.vert"), shader!("taa.frag")),
            Ssao(_) => (shader!("ssao.vert"), shader!("ssao.frag")),
            Blur => (shader!("ssao.vert"), shader!("ssao_blur.frag")),
            Down => (
                shader!("bloom_downsample.vert"),
                shader!("bloom_downsample.frag"),
            ),
            Up => (
                shader!("bloom_upsample.vert"),
                shader!("bloom_upsample.frag"),
            ),
            LpvInject => (shader!("lpv_inject.comp"), &[]),
            LpvPropagate => (shader!("lpv_propagate.comp"), &[]),
            Cull => (shader!("cull_draws.comp"), &[]),
            Mesh => (shader!("mesh.comp"), &[]),
            ReduceDepth => (shader!("depth_pyramid.comp"), &[]),
            Robustness => (shader!("robustness.comp"), &[]),
        }
    }

    fn colors(self, gpu: &Gpu) -> &'static [Format] {
        use Program::*;
        match self {
            Shadow | WaterDepth | WaterExit => &[],
            WaterExitResolve => &[FLOAT4],
            Geometry => &[UNORM, VELOCITY],
            Cloud => &[HDR, HDR],
            Ssao(_) | Blur => &[AO],
            Compose | Ui | Fxaa | ShadowPreview if output_format(gpu) == UNORM => &[UNORM],
            Compose | Ui | Fxaa | ShadowPreview => &[DISPLAY],
            _ => &[HDR],
        }
    }

    fn depth(self) -> bool {
        use Program::*;
        matches!(
            self,
            Shadow
                | Geometry
                | Reflection
                | Sky
                | WaterDepth
                | WaterExit
                | CloudComposite
                | Terrain
                | Wireframe
                | Water
                | WaterMs
                | Outline
                | Hand
        )
    }

    fn samples(self, samples: vk::SampleCountFlags) -> vk::SampleCountFlags {
        use Program::*;
        if matches!(
            self,
            Sky | Cloud
                | CloudDry
                | CloudComposite
                | Terrain
                | Wireframe
                | Water
                | WaterMs
                | WaterDepth
                | WaterExit
                | Outline
                | Hand
        ) {
            samples
        } else {
            vk::SampleCountFlags::TYPE_1
        }
    }

    fn input(self) -> &'static [(u32, Format)] {
        use Format as F;
        use Program::*;
        match self {
            ShadowPreview => &[(0, F::R32G32_SFLOAT), (8, F::R32G32_SFLOAT)],
            Ui => &[
                (0, F::R32G32_SFLOAT),
                (8, F::R32G32B32A32_SFLOAT),
                (24, F::R32G32_SFLOAT),
            ],
            Outline => &[(0, F::R32G32B32_SFLOAT), (12, F::R32_UINT)],
            WaterDepth => &[(0, F::R32G32B32_SFLOAT)],
            WaterExit => &[
                (0, F::R32G32B32_SFLOAT),
                (16, F::R32_UINT),
                (28, F::R32_UINT),
            ],
            Shadow | Geometry => &[
                (0, F::R32G32B32_SFLOAT),
                (16, F::R32_UINT),
                (20, F::R16G16_SFLOAT),
                (24, F::R32_UINT),
            ],
            Cloud | CloudDry => &[
                (0, F::R32G32B32_SFLOAT),
                (12, F::R32_UINT),
                (16, F::R32_UINT),
                (28, F::R32_UINT),
            ],
            Terrain | Hand | Reflection | Wireframe | Water | WaterMs => &[
                (0, F::R32G32B32_SFLOAT),
                (12, F::R32_UINT),
                (16, F::R32_UINT),
                (20, F::R16G16_SFLOAT),
                (24, F::R32_UINT),
                (28, F::R32_UINT),
            ],
            _ => &[],
        }
    }
}

struct Module<'a>(&'a ash::Device, vk::ShaderModule);

impl<'a> Module<'a> {
    fn create(device: &'a ash::Device, bytes: &[u8]) -> Result<Self> {
        let words = ash::util::read_spv(&mut Cursor::new(bytes))
            .map_err(|e| RenderError::Device(e.to_string()))?;
        let info = vk::ShaderModuleCreateInfo::default().code(&words);
        // SAFETY: These are the build's validated SPIR-V words, with the
        // alignment required by Vulkan. Module is retained through linking.
        unsafe { device.create_shader_module(&info, None) }
            .context("create shader module")
            .map(|m| Self(device, m))
    }

    fn stage(&self, stage: Shader) -> vk::PipelineShaderStageCreateInfo<'_> {
        vk::PipelineShaderStageCreateInfo::default()
            .module(self.1)
            .name(c"main")
            .stage(stage)
    }
}
impl Drop for Module<'_> {
    fn drop(&mut self) {
        // SAFETY: A linked pipeline no longer needs its modules.
        unsafe {
            self.0.destroy_shader_module(self.1, None);
        }
    }
}

pub struct Pipeline {
    gpu: Gpu,
    pub program: Program,
    pub raw: vk::Pipeline,
    pub set_layout: vk::DescriptorSetLayout,
    pub layout: vk::PipelineLayout,
}

impl Pipeline {
    fn new(gpu: &Gpu, program: Program, samples: vk::SampleCountFlags) -> Result<Self> {
        let mut pipeline = Self {
            gpu: gpu.clone(),
            program,
            raw: vk::Pipeline::null(),
            set_layout: vk::DescriptorSetLayout::null(),
            layout: vk::PipelineLayout::null(),
        };
        let entries = program
            .bindings()
            .iter()
            .map(|&(binding, kind)| {
                vk::DescriptorSetLayoutBinding::default()
                    .binding(binding)
                    .descriptor_count(1)
                    .descriptor_type(kind)
                    .stage_flags(program.stages())
            })
            .collect::<Vec<_>>();
        let set_info = vk::DescriptorSetLayoutCreateInfo::default().bindings(&entries);
        // SAFETY: Layout arrays and ranges live for each call. 128 bytes is the
        // Vulkan guaranteed push-constant minimum. Drop unwinds partial creation.
        unsafe {
            pipeline.set_layout = gpu
                .raw
                .create_descriptor_set_layout(&set_info, None)
                .context("create descriptor layout")?;
            let push = [vk::PushConstantRange::default()
                .stage_flags(program.stages())
                .size(128)];
            let sets = [pipeline.set_layout];
            let layout_info = vk::PipelineLayoutCreateInfo::default()
                .set_layouts(&sets)
                .push_constant_ranges(&push);
            pipeline.layout = gpu
                .raw
                .create_pipeline_layout(&layout_info, None)
                .context("create pipeline layout")?;
        }
        let (first, second) = program.code(gpu, samples);
        let module = Module::create(&gpu.raw, first)?;
        let creation = if program.compute() {
            let info = vk::ComputePipelineCreateInfo::default()
                .layout(pipeline.layout)
                .stage(module.stage(Shader::COMPUTE));
            // SAFETY: Module and compute layout match the program's resource signature.
            unsafe {
                gpu.raw
                    .create_compute_pipelines(vk::PipelineCache::null(), &[info], None)
            }
        } else {
            let fragment = Module::create(&gpu.raw, second)?;
            let mut fs = fragment.stage(Shader::FRAGMENT);
            let entries = [vk::SpecializationMapEntry::default().constant_id(0).size(4)];
            let (count, info);
            if let Program::Ssao(n) = program {
                count = i32::from(n);
                info = vk::SpecializationInfo::default()
                    .map_entries(&entries)
                    .data(bytemuck::bytes_of(&count));
                fs = fs.specialization_info(&info);
            }
            let pass = gpu
                .legacy
                .as_ref()
                .map(|passes| {
                    let resolve = samples != vk::SampleCountFlags::TYPE_1
                        && !matches!(
                            program,
                            Program::Cloud
                                | Program::CloudDry
                                | Program::WaterDepth
                                | Program::WaterExit
                        );
                    passes.pipeline(
                        &gpu.raw,
                        program.colors(gpu),
                        program.depth(),
                        samples,
                        resolve,
                    )
                })
                .transpose()?;
            pipeline.graphics(samples, [module.stage(Shader::VERTEX), fs], pass)
        };
        match creation {
            Ok(handles) => pipeline.raw = handles[0],
            Err((handles, e)) => {
                for p in handles {
                    // SAFETY: Vulkan returns any partially created handles to the caller.
                    unsafe {
                        gpu.raw.destroy_pipeline(p, None);
                    }
                }
                return Err(RenderError::Device(format!(
                    "link {program:?} pipeline: {e:?}"
                )));
            }
        }
        Ok(pipeline)
    }

    fn graphics(
        &self,
        samples: vk::SampleCountFlags,
        stages: [vk::PipelineShaderStageCreateInfo<'_>; 2],
        pass: Option<vk::RenderPass>,
    ) -> std::result::Result<Vec<vk::Pipeline>, (Vec<vk::Pipeline>, vk::Result)> {
        use Program::*;
        let kind = self.program;
        let attrs = kind
            .input()
            .iter()
            .enumerate()
            .map(|(i, &(offset, format))| {
                vk::VertexInputAttributeDescription::default()
                    .location(i as u32)
                    .format(format)
                    .offset(offset)
            })
            .collect::<Vec<_>>();
        let stride = if kind == ShadowPreview { 16 } else { 32 };
        let binding = [vk::VertexInputBindingDescription::default().stride(stride)];
        let mut vertex =
            vk::PipelineVertexInputStateCreateInfo::default().vertex_attribute_descriptions(&attrs);
        if !attrs.is_empty() {
            vertex = vertex.vertex_binding_descriptions(&binding);
        }
        let assembly =
            vk::PipelineInputAssemblyStateCreateInfo::default().topology(if kind == Outline {
                vk::PrimitiveTopology::LINE_LIST
            } else {
                vk::PrimitiveTopology::TRIANGLE_LIST
            });
        let viewport = vk::PipelineViewportStateCreateInfo::default()
            .viewport_count(1)
            .scissor_count(1);
        let raster = vk::PipelineRasterizationStateCreateInfo::default()
            .line_width(1.)
            .polygon_mode(if kind == Wireframe {
                vk::PolygonMode::LINE
            } else {
                vk::PolygonMode::FILL
            })
            .front_face(vk::FrontFace::CLOCKWISE)
            .cull_mode(vk::CullModeFlags::NONE)
            .depth_bias_enable(kind == Outline)
            .depth_bias_constant_factor(2.);
        let msaa = vk::PipelineMultisampleStateCreateInfo::default().rasterization_samples(samples);
        let depth = vk::PipelineDepthStencilStateCreateInfo::default()
            .depth_test_enable(kind.depth() && !matches!(kind, Sky | CloudComposite))
            .depth_write_enable(
                kind.depth()
                    && !matches!(
                        kind,
                        Sky | Outline | Water | WaterMs | Cloud | CloudDry | CloudComposite
                    ),
            )
            .depth_compare_op(vk::CompareOp::GREATER_OR_EQUAL);
        let attachment = vk::PipelineColorBlendAttachmentState::default()
            .color_write_mask(vk::ColorComponentFlags::RGBA)
            .blend_enable(matches!(kind, Ui | Water | WaterMs | CloudComposite))
            .src_color_blend_factor(vk::BlendFactor::SRC_ALPHA)
            .dst_color_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
            .src_alpha_blend_factor(vk::BlendFactor::ONE)
            .dst_alpha_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA);
        let attachment = if matches!(kind, Cloud | CloudDry) {
            // Identical additive state for both targets; no independentBlend requirement.
            attachment
                .blend_enable(true)
                .src_color_blend_factor(vk::BlendFactor::ONE)
                .dst_color_blend_factor(vk::BlendFactor::ONE)
                .dst_alpha_blend_factor(vk::BlendFactor::ONE)
        } else {
            attachment
        };
        let blend_attachments = vec![attachment; kind.colors(&self.gpu).len()];
        let blend =
            vk::PipelineColorBlendStateCreateInfo::default().attachments(&blend_attachments);
        let dynamic = vk::PipelineDynamicStateCreateInfo::default()
            .dynamic_states(&[vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR]);
        let mut rendering = vk::PipelineRenderingCreateInfo::default()
            .color_attachment_formats(kind.colors(&self.gpu));
        if kind.depth() {
            rendering = rendering.depth_attachment_format(DEPTH);
        }
        let mut info = vk::GraphicsPipelineCreateInfo::default()
            .stages(&stages)
            .layout(self.layout)
            .vertex_input_state(&vertex)
            .input_assembly_state(&assembly)
            .viewport_state(&viewport)
            .rasterization_state(&raster)
            .multisample_state(&msaa)
            .depth_stencil_state(&depth)
            .color_blend_state(&blend)
            .dynamic_state(&dynamic);
        if let Some(pass) = pass {
            info = info.render_pass(pass).subpass(0);
        } else {
            info = info.push_next(&mut rendering);
        }
        // SAFETY: All state arrays, shader modules and chained dynamic-rendering
        // formats live until the device has consumed the create info.
        unsafe {
            self.gpu
                .raw
                .create_graphics_pipelines(vk::PipelineCache::null(), &[info], None)
        }
    }

    pub fn bind(&self, cmd: vk::CommandBuffer, set: vk::DescriptorSet) {
        let bp = if self.program.compute() {
            vk::PipelineBindPoint::COMPUTE
        } else {
            vk::PipelineBindPoint::GRAPHICS
        };
        // SAFETY: Sets come from this pipeline's layout in the recording slot.
        unsafe {
            self.gpu.raw.cmd_bind_pipeline(cmd, bp, self.raw);
            self.gpu
                .raw
                .cmd_bind_descriptor_sets(cmd, bp, self.layout, 0, &[set], &[]);
        }
    }

    pub fn push<T: bytemuck::Pod>(&self, cmd: vk::CommandBuffer, values: &T) {
        let bytes = bytemuck::bytes_of(values);
        assert!(bytes.len() <= 128 && bytes.len().is_multiple_of(4));
        // SAFETY: Checked range and stages match the pipeline layout.
        unsafe {
            self.gpu
                .raw
                .cmd_push_constants(cmd, self.layout, self.program.stages(), 0, bytes);
        }
    }
}

impl Drop for Pipeline {
    fn drop(&mut self) {
        // SAFETY: Pipeline cache is retired after all pending submissions.
        unsafe {
            self.gpu.raw.destroy_pipeline(self.raw, None);
            self.gpu.raw.destroy_pipeline_layout(self.layout, None);
            self.gpu
                .raw
                .destroy_descriptor_set_layout(self.set_layout, None);
        }
    }
}

#[derive(Default)]
pub struct Pipelines {
    cache: HashMap<(Program, vk::SampleCountFlags), Pipeline>,
    shaders: HashSet<&'static [u8]>,
}

impl Pipelines {
    pub fn ensure(
        &mut self,
        gpu: &Gpu,
        kind: Program,
        samples: vk::SampleCountFlags,
    ) -> Result<()> {
        if let std::collections::hash_map::Entry::Vacant(entry) =
            self.cache.entry((kind, kind.samples(samples)))
        {
            entry.insert(Pipeline::new(gpu, kind, kind.samples(samples))?);
            // Shader modules are temporary. Track the code retained by the
            // pipeline cache once, including across MSAA and quality variants.
            let (first, fragment) = kind.code(gpu, samples);
            self.shaders.insert(first);
            if !fragment.is_empty() {
                self.shaders.insert(fragment);
            }
        }
        Ok(())
    }
    pub fn shader_count(&self) -> u32 {
        self.shaders.len() as u32
    }
    pub fn get(&self, program: Program, samples: vk::SampleCountFlags) -> &Pipeline {
        &self.cache[&(program, program.samples(samples))]
    }
}

//! Dedicated compute diagnostics. All CPU and GPU resources belong to this
//! submission. Normal game frames never invoke either experiment.
use super::*;
use vk::{BufferUsageFlags as B, ImageLayout as L, ImageUsageFlags as I};
use zc_render_api::experimental::*;

const SINGLE: vk::SampleCountFlags = vk::SampleCountFlags::TYPE_1;
const STREAM_BYTES: usize = PASS_VERTICES * size_of::<Vertex>();

fn material_table(materials: &[Material; 256]) -> [[u32; 256]; 7] {
    let mut table = [[0; 256]; 7];
    for (i, mat) in materials.iter().enumerate() {
        table[0][i] = u32::from(mat.solid)
            | (u32::from(mat.transparent) << 1)
            | (u32::from(mat.pass == MeshPass::Fluid) << 2)
            | (u32::from(mat.tintable) << 3)
            | ((mat.pass as u32) << 4);
        for (channel, value) in mat.color.iter().enumerate() {
            table[channel + 1][i] = value.to_bits();
        }
        table[4][i] = u32::from(mat.top);
        table[5][i] = u32::from(mat.bottom);
        table[6][i] = u32::from(mat.side);
    }
    table
}

impl Vulkan {
    /// Dispatch one chunk and copy back only initialized geometry. A stream
    /// overflow invalidates the entire result, leaving CPU generation available.
    pub fn experimental_mesh(&mut self, request: &MeshRequest<'_>) -> Result<MeshResult> {
        self.checked(|this| this.dispatch_mesh(request))
    }

    fn dispatch_mesh(&mut self, request: &MeshRequest<'_>) -> Result<MeshResult> {
        let limits = &self.gpu.limits;
        if limits.max_compute_work_group_invocations < 256
            || limits.max_compute_work_group_size[..2]
                .iter()
                .any(|&v| v < 16)
            || limits.max_compute_shared_memory_size < 3 * 16 * 16 * 4
            || (limits.max_storage_buffer_range as usize) < 3 * STREAM_BYTES
        {
            return Err(RenderError::Unsupported("chunk mesh compute limits"));
        }
        if request
            .materials
            .iter()
            .flat_map(|m| &m.color)
            .any(|v| !v.is_finite())
        {
            return Err(RenderError::Invalid("non-finite meshing color"));
        }

        let mut blocks = request.blocks.to_vec();
        let mut push = [0, 0, 0, -1, -1, -1, -1];
        for (index, data) in [request.north, request.south, request.east, request.west]
            .into_iter()
            .enumerate()
        {
            if let Some(chunk) = data {
                push[3 + index] = (blocks.len() / BLOCKS) as i32;
                blocks.extend_from_slice(chunk);
            }
        }
        let materials = material_table(request.materials);
        let mut slot = Slot::new(&self.gpu)?;
        let vertices = Buffer::new(
            &self.gpu,
            (3 * STREAM_BYTES) as u64,
            B::STORAGE_BUFFER,
            true,
        )?;
        let mut counts = Buffer::new(&self.gpu, 16, B::STORAGE_BUFFER, true)?;
        counts.write(0, &[0; 16])?;
        self.pipelines.ensure(&self.gpu, Program::Mesh, SINGLE)?;
        let pipeline = self.pipelines.get(Program::Mesh, SINGLE);
        slot.begin()?;
        let inputs = slot.upload(&blocks)?;
        let props = slot.upload(bytemuck::cast_slice(&materials))?;
        let set = slot.set(
            pipeline,
            &[inputs, props, vertices.descriptor(), counts.descriptor()].map(Binding::Buffer),
        )?;
        pipeline.bind(slot.cmd, set);
        pipeline.push(slot.cmd, &push);
        // SAFETY: Exactly one 16x16 group per Y slice. The shader bounds-checks
        // atomic allocations against PASS_VERTICES in three separate streams.
        unsafe {
            self.gpu.raw.cmd_dispatch(slot.cmd, 256, 1, 1);
        }
        slot.finish_probe()?;
        let [solid, cutout, fluid, overflow]: [u32; 4] =
            bytemuck::pod_read_unaligned(counts.read_range(0, 16)?);
        if overflow != 0 {
            return Err(RenderError::OutOfMemory);
        }
        let stream = |index: usize, count: u32| -> Result<Vec<Vertex>> {
            if count as usize > PASS_VERTICES || !count.is_multiple_of(6) {
                return Err(RenderError::Device("invalid mesh output count".into()));
            }
            let data =
                vertices.read_range(index * STREAM_BYTES, count as usize * size_of::<Vertex>())?;
            Ok(bytemuck::cast_slice(data).to_vec())
        };
        Ok(MeshResult {
            solid: stream(0, solid)?,
            cutout: stream(1, cutout)?,
            fluid: stream(2, fluid)?,
        })
    }

    /// Build a conservative reverse-Z hierarchy in one submission. Each
    /// independent level rounds up so an odd final row or column is retained.
    pub fn experimental_depth_pyramid(
        &mut self,
        frame: DepthFrame,
        base: DepthLevel,
    ) -> Result<DepthPyramid> {
        self.checked(|this| this.reduce_depth(frame, base))
    }

    fn reduce_depth(&mut self, frame: DepthFrame, base: DepthLevel) -> Result<DepthPyramid> {
        if frame.extent != base.extent() {
            return Err(RenderError::Invalid("depth image and view extent differ"));
        }
        if frame.extent == [1, 1] {
            return DepthPyramid::from_levels(frame, vec![base]);
        }

        let mut slot = Slot::new(&self.gpu)?;
        self.pipelines
            .ensure(&self.gpu, Program::ReduceDepth, SINGLE)?;
        let pipeline = self.pipelines.get(Program::ReduceDepth, SINGLE);
        let info = |size| ImageInfo::texture(size, vk::Format::R32_SFLOAT);
        let mut images = vec![Image::new(&self.gpu, info(frame.extent))?];
        let mut readbacks = Vec::new();
        let bytes = bytemuck::cast_slice(base.depths());
        let mut input = Buffer::new(&self.gpu, bytes.len() as u64, B::TRANSFER_SRC, true)?;
        input.write(0, bytes)?;
        slot.begin()?;
        let cmd = slot.cmd;
        images[0].upload(cmd, &input);
        while let Some(src) = images.last().filter(|src| src.size() != [1, 1]) {
            let size = src.size().map(|v| v.div_ceil(2));
            let dst = Image::new(
                &self.gpu,
                ImageInfo {
                    usage: I::STORAGE | I::TRANSFER_SRC | I::SAMPLED,
                    ..info(size)
                },
            )?;
            dst.transition(cmd, L::GENERAL);
            let sampled = src.descriptor(self.samplers.get(Sampler::Nearest));
            let stored = vk::DescriptorImageInfo::default()
                .image_view(dst.view)
                .image_layout(L::GENERAL);
            let set = slot.set(pipeline, &[Binding::Image(sampled), Binding::Image(stored)])?;
            pipeline.bind(cmd, set);
            let [iw, ih] = src.size().map(|v| (1.0 / v as f32).to_bits());
            pipeline.push(cmd, &[0, 0, iw, ih]);
            // SAFETY: The compute shader discards lanes outside dst and clamps
            // its far taps to src. Input and output images are disjoint.
            unsafe {
                self.gpu
                    .raw
                    .cmd_dispatch(cmd, size[0].div_ceil(8), size[1].div_ceil(8), 1);
            }
            dst.transition(cmd, L::TRANSFER_SRC_OPTIMAL);
            let bytes = size[0] as u64 * size[1] as u64 * 4;
            let read = Buffer::new(&self.gpu, bytes, B::TRANSFER_DST, true)?;
            let region = vk::BufferImageCopy::default()
                .image_extent(dst.extent)
                .image_subresource(
                    vk::ImageSubresourceLayers::default()
                        .aspect_mask(vk::ImageAspectFlags::COLOR)
                        .layer_count(1),
                );
            // SAFETY: The copy writes exactly one tightly packed R32 level.
            unsafe {
                self.gpu.raw.cmd_copy_image_to_buffer(
                    cmd,
                    dst.raw,
                    L::TRANSFER_SRC_OPTIMAL,
                    read.raw,
                    &[region],
                );
            }
            dst.sampled(cmd);
            images.push(dst);
            readbacks.push((size, read, bytes as usize));
        }
        slot.finish_probe()?;
        let mut levels = vec![base];
        for (size, read, len) in readbacks {
            levels.push(DepthLevel::new(
                size,
                bytemuck::cast_slice(read.read_range(0, len)?).to_vec(),
            )?);
        }
        DepthPyramid::from_levels(frame, levels)
    }
}

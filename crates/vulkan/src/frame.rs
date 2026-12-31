//! Fence-owned transient resources. A slot may be reset only after its last
//! submission retires. Timeline ids are application ids, not swapchain indices.
use super::*;
use ash::vk::{BufferUsageFlags as B, DescriptorType as D};
use zc_render_api::{Capture, Pass, Timings};

pub const WAIT_NS: u64 = 20_000_000_000;
const QUERIES: u32 = 64;

#[derive(Clone, Copy)]
pub enum Binding {
    Image(vk::DescriptorImageInfo),
    Buffer(vk::DescriptorBufferInfo),
}

/// Reused only by its owning slot. The previous submission has completed
/// before replacement or trimming, including any pending host capture.
#[derive(Default)]
struct Scratch {
    buffer: Option<Buffer>,
    used: u64,
    idle: Idle,
}

impl Scratch {
    fn capacity(&self) -> u64 {
        self.buffer.as_ref().map_or(0, |b| b.size)
    }

    fn reserve(&mut self, gpu: &Gpu, size: u64, usage: B) -> Result<&mut Buffer> {
        if self.capacity() < size {
            let bytes = if usage == B::TRANSFER_DST {
                size
            } else {
                size.checked_next_power_of_two()
                    .ok_or(RenderError::OutOfMemory)?
            };
            self.buffer = Some(Buffer::new(gpu, bytes, usage, true)?);
            self.idle.reset();
        }
        self.used = size;
        Ok(self.buffer.as_mut().expect("positive scratch allocation"))
    }

    fn retire(&mut self, frame: u64) {
        let used = std::mem::take(&mut self.used);
        if self.idle.oversized(frame, self.capacity(), used) {
            self.buffer = None;
        }
    }
}

pub struct Slot {
    pub gpu: Gpu,
    pub fence: vk::Fence,
    pub acquired: vk::Semaphore,
    pool: vk::CommandPool,
    pub cmd: vk::CommandBuffer,
    descriptors: vk::DescriptorPool,
    query: vk::QueryPool,
    passes: Vec<Pass>,
    buffers: Vec<Scratch>,
    cursor: usize,
    pub submitted: Option<u64>,
    readback: Scratch,
    pending_capture: Option<([u32; 2], std::sync::mpsc::Sender<Capture>)>,
    staging: Scratch,
}

impl Slot {
    pub fn new(gpu: &Gpu) -> Result<Self> {
        let mut slot = Self {
            gpu: gpu.clone(),
            fence: vk::Fence::null(),
            acquired: vk::Semaphore::null(),
            pool: vk::CommandPool::null(),
            cmd: vk::CommandBuffer::null(),
            descriptors: vk::DescriptorPool::null(),
            query: vk::QueryPool::null(),
            passes: Vec::new(),
            buffers: Vec::new(),
            cursor: 0,
            submitted: None,
            readback: Scratch::default(),
            pending_capture: None,
            staging: Scratch::default(),
        };
        let pool = vk::CommandPoolCreateInfo::default()
            .queue_family_index(gpu.family)
            .flags(vk::CommandPoolCreateFlags::TRANSIENT);
        let sizes = [
            (D::COMBINED_IMAGE_SAMPLER, 2048),
            (D::UNIFORM_BUFFER, 128),
            (D::STORAGE_BUFFER, 128),
            (D::STORAGE_IMAGE, 256),
        ]
        .map(|(ty, descriptor_count)| vk::DescriptorPoolSize {
            ty,
            descriptor_count,
        });
        let descriptors = vk::DescriptorPoolCreateInfo::default()
            .max_sets(1024)
            .pool_sizes(&sizes);
        // SAFETY: All child resources belong to this device and graphics family.
        // Slot Drop is valid at every partially initialized state.
        unsafe {
            slot.fence = gpu
                .raw
                .create_fence(&vk::FenceCreateInfo::default(), None)
                .context("create frame fence")?;
            slot.acquired = gpu
                .raw
                .create_semaphore(&vk::SemaphoreCreateInfo::default(), None)
                .context("create acquire semaphore")?;
            slot.pool = gpu
                .raw
                .create_command_pool(&pool, None)
                .context("create graphics command pool")?;
            let alloc = vk::CommandBufferAllocateInfo::default()
                .command_pool(slot.pool)
                .command_buffer_count(1);
            slot.cmd = gpu
                .raw
                .allocate_command_buffers(&alloc)
                .context("allocate frame command buffer")?[0];
            slot.descriptors = gpu
                .raw
                .create_descriptor_pool(&descriptors, None)
                .context("create frame descriptor pool")?;
            if gpu.caps.timestamps {
                let query = vk::QueryPoolCreateInfo::default()
                    .query_count(QUERIES)
                    .query_type(vk::QueryType::TIMESTAMP);
                slot.query = gpu
                    .raw
                    .create_query_pool(&query, None)
                    .context("create timestamp query pool")?;
            }
        }
        Ok(slot)
    }

    pub fn begin(&mut self) -> Result<()> {
        assert!(self.submitted.is_none());
        self.cursor = 0;
        self.passes.clear();
        let begin = vk::CommandBufferBeginInfo::default()
            .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
        // SAFETY: The slot is idle and no descriptor sets from this pool are
        // retained by any other command buffer.
        unsafe {
            self.gpu
                .raw
                .reset_command_pool(self.pool, vk::CommandPoolResetFlags::empty())
                .context("reset command pool")?;
            self.gpu
                .raw
                .reset_descriptor_pool(self.descriptors, vk::DescriptorPoolResetFlags::empty())
                .context("reset descriptors")?;
            self.gpu
                .raw
                .begin_command_buffer(self.cmd, &begin)
                .context("begin frame")?;
            if self.gpu.caps.timestamps {
                self.gpu
                    .raw
                    .cmd_reset_query_pool(self.cmd, self.query, 0, QUERIES);
                self.gpu.raw.cmd_write_timestamp(
                    self.cmd,
                    vk::PipelineStageFlags::TOP_OF_PIPE,
                    self.query,
                    0,
                );
            }
        }
        Ok(())
    }

    /// Query 0 includes uploads and target initialization in total frame time.
    /// Start the first pass interval only once this setup has completed.
    pub fn begin_passes(&self) {
        if self.gpu.caps.timestamps {
            // SAFETY: The frame has reset the pool and only query 0 is in use.
            unsafe {
                self.gpu.raw.cmd_write_timestamp(
                    self.cmd,
                    vk::PipelineStageFlags::BOTTOM_OF_PIPE,
                    self.query,
                    1,
                );
            }
        }
    }

    pub fn mark(&mut self, pass: Pass) {
        if self.gpu.caps.timestamps {
            let q = self.passes.len() as u32 + 2;
            assert!(q + 1 < QUERIES);
            self.passes.push(pass);
            // SAFETY: Each index is written once after the pool reset.
            unsafe {
                self.gpu.raw.cmd_write_timestamp(
                    self.cmd,
                    vk::PipelineStageFlags::BOTTOM_OF_PIPE,
                    self.query,
                    q,
                );
            }
        }
    }

    pub fn submit(&mut self, frame: u64, present: Option<vk::Semaphore>) -> Result<()> {
        let commands = [self.cmd];
        let acquired = [self.acquired];
        let completed = [present.unwrap_or_default()];
        let mut info = vk::SubmitInfo::default().command_buffers(&commands);
        if present.is_some() {
            info = info
                .wait_semaphores(&acquired)
                .wait_dst_stage_mask(&[vk::PipelineStageFlags::TRANSFER])
                .signal_semaphores(&completed);
        }
        // SAFETY: Reset the fence only after complete recording. A failed
        // submission leaves submitted=None so no wait can target a lost fence.
        unsafe {
            if self.gpu.caps.timestamps {
                self.gpu.raw.cmd_write_timestamp(
                    self.cmd,
                    vk::PipelineStageFlags::BOTTOM_OF_PIPE,
                    self.query,
                    self.passes.len() as u32 + 2,
                );
            }
            self.gpu
                .raw
                .end_command_buffer(self.cmd)
                .context("end frame")?;
            self.gpu
                .raw
                .reset_fences(&[self.fence])
                .context("reset frame fence")?;
            self.gpu
                .raw
                .queue_submit(self.gpu.queue, &[info], self.fence)
                .context("submit frame")?;
        }
        self.submitted = Some(frame);
        Ok(())
    }

    /// Submit a one-shot diagnostic and hold all of its resources until all
    /// GPU writes are visible to the host, including on a fence timeout.
    pub fn finish_probe(&mut self) -> Result<()> {
        use vk::{AccessFlags2 as A, PipelineStageFlags2 as S};
        let barriers = vk::MemoryBarrier2::default()
            .src_stage_mask(S::COMPUTE_SHADER | S::TRANSFER)
            .src_access_mask(A::SHADER_STORAGE_WRITE | A::TRANSFER_WRITE)
            .dst_stage_mask(S::HOST)
            .dst_access_mask(A::HOST_READ);
        // SAFETY: The standalone probe records no pending render scopes.
        unsafe {
            self.gpu.memory_barrier(self.cmd, barriers);
        }
        self.submit(0, None)?;
        if let Err(e) = self.wait() {
            self.gpu.idle()?;
            return Err(e);
        }
        self.submitted = None;
        Ok(())
    }

    pub fn wait(&self) -> Result<()> {
        if self.submitted.is_some() {
            // SAFETY: The fence is associated with a successful submission.
            unsafe { self.gpu.raw.wait_for_fences(&[self.fence], true, WAIT_NS) }
                .context("frame deadline")?;
        }
        Ok(())
    }

    pub fn scratch_bytes(&self) -> u64 {
        self.staging.capacity()
            + self.readback.capacity()
            + self.buffers.iter().map(Scratch::capacity).sum::<u64>()
    }

    pub fn retire(&mut self, timeline: &mut profile::Timeline) -> Result<(Option<Timings>, f64)> {
        let Some(frame) = self.submitted else {
            return Ok((None, 0.));
        };
        let start = std::time::Instant::now();
        self.wait()?;
        let wait_ms = start.elapsed().as_secs_f64() * 1000.;
        if let Some((size, sender)) = self.pending_capture.take() {
            // The slot still owns these bytes. A dropped receipt just cancels delivery.
            let _ = sender.send(self.read_capture(size)?);
        }
        self.submitted = None;
        self.staging.retire(frame);
        self.readback.retire(frame);
        for scratch in &mut self.buffers {
            scratch.retire(frame);
        }
        if !self.gpu.caps.timestamps {
            return Ok((None, wait_ms));
        }
        let mut timestamps = [0u64; QUERIES as usize];
        let times = &mut timestamps[..self.passes.len() + 3];
        // SAFETY: The fence completed all written timestamps in this range.
        unsafe {
            self.gpu
                .raw
                .get_query_pool_results(self.query, 0, times, vk::QueryResultFlags::TYPE_64)
                .context("read GPU timing")?;
        }
        let mask = self.gpu.timestamp_mask;
        let millis = |ticks: u64| ticks as f64 * f64::from(self.gpu.limits.timestamp_period) / 1e6;
        let ms = |start: u64, end: u64| millis(end.wrapping_sub(start) & mask);
        let first = times[0];
        let last = times[times.len() - 1];
        let gap_ms = timeline.record(frame, first, last, mask).map(millis);
        let total_ms = ms(first, last);
        let passes = self
            .passes
            .iter()
            .enumerate()
            .map(|(i, &pass)| (pass, ms(times[i + 1], times[i + 2])))
            .collect();
        Ok((
            Some(Timings {
                frame,
                total_ms,
                gap_ms,
                passes,
            }),
            wait_ms,
        ))
    }

    pub fn set(&self, pipeline: &Pipeline, bindings: &[Binding]) -> Result<vk::DescriptorSet> {
        let entries = pipeline.program.bindings();
        if entries.len() != bindings.len() {
            return Err(RenderError::Invalid("descriptor count mismatch"));
        }
        let layouts = [pipeline.set_layout];
        let alloc = vk::DescriptorSetAllocateInfo::default()
            .descriptor_pool(self.descriptors)
            .set_layouts(&layouts);
        // SAFETY: Every allocation gets a distinct immutable set until the next
        // fence. Recorded commands cannot observe a later descriptor update.
        let set = unsafe { self.gpu.raw.allocate_descriptor_sets(&alloc) }
            .context("allocate descriptor set")?[0];
        let mut writes = [vk::WriteDescriptorSet::default(); 16];
        for (dst, (&(binding, ty), value)) in writes.iter_mut().zip(entries.iter().zip(bindings)) {
            let write = vk::WriteDescriptorSet::default()
                .dst_set(set)
                .dst_binding(binding)
                .descriptor_type(ty);
            *dst = match value {
                Binding::Image(image)
                    if ty == D::COMBINED_IMAGE_SAMPLER || ty == D::STORAGE_IMAGE =>
                {
                    write.image_info(std::slice::from_ref(image))
                }
                Binding::Buffer(buffer) if ty == D::STORAGE_BUFFER || ty == D::UNIFORM_BUFFER => {
                    write.buffer_info(std::slice::from_ref(buffer))
                }
                _ => return Err(RenderError::Invalid("descriptor type mismatch")),
            };
        }
        // SAFETY: Binding types match this set and the local slice lives through update.
        unsafe {
            self.gpu
                .raw
                .update_descriptor_sets(&writes[..entries.len()], &[]);
        }
        Ok(set)
    }

    fn reserve(&mut self, size: u64) -> Result<&mut Buffer> {
        if size == 0 || size > u64::from(self.gpu.limits.max_storage_buffer_range) {
            return Err(RenderError::Invalid("invalid dynamic buffer size"));
        }
        if self.cursor == self.buffers.len() {
            self.buffers.push(Scratch::default());
        }
        let usage = B::UNIFORM_BUFFER | B::STORAGE_BUFFER | B::VERTEX_BUFFER | B::INDIRECT_BUFFER;
        let buffer = self.buffers[self.cursor].reserve(&self.gpu, size, usage)?;
        self.cursor += 1;
        Ok(buffer)
    }

    pub fn upload(&mut self, data: &[u8]) -> Result<vk::DescriptorBufferInfo> {
        let size = data.len() as u64;
        let buffer = self.reserve(size)?;
        buffer.write(0, data)?;
        Ok(buffer.descriptor().range(size))
    }

    /// Convert CPU data directly into the current slot's coherent allocation.
    /// All callers write consecutive fixed-width values, including instances
    /// for indirect draws and the std430 array of LPV lights.
    pub fn upload_iter<T: bytemuck::Pod>(
        &mut self,
        values: impl ExactSizeIterator<Item = T>,
    ) -> Result<vk::DescriptorBufferInfo> {
        let stride = size_of::<T>();
        let size = values
            .len()
            .checked_mul(stride)
            .ok_or(RenderError::OutOfMemory)? as u64;
        let buffer = self.reserve(size)?;
        for (index, value) in values.enumerate() {
            buffer.write(index * stride, bytemuck::bytes_of(&value))?;
        }
        Ok(buffer.descriptor().range(size))
    }

    pub fn upload_zeroed(&mut self, size: u64) -> Result<vk::DescriptorBufferInfo> {
        let buffer = self.reserve(size)?;
        buffer.zero(size)?;
        Ok(buffer.descriptor().range(size))
    }

    /// Concatenate per-page indirect streams directly into one mapped buffer.
    pub fn upload_segments<T: bytemuck::Pod>(
        &mut self,
        pages: &[Vec<T>],
    ) -> Result<vk::DescriptorBufferInfo> {
        let size = pages.iter().try_fold(0usize, |size, page| {
            size.checked_add(std::mem::size_of_val(page.as_slice()))
                .ok_or(RenderError::OutOfMemory)
        })?;
        let buffer = self.reserve(size as u64)?;
        let mut offset = 0;
        for page in pages.iter().filter(|p| !p.is_empty()) {
            let data = bytemuck::cast_slice(page);
            buffer.write(offset, data)?;
            offset += data.len();
        }
        Ok(buffer.descriptor().range(size as u64))
    }

    pub fn record_uploads(&mut self, meshes: &Meshes) -> Result<()> {
        let bytes = meshes.data().len() as u64;
        if bytes == 0 {
            return Ok(());
        }
        let staging = self.staging.reserve(&self.gpu, bytes, B::TRANSFER_SRC)?;
        staging.write(0, meshes.data())?;
        meshes.record(self.cmd, staging.raw);
        Ok(())
    }

    pub fn record_readback(&mut self, src: &Image) -> Result<()> {
        let bytes = u64::from(src.extent.width) * u64::from(src.extent.height) * 4;
        let buffer = self.readback.reserve(&self.gpu, bytes, B::TRANSFER_DST)?;
        src.transition(self.cmd, vk::ImageLayout::TRANSFER_SRC_OPTIMAL);
        let region = vk::BufferImageCopy::default()
            .image_extent(src.extent)
            .image_subresource(
                vk::ImageSubresourceLayers::default()
                    .aspect_mask(vk::ImageAspectFlags::COLOR)
                    .layer_count(1),
            );
        // SAFETY: Final output is always one RGBA8 layer. The host reads
        // only after this transfer and the frame fence have completed.
        unsafe {
            self.gpu.raw.cmd_copy_image_to_buffer(
                self.cmd,
                src.raw,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                buffer.raw,
                &[region],
            );
            let barrier = vk::MemoryBarrier2::default()
                .src_stage_mask(vk::PipelineStageFlags2::TRANSFER)
                .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
                .dst_stage_mask(vk::PipelineStageFlags2::HOST)
                .dst_access_mask(vk::AccessFlags2::HOST_READ);
            self.gpu.memory_barrier(self.cmd, barrier);
        }
        Ok(())
    }

    pub fn defer_capture(&mut self, size: [u32; 2]) -> std::sync::mpsc::Receiver<Capture> {
        debug_assert!(self.submitted.is_some() && self.pending_capture.is_none());
        let (sender, receiver) = std::sync::mpsc::channel();
        self.pending_capture = Some((size, sender));
        receiver
    }

    pub fn capture(&self, size: [u32; 2]) -> Result<Capture> {
        self.wait()?;
        self.read_capture(size)
    }

    fn read_capture(&self, [width, height]: [u32; 2]) -> Result<Capture> {
        let data = self
            .readback
            .buffer
            .as_ref()
            .ok_or(RenderError::Invalid("missing frame capture"))?;
        let mut rgba = data.read(width as usize * height as usize * 4)?;
        if output_format(&self.gpu) == UNORM {
            encode_linear_rgba(&mut rgba);
        }
        Ok(Capture {
            width,
            height,
            rgba,
        })
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        // SAFETY: The owner drains pending submissions before dropping the slot.
        unsafe {
            self.gpu.raw.destroy_command_pool(self.pool, None);
            self.gpu.raw.destroy_descriptor_pool(self.descriptors, None);
            self.gpu.raw.destroy_semaphore(self.acquired, None);
            self.gpu.raw.destroy_fence(self.fence, None);
            self.gpu.raw.destroy_query_pool(self.query, None);
        }
    }
}

fn encode_linear_rgba(bytes: &mut [u8]) {
    static SRGB: std::sync::LazyLock<[u8; 256]> = std::sync::LazyLock::new(|| {
        std::array::from_fn(|byte| {
            let linear = byte as f32 / 255.;
            let encoded = if linear <= 0.0031308 {
                linear * 12.92
            } else {
                1.055 * linear.powf(1. / 2.4) - 0.055
            };
            (encoded * 255.).round() as u8
        })
    });
    let lut = &*SRGB;
    for pixel in bytes.as_chunks_mut::<4>().0 {
        for v in &mut pixel[..3] {
            *v = lut[*v as usize];
        }
    }
}

#[test]
fn linear_capture_encodes_color_once_and_preserves_alpha() {
    let mut data = [0, 1, 255, 128, 46, 64, 128, 0];
    encode_linear_rgba(&mut data);
    assert_eq!(data, [0, 13, 255, 128, 118, 137, 188, 0]);
}

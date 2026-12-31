//! Bound device resources. The renderer retains them until their last
//! submission fence signals. No host-visible allocation is mapped twice.
use super::*;
use ash::vk::{
    BufferUsageFlags as B, ImageLayout as Layout, ImageUsageFlags as Usage,
    MemoryPropertyFlags as Memory,
};
use std::ptr::NonNull;

/// Waiting a few seconds before releasing memory avoids allocation churn as
/// streaming demand oscillates. This is measured in submitted frames so a
/// wait-idle or repeated garbage collection cannot advance the counter.
#[derive(Default)]
pub struct Idle {
    since: Option<u64>,
}

impl Idle {
    pub const GRACE: u64 = 120;

    pub fn reset(&mut self) {
        self.since = None;
    }

    pub fn elapsed(&mut self, frame: u64, idle: bool) -> bool {
        if !idle {
            self.reset();
            return false;
        }
        frame.saturating_sub(*self.since.get_or_insert(frame)) >= Self::GRACE
    }

    pub fn oversized(&mut self, frame: u64, capacity: u64, used: u64) -> bool {
        self.elapsed(frame, capacity >= 1 << 20 && used <= capacity / 4)
    }
}

fn memory_type(
    memory: &vk::PhysicalDeviceMemoryProperties,
    bits: u32,
    flags: Memory,
    usage: B,
) -> Option<(u32, bool)> {
    // Pure transfer buffers make one trip across the bus. Prefer coherent
    // system memory over a discrete GPU's host-visible VRAM aperture. A
    // unified-memory device may only offer local heaps, which are also valid.
    let staging = flags.contains(Memory::HOST_VISIBLE)
        && (usage == B::TRANSFER_SRC || usage == B::TRANSFER_DST);
    (0..memory.memory_type_count)
        .filter(|&i| bits & (1 << i) != 0)
        .filter_map(|i| {
            let ty = memory.memory_types[i as usize];
            let heap = memory.memory_heaps[ty.heap_index as usize];
            let local = heap.flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL);
            let uncached = !ty.property_flags.contains(Memory::HOST_CACHED);
            ty.property_flags
                .contains(flags)
                .then_some((i, local, uncached))
        })
        .min_by_key(|&(_, local, uncached)| {
            (
                staging && local,
                staging && usage == B::TRANSFER_DST && uncached,
            )
        })
        .map(|(i, local, _)| (i, local))
}

fn allocate(
    gpu: &Gpu,
    req: vk::MemoryRequirements,
    flags: Memory,
    usage: B,
) -> Result<(vk::DeviceMemory, bool)> {
    let (index, local) = memory_type(&gpu.memory, req.memory_type_bits, flags, usage)
        .ok_or(RenderError::Unsupported("compatible Vulkan memory type"))?;
    let alloc = vk::MemoryAllocateInfo::default()
        .allocation_size(req.size)
        .memory_type_index(index);
    // SAFETY: The selected type and size satisfy the queried requirements.
    let memory = unsafe { gpu.raw.allocate_memory(&alloc, None) }.context("allocate GPU memory")?;
    Ok((memory, local))
}

pub struct Buffer {
    gpu: Gpu,
    pub raw: vk::Buffer,
    memory: vk::DeviceMemory,
    bytes: u64,
    local: bool,
    pub size: u64,
    mapped: Option<NonNull<u8>>,
}

impl Buffer {
    pub fn new(gpu: &Gpu, size: u64, usage: vk::BufferUsageFlags, host: bool) -> Result<Self> {
        let size = size.max(16);
        let info = vk::BufferCreateInfo::default()
            .size(size)
            .usage(usage)
            .sharing_mode(vk::SharingMode::EXCLUSIVE);
        // SAFETY: One graphics queue owns all accesses. Binding at offset zero
        // satisfies alignment. Drop handles all partially initialized states.
        unsafe {
            let raw = gpu
                .raw
                .create_buffer(&info, None)
                .context("create buffer")?;
            let mut buf = Self {
                gpu: gpu.clone(),
                raw,
                memory: vk::DeviceMemory::null(),
                bytes: 0,
                local: false,
                size,
                mapped: None,
            };
            gpu.buffer_count.set(gpu.buffer_count.get() + 1);
            let req = gpu.raw.get_buffer_memory_requirements(raw);
            let flags = if host {
                Memory::HOST_VISIBLE | Memory::HOST_COHERENT
            } else {
                Memory::DEVICE_LOCAL
            };
            (buf.memory, buf.local) = allocate(gpu, req, flags, usage)?;
            buf.bytes = req.size;
            gpu.buffer_bytes.set(gpu.buffer_bytes.get() + req.size);
            if buf.local {
                gpu.local_buffer_bytes
                    .set(gpu.local_buffer_bytes.get() + req.size);
            }
            gpu.raw
                .bind_buffer_memory(raw, buf.memory, 0)
                .context("bind buffer")?;
            if host {
                let ptr = gpu
                    .raw
                    .map_memory(buf.memory, 0, size, vk::MemoryMapFlags::empty())
                    .context("map buffer")?;
                buf.mapped = NonNull::new(ptr.cast());
            }
            Ok(buf)
        }
    }

    pub fn write(&mut self, offset: usize, data: &[u8]) -> Result<()> {
        let ptr = self
            .mapped
            .ok_or(RenderError::Invalid("write to unmapped buffer"))?;
        if offset
            .checked_add(data.len())
            .is_none_or(|end| end as u64 > self.size)
        {
            return Err(RenderError::Invalid("write exceeds buffer"));
        }
        // SAFETY: Exclusive host access, checked byte range, no alias with input.
        // Staging and frame buffers are reused only on a retired frame slot.
        unsafe {
            std::ptr::copy_nonoverlapping(data.as_ptr(), ptr.as_ptr().add(offset), data.len());
        }
        Ok(())
    }

    pub fn zero(&mut self, size: u64) -> Result<()> {
        let ptr = self
            .mapped
            .ok_or(RenderError::Invalid("clear of unmapped buffer"))?;
        if size > self.size || size > isize::MAX as u64 {
            return Err(RenderError::Invalid("clear exceeds buffer"));
        }
        // SAFETY: The entire range is inside an exclusively held, mapped
        // allocation. Only a retired frame slot clears its host buffers.
        unsafe {
            ptr.as_ptr().write_bytes(0, size as usize);
        }
        Ok(())
    }

    pub fn read(&self, len: usize) -> Result<Vec<u8>> {
        Ok(self.read_range(0, len)?.to_vec())
    }

    pub fn read_range(&self, offset: usize, len: usize) -> Result<&[u8]> {
        let ptr = self
            .mapped
            .ok_or(RenderError::Invalid("read from unmapped buffer"))?;
        if offset
            .checked_add(len)
            .is_none_or(|end| end as u64 > self.size)
        {
            return Err(RenderError::Invalid("read exceeds buffer"));
        }
        // SAFETY: Callers wait on the GPU fence after writing the complete
        // requested range. Coherent memory makes the transfer visible to CPU.
        Ok(unsafe { std::slice::from_raw_parts(ptr.as_ptr().add(offset), len) })
    }

    pub fn descriptor(&self) -> vk::DescriptorBufferInfo {
        vk::DescriptorBufferInfo::default()
            .buffer(self.raw)
            .range(self.size)
    }
}

impl Drop for Buffer {
    fn drop(&mut self) {
        // SAFETY: Unique buffer owner. No submitted command still references it.
        unsafe {
            if self.mapped.is_some() {
                self.gpu.raw.unmap_memory(self.memory);
            }
            self.gpu.raw.destroy_buffer(self.raw, None);
            self.gpu.raw.free_memory(self.memory, None);
        }
        self.gpu.buffer_count.set(self.gpu.buffer_count.get() - 1);
        self.gpu
            .buffer_bytes
            .set(self.gpu.buffer_bytes.get() - self.bytes);
        if self.local {
            self.gpu
                .local_buffer_bytes
                .set(self.gpu.local_buffer_bytes.get() - self.bytes);
        }
    }
}

pub const DEPTH: vk::Format = vk::Format::D32_SFLOAT;
pub const HDR: vk::Format = vk::Format::R16G16B16A16_SFLOAT;
pub const DISPLAY: vk::Format = vk::Format::R8G8B8A8_SRGB;
pub const UNORM: vk::Format = vk::Format::R8G8B8A8_UNORM;
/// Headless captures use the engine's linear RGBA8 render target followed by
/// a single software sRGB encoding. Windowed presentation uses sRGB hardware.
pub fn output_format(gpu: &Gpu) -> vk::Format {
    if gpu.host.surface == vk::SurfaceKHR::null() {
        UNORM
    } else {
        DISPLAY
    }
}

pub const VELOCITY: vk::Format = vk::Format::R16G16_SFLOAT;
pub const AO: vk::Format = vk::Format::R8_UNORM;
pub const FLOAT4: vk::Format = vk::Format::R32G32B32A32_SFLOAT;

pub struct Image {
    gpu: Gpu,
    pub raw: vk::Image,
    pub format: vk::Format,
    pub samples: vk::SampleCountFlags,
    pub view: vk::ImageView,
    pub slices: Vec<vk::ImageView>,
    memory: vk::DeviceMemory,
    bytes: u64,
    pub range: vk::ImageSubresourceRange,
    pub extent: vk::Extent3D,
    pub linear_filter: bool,
    pub store_op: vk::AttachmentStoreOp,
    layout: Cell<Layout>,
}

pub struct ImageInfo {
    pub size: [u32; 2],
    pub format: vk::Format,
    pub usage: Usage,
    pub samples: vk::SampleCountFlags,
    pub mips: u32,
    pub layers: u32,
    pub depth: Option<u32>,
}

impl ImageInfo {
    pub fn texture(size: [u32; 2], format: vk::Format) -> Self {
        Self {
            size,
            format,
            usage: Usage::SAMPLED | Usage::TRANSFER_DST,
            samples: vk::SampleCountFlags::TYPE_1,
            mips: 1,
            layers: 1,
            depth: None,
        }
    }
    /// No other pass may sample, load or copy this attachment's contents.
    pub fn disposable(size: [u32; 2], format: vk::Format) -> Self {
        let usage = if format == DEPTH {
            Usage::DEPTH_STENCIL_ATTACHMENT
        } else {
            Usage::COLOR_ATTACHMENT
        };
        Self {
            usage,
            ..Self::texture(size, format)
        }
    }

    pub fn target(size: [u32; 2], format: vk::Format) -> Self {
        let mut info = Self::disposable(size, format);
        info.usage |= Usage::SAMPLED | Usage::TRANSFER_DST;
        info
    }

    fn store_op(&self) -> vk::AttachmentStoreOp {
        if self.usage == Usage::COLOR_ATTACHMENT || self.usage == Usage::DEPTH_STENCIL_ATTACHMENT {
            vk::AttachmentStoreOp::DONT_CARE
        } else {
            vk::AttachmentStoreOp::STORE
        }
    }
}

impl Image {
    pub fn new(gpu: &Gpu, info: ImageInfo) -> Result<Self> {
        Self::new_with_limit(gpu, info, u64::MAX)
    }

    pub fn allocation_bytes(&self) -> u64 {
        self.bytes
    }

    pub fn new_with_limit(gpu: &Gpu, info: ImageInfo, limit: u64) -> Result<Self> {
        let [width, height] = info.size;
        let depth = info.depth.unwrap_or(1);
        let max = if info.depth.is_some() {
            gpu.limits.max_image_dimension3_d
        } else {
            gpu.caps.max_texture_size
        };
        if width.min(height).min(depth) == 0 || width.max(height).max(depth) > max {
            return Err(RenderError::Invalid("invalid image extent"));
        }
        let limits = &gpu.limits;
        if info
            .usage
            .intersects(Usage::COLOR_ATTACHMENT | Usage::DEPTH_STENCIL_ATTACHMENT)
            && (width
                > limits
                    .max_framebuffer_width
                    .min(limits.max_viewport_dimensions[0])
                || height
                    > limits
                        .max_framebuffer_height
                        .min(limits.max_viewport_dimensions[1]))
        {
            return Err(RenderError::Invalid(
                "attachment exceeds framebuffer or viewport limits",
            ));
        }
        let extent = vk::Extent3D {
            width,
            height,
            depth,
        };
        let image_type = if info.depth.is_some() {
            vk::ImageType::TYPE_3D
        } else {
            vk::ImageType::TYPE_2D
        };
        // SAFETY: Use the same type, tiling, usage and flags as image creation.
        let properties = unsafe {
            gpu.host
                .instance
                .get_physical_device_image_format_properties(
                    gpu.physical,
                    info.format,
                    image_type,
                    vk::ImageTiling::OPTIMAL,
                    info.usage,
                    vk::ImageCreateFlags::empty(),
                )
        }
        .map_err(|_| RenderError::Unsupported("image format and usage"))?;
        if width > properties.max_extent.width
            || height > properties.max_extent.height
            || depth > properties.max_extent.depth
            || info.layers > properties.max_array_layers
            || info.mips > properties.max_mip_levels
            || !properties.sample_counts.contains(info.samples)
        {
            return Err(RenderError::Unsupported(
                "image extent, mip levels or sample count",
            ));
        }
        let linear_filter = gpu
            .format_features(info.format)
            .contains(vk::FormatFeatureFlags::SAMPLED_IMAGE_FILTER_LINEAR);
        let image = vk::ImageCreateInfo::default()
            .image_type(image_type)
            .format(info.format)
            .extent(extent)
            .mip_levels(info.mips)
            .array_layers(info.layers)
            .samples(info.samples)
            .tiling(vk::ImageTiling::OPTIMAL)
            .usage(info.usage)
            .sharing_mode(vk::SharingMode::EXCLUSIVE);
        let aspect = if info.format == DEPTH {
            vk::ImageAspectFlags::DEPTH
        } else {
            vk::ImageAspectFlags::COLOR
        };
        let range = vk::ImageSubresourceRange::default()
            .aspect_mask(aspect)
            .level_count(info.mips)
            .layer_count(info.layers);
        // SAFETY: Matching image, memory and view descriptions. The image owns
        // each view, including all individually addressable shadow layers.
        unsafe {
            let raw = gpu.raw.create_image(&image, None).context("create image")?;
            let mut result = Self {
                gpu: gpu.clone(),
                raw,
                view: vk::ImageView::null(),
                format: info.format,
                samples: info.samples,
                slices: Vec::new(),
                memory: vk::DeviceMemory::null(),
                bytes: 0,
                range,
                extent,
                linear_filter,
                store_op: info.store_op(),
                layout: Cell::new(Layout::UNDEFINED),
            };
            gpu.texture_count.set(gpu.texture_count.get() + 1);
            let req = gpu.raw.get_image_memory_requirements(raw);
            if req.size > limit {
                return Err(RenderError::OutOfMemory);
            }
            result.memory = allocate(gpu, req, Memory::DEVICE_LOCAL, B::empty())?.0;
            result.bytes = req.size;
            gpu.texture_bytes.set(gpu.texture_bytes.get() + req.size);
            gpu.raw
                .bind_image_memory(raw, result.memory, 0)
                .context("bind image")?;
            let ty = if info.layers > 1 {
                vk::ImageViewType::TYPE_2D_ARRAY
            } else if info.depth.is_some() {
                vk::ImageViewType::TYPE_3D
            } else {
                vk::ImageViewType::TYPE_2D
            };
            let view = vk::ImageViewCreateInfo::default()
                .image(raw)
                .view_type(ty)
                .format(info.format)
                .subresource_range(range);
            result.view = gpu
                .raw
                .create_image_view(&view, None)
                .context("create image view")?;
            if info.layers > 1 {
                for layer in 0..info.layers {
                    let slice = view
                        .view_type(vk::ImageViewType::TYPE_2D)
                        .subresource_range(range.base_array_layer(layer).layer_count(1));
                    result.slices.push(
                        gpu.raw
                            .create_image_view(&slice, None)
                            .context("create array layer view")?,
                    );
                }
            }
            Ok(result)
        }
    }

    pub fn reset_upload(&self) {
        self.layout.set(Layout::UNDEFINED);
    }
    pub fn size(&self) -> [u32; 2] {
        [self.extent.width, self.extent.height]
    }

    pub fn descriptor(&self, sampler: vk::Sampler) -> vk::DescriptorImageInfo {
        vk::DescriptorImageInfo::default()
            .image_view(self.view)
            .sampler(sampler)
            .image_layout(Layout::SHADER_READ_ONLY_OPTIMAL)
    }

    pub fn transition(&self, cmd: vk::CommandBuffer, to: Layout) {
        let old = self.layout.replace(to);
        if old == to && to == Layout::SHADER_READ_ONLY_OPTIMAL {
            return;
        }
        barrier(&self.gpu, cmd, self.raw, self.range, old, to);
    }

    pub fn sampled(&self, cmd: vk::CommandBuffer) {
        self.transition(cmd, Layout::SHADER_READ_ONLY_OPTIMAL);
    }

    pub fn clear(&self, cmd: vk::CommandBuffer, color: [f32; 4]) {
        self.transition(cmd, Layout::TRANSFER_DST_OPTIMAL);
        // SAFETY: All subresources are in TRANSFER_DST with the matching aspect.
        unsafe {
            if self.range.aspect_mask == vk::ImageAspectFlags::DEPTH {
                self.gpu.raw.cmd_clear_depth_stencil_image(
                    cmd,
                    self.raw,
                    Layout::TRANSFER_DST_OPTIMAL,
                    &vk::ClearDepthStencilValue::default(),
                    &[self.range],
                );
            } else {
                self.gpu.raw.cmd_clear_color_image(
                    cmd,
                    self.raw,
                    Layout::TRANSFER_DST_OPTIMAL,
                    &vk::ClearColorValue { float32: color },
                    &[self.range],
                );
            }
        }
        self.sampled(cmd);
    }

    pub fn upload(&self, cmd: vk::CommandBuffer, source: &Buffer) {
        self.transition(cmd, Layout::TRANSFER_DST_OPTIMAL);
        let level = vk::ImageSubresourceLayers::default()
            .aspect_mask(vk::ImageAspectFlags::COLOR)
            .layer_count(1);
        let copy = vk::BufferImageCopy::default()
            .image_subresource(level)
            .image_extent(self.extent);
        // SAFETY: Source staging buffer was sized to the base level including
        // depth and channel width. Each blit targets a disjoint smaller mip.
        unsafe {
            self.gpu.raw.cmd_copy_buffer_to_image(
                cmd,
                source.raw,
                self.raw,
                Layout::TRANSFER_DST_OPTIMAL,
                &[copy],
            );
            for i in 1..self.range.level_count {
                let prev = self.range.base_mip_level(i - 1).level_count(1);
                barrier(
                    &self.gpu,
                    cmd,
                    self.raw,
                    prev,
                    Layout::TRANSFER_DST_OPTIMAL,
                    Layout::TRANSFER_SRC_OPTIMAL,
                );
                let offsets = |mip: u32| {
                    [
                        vk::Offset3D::default(),
                        vk::Offset3D {
                            x: (self.extent.width >> mip).max(1) as i32,
                            y: (self.extent.height >> mip).max(1) as i32,
                            z: 1,
                        },
                    ]
                };
                let blit = vk::ImageBlit::default()
                    .src_subresource(level.mip_level(i - 1))
                    .src_offsets(offsets(i - 1))
                    .dst_subresource(level.mip_level(i))
                    .dst_offsets(offsets(i));
                self.gpu.raw.cmd_blit_image(
                    cmd,
                    self.raw,
                    Layout::TRANSFER_SRC_OPTIMAL,
                    self.raw,
                    Layout::TRANSFER_DST_OPTIMAL,
                    &[blit],
                    vk::Filter::LINEAR,
                );
                barrier(
                    &self.gpu,
                    cmd,
                    self.raw,
                    prev,
                    Layout::TRANSFER_SRC_OPTIMAL,
                    Layout::SHADER_READ_ONLY_OPTIMAL,
                );
            }
        }
        let last = self
            .range
            .base_mip_level(self.range.level_count - 1)
            .level_count(1);
        barrier(
            &self.gpu,
            cmd,
            self.raw,
            last,
            Layout::TRANSFER_DST_OPTIMAL,
            Layout::SHADER_READ_ONLY_OPTIMAL,
        );
        self.layout.set(Layout::SHADER_READ_ONLY_OPTIMAL);
    }
}

impl Drop for Image {
    fn drop(&mut self) {
        // SAFETY: Views precede their parent image and allocation. Retirement
        // occurs only after the submission using these objects has completed.
        unsafe {
            for &view in &self.slices {
                self.gpu.raw.destroy_image_view(view, None);
            }
            self.gpu.raw.destroy_image_view(self.view, None);
            self.gpu.raw.destroy_image(self.raw, None);
            self.gpu.raw.free_memory(self.memory, None);
        }
        self.gpu.texture_count.set(self.gpu.texture_count.get() - 1);
        self.gpu
            .texture_bytes
            .set(self.gpu.texture_bytes.get() - self.bytes);
    }
}

fn scope(layout: Layout) -> (vk::PipelineStageFlags2, vk::AccessFlags2) {
    use vk::{AccessFlags2 as A, PipelineStageFlags2 as S};
    match layout {
        Layout::UNDEFINED | Layout::PRESENT_SRC_KHR => (S::NONE, A::NONE),
        Layout::COLOR_ATTACHMENT_OPTIMAL => (
            S::COLOR_ATTACHMENT_OUTPUT,
            A::COLOR_ATTACHMENT_WRITE | A::COLOR_ATTACHMENT_READ,
        ),
        Layout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL => (
            S::EARLY_FRAGMENT_TESTS | S::LATE_FRAGMENT_TESTS,
            A::DEPTH_STENCIL_ATTACHMENT_WRITE | A::DEPTH_STENCIL_ATTACHMENT_READ,
        ),
        // Water reads the same samples as the fixed-function depth test.
        // Account for attachment store operations at the end of the pass.
        Layout::DEPTH_STENCIL_READ_ONLY_OPTIMAL => (
            S::EARLY_FRAGMENT_TESTS | S::LATE_FRAGMENT_TESTS | S::FRAGMENT_SHADER,
            A::DEPTH_STENCIL_ATTACHMENT_READ
                | A::DEPTH_STENCIL_ATTACHMENT_WRITE
                | A::SHADER_SAMPLED_READ,
        ),
        Layout::TRANSFER_SRC_OPTIMAL => (S::TRANSFER, A::TRANSFER_READ),
        Layout::TRANSFER_DST_OPTIMAL => (S::TRANSFER, A::TRANSFER_WRITE),
        Layout::SHADER_READ_ONLY_OPTIMAL => (
            S::FRAGMENT_SHADER | S::COMPUTE_SHADER,
            A::SHADER_SAMPLED_READ,
        ),
        _ => (S::ALL_COMMANDS, A::MEMORY_READ | A::MEMORY_WRITE),
    }
}

pub fn barrier(
    gpu: &Gpu,
    cmd: vk::CommandBuffer,
    image: vk::Image,
    range: vk::ImageSubresourceRange,
    old: Layout,
    new: Layout,
) {
    let (src_stage, src_access) = scope(old);
    let (dst_stage, dst_access) = scope(new);
    let barriers = vk::ImageMemoryBarrier2::default()
        .src_stage_mask(src_stage)
        .src_access_mask(src_access)
        .dst_stage_mask(dst_stage)
        .dst_access_mask(dst_access)
        .old_layout(old)
        .new_layout(new)
        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .image(image)
        .subresource_range(range);
    // SAFETY: Recorded outside rendering on the sole owning queue. The image
    // tracks layouts in submission order, including repeated attachment writes.
    unsafe {
        gpu.image_barrier(cmd, barriers);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transfer_memory_prefers_system_heap_with_coherent_unified_fallback() {
        let mut memory = vk::PhysicalDeviceMemoryProperties {
            memory_type_count: 4,
            memory_heap_count: 2,
            ..Default::default()
        };
        let host = Memory::HOST_VISIBLE | Memory::HOST_COHERENT;
        memory.memory_heaps[0].flags = vk::MemoryHeapFlags::DEVICE_LOCAL;
        memory.memory_types[0] = vk::MemoryType {
            heap_index: 0,
            property_flags: host | Memory::DEVICE_LOCAL,
        };
        memory.memory_types[1] = vk::MemoryType {
            heap_index: 1,
            property_flags: Memory::HOST_VISIBLE,
        };
        memory.memory_types[2] = vk::MemoryType {
            heap_index: 1,
            property_flags: host,
        };
        memory.memory_types[3] = vk::MemoryType {
            heap_index: 1,
            property_flags: host | Memory::HOST_CACHED,
        };

        let choose = |bits, usage| memory_type(&memory, bits, host, usage);
        assert_eq!(choose(15, B::TRANSFER_SRC), Some((2, false)));
        assert_eq!(choose(15, B::TRANSFER_DST), Some((3, false)));
        assert_eq!(choose(15, B::STORAGE_BUFFER), Some((0, true)));
        assert_eq!(choose(3, B::TRANSFER_DST), Some((0, true)));
        assert_eq!(choose(2, B::TRANSFER_SRC), None);
        assert_eq!(choose(0, B::TRANSFER_SRC), None);
        assert_eq!(
            memory_type(&memory, 14, Memory::DEVICE_LOCAL, B::empty()),
            None
        );
    }

    #[test]
    fn idle_grace_is_based_on_completed_frames_and_restarts_on_reuse() {
        let mut idle = Idle::default();
        let size = 4 << 20;
        assert!(!idle.oversized(10, size, 0));
        for _ in 0..500 {
            assert!(!idle.oversized(10, size, 0));
        }
        assert!(!idle.oversized(10 + Idle::GRACE - 1, size, 0));
        assert!(!idle.oversized(10 + Idle::GRACE, size, size / 4 + 1));
        assert!(!idle.oversized(140, size, size / 4));
        assert!(!idle.oversized(140 + Idle::GRACE - 1, size, 0));
        assert!(idle.oversized(140 + Idle::GRACE, size, 0));
        assert!(!idle.oversized(500, 64 << 10, 0));
        assert!(!idle.oversized(1000, 64 << 10, 0));
    }

    #[test]
    fn only_unsampled_unread_attachments_discard_their_contents() {
        use vk::AttachmentStoreOp as Store;
        for format in [HDR, DEPTH, VELOCITY, UNORM] {
            let disposable = ImageInfo::disposable([128; 2], format);
            assert_eq!(disposable.store_op(), Store::DONT_CARE);
            let sampled = ImageInfo::target([128; 2], format);
            assert_eq!(sampled.store_op(), Store::STORE);
            let readback = ImageInfo {
                usage: disposable.usage | Usage::TRANSFER_SRC,
                ..disposable
            };
            assert_eq!(readback.store_op(), Store::STORE);
        }
    }
}

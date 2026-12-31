//! Persistent textures and page-suballocated vertex data. A graphics queue
//! submission copies only dirty ranges, grouped by destination page.
use super::*;
use ash::vk::{BufferUsageFlags as Usage, ImageUsageFlags as I};
use std::collections::{BTreeMap, HashMap, VecDeque};
use zc_render_api::{MeshId, TextureId, Vertex};

pub struct Samplers {
    gpu: Gpu,
    cache: HashMap<Sampler, vk::Sampler>,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum Sampler {
    Nearest,
    Linear,
    Noise,
    Shadow,
    Anisotropic(u8),
}

impl Samplers {
    pub fn new(gpu: &Gpu) -> Result<Self> {
        let mut s = Self {
            gpu: gpu.clone(),
            cache: HashMap::new(),
        };
        for key in [
            Sampler::Nearest,
            Sampler::Linear,
            Sampler::Anisotropic(1),
            Sampler::Noise,
            Sampler::Shadow,
        ] {
            s.ensure(key)?;
        }
        Ok(s)
    }

    pub fn ensure(&mut self, key: Sampler) -> Result<()> {
        if self.cache.contains_key(&key) {
            return Ok(());
        }
        let (filter, max) = match key {
            Sampler::Nearest | Sampler::Noise => (vk::Filter::NEAREST, 1.),
            Sampler::Anisotropic(a) => (
                vk::Filter::LINEAR,
                (a as f32).clamp(1., self.gpu.limits.max_sampler_anisotropy),
            ),
            _ => (vk::Filter::LINEAR, 1.),
        };
        let address = if key == Sampler::Noise {
            vk::SamplerAddressMode::REPEAT
        } else {
            vk::SamplerAddressMode::CLAMP_TO_EDGE
        };
        let mip = if filter == vk::Filter::NEAREST {
            vk::SamplerMipmapMode::NEAREST
        } else {
            vk::SamplerMipmapMode::LINEAR
        };
        let info = vk::SamplerCreateInfo::default()
            .address_mode_u(address)
            .address_mode_v(address)
            .address_mode_w(address)
            .mag_filter(filter)
            .min_filter(filter)
            .mipmap_mode(mip)
            .compare_enable(key == Sampler::Shadow)
            .compare_op(vk::CompareOp::GREATER_OR_EQUAL)
            .anisotropy_enable(self.gpu.anisotropy && max > 1.)
            .max_anisotropy(max)
            .max_lod(if matches!(key, Sampler::Anisotropic(_)) {
                vk::LOD_CLAMP_NONE
            } else {
                0.
            });
        // SAFETY: Enabled anisotropy and limits match the selected device.
        let sampler =
            unsafe { self.gpu.raw.create_sampler(&info, None) }.context("create sampler")?;
        self.cache.insert(key, sampler);
        Ok(())
    }
    pub fn get(&self, key: Sampler) -> vk::Sampler {
        self.cache[&key]
    }
}
impl Drop for Samplers {
    fn drop(&mut self) {
        for &sampler in self.cache.values() {
            // SAFETY: All descriptor users are retired before sampler teardown.
            unsafe {
                self.gpu.raw.destroy_sampler(sampler, None);
            }
        }
    }
}

struct Texture {
    image: Image,
    upload: Option<Buffer>,
}

// Vulkan's sRGB blits average linear RGB and alpha separately. Weight RGB
// before the first blit so invisible source colours cannot tint any level.
// Stream bounded chunks rather than duplicating an entire high-res pack.
fn stage_atlas(staging: &mut Buffer, data: &[u8]) -> Result<()> {
    let mut scratch = [0u8; 16384];
    for (index, src) in data.chunks(scratch.len()).enumerate() {
        let offset = index * scratch.len();
        if src.as_chunks::<4>().0.iter().all(|p| p[3] == 255) {
            staging.write(offset, src)?;
            continue;
        }
        let dst = &mut scratch[..src.len()];
        dst.copy_from_slice(src);
        for pixel in dst.as_chunks_mut::<4>().0 {
            match pixel[3] {
                255 => continue,
                0 => pixel.fill(0),
                _ => {
                    let linear = zc_render_api::UiVertex::linear_rgba(*pixel);
                    for (channel, value) in pixel[..3].iter_mut().zip(linear) {
                        let v = value * linear[3];
                        let srgb = if v <= 0.0031308 {
                            v * 12.92
                        } else {
                            1.055 * v.powf(1. / 2.4) - 0.055
                        };
                        *channel = (srgb * 255.).round() as u8;
                    }
                }
            }
        }
        staging.write(offset, dst)?;
    }
    Ok(())
}

const FLAT_NORMAL: TextureId = TextureId(9);
const NOISE: TextureId = TextureId(10);
const IDENTITY_LUT: TextureId = TextureId(11);
// Private companion for alpha-weighted terrain. Fluids and UI must retain
// the public atlas's straight RGB, even where the source alpha is zero.
const CUTOUT_ATLAS: TextureId = TextureId(12);

pub struct Textures {
    gpu: Gpu,
    textures: BTreeMap<TextureId, Texture>,
    retired: VecDeque<(u64, Texture)>,
    staging: VecDeque<(u64, Buffer)>,
    completed: u64,
}

impl Textures {
    pub fn new(gpu: &Gpu) -> Result<Self> {
        let mut s = Self {
            gpu: gpu.clone(),
            textures: BTreeMap::new(),
            retired: VecDeque::new(),
            staging: VecDeque::new(),
            completed: 0,
        };
        // One texel per atlas tile keeps half-texel clamps in the shadow
        // cutout shader well-defined when an opaque mask is substituted.
        s.replace(
            TextureId::WHITE,
            ImageInfo::texture([16, 16], UNORM),
            &[255; 16 * 16 * 4],
            0,
        )?;
        s.replace(
            FLAT_NORMAL,
            ImageInfo::texture([1, 1], UNORM),
            &[128, 128, 255, 255],
            0,
        )?;
        let noise = (0..16)
            .flat_map(|i| {
                let (y, x) = (i as f32 * 2.3999631).sin_cos();
                [
                    (127.5 + x * 127.5) as u8,
                    (127.5 + y * 127.5) as u8,
                    128,
                    255,
                ]
            })
            .collect::<Vec<_>>();
        s.replace(NOISE, ImageInfo::texture([4, 4], UNORM), &noise, 0)?;
        let lut = (0..32u32.pow(3))
            .flat_map(|idx| {
                let sample = |axis| (((idx >> axis) & 31u32) * 255u32 / 31u32) as u8;
                [sample(0), sample(5), sample(10), 255]
            })
            .collect::<Vec<_>>();
        s.replace(
            IDENTITY_LUT,
            ImageInfo {
                depth: Some(32),
                ..ImageInfo::texture([32, 32], UNORM)
            },
            &lut,
            0,
        )?;
        Ok(s)
    }

    pub fn update(&mut self, changes: &[TextureUpdate<'_>], frame: u64) -> Result<()> {
        let mut pending = Vec::with_capacity(changes.len());
        for change in changes {
            change.validate()?;
            let id = change.id();
            let texture = match *change {
                TextureUpdate::Rgba(_, [w, h], bytes) => {
                    Some(self.prepare(id, w, h, bytes, false)?)
                }
                TextureUpdate::Environment([w, h], pixels) => {
                    Some(self.prepare(id, w, h, bytemuck::cast_slice(pixels), true)?)
                }
                TextureUpdate::Remove(_) => None,
            };
            pending.push((id, texture));
            if let TextureUpdate::Rgba(TextureId::ATLAS, [w, h], bytes) = *change
                && bytes.as_chunks::<4>().0.iter().any(|p| p[3] != 255)
            {
                pending.push((
                    CUTOUT_ATLAS,
                    Some(self.prepare(CUTOUT_ATLAS, w, h, bytes, false)?),
                ));
            }
        }
        // No fallible Vulkan operations beyond this point. Failed staging
        // leaves all in-flight descriptors and the old atlas undisturbed.
        for (id, texture) in pending {
            self.remove(id, frame);
            if let Some(texture) = texture {
                self.textures.insert(id, texture);
            }
        }
        Ok(())
    }

    fn prepare(&self, id: TextureId, w: u32, h: u32, data: &[u8], hdr: bool) -> Result<Texture> {
        let format = if hdr {
            FLOAT4
        } else if matches!(
            id,
            TextureId::NORMAL
                | TextureId::ROUGHNESS
                | TextureId::DISPLACEMENT
                | TextureId::COLOR_LUT
        ) {
            UNORM
        } else {
            DISPLAY
        };
        let mut info = ImageInfo::texture([w, h], format);
        if id == TextureId::COLOR_LUT {
            if [w, h] != [32, 1024] {
                return Err(RenderError::Invalid("expected 32x32x32 color LUT"));
            }
            info.size = [32, 32];
            info.depth = Some(32);
        }
        let tile = match id {
            TextureId::ATLAS
            | CUTOUT_ATLAS
            | TextureId::NORMAL
            | TextureId::ROUGHNESS
            // Whole-image blits must halve every tile exactly, through
            // one texel per tile. Other uploads retain their base level.
            | TextureId::DISPLACEMENT if w == h && w.is_power_of_two() => w / 16,
            TextureId::ENVIRONMENT => w.max(h),
            _ => 0,
        };
        if tile > 1 {
            let features = self.gpu.format_features(format);
            use vk::FormatFeatureFlags as F;
            if features.contains(F::BLIT_SRC | F::BLIT_DST | F::SAMPLED_IMAGE_FILTER_LINEAR) {
                info.mips = tile.ilog2() + 1;
                info.usage |= I::TRANSFER_SRC;
            }
        }
        self.allocate(id, info, data)
    }

    fn replace(&mut self, id: TextureId, info: ImageInfo, data: &[u8], frame: u64) -> Result<()> {
        let texture = self.allocate(id, info, data)?;
        self.remove(id, frame);
        self.textures.insert(id, texture);
        Ok(())
    }

    fn allocate(&self, id: TextureId, info: ImageInfo, data: &[u8]) -> Result<Texture> {
        let [w, h] = info.size;
        let bytes = if info.format == FLOAT4 { 16 } else { 4 };
        if (w as usize)
            .checked_mul(h as usize)
            .and_then(|n| n.checked_mul(info.depth.unwrap_or(1) as usize))
            .and_then(|n| n.checked_mul(bytes))
            != Some(data.len())
        {
            return Err(RenderError::Invalid("texture byte count"));
        }
        let image = Image::new(&self.gpu, info)?;
        let mut staging = Buffer::new(&self.gpu, data.len() as u64, Usage::TRANSFER_SRC, true)?;
        if id == CUTOUT_ATLAS {
            stage_atlas(&mut staging, data)?;
        } else {
            staging.write(0, data)?;
        }
        Ok(Texture {
            image,
            upload: Some(staging),
        })
    }

    pub fn remove(&mut self, id: TextureId, frame: u64) {
        if id == TextureId::ATLAS {
            self.remove(CUTOUT_ATLAS, frame);
        }
        if let Some(old) = self.textures.remove(&id)
            && old.upload.is_none()
            && frame > self.completed
        {
            self.retired.push_back((frame, old));
        }
    }
    pub fn reclaim(&mut self, frame: u64) {
        self.completed = self.completed.max(frame);
        while self.retired.front().is_some_and(|(n, _)| *n <= frame) {
            self.retired.pop_front();
        }
        while self.staging.front().is_some_and(|(n, _)| *n <= frame) {
            self.staging.pop_front();
        }
    }

    pub fn abort(&self) {
        for t in self.textures.values() {
            if t.upload.is_some() {
                t.image.reset_upload();
            }
        }
    }
    pub fn record(&self, cmd: vk::CommandBuffer) -> u64 {
        let mut bytes = 0;
        for tex in self.textures.values() {
            if let Some(source) = &tex.upload {
                bytes += source.size;
                tex.image.upload(cmd, source);
            }
        }
        bytes
    }

    pub fn commit(&mut self, frame: u64) {
        for tex in self.textures.values_mut() {
            if let Some(source) = tex.upload.take() {
                self.staging.push_back((frame, source));
            }
        }
    }

    pub fn get(&self, id: TextureId) -> &Image {
        let fallback = match id {
            TextureId::NORMAL => FLAT_NORMAL,
            TextureId::COLOR_LUT => IDENTITY_LUT,
            _ => TextureId::WHITE,
        };
        &self
            .textures
            .get(&id)
            .unwrap_or_else(|| &self.textures[&fallback])
            .image
    }
    pub fn noise(&self) -> &Image {
        self.get(NOISE)
    }
    pub fn cutout_atlas(&self) -> &Image {
        self.textures
            .get(&CUTOUT_ATLAS)
            .map_or_else(|| self.get(TextureId::ATLAS), |t| &t.image)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Slice {
    pub page: usize,
    pub first: u32,
    pub count: u32,
}

#[derive(Default)]
struct Ranges(BTreeMap<u32, u32>);

impl Ranges {
    fn vacant(&self, capacity: u32) -> bool {
        self.0.len() == 1 && self.0.get(&0) == Some(&capacity)
    }

    fn acquire(&mut self, count: u32) -> Option<u32> {
        let (&first, &available) = self.0.iter().find(|&(_, &n)| n >= count)?;
        self.0.remove(&first);
        if available > count {
            self.0.insert(first + count, available - count);
        }
        Some(first)
    }

    fn release(&mut self, mut first: u32, mut count: u32) {
        if let Some((&start, &prev)) = self.0.range(..first).next_back()
            && start + prev == first
        {
            self.0.remove(&start);
            first = start;
            count += prev;
        }
        if let Some(next) = self.0.remove(&(first + count)) {
            count += next;
        }
        self.0.insert(first, count);
    }
}

struct Page {
    buffer: Buffer,
    free: Ranges,
    pending: Vec<vk::BufferCopy>,
    idle: Idle,
}

pub struct Meshes {
    gpu: Gpu,
    budget: u64,
    allocated: u64,
    // Page indices occur in live and retired slices. Removing a buffer may
    // leave a vacant index, but must never shift any other page.
    pages: Vec<Option<Page>>,
    active: HashMap<MeshId, Slice>,
    retired: VecDeque<(u64, Slice)>,
    data: Vec<u8>,
    data_idle: Idle,
    canceled_bytes: usize,
    completed: u64,
}

impl Meshes {
    pub fn new(gpu: &Gpu, budget: u64) -> Self {
        Self {
            gpu: gpu.clone(),
            budget,
            allocated: 0,
            pages: Vec::new(),
            active: HashMap::new(),
            retired: VecDeque::new(),
            data: Vec::new(),
            data_idle: Idle::default(),
            canceled_bytes: 0,
            completed: 0,
        }
    }

    pub fn upload(&mut self, id: MeshId, vertices: &[Vertex]) -> Result<()> {
        if vertices.is_empty()
            || vertices.len() > u32::MAX as usize
            || self.active.contains_key(&id)
        {
            return Err(RenderError::Invalid("invalid mesh generation"));
        }
        let count = vertices.len() as u32;
        let slice = self.allocate(count)?;
        if self.canceled_bytes != 0 && self.data.len() as u64 + u64::from(count) * 32 > self.budget
        {
            self.compact_uploads();
        }
        let offset = self.data.len() as u64;
        self.data.extend_from_slice(bytemuck::cast_slice(vertices));
        self.pages[slice.page]
            .as_mut()
            .expect("allocated page")
            .pending
            .push(vk::BufferCopy {
                src_offset: offset,
                dst_offset: u64::from(slice.first) * 32,
                size: u64::from(count) * 32,
            });
        self.active.insert(id, slice);
        Ok(())
    }

    fn allocate(&mut self, count: u32) -> Result<Slice> {
        for (page, p) in self.pages.iter_mut().enumerate() {
            if let Some(p) = p
                && let Some(first) = p.free.acquire(count)
            {
                p.idle.reset();
                return Ok(Slice { page, first, count });
            }
        }
        if u64::from(count) * 32 > self.budget.saturating_sub(self.allocated) {
            // A large contiguous request can replace smaller empty pages
            // even during their grace period. Never evict a live allocation.
            self.trim_empty_pages(true);
        }
        let bytes = (u64::from(count) * 32)
            .max(16 << 20)
            .min(self.budget.saturating_sub(self.allocated));
        if bytes < u64::from(count) * 32 {
            return Err(RenderError::OutOfMemory);
        }
        let buffer = Buffer::new(
            &self.gpu,
            bytes,
            Usage::TRANSFER_DST | Usage::VERTEX_BUFFER,
            false,
        )?;
        let mut free = Ranges::default();
        let extra = (bytes / 32) as u32 - count;
        if extra > 0 {
            free.release(count, extra);
        }
        let page = self
            .pages
            .iter()
            .position(Option::is_none)
            .unwrap_or(self.pages.len());
        if page == self.pages.len() {
            self.pages.push(None);
        }
        self.pages[page] = Some(Page {
            buffer,
            free,
            pending: Vec::new(),
            idle: Idle::default(),
        });
        self.allocated += bytes;
        Ok(Slice {
            page,
            first: 0,
            count,
        })
    }

    pub fn remove(&mut self, id: MeshId, frame: u64) {
        if let Some(slice) = self.active.remove(&id) {
            // A pending upload can be canceled outright. Dropping the copy
            // region is essential before reusing the destination this frame.
            let p = self.pages[slice.page].as_mut().expect("live mesh page");
            if let Some(index) = p
                .pending
                .iter()
                .position(|c| c.dst_offset == u64::from(slice.first) * 32)
            {
                let canceled = p.pending.swap_remove(index);
                if canceled.src_offset + canceled.size == self.data.len() as u64 {
                    self.data.truncate(canceled.src_offset as usize);
                } else {
                    self.canceled_bytes += canceled.size as usize;
                }
                p.free.release(slice.first, slice.count);
            } else if frame <= self.completed {
                p.free.release(slice.first, slice.count);
            } else {
                self.retired.push_back((frame, slice));
            }
        }
    }

    /// Canceling an unsent mesh can leave a hole in the staging stream. Pack
    /// the live copies in source order once before submission. This keeps
    /// repeated churn bounded by the mesh budget and transfer stats exact.
    pub fn compact_uploads(&mut self) {
        if self.canceled_bytes == 0 {
            return;
        }
        let mut copies: Vec<_> = self
            .pages
            .iter_mut()
            .flatten()
            .flat_map(|page| &mut page.pending)
            .collect();
        copies.sort_unstable_by_key(|copy| copy.src_offset);
        let mut offset = 0;
        for copy in copies {
            let start = copy.src_offset as usize;
            let size = copy.size as usize;
            if start != offset {
                self.data.copy_within(start..start + size, offset);
                copy.src_offset = offset as u64;
            }
            offset += size;
        }
        debug_assert_eq!(offset + self.canceled_bytes, self.data.len());
        self.data.truncate(offset);
        self.canceled_bytes = 0;
    }

    pub fn reclaim(&mut self, frame: u64) {
        self.completed = self.completed.max(frame);
        while self.retired.front().is_some_and(|(n, _)| *n <= frame) {
            let (_, slice) = self.retired.pop_front().unwrap();
            self.pages[slice.page]
                .as_mut()
                .expect("retired mesh page")
                .free
                .release(slice.first, slice.count);
        }
        self.trim_empty_pages(false);
    }

    fn trim_empty_pages(&mut self, force: bool) {
        for slot in &mut self.pages {
            let Some(page) = slot else { continue };
            let vacant =
                page.pending.is_empty() && page.free.vacant((page.buffer.size / 32) as u32);
            if page.idle.elapsed(self.completed, vacant) || (force && vacant) {
                self.allocated -= page.buffer.size;
                *slot = None;
            }
        }
        while self.pages.last().is_some_and(Option::is_none) {
            self.pages.pop();
        }
    }

    pub fn usage(&self) -> (u64, u64) {
        let live = self.active.values().map(|s| u64::from(s.count) * 32).sum();
        (live, self.allocated)
    }
    pub fn get(&self, id: MeshId) -> Result<Slice> {
        self.active
            .get(&id)
            .copied()
            .ok_or(RenderError::StaleMesh(id))
    }
    pub fn page(&self, page: usize) -> vk::Buffer {
        self.pages[page]
            .as_ref()
            .expect("live mesh page")
            .buffer
            .raw
    }
    pub fn data(&self) -> &[u8] {
        &self.data
    }
    pub fn record(&self, cmd: vk::CommandBuffer, source: vk::Buffer) {
        if self.data.is_empty() {
            return;
        }
        // SAFETY: Each live mesh owns a nonoverlapping destination slice in an
        // exclusive graphics-family page. Staging offsets are aligned to 32.
        unsafe {
            for page in self.pages.iter().flatten() {
                if !page.pending.is_empty() {
                    self.gpu
                        .raw
                        .cmd_copy_buffer(cmd, source, page.buffer.raw, &page.pending);
                }
            }
            let memory = vk::MemoryBarrier2::default()
                .src_stage_mask(vk::PipelineStageFlags2::TRANSFER)
                .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
                .dst_stage_mask(vk::PipelineStageFlags2::VERTEX_ATTRIBUTE_INPUT)
                .dst_access_mask(vk::AccessFlags2::VERTEX_ATTRIBUTE_READ);
            self.gpu.memory_barrier(cmd, memory);
        }
    }
    pub fn commit(&mut self, frame: u64) {
        for p in self.pages.iter_mut().flatten() {
            p.pending.clear();
        }
        let release =
            self.data_idle
                .oversized(frame, self.data.capacity() as u64, self.data.len() as u64);
        self.data.clear();
        if release {
            self.data = Vec::new();
            self.data_idle.reset();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn page_free_ranges_merge_in_any_order() {
        let mut ranges = Ranges::default();
        ranges.release(0, 100);
        assert_eq!(ranges.acquire(20), Some(0));
        assert_eq!(ranges.acquire(20), Some(20));
        assert_eq!(ranges.acquire(20), Some(40));
        ranges.release(0, 20);
        ranges.release(40, 20);
        assert_eq!(ranges.acquire(61), None);
        assert!(!ranges.vacant(100));
        ranges.release(20, 20);
        assert!(ranges.vacant(100));
        assert!(!ranges.vacant(99));
        assert_eq!(ranges.acquire(100), Some(0));
        assert_eq!(ranges.acquire(1), None);
        assert!(!ranges.vacant(100));
    }
}

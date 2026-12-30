//! WSI is a final copy from the same native-resolution sRGB image used for
//! offscreen readback. Acquire is deferred until all scene recording succeeds.
use super::*;
use ash::{
    khr::swapchain,
    vk::{ImageLayout as Layout, PresentModeKHR as Mode},
};

pub struct Swapchain {
    gpu: Gpu,
    ext: swapchain::Device,
    raw: vk::SwapchainKHR,
    pub size: [u32; 2],
    pub dirty: bool,
    images: Vec<vk::Image>,
    ready: Vec<vk::Semaphore>,
}

impl Swapchain {
    pub fn new(gpu: &Gpu, requested: [u32; 2], vsync: bool) -> Result<Option<Self>> {
        let host = &gpu.host;
        let surface = host.surface;
        let ext = swapchain::Device::new(&host.instance, &gpu.raw);
        // SAFETY: This non-null surface is retained by the device, with
        // presentation support already tested on the chosen family.
        let (caps, formats, modes) = unsafe {
            (
                host.surface_ext
                    .get_physical_device_surface_capabilities(gpu.physical, surface)
                    .context("surface capabilities")?,
                host.surface_ext
                    .get_physical_device_surface_formats(gpu.physical, surface)
                    .context("surface formats")?,
                host.surface_ext
                    .get_physical_device_surface_present_modes(gpu.physical, surface)
                    .context("presentation modes")?,
            )
        };
        let format = formats
            .iter()
            .find(|f| {
                matches!(
                    f.format,
                    vk::Format::B8G8R8A8_SRGB | vk::Format::R8G8B8A8_SRGB
                ) && f.color_space == vk::ColorSpaceKHR::SRGB_NONLINEAR
                    && gpu
                        .format_features(f.format)
                        .contains(vk::FormatFeatureFlags::BLIT_DST)
            })
            .ok_or(RenderError::Unsupported("sRGB window surface"))?;
        if !caps
            .supported_usage_flags
            .contains(vk::ImageUsageFlags::TRANSFER_DST)
            || !gpu
                .format_features(DISPLAY)
                .contains(vk::FormatFeatureFlags::BLIT_SRC)
        {
            return Err(RenderError::Unsupported("transfer to presentation image"));
        }
        let mut extent = caps.current_extent;
        if extent.width == u32::MAX {
            extent.width =
                requested[0].clamp(caps.min_image_extent.width, caps.max_image_extent.width);
            extent.height =
                requested[1].clamp(caps.min_image_extent.height, caps.max_image_extent.height);
        }
        if extent.width == 0 || extent.height == 0 {
            return Ok(None);
        }
        let count = if caps.max_image_count != 0 {
            (caps.min_image_count + 1).min(caps.max_image_count)
        } else {
            caps.min_image_count + 1
        };
        let mode = if vsync {
            Mode::FIFO
        } else {
            [Mode::MAILBOX, Mode::IMMEDIATE]
                .into_iter()
                .find(|m| modes.contains(m))
                .unwrap_or(Mode::FIFO)
        };
        use vk::CompositeAlphaFlagsKHR as Alpha;
        let alpha = [
            Alpha::OPAQUE,
            Alpha::PRE_MULTIPLIED,
            Alpha::POST_MULTIPLIED,
            Alpha::INHERIT,
        ]
        .into_iter()
        .find(|a| caps.supported_composite_alpha.contains(*a))
        .ok_or(RenderError::Unsupported("surface alpha mode"))?;
        let info = vk::SwapchainCreateInfoKHR::default()
            .surface(surface)
            .min_image_count(count)
            .image_format(format.format)
            .image_color_space(format.color_space)
            .image_extent(extent)
            .image_array_layers(1)
            .image_usage(vk::ImageUsageFlags::TRANSFER_DST)
            .image_sharing_mode(vk::SharingMode::EXCLUSIVE)
            .pre_transform(caps.current_transform)
            .composite_alpha(alpha)
            .present_mode(mode)
            .clipped(true);
        // SAFETY: Parameters were selected from surface capabilities. Completed
        // semaphores are indexed by acquired image, never by the CPU frame slot.
        unsafe {
            let raw = ext
                .create_swapchain(&info, None)
                .context("create swapchain")?;
            let mut chain = Self {
                gpu: gpu.clone(),
                ext,
                raw,
                size: [extent.width, extent.height],
                dirty: false,
                images: Vec::new(),
                ready: Vec::new(),
            };
            chain.images = chain
                .ext
                .get_swapchain_images(raw)
                .context("get swapchain images")?;
            for _ in &chain.images {
                chain.ready.push(
                    gpu.raw
                        .create_semaphore(&vk::SemaphoreCreateInfo::default(), None)
                        .context("present semaphore")?,
                );
            }
            Ok(Some(chain))
        }
    }

    pub fn acquire(&mut self, slot: &Slot, src: &Image) -> Result<Option<u32>> {
        // SAFETY: The previous submission consuming this semaphore has retired.
        let acquired = unsafe {
            self.ext
                .acquire_next_image(self.raw, frame::WAIT_NS, slot.acquired, vk::Fence::null())
        };
        let index = match acquired {
            Ok((index, suboptimal)) => {
                self.dirty |= suboptimal;
                index
            }
            Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => {
                self.dirty = true;
                return Ok(None);
            }
            Err(e) => return Err(e).context("acquire presentation image"),
        };
        let target = self.images[index as usize];
        let range = vk::ImageSubresourceRange::default()
            .aspect_mask(vk::ImageAspectFlags::COLOR)
            .layer_count(1)
            .level_count(1);
        src.transition(slot.cmd, Layout::TRANSFER_SRC_OPTIMAL);
        // Discarding the acquired image does not remove presentation's
        // previous read. Chain this layout transition to the acquire wait
        // at TRANSFER in Slot::submit, including on the image's first use.
        let acquired = vk::ImageMemoryBarrier2::default()
            .src_stage_mask(vk::PipelineStageFlags2::TRANSFER)
            .dst_stage_mask(vk::PipelineStageFlags2::TRANSFER)
            .dst_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
            .old_layout(Layout::UNDEFINED)
            .new_layout(Layout::TRANSFER_DST_OPTIMAL)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .image(target)
            .subresource_range(range);
        let layers = vk::ImageSubresourceLayers::default()
            .aspect_mask(vk::ImageAspectFlags::COLOR)
            .layer_count(1);
        let p = |[w, h]: [u32; 2]| {
            [
                vk::Offset3D::default(),
                vk::Offset3D {
                    x: w as i32,
                    y: h as i32,
                    z: 1,
                },
            ]
        };
        let blit = vk::ImageBlit::default()
            .src_subresource(layers)
            .dst_subresource(layers)
            .src_offsets(p(src.size()))
            .dst_offsets(p(self.size));
        // SAFETY: Source and target are distinct, single-sample sRGB images. The
        // submit wait stage includes this blit and the initial layout transition.
        unsafe {
            self.gpu.image_barrier(slot.cmd, acquired);
            self.gpu.raw.cmd_blit_image(
                slot.cmd,
                src.raw,
                Layout::TRANSFER_SRC_OPTIMAL,
                target,
                Layout::TRANSFER_DST_OPTIMAL,
                &[blit],
                vk::Filter::NEAREST,
            );
        }
        barrier(
            &self.gpu,
            slot.cmd,
            target,
            range,
            Layout::TRANSFER_DST_OPTIMAL,
            Layout::PRESENT_SRC_KHR,
        );
        Ok(Some(index))
    }
    pub fn ready(&self, index: u32) -> vk::Semaphore {
        self.ready[index as usize]
    }
    pub fn present(&mut self, index: u32) -> Result<()> {
        let swapchains = [self.raw];
        let waits = [self.ready(index)];
        let indices = [index];
        let info = vk::PresentInfoKHR::default()
            .swapchains(&swapchains)
            .wait_semaphores(&waits)
            .image_indices(&indices);
        // SAFETY: index was successfully acquired and the submitted blit signals
        // this image's ready semaphore and completes the present transition.
        match unsafe { self.ext.queue_present(self.gpu.queue, &info) } {
            Ok(suboptimal) => self.dirty |= suboptimal,
            Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => self.dirty = true,
            Err(e) => return Err(e).context("present"),
        }
        Ok(())
    }
}

impl Drop for Swapchain {
    fn drop(&mut self) {
        // SAFETY: WSI resources are only replaced after draining the queue.
        unsafe {
            for &semaphore in &self.ready {
                self.gpu.raw.destroy_semaphore(semaphore, None);
            }
            self.ext.destroy_swapchain(self.raw, None);
        }
    }
}

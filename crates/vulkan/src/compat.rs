//! Traditional Vulkan render passes. Both paths consume the same attachment
//! descriptions from the recorder. The graph has at most two color outputs,
//! one depth view and one single-sample resolve of the scene color.
//!
//! Render passes are independent of extent and cached for the device's
//! lifetime. Framebuffers refer to specific views and retire with Targets.
use super::{DEPTH, Gpu, Image, Result, VkResult, vk};
use std::{cell::RefCell, collections::HashMap};
use vk::{
    AttachmentLoadOp as Load, AttachmentStoreOp as Store, ImageLayout as Layout,
    SampleCountFlags as Samples,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Key {
    colors: [vk::Format; 2],
    depth: bool,
    depth_layout: Layout,
    resolve: bool,
    samples: Samples,
    load: Load,
    depth_load: Load,
    stores: [Store; 3],
}

impl Key {
    fn new(formats: impl Iterator<Item = vk::Format>, depth: bool, samples: Samples) -> Self {
        let mut colors = [vk::Format::UNDEFINED; 2];
        for (index, format) in formats.enumerate() {
            colors[index] = format;
        }
        Self {
            colors,
            depth,
            depth_layout: Layout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL,
            resolve: false,
            samples,
            load: Load::CLEAR,
            depth_load: Load::CLEAR,
            stores: [Store::STORE; 3],
        }
    }

    fn create(self, device: &ash::Device) -> Result<vk::RenderPass> {
        let mut attachments = Vec::with_capacity(4);
        let mut colors = Vec::with_capacity(2);
        let mut attach = |format, samples, layout, load, store| {
            let index = attachments.len() as u32;
            // Layout transitions and hazards are handled outside the pass by
            // Image::transition, exactly as for the dynamic rendering path.
            attachments.push(
                vk::AttachmentDescription::default()
                    .format(format)
                    .samples(samples)
                    .load_op(load)
                    .store_op(store)
                    .stencil_load_op(Load::DONT_CARE)
                    .stencil_store_op(Store::DONT_CARE)
                    .initial_layout(layout)
                    .final_layout(layout),
            );
            vk::AttachmentReference::default()
                .attachment(index)
                .layout(layout)
        };
        for (i, format) in self.colors.into_iter().enumerate() {
            if format != vk::Format::UNDEFINED {
                colors.push(attach(
                    format,
                    self.samples,
                    Layout::COLOR_ATTACHMENT_OPTIMAL,
                    self.load,
                    self.stores[i],
                ));
            }
        }
        let mut subpass = vk::SubpassDescription::default()
            .pipeline_bind_point(vk::PipelineBindPoint::GRAPHICS)
            .color_attachments(&colors);
        let depth;
        if self.depth {
            depth = attach(
                DEPTH,
                self.samples,
                self.depth_layout,
                self.depth_load,
                self.stores[2],
            );
            subpass = subpass.depth_stencil_attachment(&depth);
        }
        let resolve;
        if self.resolve {
            // The scene resolves to HDR. Cloud targets retain
            // individual samples for compositing on either side of water.
            resolve = [attach(
                self.colors[0],
                Samples::TYPE_1,
                Layout::COLOR_ATTACHMENT_OPTIMAL,
                Load::DONT_CARE,
                Store::STORE,
            )];
            subpass = subpass.resolve_attachments(&resolve);
        }
        let subpasses = [subpass];
        let info = vk::RenderPassCreateInfo::default()
            .attachments(&attachments)
            .subpasses(&subpasses);
        // SAFETY: Attachment references are indices into attachments, all
        // subpass arrays outlive the call and there is just one subpass.
        unsafe { device.create_render_pass(&info, None) }
            .context("create compatibility render pass")
    }
}

#[derive(Default)]
pub(super) struct RenderPasses(RefCell<HashMap<Key, vk::RenderPass>>);

impl RenderPasses {
    fn get(&self, device: &ash::Device, key: Key) -> Result<vk::RenderPass> {
        let mut passes = self.0.borrow_mut();
        if let Some(&pass) = passes.get(&key) {
            return Ok(pass);
        }
        let pass = key.create(device)?;
        passes.insert(key, pass);
        Ok(pass)
    }

    pub fn pipeline(
        &self,
        device: &ash::Device,
        colors: &[vk::Format],
        depth: bool,
        samples: Samples,
        resolve: bool,
    ) -> Result<vk::RenderPass> {
        // Load/store operations do not affect render pass compatibility.
        let mut key = Key::new(colors.iter().copied(), depth, samples);
        key.resolve = resolve;
        self.get(device, key)
    }

    pub fn destroy(&mut self, device: &ash::Device) {
        for (_, pass) in self.0.get_mut().drain() {
            // SAFETY: Invoked by Device::drop after its final child has gone.
            unsafe { device.destroy_render_pass(pass, None) };
        }
    }
}

#[derive(PartialEq, Eq, Hash)]
struct FrameKey {
    pass: vk::RenderPass,
    views: [vk::ImageView; 4],
}

pub(super) struct Framebuffers {
    gpu: Gpu,
    cache: RefCell<HashMap<FrameKey, vk::Framebuffer>>,
}

impl Framebuffers {
    pub fn new(gpu: &Gpu) -> Self {
        Self {
            gpu: gpu.clone(),
            cache: RefCell::default(),
        }
    }

    fn get(&self, key: FrameKey, extent: vk::Extent2D, count: usize) -> Result<vk::Framebuffer> {
        let mut cache = self.cache.borrow_mut();
        if let Some(&fb) = cache.get(&key) {
            return Ok(fb);
        }
        let info = vk::FramebufferCreateInfo::default()
            .render_pass(key.pass)
            .attachments(&key.views[..count])
            .width(extent.width)
            .height(extent.height)
            .layers(1);
        // SAFETY: The views all belong to this target generation, cover the
        // render area, and follow the render pass's attachment order.
        let fb = unsafe { self.gpu.raw.create_framebuffer(&info, None) }
            .context("create compatibility framebuffer")?;
        cache.insert(key, fb);
        Ok(fb)
    }

    pub fn begin(
        &self,
        cmd: vk::CommandBuffer,
        area: vk::Rect2D,
        samples: Samples,
        images: &[&Image],
        colors: &[vk::RenderingAttachmentInfo<'_>],
        depth: Option<&vk::RenderingAttachmentInfo<'_>>,
    ) -> Result<()> {
        let passes = self.gpu.legacy.as_ref().expect("compatibility path");
        let mut key = Key::new(
            images.iter().map(|image| image.format),
            depth.is_some(),
            samples,
        );
        let mut views = [vk::ImageView::null(); 4];
        let mut clears = [vk::ClearValue::default(); 3];
        for (i, binding) in colors.iter().enumerate() {
            views[i] = binding.image_view;
            clears[i] = binding.clear_value;
            key.load = binding.load_op;
            key.stores[i] = binding.store_op;
        }
        if let Some(binding) = depth {
            views[colors.len()] = binding.image_view;
            clears[colors.len()] = binding.clear_value;
            key.stores[2] = binding.store_op;
            key.depth_load = binding.load_op;
            key.depth_layout = binding.image_layout;
        }
        let clear_count = colors.len() + usize::from(depth.is_some());
        let resolve = colors
            .first()
            .is_some_and(|c| c.resolve_image_view != vk::ImageView::null());
        key.resolve = resolve;
        if resolve {
            views[clear_count] = colors[0].resolve_image_view;
            assert_ne!(views[clear_count], vk::ImageView::null());
        }
        let pass = passes.get(&self.gpu.raw, key)?;
        let fb = self.get(
            FrameKey { pass, views },
            area.extent,
            clear_count + usize::from(resolve),
        )?;
        let info = vk::RenderPassBeginInfo::default()
            .render_pass(pass)
            .framebuffer(fb)
            .render_area(area)
            .clear_values(&clears[..clear_count]);
        // SAFETY: All attachment transitions precede this command. The
        // recorder closes the pass before emitting the next transition.
        unsafe {
            self.gpu
                .raw
                .cmd_begin_render_pass(cmd, &info, vk::SubpassContents::INLINE)
        };
        Ok(())
    }
}

impl Drop for Framebuffers {
    fn drop(&mut self) {
        for (_, fb) in self.cache.get_mut().drain() {
            // SAFETY: This target generation has retired and its image views
            // have not yet been destroyed.
            unsafe { self.gpu.raw.destroy_framebuffer(fb, None) };
        }
    }
}

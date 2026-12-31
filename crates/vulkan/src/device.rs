//! Vulkan ownership root. Device children retain an Rc so the device, instance,
//! loader and SDL window outlive every object. The graph is deliberately !Send.
use super::*;
use ash::{Entry, Instance, ext, khr};
use sdl3::video::Window;
use std::{
    ffi::{CStr, CString, c_void},
    sync::atomic::{AtomicU32, Ordering},
};
use zc_render_api::Capabilities;

pub type Gpu = Rc<Device>;

pub trait VkResult<T> {
    fn context(self, operation: &'static str) -> Result<T>;
}

impl<T> VkResult<T> for std::result::Result<T, vk::Result> {
    fn context(self, operation: &'static str) -> Result<T> {
        self.map_err(|err| match err {
            vk::Result::ERROR_OUT_OF_DEVICE_MEMORY | vk::Result::ERROR_OUT_OF_HOST_MEMORY => {
                RenderError::OutOfMemory
            }
            vk::Result::ERROR_DEVICE_LOST => RenderError::DeviceLost(operation),
            _ => RenderError::Device(format!("{operation}: {err:?}")),
        })
    }
}

struct Debug {
    ext: ext::debug_utils::Instance,
    messenger: vk::DebugUtilsMessengerEXT,
    errors: Box<AtomicU32>,
}

unsafe extern "system" fn diagnostic(
    severity: vk::DebugUtilsMessageSeverityFlagsEXT,
    _: vk::DebugUtilsMessageTypeFlagsEXT,
    data: *const vk::DebugUtilsMessengerCallbackDataEXT<'_>,
    user: *mut c_void,
) -> vk::Bool32 {
    // SAFETY: Vulkan guarantees callback data for this call. The boxed atomic
    // is stable for the entire lifetime of the messenger including teardown.
    let msg = unsafe { CStr::from_ptr((*data).p_message) }.to_string_lossy();
    if severity.contains(vk::DebugUtilsMessageSeverityFlagsEXT::ERROR) {
        // SAFETY: user points to the boxed error counter set below.
        unsafe { &*user.cast::<AtomicU32>() }.fetch_add(1, Ordering::Relaxed);
        tracing::error!(target: "vulkan", "{msg}");
    } else {
        tracing::warn!(target: "vulkan", "{msg}");
    }
    vk::FALSE
}

pub struct Host {
    _entry: Entry,
    pub instance: Instance,
    api_version: u32,
    pub surface_ext: khr::surface::Instance,
    pub surface: vk::SurfaceKHR,
    _window: Option<Window>,
    debug: Option<Debug>,
}

impl Host {
    fn load_entry() -> Result<Entry> {
        // SAFETY: Only resolve the system Vulkan loader or one in the configured
        // native runtime path, retaining Entry while any function is callable.
        match unsafe { Entry::load() } {
            Ok(entry) => Ok(entry),
            Err(e) => {
                if let Some(paths) = std::env::var_os("ZIGCRAFT_RUNTIME_LIBRARY_PATH") {
                    for p in std::env::split_paths(&paths) {
                        let library = p.join("libvulkan.so.1");
                        if library.is_file() {
                            // SAFETY: same loader ownership as above.
                            if let Ok(entry) = unsafe { Entry::load_from(library) } {
                                return Ok(entry);
                            }
                        }
                    }
                }
                Err(RenderError::Device(format!("loading Vulkan: {e}")))
            }
        }
    }

    fn new(window: Option<&Window>, validation: bool) -> Result<Self> {
        let entry = Self::load_entry()?;
        // Vulkan 1.0 loaders need not export vkEnumerateInstanceVersion.
        // SAFETY: Entry keeps the loader alive for the query.
        let loader = unsafe { entry.try_enumerate_instance_version() }
            .context("query Vulkan loader version")?
            .unwrap_or(vk::API_VERSION_1_0);
        let api_version = if std::env::var_os("ZIGCRAFT_VULKAN_COMPAT").as_deref()
            == Some(std::ffi::OsStr::new("1"))
        {
            vk::API_VERSION_1_0
        } else {
            loader.min(vk::API_VERSION_1_3)
        };
        let names = window
            .map(Window::vulkan_instance_extensions)
            .transpose()
            .map_err(|e| RenderError::Device(e.to_string()))?
            .unwrap_or_default();
        let strings = names
            .iter()
            .map(|n| {
                CString::new(n.as_bytes())
                    .map_err(|_| RenderError::Invalid("invalid instance extension"))
            })
            .collect::<Result<Vec<_>>>()?;
        let mut extensions = strings.iter().map(|s| s.as_ptr()).collect::<Vec<_>>();
        let mut layers = Vec::new();
        if validation {
            extensions.push(ext::debug_utils::NAME.as_ptr());
            layers.push(c"VK_LAYER_KHRONOS_validation".as_ptr());
        }
        let app_info = vk::ApplicationInfo::default()
            .application_name(c"Craftination")
            .engine_name(c"Craftination")
            .api_version(api_version);
        let create = vk::InstanceCreateInfo::default()
            .application_info(&app_info)
            .enabled_extension_names(&extensions)
            .enabled_layer_names(&layers);
        // SAFETY: The info, layer names and extension strings live through creation.
        let instance =
            unsafe { entry.create_instance(&create, None) }.context("create Vulkan instance")?;
        let surface_ext = khr::surface::Instance::new(&entry, &instance);
        let mut host = Self {
            _entry: entry,
            api_version,
            instance,
            surface_ext,
            surface: vk::SurfaceKHR::null(),
            _window: window.cloned(),
            debug: None,
        };
        if validation {
            let ext = ext::debug_utils::Instance::new(&host._entry, &host.instance);
            let mut errors = Box::new(AtomicU32::new(0));
            let info = vk::DebugUtilsMessengerCreateInfoEXT::default()
                .message_severity(
                    vk::DebugUtilsMessageSeverityFlagsEXT::ERROR
                        | vk::DebugUtilsMessageSeverityFlagsEXT::WARNING,
                )
                .message_type(
                    vk::DebugUtilsMessageTypeFlagsEXT::VALIDATION
                        | vk::DebugUtilsMessageTypeFlagsEXT::PERFORMANCE
                        | vk::DebugUtilsMessageTypeFlagsEXT::GENERAL,
                )
                .pfn_user_callback(Some(diagnostic))
                .user_data((&mut *errors as *mut AtomicU32).cast());
            // SAFETY: Debug outlives the callback, and host owns the instance.
            let messenger = unsafe { ext.create_debug_utils_messenger(&info, None) }
                .context("create debug messenger")?;
            host.debug = Some(Debug {
                ext,
                messenger,
                errors,
            });
        }
        if let Some(window) = window {
            // SAFETY: This instance enables SDL's required extensions. The host
            // retains a clone of the window until after surface destruction.
            host.surface = unsafe { window.vulkan_create_surface(host.instance.handle()) }
                .map_err(|e| RenderError::Device(format!("create SDL surface: {e}")))?;
        }
        Ok(host)
    }

    fn select(&self) -> Result<(vk::PhysicalDevice, u32, u32)> {
        // SAFETY: Physical device and surface handles are from this live instance.
        unsafe {
            let mut candidates = Vec::new();
            for physical in self
                .instance
                .enumerate_physical_devices()
                .context("enumerate adapters")?
            {
                let props = self.instance.get_physical_device_properties(physical);
                if self.surface != vk::SurfaceKHR::null()
                    && !self
                        .instance
                        .enumerate_device_extension_properties(physical)
                        .context("enumerate window extensions")?
                        .iter()
                        .any(|e| CStr::from_ptr(e.extension_name.as_ptr()) == khr::swapchain::NAME)
                {
                    continue;
                }
                let rank = match props.device_type {
                    vk::PhysicalDeviceType::DISCRETE_GPU => 3,
                    vk::PhysicalDeviceType::INTEGRATED_GPU => 2,
                    _ => 1,
                };
                for (index, family) in self
                    .instance
                    .get_physical_device_queue_family_properties(physical)
                    .iter()
                    .enumerate()
                {
                    if !family
                        .queue_flags
                        .contains(vk::QueueFlags::GRAPHICS | vk::QueueFlags::COMPUTE)
                    {
                        continue;
                    }
                    if self.surface != vk::SurfaceKHR::null()
                        && !self
                            .surface_ext
                            .get_physical_device_surface_support(
                                physical,
                                index as u32,
                                self.surface,
                            )
                            .context("query presentation support")?
                    {
                        continue;
                    }
                    candidates.push((rank, physical, index as u32, family.timestamp_valid_bits));
                    break;
                }
            }
            candidates
                .into_iter()
                .max_by_key(|&(rank, ..)| rank)
                .map(|(_, p, q, t)| (p, q, t))
                .ok_or(RenderError::Unsupported(
                    "Vulkan graphics and compute queue with required presentation support",
                ))
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        // SAFETY: Unique owner after the last device is gone, including partial init.
        unsafe {
            if self.surface != vk::SurfaceKHR::null() {
                self.surface_ext.destroy_surface(self.surface, None);
            }
            if let Some(d) = self.debug.take() {
                d.ext.destroy_debug_utils_messenger(d.messenger, None);
            }
            self.instance.destroy_instance(None);
        }
    }
}

pub struct Device {
    pub host: Host,
    pub raw: ash::Device,
    pub physical: vk::PhysicalDevice,
    pub family: u32,
    pub queue: vk::Queue,
    pub memory: vk::PhysicalDeviceMemoryProperties,
    pub limits: vk::PhysicalDeviceLimits,
    pub caps: Capabilities,
    pub timestamp_mask: u64,
    /// Present only when the device requires traditional render passes
    /// and Vulkan 1.0 synchronization.
    pub legacy: Option<compat::RenderPasses>,
    pub memory_budget: bool,
    pub anisotropy: bool,
    pub sample_shading: bool,
    pub store_none: bool,
    pub sampled_depth_counts: vk::SampleCountFlags,
    pub cloud_samples: u8,
    pub robust: bool,
    pub diagnostics: diagnostics::Diagnostics,
    pub buffer_count: Cell<u32>,
    pub texture_count: Cell<u32>,
    pub buffer_bytes: Cell<u64>,
    pub local_buffer_bytes: Cell<u64>,
    pub texture_bytes: Cell<u64>,
}

impl Device {
    pub fn new(
        window: Option<&Window>,
        validation: bool,
        profiling: bool,
        allow_sample_shading: bool,
        force_legacy: bool,
    ) -> Result<Gpu> {
        let host = Host::new(window, validation)?;
        let (physical, family, timestamp_bits) = host.select()?;
        // SAFETY: All queries use the selected device and structures with
        // matching sTypes. Enabled features are subsets of queried features.
        unsafe {
            let props = host.instance.get_physical_device_properties(physical);
            let version = props.api_version.min(host.api_version);
            let features2 = version >= vk::API_VERSION_1_1;
            let driver_name = if version >= vk::API_VERSION_1_2 {
                let mut driver = vk::PhysicalDeviceDriverProperties::default();
                let mut properties =
                    vk::PhysicalDeviceProperties2::default().push_next(&mut driver);
                host.instance
                    .get_physical_device_properties2(physical, &mut properties);
                format!(
                    "{} {} ({:#x})",
                    CStr::from_ptr(driver.driver_name.as_ptr()).to_string_lossy(),
                    CStr::from_ptr(driver.driver_info.as_ptr()).to_string_lossy(),
                    props.driver_version
                )
            } else {
                format!(
                    "Vulkan {}.{} ({:#x})",
                    vk::api_version_major(version),
                    vk::api_version_minor(version),
                    props.driver_version
                )
            };
            let mut supported = vk::PhysicalDeviceVulkan13Features::default();
            if version >= vk::API_VERSION_1_3 {
                let mut query = vk::PhysicalDeviceFeatures2::default().push_next(&mut supported);
                host.instance
                    .get_physical_device_features2(physical, &mut query);
            }
            let modern = !force_legacy
                && supported.dynamic_rendering != 0
                && supported.synchronization2 != 0;
            let limits = props.limits;
            let memory = host
                .instance
                .get_physical_device_memory_properties(physical);
            let features = host.instance.get_physical_device_features(physical);
            let available = host
                .instance
                .enumerate_device_extension_properties(physical)
                .context("enumerate device extensions")?;
            let supports = |name: &CStr| {
                available
                    .iter()
                    .any(|ext| CStr::from_ptr(ext.extension_name.as_ptr()) == name)
            };
            let mut device_fault = false;
            if features2 && supports(ext::device_fault::NAME) {
                let mut opt = vk::PhysicalDeviceFaultFeaturesEXT::default();
                let mut query = vk::PhysicalDeviceFeatures2::default().push_next(&mut opt);
                host.instance
                    .get_physical_device_features2(physical, &mut query);
                device_fault = opt.device_fault != 0;
            }
            let mut robust = false;
            if features2 && supports(ext::robustness2::NAME) && features.robust_buffer_access != 0 {
                let mut opt = vk::PhysicalDeviceRobustness2FeaturesEXT::default();
                let mut query = vk::PhysicalDeviceFeatures2::default().push_next(&mut opt);
                host.instance
                    .get_physical_device_features2(physical, &mut query);
                robust = opt.robust_buffer_access2 != 0;
            }
            let mut extensions = Vec::new();
            // STORE_OP_NONE is core in 1.3. Older render passes can use
            // the same operation through the device extension.
            let store_none = if version >= vk::API_VERSION_1_3 {
                true
            } else if supports(ext::load_store_op_none::NAME) {
                extensions.push(ext::load_store_op_none::NAME.as_ptr());
                true
            } else {
                false
            };
            let memory_budget = profiling && features2 && supports(ext::memory_budget::NAME);
            if memory_budget {
                extensions.push(ext::memory_budget::NAME.as_ptr());
            }
            if host.surface != vk::SurfaceKHR::null() {
                extensions.push(khr::swapchain::NAME.as_ptr());
            }
            if robust {
                extensions.push(ext::robustness2::NAME.as_ptr());
            }
            if device_fault {
                extensions.push(ext::device_fault::NAME.as_ptr());
            }
            let anisotropy = features.sampler_anisotropy != 0;
            let supported_samples = |format, usage| {
                host.instance
                    .get_physical_device_image_format_properties(
                        physical,
                        format,
                        vk::ImageType::TYPE_2D,
                        vk::ImageTiling::OPTIMAL,
                        usage,
                        vk::ImageCreateFlags::empty(),
                    )
                    .map(|properties| properties.sample_counts)
                    .map_err(|_| RenderError::Unsupported("HDR color and D32 depth attachments"))
            };
            let sample_shading = allow_sample_shading && features.sample_rate_shading != 0;
            let samples = limits.framebuffer_color_sample_counts
                & limits.framebuffer_depth_sample_counts
                & supported_samples(HDR, vk::ImageUsageFlags::COLOR_ATTACHMENT)?
                & supported_samples(DEPTH, vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT)?;
            let sampled_depth_counts = samples
                & supported_samples(
                    DEPTH,
                    vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT
                        | vk::ImageUsageFlags::SAMPLED
                        | vk::ImageUsageFlags::TRANSFER_DST,
                )?;
            let mut cloud_samples = sampled_depth_counts
                & supported_samples(
                    HDR,
                    vk::ImageUsageFlags::COLOR_ATTACHMENT
                        | vk::ImageUsageFlags::SAMPLED
                        | vk::ImageUsageFlags::TRANSFER_DST,
                )?;
            if !sample_shading {
                // cloud_dry_ms reconstructs the standard 2x and 4x positions.
                // For unknown layouts only a single depth comparison is safe.
                let mut known = vk::SampleCountFlags::TYPE_1;
                if limits.standard_sample_locations != 0 {
                    known |= vk::SampleCountFlags::TYPE_2 | vk::SampleCountFlags::TYPE_4;
                }
                cloud_samples &= known;
            }
            let caps = Capabilities {
                device: CStr::from_ptr(props.device_name.as_ptr())
                    .to_string_lossy()
                    .into_owned(),
                driver: driver_name,
                max_texture_size: limits.max_image_dimension2_d,
                msaa_samples: samples.as_raw() as u8,
                wireframe: features.fill_mode_non_solid != 0,
                indirect: features.multi_draw_indirect != 0
                    && features.draw_indirect_first_instance != 0,
                compute: true,
                timestamps: timestamp_bits != 0,
                device_fault,
                vram_bytes: memory.memory_heaps[..memory.memory_heap_count as usize]
                    .iter()
                    .filter(|heap| heap.flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL))
                    .map(|heap| heap.size)
                    .sum(),
            };
            let mut driver_features = vk::PhysicalDeviceVulkan13Features::default()
                .dynamic_rendering(true)
                .synchronization2(true)
                .maintenance4(supported.maintenance4 != 0);
            let mut robustness =
                vk::PhysicalDeviceRobustness2FeaturesEXT::default().robust_buffer_access2(robust);
            let mut fault =
                vk::PhysicalDeviceFaultFeaturesEXT::default().device_fault(device_fault);
            let enabled = vk::PhysicalDeviceFeatures::default()
                .sample_rate_shading(sample_shading)
                .sampler_anisotropy(anisotropy)
                .fill_mode_non_solid(caps.wireframe)
                .multi_draw_indirect(caps.indirect)
                .draw_indirect_first_instance(caps.indirect)
                .robust_buffer_access(features.robust_buffer_access != 0);
            let queues = [vk::DeviceQueueCreateInfo::default()
                .queue_family_index(family)
                .queue_priorities(&[1.0])];
            let mut create = vk::DeviceCreateInfo::default()
                .queue_create_infos(&queues)
                .enabled_extension_names(&extensions)
                .enabled_features(&enabled);
            if modern {
                create = create.push_next(&mut driver_features);
            }
            if robust {
                create = create.push_next(&mut robustness);
            }
            if device_fault {
                create = create.push_next(&mut fault);
            }
            let raw = host
                .instance
                .create_device(physical, &create, None)
                .context("create Vulkan device")?;
            let queue = raw.get_device_queue(family, 0);
            let timestamp_mask = u64::MAX.checked_shr(64 - timestamp_bits).unwrap_or(0);
            let diagnostics =
                diagnostics::Diagnostics::new(&host.instance, &raw, device_fault, validation);
            tracing::info!(device = %caps.device, api_major = vk::api_version_major(version),
                api_minor = vk::api_version_minor(version), dynamic_rendering = modern, robust,
                device_fault, validation, store_none, "Vulkan initialized");
            Ok(Rc::new(Self {
                host,
                raw,
                physical,
                family,
                queue,
                memory,
                limits,
                caps,
                timestamp_mask,
                legacy: (!modern).then(compat::RenderPasses::default),
                memory_budget,
                anisotropy,
                sample_shading,
                store_none,
                sampled_depth_counts,
                cloud_samples: cloud_samples.as_raw() as u8,
                robust,
                diagnostics,
                buffer_count: Cell::new(0),
                texture_count: Cell::new(0),
                buffer_bytes: Cell::new(0),
                local_buffer_bytes: Cell::new(0),
                texture_bytes: Cell::new(0),
            }))
        }
    }

    pub fn validation_errors(&self) -> u32 {
        self.host
            .debug
            .as_ref()
            .map_or(0, |d| d.errors.load(Ordering::Relaxed))
    }

    pub fn format_features(&self, format: vk::Format) -> vk::FormatFeatureFlags {
        // SAFETY: The physical device is retained by the owning instance.
        unsafe {
            self.host
                .instance
                .get_physical_device_format_properties(self.physical, format)
        }
        .optimal_tiling_features
    }

    pub fn idle(&self) -> Result<()> {
        // SAFETY: All queue access is exclusive to the render thread.
        unsafe { self.raw.device_wait_idle() }.context("wait for GPU")
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        if let Some(passes) = &mut self.legacy {
            passes.destroy(&self.raw);
        }
        // SAFETY: Last Rc, all device children have already been destroyed.
        unsafe {
            self.raw.destroy_device(None);
        }
    }
}

//! Optional pass markers and a bounded one-shot fault report. The Vulkan
//! device remains owned until its users and diagnostic entry points retire.
use super::*;
use ash::ext;
use zc_render_api::Pass;

pub struct Diagnostics {
    labels: Option<ext::debug_utils::Device>,
    fault: Option<ext::device_fault::Device>,
    lost: Cell<Option<&'static str>>,
}

impl Diagnostics {
    pub fn new(instance: &ash::Instance, device: &ash::Device, fault: bool, labels: bool) -> Self {
        Self {
            labels: labels.then(|| ext::debug_utils::Device::new(instance, device)),
            fault: fault.then(|| ext::device_fault::Device::new(instance, device)),
            lost: Cell::new(None),
        }
    }

    pub fn mark(&self, cmd: vk::CommandBuffer, pass: Pass) {
        let Some(labels) = &self.labels else { return };
        let name = match pass {
            Pass::Culling => c"Opaque visibility",
            Pass::Lpv => c"Light propagation volume",
            Pass::Shadow(0) => c"Shadow cascade 0",
            Pass::Shadow(1) => c"Shadow cascade 1",
            Pass::Shadow(2) => c"Shadow cascade 2",
            Pass::Shadow(_) => c"Shadow cascade 3",
            Pass::Geometry => c"Normals, velocity and depth",
            Pass::Ssao => c"Ambient occlusion",
            Pass::Reflection => c"Planar reflection",
            Pass::WaterExit => c"Submerged water exits",
            Pass::Sky => c"Sky",
            Pass::CloudLayer => c"Cloud layer",
            Pass::Cloud => c"Clouds",
            Pass::Opaque => c"Terrain",
            Pass::Water => c"Water",
            Pass::CloudBehindWater => c"Clouds behind water",
            Pass::Entity => c"Entities",
            Pass::Outline => c"Selection",
            Pass::Hand => c"First-person mesh",
            Pass::Taa => c"Temporal resolve",
            Pass::Bloom => c"Bloom",
            Pass::Compose => c"Tone mapping",
            Pass::Fxaa => c"FXAA",
            Pass::Ui => c"Interface",
            Pass::Readback => c"Capture",
        };
        let marker = vk::DebugUtilsLabelEXT::default().label_name(name);
        // SAFETY: The extension is enabled and cmd is recording on this device.
        unsafe { labels.cmd_insert_debug_utils_label(cmd, &marker) };
    }

    pub fn check(&self) -> Result<()> {
        match self.lost.get() {
            Some(operation) => Err(RenderError::DeviceLost(operation)),
            None => Ok(()),
        }
    }

    pub fn report_loss(&self, operation: &'static str) {
        if self.lost.get().is_some() {
            return;
        }
        self.lost.set(Some(operation));
        tracing::error!(
            operation,
            "Vulkan device lost. A new logical device is required"
        );
        let Some(fault) = &self.fault else { return };
        let query = fault.fp().get_device_fault_info_ext;
        let mut counts = vk::DeviceFaultCountsEXT::default();
        // SAFETY: Called only after ERROR_DEVICE_LOST and when deviceFault
        // was enabled. A null info pointer queries the counts first.
        let status = unsafe { query(fault.device(), &mut counts, std::ptr::null_mut()) };
        if status != vk::Result::SUCCESS {
            tracing::warn!(?status, "Could not query device fault counts");
            return;
        }
        let address_count = counts.address_info_count;
        let vendor_count = counts.vendor_info_count;
        // A failing device can report large counts. Bound the stack storage
        // and allow INCOMPLETE. No driver-specific binary dump is requested.
        let mut addresses = [vk::DeviceFaultAddressInfoEXT::default(); 8];
        let mut vendors = [vk::DeviceFaultVendorInfoEXT::default(); 8];
        counts.address_info_count = address_count.min(addresses.len() as u32);
        counts.vendor_info_count = vendor_count.min(vendors.len() as u32);
        counts.vendor_binary_size = 0;
        let mut info = vk::DeviceFaultInfoEXT {
            p_address_infos: addresses.as_mut_ptr(),
            p_vendor_infos: vendors.as_mut_ptr(),
            ..Default::default()
        };
        // SAFETY: Live output arrays each have at least their corresponding
        // input count. The vendor binary pointer and byte count are both zero.
        let status = unsafe { query(fault.device(), &mut counts, &mut info) };
        if matches!(status, vk::Result::SUCCESS | vk::Result::INCOMPLETE) {
            let description = info
                .description_as_c_str()
                .unwrap_or(c"no description")
                .to_string_lossy();
            tracing::error!(%description, address_count, vendor_count, "Vulkan device fault");
        } else {
            tracing::warn!(?status, "Could not read device fault report");
        }
    }
}

#[test]
fn device_loss_is_distinct_from_invalid_input_and_stops_future_submissions() {
    let state = Diagnostics {
        labels: None,
        fault: None,
        lost: Cell::new(None),
    };
    assert!(state.check().is_ok());
    let failure: Result<()> = Err(vk::Result::ERROR_DEVICE_LOST).context("test submission");
    let Err(RenderError::DeviceLost(operation)) = failure else {
        panic!("lost typed error")
    };
    state.report_loss(operation);
    state.report_loss("later wait");
    assert!(matches!(
        state.check(),
        Err(RenderError::DeviceLost("test submission"))
    ));
}

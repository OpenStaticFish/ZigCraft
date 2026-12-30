//! Retirement timing and opt-in diagnostics. CPU frame N can wait for N−2. Pair the
//! fence wait with the submission it actually completed. GPU timer deltas
//! stay in the device clock domain and never mix with host Instants.
use super::*;
use std::time::Instant;

#[derive(Default)]
pub struct Profile {
    pending: [Option<(Instant, u64)>; 2],
    window: Window,
}

/// Both frame slots retire against a single stream of device timestamps.
/// Keep only the last measured end, including after a slot drain.
#[derive(Default)]
pub(super) struct Timeline {
    previous: Option<(u64, u64)>,
}

impl Timeline {
    pub(super) fn record(&mut self, frame: u64, start: u64, end: u64, mask: u64) -> Option<u64> {
        gap(self.previous.replace((frame, end)), frame, start, mask)
    }
}

#[derive(Default)]
struct Window {
    count: u32,
    last: u64,
    worst: Sample,
    max_gap_ms: f64,
    max_upload: u64,
}

#[derive(Default)]
struct Sample {
    frame: u64,
    wait_ms: f64,
    observed_ms: f64,
    gpu_ms: Option<f64>,
    gap_ms: Option<f64>,
    upload: u64,
}

impl Window {
    fn push(&mut self, sample: Sample) {
        self.count += 1;
        self.last = sample.frame;
        self.max_gap_ms = self.max_gap_ms.max(sample.gap_ms.unwrap_or_default());
        self.max_upload = self.max_upload.max(sample.upload);
        if self.count == 1 || sample.wait_ms > self.worst.wait_ms {
            self.worst = sample;
        }
    }
}

/// Consecutive submissions can overlap on one queue. A start timestamp before
/// the preceding end is then a zero gap. Interpret deltas in the low half of
/// the timestamp range as forward motion, including across counter wrap.
fn gap(previous: Option<(u64, u64)>, frame: u64, start: u64, mask: u64) -> Option<u64> {
    let (prior_frame, end) = previous?;
    if prior_frame.checked_add(1) != Some(frame) || mask == 0 {
        return None;
    }
    let ticks = start.wrapping_sub(end) & mask;
    Some(if ticks > mask / 2 { 0 } else { ticks })
}

impl Profile {
    pub fn from_env() -> Option<Self> {
        (std::env::var("ZIGCRAFT_GPU_DIAGNOSTICS").as_deref() == Ok("1")).then(Self::default)
    }

    pub fn submitted(&mut self, frame: u64, upload: u64) {
        let slot = &mut self.pending[(frame - 1) as usize % 2];
        debug_assert!(slot.is_none());
        *slot = Some((Instant::now(), upload));
    }

    pub fn retire(&mut self, frame: u64, wait_ms: f64, timings: Option<&Timings>) {
        let Some((submitted, upload)) = self.pending[(frame - 1) as usize % 2].take() else {
            return;
        };
        let observed_ms = submitted.elapsed().as_secs_f64() * 1000.;
        self.window.push(Sample {
            frame,
            wait_ms,
            observed_ms,
            gpu_ms: timings.map(|t| t.total_ms),
            gap_ms: timings.and_then(|t| t.gap_ms),
            upload,
        });
    }

    pub fn ready(&self) -> bool {
        self.window.last == 1 || self.window.count >= 120
    }

    pub fn flush(&mut self, gpu: &Gpu, slots: &[Slot; 2], meshes: &Meshes) {
        let window = std::mem::take(&mut self.window);
        if window.count == 0 {
            return;
        }
        let worst = window.worst;
        let local = gpu.local_buffer_bytes.get();
        let (live, reserved) = meshes.usage();
        let mib = |bytes: u64| bytes as f64 / 1_048_576.;
        tracing::info!(
            retired = window.last,
            count = window.count,
            waited_frame = worst.frame,
            wait_ms = worst.wait_ms,
            submit_to_retire_ms = worst.observed_ms,
            gpu_ms = worst.gpu_ms,
            gap_ms = worst.gap_ms,
            upload_mib = mib(worst.upload),
            max_gap_ms = window.max_gap_ms,
            max_upload_mib = mib(window.max_upload),
            app_local_mib = mib(gpu.texture_bytes.get() + local),
            app_nonlocal_mib = mib(gpu.buffer_bytes.get() - local),
            images_mib = mib(gpu.texture_bytes.get()),
            mesh_live_mib = mib(live),
            mesh_reserved_mib = mib(reserved),
            scratch_mib = mib(slots.iter().map(Slot::scratch_bytes).sum()),
            memory_budget = gpu.memory_budget,
            "Vulkan retirement"
        );
        if gpu.memory_budget {
            log_heaps(gpu, window.last);
        }
    }
}

fn log_heaps(gpu: &Gpu, frame: u64) {
    let mut budget = vk::PhysicalDeviceMemoryBudgetPropertiesEXT::default();
    let mut properties = vk::PhysicalDeviceMemoryProperties2::default().push_next(&mut budget);
    // SAFETY: Called only for a device advertising VK_EXT_memory_budget.
    // Both output structures live through the synchronous instance query.
    unsafe {
        gpu.host
            .instance
            .get_physical_device_memory_properties2(gpu.physical, &mut properties);
    }
    for i in 0..gpu.memory.memory_heap_count as usize {
        let heap = gpu.memory.memory_heaps[i];
        tracing::info!(
            retired = frame,
            heap = i,
            local = heap.flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL),
            size_mib = heap.size >> 20,
            usage_mib = budget.heap_usage[i] >> 20,
            budget_mib = budget.heap_budget[i] >> 20,
            "Vulkan memory budget"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeline_uses_consecutive_submissions_even_across_slots() {
        let mut timeline = Timeline::default();
        assert_eq!(timeline.record(40, 200, 241, 255), None);
        assert_eq!(timeline.record(41, 250, 5, 255), Some(9));
        assert_eq!(timeline.record(42, 2, 10, 255), Some(0));
        assert_eq!(timeline.record(44, 20, 23, 255), None);
        assert_eq!(timeline.record(45, 25, 26, 255), Some(2));
    }

    #[test]
    fn gaps_handle_overlap_wrap_and_interruptions() {
        let previous = Some((3, 248));
        assert_eq!(gap(previous, 4, 251, 255), Some(3));
        assert_eq!(gap(previous, 4, 5, 255), Some(13));
        assert_eq!(gap(previous, 4, 247, 255), Some(0));
        assert_eq!(gap(previous, 5, 252, 255), None);
        assert_eq!(gap(previous, 4, 252, 0), None);
        assert_eq!(gap(None, 4, 252, 255), None);
    }

    #[test]
    fn samples_keep_the_waited_submission_and_track_other_peaks_separately() {
        let mut window = Window::default();
        for (frame, wait_ms) in [(30, 1.), (31, 85.), (32, 2.)] {
            window.push(Sample {
                frame,
                wait_ms,
                upload: frame,
                gpu_ms: Some(frame as f64),
                gap_ms: Some(60. - frame as f64),
                ..Sample::default()
            });
        }
        assert_eq!(window.count, 3);
        assert_eq!(window.last, 32);
        assert_eq!(window.worst.frame, 31);
        assert_eq!(window.worst.gpu_ms, Some(31.));
        assert_eq!(window.worst.gap_ms, Some(29.));
        assert_eq!(window.max_upload, 32);
        assert_eq!(window.max_gap_ms, 30.);
    }
}

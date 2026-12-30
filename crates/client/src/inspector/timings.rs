//! CPU submissions are synchronous. GPU timestamps can retire several
//! submissions later, so preserve and identify the last completed measurement.
use imgui::Ui;
use zc_renderer::{Capabilities, Stats, Timings};

const SAMPLES: usize = 180;

#[derive(Default)]
pub(super) struct History {
    frame_ms: Vec<f32>,
    sorted_ms: Vec<f32>,
    next: usize,
    gpu: Option<Timings>,
}

impl History {
    pub fn sample(&mut self, seconds: f64, stats: &Stats) {
        if seconds.is_finite() && seconds > 0. {
            let ms = (seconds * 1000.).min(f64::from(f32::MAX)) as f32;
            if self.frame_ms.len() < SAMPLES {
                self.frame_ms.push(ms);
            } else {
                self.frame_ms[self.next] = ms;
                self.next = (self.next + 1) % SAMPLES;
            }
        }
        if let Some(gpu) = &stats.gpu {
            self.gpu
                .get_or_insert_with(Timings::default)
                .clone_from(gpu);
        }
    }

    fn average(&self) -> f32 {
        self.frame_ms.iter().sum::<f32>() / self.frame_ms.len().max(1) as f32
    }

    pub fn fps(&self, ui: &Ui) {
        let ms = self.average();
        if ms > 0. {
            ui.text(format!("{:5.1} FPS   {:5.2} ms", 1000. / ms, ms));
        } else {
            ui.text_disabled("Waiting for frame time");
        }
    }

    fn percentile(&mut self, pct: usize) -> f32 {
        self.sorted_ms.clone_from(&self.frame_ms);
        let i = (self.sorted_ms.len() * pct).div_ceil(100).saturating_sub(1);
        if i >= self.sorted_ms.len() {
            return 0.;
        }
        *self.sorted_ms.select_nth_unstable_by(i, f32::total_cmp).1
    }

    fn cpu(&mut self, ui: &Ui, stats: &Stats, detailed: bool) {
        if self.frame_ms.len() >= 2 && (detailed || ui.io().display_size[1] > 570.) {
            let p99 = self.percentile(99);
            let width = if detailed {
                ui.content_region_avail()[0].max(80.)
            } else {
                248.
            };
            ui.text(format!("Mean {:.2} ms   p99 {:.2} ms", self.average(), p99));
            ui.plot_lines("##frame-time", &self.frame_ms)
                .values_offset(self.next)
                .scale_min(0.)
                .scale_max((p99 * 1.15).max(17.))
                .graph_size([width, 54.])
                .build();
        }
        let cpu = stats.cpu;
        ui.text(format!(
            "Begin  {:5.2} ms   Fence  {:5.2} ms",
            cpu.begin_frame_ms, cpu.fence_wait_ms
        ));
        ui.text(format!(
            "Record {:5.2} ms   Submit {:5.2} ms",
            cpu.record_ms, cpu.submit_ms
        ));
        ui.separator();
    }

    pub fn overlay(
        &mut self,
        ui: &Ui,
        stats: &Stats,
        caps: &Capabilities,
        world: &zc_world::WorldStats,
    ) {
        self.fps(ui);
        self.cpu(ui, stats, false);
        ui.text(crate::hud::diagnostics::timings(
            world,
            stats,
            self.gpu.as_ref(),
            caps.timestamps,
        ));
    }

    pub fn details(&mut self, ui: &Ui, stats: &Stats, caps: &Capabilities) {
        self.cpu(ui, stats, true);
        if let Some(gpu) = &self.gpu {
            ui.text(format!("GPU #{:<9} {:6.2} ms", gpu.frame, gpu.total_ms));
            if let Some(gap) = gpu.gap_ms {
                ui.text(format!("Gap before submission   {gap:7.3} ms"));
            }
            for &(pass, ms) in &gpu.passes {
                ui.text(format!("{:<24}{:7.3} ms", format!("{pass:?}"), ms));
            }
        } else if caps.timestamps {
            ui.text_disabled("GPU timestamps pending");
        } else {
            ui.text_disabled("GPU timestamps unavailable");
        }
        ui.separator();
        ui.text(format!(
            "{} calls   {} vertices   {} chunks",
            stats.draw_calls, stats.vertices, stats.chunks_visible
        ));
        ui.text(format!(
            "Meshes   {} visible   {} culled",
            stats.meshes_visible, stats.meshes_culled
        ));
        ui.text(format!(
            "Resolution {:.0}%   Upload {:.2} MiB",
            stats.resolution_scale * 100.,
            stats.uploaded_bytes as f64 / 1048576.
        ));
        ui.text(format!(
            "Buffers {:.1} MiB   Textures {:.1} MiB",
            stats.buffer_bytes as f64 / 1048576.,
            stats.texture_bytes as f64 / 1048576.
        ));
        ui.separator();
        ui.text_wrapped(&caps.device);
        ui.text_wrapped(&caps.driver);
        ui.text(format!(
            "Texture limit {}   MSAA {}x",
            caps.max_texture_size, caps.msaa_samples
        ));
        if caps.vram_bytes != 0 {
            ui.text(format!(
                "Device memory {:.1} GiB",
                caps.vram_bytes as f64 / 1073741824.
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dropped_samples_wrap_and_delayed_gpu_data_is_retained() {
        let mut history = History::default();
        let stats = Stats {
            gpu: Some(Timings {
                frame: 42,
                total_ms: 21.5,
                ..Default::default()
            }),
            ..Default::default()
        };
        history.sample(0., &stats);
        history.sample(f64::NAN, &stats);
        assert!(history.frame_ms.is_empty());
        history.sample(3., &stats);
        for _ in 0..SAMPLES {
            history.sample(0.01, &Stats::default());
        }
        assert_eq!(history.next, 1);
        assert_eq!(history.percentile(99), 10.);
        assert_eq!(history.average(), 10.);
        assert_eq!(history.gpu.unwrap().frame, 42);
    }
}

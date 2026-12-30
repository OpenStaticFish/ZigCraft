use super::{Capture, Inspection};
use crate::Play;
use imgui::Ui;
use zc_renderer::Stats;
use zc_voxel::{BlockId, ChunkPos};
use zc_world::{ChunkReport, DiagnosticRegion, World, WorldStats};

#[derive(Default)]
pub(super) struct Chunks {
    pinned: Option<ChunkPos>,
    histogram: Option<ChunkReport>,
}

impl Chunks {
    pub fn readout(&self, ui: &Ui, play: &Play, renderer: &Stats, s: &WorldStats) {
        let world = &play.world;
        let pos = self.pinned.unwrap_or_else(|| play.game.center());
        ui.text(crate::hud::diagnostics::chunks(play, pos, s, renderer));
        if s.budget_limited {
            ui.text_colored([1., 0.8, 0.3, 1.], "Radius reduced by memory budget");
        }
        if s.save_failures > 0 {
            ui.text_colored(
                [1., 0.43, 0.29, 1.],
                format!("{} save warnings", s.save_failures),
            );
        }
        if world.is_paused() {
            ui.text_colored([1., 0.8, 0.3, 1.], "Streaming paused");
        }
    }

    pub fn controls(&mut self, ui: &Ui, frame: &mut Inspection<'_>, capture: &mut Capture) {
        let play = &mut *frame.play;
        self.readout(ui, play, frame.stats, &play.world.stats());
        if ui
            .input_int("View distance", &mut frame.settings.render_distance)
            .build()
        {
            frame.settings.render_distance = frame.settings.render_distance.max(1);
            capture.settings_changed = true;
        }
        let world = &mut play.world;
        let mut paused = world.is_paused();
        if ui.checkbox("Pause streaming", &mut paused) {
            world.set_paused(paused);
        }
        let center = play.game.center();
        let selected = self.pinned.unwrap_or(center);
        let mut coords = [selected.x, selected.z];
        if ui.input_int2("Inspect XZ", &mut coords).build() {
            self.pinned = Some(ChunkPos::new(coords[0], coords[1]));
        }
        if ui.small_button("Follow player") {
            self.pinned = None;
        }
        ui.same_line();
        if ui.small_button("Pin here") {
            self.pinned = Some(center);
        }
        if let Some(hit) = play.game.target {
            ui.same_line();
            if ui.small_button("Pin target") {
                self.pinned = Some(hit.pos.chunk());
            }
        }
        let selected = self.pinned.unwrap_or(center);
        if self
            .histogram
            .as_ref()
            .is_some_and(|report| report.pos != selected)
        {
            self.histogram = None;
        }
        ui.separator();
        if let Some(state) = world.chunk_state(selected) {
            ui.text(format!(
                "Vertices   {} solid   {} cutout   {} fluid",
                state.solid, state.cutout, state.fluid
            ));
            ui.text(format!(
                "Mesh v{}   Dirty {:04X}   {}",
                state.mesh_revision,
                state.dirty_sections,
                if state.meshing {
                    "Building"
                } else if !state.lighting_current {
                    "Lighting"
                } else if state.has_mesh {
                    "Resident"
                } else {
                    "Pending"
                }
            ));
            ui.text(format!(
                "Storage   {}",
                if state.save_failed {
                    "Write failed"
                } else if state.saving {
                    "Saving"
                } else if state.unsaved {
                    "Modified"
                } else if world.level().is_none() {
                    "Temporary"
                } else {
                    "Clean"
                }
            ));
            if ui.small_button("Count blocks") {
                self.histogram = world
                    .diagnose_region(DiagnosticRegion {
                        min: selected,
                        max: selected,
                    })
                    .pop();
            }
        } else {
            self.histogram = None;
            ui.text_disabled("Outside loaded world");
        }
        if let Some(report) = &self.histogram {
            ui.text_disabled("Block counts at last request");
            for (id, &count) in report
                .block_counts
                .iter()
                .enumerate()
                .filter(|(_, count)| **count > 0)
            {
                ui.text(format!(
                    "{:>6}  {:>3}   {}",
                    count,
                    id,
                    BlockId(id as u8).def().name
                ));
            }
        }
        if ui.collapsing_header("Streaming boundary", imgui::TreeNodeFlags::empty()) {
            boundary(ui, world);
        }
    }
}

fn boundary(ui: &Ui, world: &World) {
    let report = world.boundary_report();
    ui.text(format!(
        "{} ready   {} pending   {} missing",
        report.ready,
        report.pending.len(),
        report.missing.len()
    ));
    for (label, positions) in [("Missing", report.missing), ("Pending", report.pending)] {
        for pos in positions.iter().take(8) {
            ui.text(format!("{label}  {}, {}", pos.x, pos.z));
        }
    }
}

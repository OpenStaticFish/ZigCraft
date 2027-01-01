//! Read-only CPU diagnostics for already resident chunks. No disk reads,
//! generated neighbors, GPU queries or changes to the streaming plan.

use crate::{Resident, World};
use std::fmt::{self, Display};
use std::str::FromStr;
use zc_voxel::{BlockPos, ChunkPos, PackedLight};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiagnosticRegion {
    pub min: ChunkPos,
    pub max: ChunkPos,
}

impl DiagnosticRegion {
    pub fn contains(self, pos: ChunkPos) -> bool {
        (self.min.x..=self.max.x).contains(&pos.x) && (self.min.z..=self.max.z).contains(&pos.z)
    }

    pub(super) fn from_env() -> Option<Self> {
        let input = std::env::var("ZIGCRAFT_DIAGNOSE_REGION").ok()?;
        match input.parse() {
            Ok(bounds) => Some(bounds),
            Err(error) => {
                tracing::warn!(%error, "ignoring invalid ZIGCRAFT_DIAGNOSE_REGION");
                None
            }
        }
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("expected min_chunk_x,min_chunk_z,max_chunk_x,max_chunk_z in ascending order")]
pub struct RegionParseError;

impl FromStr for DiagnosticRegion {
    type Err = RegionParseError;
    fn from_str(input: &str) -> Result<Self, Self::Err> {
        let mut fields = input.split(',');
        let mut next = || {
            fields
                .next()
                .ok_or(RegionParseError)?
                .trim()
                .parse()
                .map_err(|_| RegionParseError)
        };
        let min = ChunkPos::new(next()?, next()?);
        let max = ChunkPos::new(next()?, next()?);
        if fields.next().is_some() || min.x > max.x || min.z > max.z {
            return Err(RegionParseError);
        }
        Ok(Self { min, max })
    }
}

/// A cheap per-frame snapshot for debug tools. In contrast to a full
/// `ChunkReport`, this never scans the block array.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChunkState {
    pub mesh_revision: u64,
    pub solid: usize,
    pub cutout: usize,
    pub fluid: usize,
    pub has_mesh: bool,
    pub dirty_sections: u32,
    pub lighting_current: bool,
    pub meshing: bool,
    pub unsaved: bool,
    pub saving: bool,
    pub save_failed: bool,
}

#[derive(Clone, Debug)]
pub struct ChunkReport {
    pub pos: ChunkPos,
    pub block_counts: [u32; 256],
    pub solid: usize,
    pub cutout: usize,
    pub fluid: usize,
    pub has_mesh: bool,
    pub dirty_sections: u32,
    pub lighting_current: bool,
    pub unsaved: bool,
}

impl ChunkReport {
    pub fn vertices(&self) -> usize {
        self.solid + self.cutout + self.fluid
    }
}

impl Display for ChunkReport {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            out,
            "DIAGNOSE_CHUNK ({},{}): block_counts=[",
            self.pos.x, self.pos.z
        )?;
        for (id, count) in self.block_counts.iter().enumerate() {
            if *count > 0 {
                write!(out, "{id}:{count},")?;
            }
        }
        write!(out, "] verts={}", self.vertices())
    }
}

#[derive(Clone, Debug, Default)]
pub struct BoundaryReport {
    pub ready: usize,
    pub pending: Vec<ChunkPos>,
    pub missing: Vec<ChunkPos>,
}

impl World {
    /// Current streaming plan, nearest targets first. The plan can include
    /// chunks still waiting for generation, meshing or upload.
    pub fn stream_targets(&self) -> &[ChunkPos] {
        &self.targets
    }

    pub fn diagnostic_region(&self) -> Option<DiagnosticRegion> {
        self.diagnostic_region
    }

    /// Report matching residents in stable coordinate order. Iteration is
    /// bounded by residency, even for a rectangle spanning the entire map.
    pub fn diagnose_region(&self, bounds: DiagnosticRegion) -> Vec<ChunkReport> {
        let mut reports: Vec<_> = self
            .chunks
            .iter()
            .filter(|(p, _)| bounds.contains(**p))
            .map(|(_, entry)| self.report(entry))
            .collect();
        reports.sort_unstable_by_key(|report| report.pos);
        reports
    }

    pub(super) fn trace_chunk(&self, pos: ChunkPos) {
        if self
            .diagnostic_region
            .is_some_and(|bounds| bounds.contains(pos))
            && let Some(entry) = self.chunks.get(&pos)
        {
            // The opt-in histogram is logged once per mesh revision. The
            // CPU only knows publication, not the eventual GPU frustum.
            tracing::warn!("{}", self.report(entry));
        }
    }

    pub fn chunk_state(&self, pos: ChunkPos) -> Option<ChunkState> {
        Some(self.snapshot(self.chunks.get(&pos)?))
    }

    fn snapshot(&self, entry: &Resident) -> ChunkState {
        let mesh = entry.mesh.as_deref();
        ChunkState {
            mesh_revision: entry.mesh_revision,
            solid: mesh.map_or(0, |m| m.solid.len()),
            cutout: mesh.map_or(0, |m| m.cutout.len()),
            fluid: mesh.map_or(0, |m| m.fluid.len()),
            has_mesh: mesh.is_some(),
            dirty_sections: entry.dirty,
            lighting_current: self.light_queue.settled(entry.chunk.pos),
            meshing: self.tasks.contains_key(&entry.chunk.pos),
            unsaved: entry.save_needed,
            saving: entry.saving.is_some(),
            save_failed: entry.save_failed,
        }
    }

    fn report(&self, entry: &Resident) -> ChunkReport {
        let pos = entry.chunk.pos;
        let mut block_counts = [0; 256];
        for id in entry.chunk.blocks.iter() {
            block_counts[usize::from(id.0)] += 1;
        }
        let state = self.snapshot(entry);
        ChunkReport {
            pos,
            block_counts,
            solid: state.solid,
            cutout: state.cutout,
            fluid: state.fluid,
            has_mesh: state.has_mesh,
            dirty_sections: state.dirty_sections,
            lighting_current: state.lighting_current,
            unsaved: state.unsaved,
        }
    }

    pub fn debug_light(&self, block: BlockPos) -> Option<PackedLight> {
        let i = block.local_in(self.bounds())?.index();
        Some(self.chunk(block.chunk())?.light[i])
    }

    /// Inspect only the outer one-chunk annulus of the active plan.
    pub fn boundary_report(&self) -> BoundaryReport {
        let mut report = BoundaryReport::default();
        let Some(center) = self.center else {
            return report;
        };
        let radius = self.active_render_distance();
        let inner = i64::from((radius - 1).max(0)).pow(2);
        let outer = i64::from(radius).pow(2);
        for &key in &self.targets {
            let d2 = i64::from(key.x - center.x).pow(2) + i64::from(key.z - center.z).pow(2);
            if !(inner..=outer).contains(&d2) {
                continue;
            }
            match self.chunks.get(&key) {
                Some(c) if c.dirty == 0 && c.mesh.is_some() => report.ready += 1,
                Some(_) => report.pending.push(key),
                None => report.missing.push(key),
            }
        }
        report
    }
}

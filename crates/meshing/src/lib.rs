//! CPU terrain geometry, in chunk-local coordinates. The renderer owns all GPU
//! buffers. Faces are triangle lists with a stable packed vertex ABI.
#![forbid(unsafe_code)]

mod greedy;
mod neighborhood;
mod shapes;
pub use neighborhood::Neighbors;
use zc_voxel::{BlockId, Chunk};
mod vertex;
pub use vertex::Vertex;

pub type Tiles = [[u16; 3]; 256];

/// World vertices use bit 8 above the 16×16 atlas index for foliage.
/// UI and held items keep plain tile indices. See atlas.glsl.
pub const LEAF_TILE: u16 = 1 << 8;

pub fn terrain_tiles(mut tiles: Tiles) -> Tiles {
    for block in BlockId::ALL {
        if block.is_leaves() {
            for tile in &mut tiles[block.0 as usize] {
                *tile |= LEAF_TILE;
            }
        }
    }
    tiles
}

#[derive(Default, Debug)]
pub struct Mesh {
    pub solid: Vec<Vertex>,
    pub cutout: Vec<Vertex>,
    pub fluid: Vec<Vertex>,
    ends: [[usize; 3]; 24],
    bounds: zc_voxel::WorldBounds,
}

impl Mesh {
    pub fn len(&self) -> usize {
        self.solid.len() + self.cutout.len() + self.fluid.len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn bytes(&self) -> usize {
        self.len() * size_of::<Vertex>()
    }
    /// Heap storage retained by the CPU cache, including spare capacity.
    pub fn allocated_bytes(&self) -> usize {
        (self.solid.capacity() + self.cutout.capacity() + self.fluid.capacity())
            * size_of::<Vertex>()
    }
    pub fn fluid_bounds(&self) -> Option<([f32; 3], [f32; 3])> {
        let first = self.fluid.first()?.pos;
        let mut min = first;
        let mut max = first;
        for v in &self.fluid {
            for axis in 0..3 {
                min[axis] = min[axis].min(v.pos[axis]);
                max[axis] = max[axis].max(v.pos[axis]);
            }
        }
        Some((min, max))
    }
}

impl Mesh {
    pub fn build(chunk: &Chunk, neighbors: Neighbors<'_>, tiles: &Tiles) -> Self {
        Self::rebuild(chunk, neighbors, tiles, None, u32::MAX)
    }

    /// Reuse the previous vertex ranges for untouched 16³ sections. The
    /// output stays contiguous per pass for a single upload and draw.
    pub fn rebuild(
        chunk: &Chunk,
        neighbors: Neighbors<'_>,
        tiles: &Tiles,
        previous: Option<&Self>,
        dirty: u32,
    ) -> Self {
        Self::rebuild_cancellable(chunk, neighbors, tiles, previous, dirty, || false)
            .expect("unconditional mesh rebuild")
    }

    /// Check for cancellation between sections so superseded jobs release
    /// their chunk snapshots promptly. Never publish a partially built mesh.
    pub fn rebuild_cancellable(
        chunk: &Chunk,
        neighbors: Neighbors<'_>,
        tiles: &Tiles,
        previous: Option<&Self>,
        dirty: u32,
        mut cancelled: impl FnMut() -> bool,
    ) -> Option<Self> {
        let samples = neighborhood::Samples {
            center: chunk,
            neighbors,
        };
        let previous = previous.filter(|p| p.bounds == chunk.bounds());
        let mut mesh = Mesh {
            bounds: chunk.bounds(),
            ..Mesh::default()
        };
        if let Some(prev) = previous {
            mesh.solid.reserve_exact(prev.solid.len());
            mesh.cutout.reserve_exact(prev.cutout.len());
            mesh.fluid.reserve_exact(prev.fluid.len());
        }
        for section in 0..chunk.bounds().sections() {
            if cancelled() {
                return None;
            }
            if let Some(prev) = previous
                && dirty & (1 << section) == 0
            {
                let start = if section == 0 {
                    [0; 3]
                } else {
                    prev.ends[section - 1]
                };
                let end = prev.ends[section];
                mesh.solid.extend_from_slice(&prev.solid[start[0]..end[0]]);
                mesh.cutout
                    .extend_from_slice(&prev.cutout[start[1]..end[1]]);
                mesh.fluid.extend_from_slice(&prev.fluid[start[2]..end[2]]);
            } else {
                let cells = &chunk.blocks[section * 4096..(section + 1) * 4096];
                if cells.iter().any(|&block| block != BlockId::AIR) {
                    let opaque = cells
                        .iter()
                        .all(|block| block.def().is_full_cube_occluder());
                    let y = chunk.bounds().min_y() + section as i32 * 16;
                    greedy::section(&mut mesh, &samples, tiles, y, opaque);
                    if !opaque {
                        shapes::section(&mut mesh, &samples, tiles, y);
                    }
                }
            }
            mesh.ends[section] = [mesh.solid.len(), mesh.cutout.len(), mesh.fluid.len()];
        }
        if cancelled() {
            return None;
        }
        // Finished snapshots are immutable. Avoid retaining up to twice
        // the required vertex storage across thousands of resident chunks.
        mesh.solid.shrink_to_fit();
        mesh.cutout.shrink_to_fit();
        mesh.fluid.shrink_to_fit();
        Some(mesh)
    }
}

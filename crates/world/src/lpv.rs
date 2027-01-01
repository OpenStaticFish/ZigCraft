//! CPU extraction for light propagation volumes. Only block centers in the
//! half-open volume participate. A cell is occluded if any opaque block
//! maps to it, independently of the point-light budget.

use crate::{Error, Result, World};
use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use zc_voxel::{BlockId, Chunk};

#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct PointLight {
    pub pos_radius: [f32; 4],
    pub color: [f32; 4],
}

const _: () = assert!(size_of::<PointLight>() == 32);
const _: () = assert!(std::mem::offset_of!(PointLight, color) == 16);

#[derive(Default, Debug, PartialEq)]
pub struct LpvGrid {
    pub lights: Vec<PointLight>,
    /// Row-major, with x increasing fastest: x + size * (y + size * z).
    pub occlusion: Vec<u32>,
}

#[derive(Clone, Copy)]
struct Volume {
    origin: Vec3,
    cell_size: f32,
    size: usize,
}

impl Volume {
    fn axis<const N: usize>(&self, origin: f32, base: i32) -> ([usize; N], std::ops::Range<usize>) {
        // Work in local coordinates so a camera distant from zero doesn't
        // lose every second block center to f32 rounding.
        let start = f64::from(origin) - f64::from(base) - 0.5;
        let end = start + self.size as f64 * f64::from(self.cell_size);
        let range = (start.ceil() as usize).min(N)..(end.ceil() as usize).min(N);
        let mut offsets = [0; N];
        for i in range.clone() {
            offsets[i] =
                (((i as f64 - start) / f64::from(self.cell_size)) as usize).min(self.size - 1);
        }
        (offsets, range)
    }

    fn collect(&self, chunk: &Chunk, out: &mut LpvGrid, max_lights: usize) {
        let (ox, oz) = chunk.pos.origin();
        let (gx, xs) = self.axis::<16>(self.origin.x, ox);
        let (gz, zs) = self.axis::<16>(self.origin.z, oz);
        if xs.is_empty() || zs.is_empty() {
            return;
        }
        let base = chunk.bounds().min_y();
        let (gy, mut ys) = self.axis::<384>(self.origin.y, base);
        ys.end = ys.end.min(chunk.bounds().height());
        for y in ys {
            for z in zs.clone() {
                let row = self.size * (gy[y] + self.size * gz[z]);
                let start = Chunk::index(0, y, z);
                for x in xs.clone() {
                    let block = chunk.blocks[start + x];
                    if block == BlockId::AIR {
                        continue;
                    }
                    let def = block.def();
                    if def.is_opaque() {
                        out.occlusion[row + gx[x]] = 1;
                    }
                    if out.lights.len() < max_lights && def.light_emission != [0; 3] {
                        let [r, g, b] = def.light_emission.map(|c| f32::from(c) / 15.);
                        out.lights.push(PointLight {
                            pos_radius: [
                                (ox + x as i32) as f32 + 0.5,
                                (base + y as i32) as f32 + 0.5,
                                (oz + z as i32) as f32 + 0.5,
                                (6. * r.max(g).max(b)).max(1.),
                            ],
                            color: [r, g, b, 1.],
                        });
                    }
                }
            }
        }
    }
}

impl World {
    pub fn lpv_grid(
        &self,
        origin: Vec3,
        grid_size: u32,
        cell_size: f32,
        max_lights: usize,
    ) -> Result<LpvGrid> {
        let mut grid = LpvGrid::default();
        self.write_lpv_grid(origin, grid_size, cell_size, max_lights, &mut grid)?;
        Ok(grid)
    }

    /// Call again when the sampling window or `geometry_revision` changes.
    /// The input grid retains its allocation across calls.
    pub fn write_lpv_grid(
        &self,
        origin: Vec3,
        grid_size: u32,
        cell_size: f32,
        max_lights: usize,
        grid: &mut LpvGrid,
    ) -> Result<()> {
        if !(1..=256).contains(&grid_size)
            || !origin.is_finite()
            || cell_size <= 0.
            || !(cell_size * grid_size as f32).is_finite()
        {
            return Err(Error::LpvDimensions);
        }
        let volume = Volume {
            origin,
            size: grid_size as usize,
            cell_size,
        };
        grid.lights.clear();
        grid.occlusion.clear();
        grid.occlusion.resize(volume.size.pow(3), 0);
        // Targets are ordered by distance to the camera. When the light
        // budget is hit, favor nearby chunks regardless of worker ordering.
        for pos in &self.targets {
            if let Some(chunk) = self.chunk(*pos) {
                volume.collect(chunk, grid, max_lights);
            }
        }
        Ok(())
    }
}

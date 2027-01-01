use zc_voxel::palette;
use zc_voxel::{Biome, BlockId, Chunk, Face, PackedLight};

/// The four immutable inputs are shared by all meshing stages. Only tint
/// clamps missing diagonal samples onto the nearest X neighbor.
#[derive(Clone, Copy, Default)]
pub struct Neighbors<'a> {
    pub north: Option<&'a Chunk>,
    pub south: Option<&'a Chunk>,
    pub east: Option<&'a Chunk>,
    pub west: Option<&'a Chunk>,
}

pub(crate) struct Samples<'a> {
    pub center: &'a Chunk,
    pub neighbors: Neighbors<'a>,
}

pub(crate) fn channels(light: PackedLight) -> [u8; 4] {
    let [r, g, b] = light.rgb();
    [light.sky(), r, g, b]
}

impl Samples<'_> {
    fn column(&self, x: i32, z: i32, clamp_diagonal: bool) -> Option<(&Chunk, usize, usize)> {
        let adjacent = if x < 0 {
            (self.neighbors.west?, 15, z)
        } else if x >= 16 {
            (self.neighbors.east?, 0, z)
        } else if z < 0 {
            (self.neighbors.north?, x, 15)
        } else if z >= 16 {
            (self.neighbors.south?, x, 0)
        } else {
            (self.center, x, z)
        };
        let (chunk, x, z) = adjacent;
        if !clamp_diagonal && !(0..16).contains(&z) {
            return None;
        }
        Some((chunk, x as usize, z.clamp(0, 15) as usize))
    }

    pub fn block(&self, [x, y, z]: [i32; 3]) -> BlockId {
        self.column(x, z, false)
            .and_then(|(chunk, x, z)| {
                chunk
                    .bounds()
                    .offset(y)
                    .map(|local| chunk.block(x, usize::from(local), z))
            })
            .unwrap_or(BlockId::AIR)
    }

    /// The shape pass still draws the plant. The greedy pass sees the
    /// surrounding volume, including across chunk and section boundaries.
    pub fn volume(&self, mut cell: [i32; 3]) -> BlockId {
        let id = self.block(cell);
        if !id.is_aquatic_plant() {
            return id;
        }
        loop {
            cell[1] += 1;
            let above = self.block(cell);
            if !above.is_aquatic_plant() {
                return if id.contains_water(above == BlockId::WATER) {
                    BlockId::WATER
                } else {
                    BlockId::AIR
                };
            }
        }
    }

    pub fn light(&self, [x, y, z]: [i32; 3]) -> PackedLight {
        if y >= self.center.bounds().max_y_exclusive() {
            return PackedLight::DAYLIGHT;
        }
        if y < self.center.bounds().min_y() {
            return PackedLight::DARK;
        }
        self.column(x, z, false)
            .map_or(PackedLight::DARK, |(chunk, x, z)| {
                chunk.light_at(x as i32, y, z as i32)
            })
    }

    fn biome(&self, x: i32, z: i32) -> Biome {
        let (c, x, z) = self.column(x, z, true).unwrap_or((
            self.center,
            x.clamp(0, 15) as usize,
            z.clamp(0, 15) as usize,
        ));
        c.biome(x, z)
    }

    pub fn tint(&self, x: i32, z: i32, block: BlockId, face: Face) -> [f32; 3] {
        let (index, variant) = match block {
            BlockId::GRASS if face == Face::Top => (0, false),
            BlockId::LEAVES => (1, false),
            BlockId::WATER => (2, false),
            BlockId::MANGROVE_LEAVES
            | BlockId::JUNGLE_LEAVES
            | BlockId::ACACIA_LEAVES
            | BlockId::BIRCH_LEAVES
            | BlockId::SPRUCE_LEAVES => (1, true),
            _ => return [1.0; 3],
        };
        let base = block.def().default_color;
        let mut color = [0.0; 3];
        for dx in -1..=1 {
            for dz in -1..=1 {
                let tint = palette(self.biome(x + dx, z + dz))[index];
                for i in 0..3 {
                    color[i] += if variant {
                        base[i] * 0.70 + tint[i] * 0.30
                    } else {
                        tint[i]
                    };
                }
            }
        }
        color.map(|v| v / 9.0)
    }

    /// Ambient occlusion from two side cells and their diagonal on the
    /// exterior face. The corner also chooses the triangulation diagonal.
    pub fn ao(&self, point: [f32; 3], center: [f32; 3], face: Face) -> f32 {
        let mut p = point.map(|x| x as i32);
        let (axis, u, v) = match face {
            Face::East | Face::West => (0, 1, 2),
            Face::Top | Face::Bottom => (1, 0, 2),
            Face::North | Face::South => (2, 0, 1),
        };
        p[axis] += face.normal()[axis].min(0);
        // Start in the exposed cell just inside this corner. On a high
        // edge the integer vertex itself is already in the *next* cell.
        let du = if point[u] > center[u] { 1 } else { -1 };
        let dv = if point[v] > center[v] { 1 } else { -1 };
        p[u] -= du.max(0);
        p[v] -= dv.max(0);
        let occlusion = |offset_u, offset_v| -> f32 {
            let mut q = p;
            q[u] += offset_u;
            q[v] += offset_v;
            // An unavailable diagonal is open, not a second copy of a side.
            let def = self.block(q).def();
            if def.is_solid && !def.is_transparent {
                1.0
            } else {
                0.0
            }
        };
        let a = occlusion(du, 0);
        let b = occlusion(0, dv);
        if a + b == 2.0 {
            0.4
        } else {
            1.0 - (a + b + occlusion(du, dv)) * 0.2
        }
    }

    pub fn smooth_light(&self, point: [f32; 3], face: Face, floor: [u8; 4]) -> [f32; 4] {
        let normal = face.normal();
        let cell = point.map(|v| v as i32);
        let mut sum = [0; 4];
        let mut count = 0;
        let mut direct = false;
        let sample = |i: usize| match normal[i] {
            1 => cell[i]..=cell[i],
            -1 => cell[i] - 1..=cell[i] - 1,
            _ => cell[i] - 1..=cell[i],
        };
        for x in sample(0) {
            for y in sample(1) {
                for z in sample(2) {
                    let p = [x, y, z];
                    let def = self.block(p).def();
                    if def.is_opaque() && def.light_emission == [0; 3] {
                        continue;
                    }
                    let c = channels(self.light(p));
                    direct |= c[0] == 15;
                    for i in 0..4 {
                        sum[i] += c[i];
                    }
                    count += 1;
                }
            }
        }
        let mut result = if sum == [0; 4] {
            channels(self.light(std::array::from_fn(|i| cell[i] + normal[i].min(0))))
        } else {
            sum.map(|v| (v + count / 2) / count)
        };
        if direct {
            result[0] = 15;
        }
        std::array::from_fn(|i| result[i].max(floor[i]) as f32 / 15.0)
    }
}

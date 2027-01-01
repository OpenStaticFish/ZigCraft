use crate::{
    Biome, BlockId, CHUNK_AREA, CHUNK_SIZE_X, CHUNK_SIZE_Z, ChunkPos, PackedLight, WorldBounds,
};

/// A 16×16 column of contiguous 16³ sections, X then Z then local Y.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chunk {
    pub pos: ChunkPos,
    bounds: WorldBounds,
    pub blocks: Box<[BlockId]>,
    pub light: Box<[PackedLight]>,
    pub biomes: Box<[Biome; CHUNK_AREA]>,
    pub heightmap: Box<[i16; CHUNK_AREA]>,
}

fn filled<T: Copy, const N: usize>(value: T) -> Box<[T; N]> {
    // Initialize directly on the heap, including in unoptimized worker builds.
    vec![value; N]
        .into_boxed_slice()
        .try_into()
        .unwrap_or_else(|_| unreachable!())
}

impl Chunk {
    pub fn new(pos: ChunkPos) -> Self {
        Self::with_bounds(pos, WorldBounds::Legacy)
    }

    pub fn with_bounds(pos: ChunkPos, bounds: WorldBounds) -> Self {
        Self {
            pos,
            bounds,
            blocks: vec![BlockId::AIR; bounds.volume()].into_boxed_slice(),
            light: vec![PackedLight::DARK; bounds.volume()].into_boxed_slice(),
            biomes: filled(Biome::Plains),
            heightmap: filled(if bounds == WorldBounds::Legacy {
                0
            } else {
                bounds.empty_height()
            }),
        }
    }

    pub const fn bounds(&self) -> WorldBounds {
        self.bounds
    }

    /// Y is a local offset. Use `BlockPos::local_in` for world Y.
    pub const fn index(x: usize, y: usize, z: usize) -> usize {
        assert!(x < CHUNK_SIZE_X && y < WorldBounds::Tall.height() && z < CHUNK_SIZE_Z);
        x + z * CHUNK_SIZE_X + y * CHUNK_AREA
    }

    pub fn block(&self, x: usize, y: usize, z: usize) -> BlockId {
        self.blocks[Self::index(x, y, z)]
    }

    pub fn set_block(&mut self, x: usize, y: usize, z: usize, block: BlockId) {
        self.blocks[Self::index(x, y, z)] = block;
    }

    pub fn biome(&self, x: usize, z: usize) -> Biome {
        self.biomes[Self::index(x, 0, z)]
    }

    pub fn light_at(&self, x: i32, y: i32, z: i32) -> PackedLight {
        if x as usize >= CHUNK_SIZE_X || z as usize >= CHUNK_SIZE_Z || y < self.bounds.min_y() {
            PackedLight::DARK
        } else if y >= self.bounds.max_y_exclusive() {
            PackedLight::DAYLIGHT
        } else {
            self.light[Self::index(x as usize, (y - self.bounds.min_y()) as usize, z as usize)]
        }
    }

    /// Highest live non-air cell, including foliage, water and player edits.
    /// Distinct from the terrain height field persisted by world generation.
    pub fn map_surface(&self, x: usize, z: usize) -> Option<(i16, BlockId)> {
        (0..self.bounds.height()).rev().find_map(|y| {
            let block = self.block(x, y, z);
            (block != BlockId::AIR).then_some((y as i16 + self.bounds.min_y() as i16, block))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BlockPos, CHUNK_VOLUME};

    #[test]
    fn world_y_is_checked_before_section_addressing() {
        let bounds = WorldBounds::Tall;
        for y in [
            i32::MIN,
            -65,
            -64,
            -49,
            -48,
            -17,
            -16,
            -1,
            0,
            15,
            16,
            63,
            64,
            65,
            191,
            192,
            255,
            256,
            318,
            319,
            320,
            i32::MAX,
        ] {
            for x in [-17, -16, -1, 0, 15, 16] {
                let p = BlockPos::new(x, y, !x);
                assert_eq!(p.local().is_some(), (0..256).contains(&y));
                let local = p.local_in(bounds);
                assert_eq!(local.is_some(), (-64..320).contains(&y));
                if let Some(local) = local {
                    assert_eq!(
                        bounds.section(y),
                        Some(((y.div_euclid(16) + 4) as usize, y.rem_euclid(16) as usize))
                    );
                    assert_eq!(
                        local.index(),
                        (x.rem_euclid(16) + 16 * (!x).rem_euclid(16) + 256 * (y + 64)) as usize
                    );
                }
            }
        }
    }

    #[test]
    fn layout_and_boundary_samples() {
        let mut chunk = Chunk::new(ChunkPos::new(-1, 0));
        assert_eq!(Chunk::index(5, 2, 3), 5 + 16 * 3 + 256 * 2);
        assert_eq!(Chunk::index(15, 255, 15), CHUNK_VOLUME - 1);
        assert_eq!(chunk.map_surface(3, 4), None);
        chunk.set_block(3, 100, 4, BlockId::WATER);
        assert_eq!(chunk.map_surface(3, 4), Some((100, BlockId::WATER)));
        assert_eq!(chunk.light_at(2, 256, 4), PackedLight::DAYLIGHT);
        assert_eq!(chunk.light_at(-1, 256, 4), PackedLight::DARK);
        assert_eq!(chunk.light_at(2, -1, 4), PackedLight::DARK);
    }
}

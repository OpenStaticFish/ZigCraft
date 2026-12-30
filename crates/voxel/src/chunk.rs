use crate::{
    Biome, BlockId, CHUNK_AREA, CHUNK_SIZE_X, CHUNK_SIZE_Y, CHUNK_SIZE_Z, CHUNK_VOLUME, ChunkPos,
    PackedLight,
};

/// A single 16×256×16 column. Storage order is X, then Z, then Y.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chunk {
    pub pos: ChunkPos,
    pub blocks: Box<[BlockId; CHUNK_VOLUME]>,
    pub light: Box<[PackedLight; CHUNK_VOLUME]>,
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
        Self {
            pos,
            blocks: filled(BlockId::AIR),
            light: filled(PackedLight::DARK),
            biomes: filled(Biome::Plains),
            heightmap: filled(0),
        }
    }

    pub const fn index(x: usize, y: usize, z: usize) -> usize {
        assert!(x < CHUNK_SIZE_X && y < CHUNK_SIZE_Y && z < CHUNK_SIZE_Z);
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
        if x as usize >= CHUNK_SIZE_X || z as usize >= CHUNK_SIZE_Z || y < 0 {
            PackedLight::DARK
        } else if y as usize >= CHUNK_SIZE_Y {
            PackedLight::DAYLIGHT
        } else {
            self.light[Self::index(x as usize, y as usize, z as usize)]
        }
    }

    /// Highest live non-air cell, including foliage, water and player edits.
    /// Distinct from the terrain height field persisted by world generation.
    pub fn map_surface(&self, x: usize, z: usize) -> Option<(u8, BlockId)> {
        (0..CHUNK_SIZE_Y).rev().find_map(|y| {
            let block = self.block(x, y, z);
            (block != BlockId::AIR).then_some((y as u8, block))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

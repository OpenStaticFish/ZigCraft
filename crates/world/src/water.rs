use std::sync::Arc;
use zc_voxel::{BlockId, BlockPos, CHUNK_AREA, Chunk, WorldBounds};

/// Immutable occupancy shared by the worker result and the published scene.
/// A dry chunk needs no allocation; wet chunks store one bit per voxel.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WaterMask(Option<Arc<[u64]>>, WorldBounds);

impl WaterMask {
    pub fn from_chunk(chunk: &Chunk) -> Self {
        if !chunk.blocks.contains(&BlockId::WATER) {
            return Self::default();
        }
        let mut bits = vec![0u64; chunk.bounds().volume() / 64];
        let mut above = [false; CHUNK_AREA];
        // Scan downward so only plants connected to water above them count.
        for (index, &id) in chunk.blocks.iter().enumerate().rev() {
            let wet = &mut above[index % CHUNK_AREA];
            *wet = id.contains_water(*wet);
            if *wet {
                bits[index / 64] |= 1 << (index % 64);
            }
        }
        Self(Some(bits.into()), chunk.bounds())
    }

    /// The caller selects the mask for the position's chunk.
    pub fn contains(&self, pos: BlockPos) -> bool {
        self.0.as_ref().is_some_and(|bits| {
            pos.local_in(self.1).is_some_and(|local| {
                let i = local.index();
                bits[i / 64] & (1 << (i % 64)) != 0
            })
        })
    }

    pub fn bytes(&self) -> usize {
        self.0.as_deref().map_or(0, size_of_val)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Result, World, WorldConfig};
    use zc_voxel::{ChunkPos, GeneratorId};

    #[test]
    fn remeshing_reuses_occupancy_until_local_blocks_change() -> Result<()> {
        let mut world = World::new(WorldConfig {
            generator: GeneratorId::Flat,
            workers: 1,
            render_distance: 1,
            ..Default::default()
        })?;
        let center = ChunkPos::default();
        world.settle(center)?;
        world.set_block(8, 100, 8, BlockId::WATER)?;
        world.settle(center)?;
        let drain = |w: &mut World| {
            w.drain_meshes()
                .into_iter()
                .find(|c| c.pos == center)
                .unwrap()
        };
        let original = drain(&mut world);
        // Neighbor lighting crosses the seam but does not alter our blocks.
        world.set_block(16, 100, 8, BlockId::GLOWSTONE)?;
        world.settle(center)?;
        let relit = drain(&mut world);
        assert_ne!(original.revision, relit.revision);
        assert!(Arc::ptr_eq(
            original.water.0.as_ref().unwrap(),
            relit.water.0.as_ref().unwrap()
        ));
        world.set_block(8, 100, 8, BlockId::AIR)?;
        world.settle(center)?;
        let drained = drain(&mut world);
        assert_eq!(drained.water.bytes(), 0);
        assert!(original.water.contains(BlockPos::new(8, 100, 8)));
        Ok(())
    }
}

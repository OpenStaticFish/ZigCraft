//! Transient sessions keep sparse block overrides instead of a disk store.
//! Regeneration replays only edited cells, before computing light or meshes.
//! Reverting a cell to its generated value removes its override.

use std::collections::HashMap;
use std::sync::Arc;
use zc_voxel::{BlockId, CHUNK_AREA, CHUNK_VOLUME, Chunk, ChunkPos};

const _: () = assert!(CHUNK_VOLUME == u16::MAX as usize + 1);

#[derive(Clone, Copy)]
struct Edit {
    index: u16,
    original: BlockId,
    current: BlockId,
}

#[derive(Default, Clone)]
pub(super) struct Overrides(Vec<Edit>);

impl Overrides {
    fn record(&mut self, index: u16, old: BlockId, new: BlockId) {
        match self.0.binary_search_by_key(&index, |change| change.index) {
            Ok(i) if self.0[i].original == new => {
                self.0.remove(i);
            }
            Ok(i) => self.0[i].current = new,
            Err(i) => self.0.insert(
                i,
                Edit {
                    index,
                    original: old,
                    current: new,
                },
            ),
        }
    }

    pub(super) fn apply(&self, chunk: &mut Chunk) {
        let mut dirty = [false; CHUNK_AREA];
        for edit in &self.0 {
            let index = usize::from(edit.index);
            chunk.blocks[index] = edit.current;
            dirty[index % CHUNK_AREA] |=
                edit.original.def().is_opaque() != edit.current.def().is_opaque();
        }
        for (column, changed) in dirty.into_iter().enumerate() {
            if changed {
                update_height(chunk, column);
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Edits {
    by_chunk: HashMap<ChunkPos, Arc<Overrides>>,
    allocated: usize,
}

impl Edits {
    pub(super) fn record(&mut self, key: ChunkPos, index: usize, old: BlockId, new: BlockId) {
        let snapshot = self.by_chunk.entry(key).or_default();
        // Cloning a shared Vec can drop its spare capacity. Subtract the
        // pre-clone allocation even while a cancelled worker holds the Arc.
        self.allocated -= snapshot.0.capacity() * size_of::<Edit>();
        let entries = Arc::make_mut(snapshot);
        entries.record(index as u16, old, new);
        if entries.0.is_empty() {
            self.by_chunk.remove(&key);
        } else {
            self.allocated += entries.0.capacity() * size_of::<Edit>();
        }
    }

    pub(super) fn get(&self, key: ChunkPos) -> Option<Arc<Overrides>> {
        self.by_chunk.get(&key).cloned()
    }

    pub(super) fn bytes(&self) -> usize {
        self.allocated + self.by_chunk.len() * (size_of::<Overrides>() + size_of::<ChunkPos>() + 24)
    }
}

pub(super) fn update_height(chunk: &mut Chunk, column: usize) {
    chunk.heightmap[column] = (0..256)
        .rev()
        .find(|h| chunk.blocks[h * CHUNK_AREA + column].def().is_opaque())
        .map_or(-1, |height| height as i16);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worker_snapshot_does_not_leave_capacity_charged_to_the_owner() {
        let mut edits = Edits::default();
        let pos = ChunkPos::new(-1, 1);
        edits.record(pos, 200, BlockId::AIR, BlockId::GLASS);
        let old = edits.get(pos).unwrap();
        edits.record(pos, 200, BlockId::GLASS, BlockId::AIR);
        assert_eq!(edits.bytes(), 0);
        assert!(edits.get(pos).is_none());
        let mut chunk = Chunk::new(pos);
        old.apply(&mut chunk);
        assert_eq!(chunk.blocks[200], BlockId::GLASS);
    }
}

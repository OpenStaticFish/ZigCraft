use super::{Error, Result, World};
use std::time::{Duration, Instant};
use zc_world_store::{SaveAck, SaveJob};

impl World {
    fn acknowledge(&mut self, ack: SaveAck) -> Result<()> {
        if let Some(entry) = self.chunks.get_mut(&ack.pos)
            && entry.saving == Some(ack.revision)
        {
            entry.saving = None;
            entry.save_failed = ack.result.is_err();
            if ack.result.is_ok() && ack.revision == entry.save_revision && ack.lighting_current {
                entry.save_needed = false;
            }
        }
        ack.result?;
        Ok(())
    }

    fn poll_saves(&mut self, wait: bool) -> Result<()> {
        let mut first_error = None;
        while let Some(store) = self.store.as_mut() {
            let Some(ack) = (if wait { store.wait()? } else { store.poll()? }) else {
                break;
            };
            if let Err(error) = self.acknowledge(ack) {
                first_error.get_or_insert(error);
            }
        }
        first_error.map_or(Ok(()), Err)
    }

    fn queue_saves(&mut self, all: bool) -> Result<usize> {
        let Some(store) = self.store.as_mut() else {
            return Ok(0);
        };
        let mut count = 0;
        for (pos, chunk) in &mut self.chunks {
            if !chunk.save_needed || chunk.saving.is_some() || chunk.save_failed {
                continue;
            }
            if (!all && self.wanted.contains(pos)) || !self.light_queue.settled(*pos) {
                continue;
            }
            if !store.submit(SaveJob {
                chunk: chunk.chunk.clone(),
                revision: chunk.save_revision,
                lighting_current: true,
            })? {
                break;
            }
            chunk.saving = Some(chunk.save_revision);
            count += 1;
        }
        Ok(count)
    }

    pub(super) fn autosave(&mut self) -> Result<()> {
        if self.store.is_none() {
            return Ok(());
        }
        if let Err(e) = self.poll_saves(false) {
            if matches!(e, Error::Storage(zc_world_store::Error::Worker)) {
                return Err(e);
            }
            tracing::warn!(%e,"unsaved chunk retained for retry");
        }
        let due = self.last_save.elapsed() >= Duration::from_secs(60);
        if due {
            self.last_save = Instant::now();
            self.autosaving = true;
            for entry in self.chunks.values_mut() {
                entry.save_failed = false;
            }
        }
        self.queue_saves(self.autosaving)?;
        if self.autosaving {
            // Keep filling the bounded channel on later frames until every
            // dirty revision has a snapshot, even when more than one batch
            // became due at once.
            self.autosaving = self.chunks.values().any(|entry| {
                entry.save_needed && !entry.save_failed && entry.saving != Some(entry.save_revision)
            });
        }
        Ok(())
    }

    /// Pending warnings include those left by an earlier process. Acknowledge
    /// only once they have actually been shown, with no writes in flight.
    pub fn save_failures(&self) -> usize {
        self.store.as_ref().map_or(0, |store| store.warnings())
    }

    pub fn saving(&self) -> bool {
        self.store
            .as_ref()
            .is_some_and(|store| store.pending() != 0)
    }

    pub fn acknowledge_save_failures(&mut self) -> Result<usize> {
        Ok(match &mut self.store {
            Some(store) => store.acknowledge_warnings()?,
            None => 0,
        })
    }

    /// A successful close has written the last-played metadata. Do not write
    /// it a second time from Drop. If the transition is cancelled, the next
    /// successful tick or edit reactivates the shutdown checkpoint.
    pub fn prepare_close(&mut self) -> Result<()> {
        self.flush()?;
        self.entered = false;
        Ok(())
    }

    /// Explicit durability barrier used by exit, replay and tests. Finish
    /// pending lighting first, wait for all snapshots, then resubmit any
    /// revision edited while an older snapshot was in flight.
    pub fn flush(&mut self) -> Result<()> {
        if self.store.is_none() {
            return Ok(());
        }
        self.process_light(usize::MAX);
        if let Err(e) = self.poll_saves(true) {
            if matches!(e, Error::Storage(zc_world_store::Error::Worker)) {
                return Err(e);
            }
            tracing::warn!(%e, "retrying dirty chunks during flush");
        }
        for entry in self.chunks.values_mut() {
            entry.save_failed = false;
        }
        let mut failure = None;
        while self.queue_saves(true)? != 0 {
            if let Err(e) = self.poll_saves(true) {
                if matches!(e, Error::Storage(zc_world_store::Error::Worker)) {
                    return Err(e);
                }
                failure.get_or_insert(e);
            }
        }
        if let Some(error) = failure {
            return Err(error);
        }
        if self.chunks.values().any(|c| c.save_needed) {
            return Err(Error::Unsaved);
        }
        if self.entered
            && let Some(store) = self.store.as_mut()
        {
            store.save_metadata()?;
        }
        self.last_save = Instant::now();
        self.autosaving = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::WorldConfig;
    use std::path::Path;
    use zc_voxel::{BlockId as B, ChunkPos, GeneratorId};
    use zc_world_store::Reader;

    const CENTER: ChunkPos = ChunkPos::new(0, 0);

    fn world(dir: &Path, radius: i32) -> World {
        let mut world = World::new(WorldConfig {
            generator: GeneratorId::Flat,
            workers: 2,
            save_dir: Some(dir.to_owned()),
            ..Default::default()
        })
        .unwrap();
        world.load_square(CENTER, radius).unwrap();
        world
    }

    #[test]
    fn acknowledgement_cannot_clean_a_newer_edit() {
        let root = tempfile::tempdir().unwrap();
        let reader = Reader::new(root.path());
        let mut world = world(root.path(), 0);
        world.set_block(5, 78, 9, B::GLASS).unwrap();
        assert_eq!(world.queue_saves(true).unwrap(), 1);
        assert!(world.saving());
        assert!(world.acknowledge_save_failures().is_err());
        // Queue ownership is deterministic even if the worker runs quickly.
        // No acknowledgement can be applied before poll_saves below.
        world.set_block(5, 78, 9, B::LEAVES).unwrap();
        world.poll_saves(true).unwrap();
        assert!(!world.saving());
        assert!(world.chunks[&CENTER].save_needed);
        let old = reader.load(CENTER).unwrap().unwrap();
        assert_eq!(old.chunk.block(5, 78, 9), B::GLASS);
        world.flush().unwrap();
        assert!(!world.chunks[&CENTER].save_needed);
        let new = reader.load(CENTER).unwrap().unwrap();
        assert_eq!(new.chunk.block(5, 78, 9), B::LEAVES);
    }

    #[test]
    fn autosave_drains_dirty_sets_larger_than_the_writer_queue() {
        let root = tempfile::tempdir().unwrap();
        let mut world = world(root.path(), 2);
        for pos in world.targets.clone() {
            let (x, z) = pos.origin();
            world.set_block(x, 130, z, B::GLASS).unwrap();
        }
        world.last_save = Instant::now() - Duration::from_secs(61);
        world.autosave().unwrap();
        assert!(world.autosaving);
        assert!(world.stats().save_queue > 0);
        world.poll_saves(true).unwrap();
        world.autosave().unwrap();
        world.poll_saves(true).unwrap();
        assert!(!world.autosaving);
        assert!(world.chunks.values().all(|c| !c.save_needed));
        let reader = Reader::new(root.path());
        for &key in world.chunks.keys() {
            assert_eq!(
                reader.load(key).unwrap().unwrap().chunk.block(0, 130, 0),
                B::GLASS
            );
        }
    }
}

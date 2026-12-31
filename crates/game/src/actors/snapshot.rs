//! A portable checkpoint of built-in actor components for tests and replays.
//! Entity bits are opaque hecs handles within this schema, never save-region
//! indices. Persisting arbitrary new components requires an explicit schema
//! extension so that restoring cannot silently discard mechanics.
use super::{Actors, Appearance, Body, Transform};
use anyhow::{Context, Result, ensure};
use hecs::{Entity, EntityBuilder, World};
use serde::{Deserialize, Serialize};

const VERSION: u32 = 1;
// spawn_at allocates storage through the largest ID, including holes.
const MAX_SLOTS: u32 = 1 << 20;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    version: u32,
    entities: Vec<Row>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    handle: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    transform: Option<Transform>,
    #[serde(skip_serializing_if = "Option::is_none")]
    body: Option<Body>,
    #[serde(skip_serializing_if = "Option::is_none")]
    appearance: Option<Appearance>,
}

impl Row {
    fn validate(&self) -> Result<Entity> {
        let id = Entity::from_bits(self.handle).context("invalid actor handle")?;
        ensure!(id.id() < MAX_SLOTS, "actor slot exceeds snapshot limit");
        if let Some(t) = self.transform {
            ensure!(
                t.center.is_finite()
                    && t.rotation.is_normalized()
                    && t.scale.is_finite()
                    && t.scale.min_element() > 0.,
                "invalid actor transform"
            );
        }
        if let Some(body) = self.body {
            // Reject unbounded collision sweeps before allocating the world.
            ensure!(
                body.size.is_finite()
                    && body.size.min_element() > 0.
                    && body.size.max_element() <= 32.
                    && body.velocity.is_finite()
                    && body.velocity.abs().max_element() <= 4096.
                    && body.acceleration.is_finite()
                    && body.acceleration.abs().max_element() <= 4096.
                    && body.gravity.is_finite()
                    && body.gravity.abs() <= 4096.,
                "invalid actor body"
            );
        }
        if let Some(appearance) = self.appearance {
            ensure!(
                appearance.tint.is_finite() && appearance.tint.min_element() >= 0.,
                "invalid actor tint"
            );
        }
        Ok(id)
    }
}

impl Actors {
    /// Capture even empty entities. An exclusive borrow prevents conflicts
    /// with component writers while reading across archetypes.
    pub fn snapshot(&mut self) -> Result<Snapshot> {
        let mut entities = Vec::with_capacity(self.0.len() as usize);
        for entity in self.0.iter() {
            let row = Row {
                handle: entity.entity().to_bits().get(),
                transform: entity.get::<&Transform>().map(|v| *v),
                body: entity.get::<&Body>().map(|v| *v),
                appearance: entity.get::<&Appearance>().map(|v| *v),
            };
            let count = usize::from(row.transform.is_some())
                + usize::from(row.body.is_some())
                + usize::from(row.appearance.is_some());
            ensure!(
                count == entity.len(),
                "unregistered component on actor {}",
                row.handle
            );
            row.validate()?;
            entities.push(row);
        }
        entities.sort_unstable_by_key(|row| row.handle);
        Ok(Snapshot {
            version: VERSION,
            entities,
        })
    }

    /// Validate all rows first. Reject duplicate slots even if their generation
    /// differs. Recreate in slot order to keep sparse allocation linear.
    pub fn restore(&mut self, snapshot: &Snapshot) -> Result<()> {
        ensure!(
            snapshot.version == VERSION,
            "unsupported actor snapshot version {}",
            snapshot.version
        );
        ensure!(
            snapshot.entities.len() <= MAX_SLOTS as usize,
            "too many actors"
        );
        let mut rows = snapshot
            .entities
            .iter()
            .map(|row| Ok((row.validate()?, row)))
            .collect::<Result<Vec<_>>>()?;
        rows.sort_unstable_by_key(|(entity, _)| entity.id());
        ensure!(
            rows.windows(2).all(|pair| pair[0].0.id() != pair[1].0.id()),
            "duplicate actor slot"
        );
        let mut world = World::new();
        let mut builder = EntityBuilder::new();
        for (id, row) in rows {
            if let Some(t) = row.transform {
                builder.add(t);
            }
            if let Some(b) = row.body {
                builder.add(b);
            }
            if let Some(a) = row.appearance {
                builder.add(a);
            }
            world.spawn_at(id, builder.build());
        }
        self.0 = world;
        self.reset_motion();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;
    use zc_voxel::BlockId;

    #[test]
    fn sparse_actor_roundtrip_preserves_live_generations_and_optional_components() -> Result<()> {
        let mut actors = Actors::default();
        let first = actors.0.spawn(());
        let empty = actors.0.spawn(());
        let hole = actors.0.spawn(());
        actors.0.spawn((Body::default(),));
        actors.0.despawn(first)?;
        let live = actors.0.spawn((
            Transform::at(Vec3::new(10., 20., 30.)),
            Appearance {
                block: BlockId::GRASS,
                tint: Vec3::X,
                hidden: true,
            },
        ));
        actors.0.despawn(hole)?;
        let snapshot = actors.snapshot()?;
        let json = serde_json::to_vec(&snapshot)?;
        let mut restored = Actors::default();
        restored.restore(&serde_json::from_slice(&json)?)?;
        assert!(restored.0.contains(live));
        assert!(restored.0.contains(empty));
        assert!(!restored.0.contains(first));
        assert!(!restored.0.contains(hole));
        assert!(restored.visible().is_empty());
        assert_eq!(restored.snapshot()?, snapshot);
        assert_ne!(restored.0.spawn(()), live);
        Ok(())
    }

    #[test]
    fn rejects_invalid_rows_before_replacing_the_current_actors() -> Result<()> {
        let mut actors = Actors::default();
        actors.0.spawn((Body::default(),));
        let before = actors.snapshot()?;
        let mut invalid = before.clone();
        invalid.version += 1;
        assert!(actors.restore(&invalid).is_err());
        let mut invalid = before.clone();
        invalid.entities.push(invalid.entities[0].clone());
        assert!(actors.restore(&invalid).is_err());
        for handle in [0, u64::MAX] {
            let mut invalid = before.clone();
            invalid.entities[0].handle = handle;
            assert!(actors.restore(&invalid).is_err());
        }
        let mut invalid = before.clone();
        invalid.entities[0].body.as_mut().unwrap().size.x = f32::INFINITY;
        assert!(actors.restore(&invalid).is_err());
        assert_eq!(actors.snapshot()?, before);
        actors.0.spawn(("new component",));
        assert!(actors.snapshot().is_err());
        Ok(())
    }
}

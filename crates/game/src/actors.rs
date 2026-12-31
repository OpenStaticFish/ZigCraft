//! Dynamic objects share collision queries with the player. Mesh identity here
//! is a material and shape, independent of GPU lifetimes.
mod snapshot;
pub use snapshot::Snapshot;

use crate::{
    TICK, Terrain,
    player::{GRAVITY, TERMINAL_SPEED},
};
use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};
use zc_voxel::{Aabb, BlockId, collides_with_world, move_and_collide};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Transform {
    pub center: Vec3,
    #[serde(default)]
    pub rotation: Quat,
    #[serde(default = "one")]
    pub scale: Vec3,
}

fn one() -> Vec3 {
    Vec3::ONE
}

impl Transform {
    pub fn at(center: Vec3) -> Self {
        Self {
            center,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Body {
    pub velocity: Vec3,
    pub acceleration: Vec3,
    pub size: Vec3,
    pub gravity: f32,
    pub grounded: bool,
}

impl Default for Body {
    fn default() -> Self {
        Self::new(Vec3::ONE)
    }
}

impl Body {
    pub fn new(size: Vec3) -> Self {
        Self {
            velocity: Vec3::ZERO,
            acceleration: Vec3::ZERO,
            size,
            gravity: GRAVITY,
            grounded: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Appearance {
    pub block: BlockId,
    #[serde(default = "one")]
    pub tint: Vec3,
    #[serde(default)]
    pub hidden: bool,
}

impl From<BlockId> for Appearance {
    fn from(block: BlockId) -> Self {
        Self {
            block,
            tint: Vec3::ONE,
            hidden: false,
        }
    }
}

struct Segment {
    from: Vec3,
    to: Vec3,
    follow_axes: bool,
}

impl Segment {
    fn new(from: Vec3, to: Vec3, size: Vec3, terrain: &impl Terrain) -> Self {
        let delta = (to - from).abs();
        // A diagonal can cut a solid corner even when the collision solver
        // cleared it. Keep straight motion in free space. For unusually long
        // steps follow the solver directly rather than scan a large volume.
        let follow_axes = delta.element_sum() > delta.max_element()
            && (delta.max_element() > 1.
                || collides_with_world(
                    Aabb::from_center_size(from.lerp(to, 0.5), size + delta),
                    |p| terrain.block(p).unwrap_or(BlockId::STONE),
                ));
        Self {
            from,
            to,
            follow_axes,
        }
    }

    fn sample(&self, fraction: f32) -> Vec3 {
        if fraction >= 1. {
            return self.to;
        }
        if !self.follow_axes {
            return self.from.lerp(self.to, fraction);
        }
        // Walk move_and_collide's Y/X/Z segments at constant path speed.
        let delta = self.to - self.from;
        let mut distance = delta.abs().element_sum() * fraction;
        let mut point = self.from;
        for axis in [1, 0, 2] {
            let length = delta[axis].abs();
            if distance < length {
                point[axis] += delta[axis].signum() * distance;
                break;
            }
            point[axis] = self.to[axis];
            distance -= length;
        }
        point
    }
}

#[derive(Default)]
pub struct Actors(
    pub hecs::World,
    // Only body integration moves actors. Keep both endpoints so an external
    // transform write (even a short teleport) invalidates the segment.
    std::collections::HashMap<hecs::Entity, Segment>,
);

impl Actors {
    pub fn step(&mut self, terrain: &impl Terrain) {
        self.1.clear();
        for (id, transform, body) in self
            .0
            .query_mut::<(hecs::Entity, &mut Transform, &mut Body)>()
        {
            if terrain
                .block(zc_voxel::BlockPos::from_point(transform.center))
                .is_none()
            {
                continue;
            }
            body.velocity += body.acceleration * TICK as f32;
            body.velocity.y = (body.velocity.y - body.gravity * TICK as f32).max(-TERMINAL_SPEED);
            let bounds = Aabb::from_center_size(transform.center, body.size);
            let result = move_and_collide(bounds, body.velocity, TICK as f32, |p| {
                terrain.block(p).unwrap_or(BlockId::STONE)
            });
            if result.position != transform.center {
                self.1.insert(
                    id,
                    Segment::new(transform.center, result.position, body.size, terrain),
                );
            }
            transform.center = result.position;
            body.velocity = result.velocity;
            body.grounded = result.grounded;
        }
    }
    pub fn visible(&self) -> Vec<(Transform, Appearance)> {
        self.sample(1.)
    }
    pub(super) fn reset_motion(&mut self) {
        self.1.clear();
    }
    pub(super) fn sample(&self, fraction: f32) -> Vec<(Transform, Appearance)> {
        self.0
            .query::<(hecs::Entity, &Transform, &Appearance)>()
            .iter()
            .filter(|(_, _, appearance)| !appearance.hidden)
            .map(|(id, transform, appearance)| {
                let mut sampled = *transform;
                if let Some(segment) = self.1.get(&id)
                    && segment.to == sampled.center
                {
                    sampled.center = segment.sample(fraction);
                }
                (sampled, *appearance)
            })
            .collect()
    }
}

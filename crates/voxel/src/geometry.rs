//! Spatial queries use world-space coordinates and a read-only block callback.
//! They work against resident worlds, snapshots and small test scenes alike.

use crate::{BlockId, BlockPos, Face, RenderShape, WorldBounds};
use glam::Vec3;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aabb {
    pub min: Vec3,
    pub max: Vec3,
}

impl Aabb {
    pub const UNIT: Self = Self {
        min: Vec3::ZERO,
        max: Vec3::ONE,
    };
    const SLAB: Self = Self {
        min: Vec3::ZERO,
        max: Vec3::new(1., 0.5, 1.),
    };
    const STEP: Self = Self {
        min: Vec3::new(0., 0.5, 0.5),
        max: Vec3::ONE,
    };

    pub fn from_center_size(center: Vec3, size: Vec3) -> Self {
        Self {
            min: center - size * 0.5,
            max: center + size * 0.5,
        }
    }

    pub fn center(self) -> Vec3 {
        (self.min + self.max) * 0.5
    }
    pub fn size(self) -> Vec3 {
        self.max - self.min
    }
    pub fn translated(self, offset: Vec3) -> Self {
        Self {
            min: self.min + offset,
            max: self.max + offset,
        }
    }

    /// Closed intersection includes a contact on a face, edge or corner.
    pub fn intersects(self, other: Self) -> bool {
        self.min.cmple(other.max).all() && self.max.cmpge(other.min).all()
    }

    /// Open intersection is appropriate for movement parallel to a wall.
    pub fn overlaps(self, other: Self) -> bool {
        self.min.cmplt(other.max).all() && self.max.cmpgt(other.min).all()
    }

    pub fn intersect_ray(self, origin: Vec3, direction: Vec3) -> Option<(f32, Face)> {
        let dir = direction.try_normalize()?;
        intersect_bounds(self, origin, dir)
    }
}

impl RenderShape {
    /// Bounds in cell coordinates, shared by meshing, collisions and targeting.
    /// Non-box decorations are targeted by cell as in the original game.
    pub fn boxes(self) -> &'static [Aabb] {
        match self {
            Self::Slab => &[Aabb::SLAB],
            Self::Stairs => &[Aabb::SLAB, Aabb::STEP],
            _ => &[Aabb::UNIT],
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct RayHit {
    pub pos: BlockPos,
    pub face: Face,
    pub block: BlockId,
    pub distance: f32,
}

const NEGATIVE: [Face; 3] = [Face::West, Face::Bottom, Face::North];
const POSITIVE: [Face; 3] = [Face::East, Face::Top, Face::South];

fn intersect_bounds(bounds: Aabb, origin: Vec3, dir: Vec3) -> Option<(f32, Face)> {
    if !origin.is_finite() {
        return None;
    }
    let mut near = 0.0;
    let mut far = f32::INFINITY;
    let mut face = Face::Top;
    for axis in 0..3 {
        if dir[axis].abs() < 1e-8 {
            if origin[axis] < bounds.min[axis] || origin[axis] > bounds.max[axis] {
                return None;
            }
            continue;
        }
        let a = (bounds.min[axis] - origin[axis]) / dir[axis];
        let b = (bounds.max[axis] - origin[axis]) / dir[axis];
        if a.min(b) > near {
            near = a.min(b);
            face = if a > b {
                POSITIVE[axis]
            } else {
                NEGATIVE[axis]
            };
        }
        far = far.min(a.max(b));
        if near > far {
            return None;
        }
    }
    Some((near, face))
}

/// Grid traversal in order of increasing distance. Ties visit X, Y then Z.
/// Water and lava are traversed so the player can target submerged terrain.
/// The sampler may return a block directly, or `Option<BlockId>` for a
/// streaming world. Unknown cells stop the ray without producing a hit.
pub fn raycast<B: Into<Option<BlockId>>>(
    origin: Vec3,
    direction: Vec3,
    reach: f32,
    mut get: impl FnMut(BlockPos) -> B,
) -> Option<RayHit> {
    if !origin.is_finite() || !reach.is_finite() || reach <= 0.0 {
        return None;
    }
    let dir = direction.try_normalize()?;
    let mut cell = origin.floor().as_ivec3();
    let mut next = [f64::INFINITY; 3];
    let mut delta = [f64::INFINITY; 3];
    for axis in 0..3 {
        if dir[axis].abs() < 1e-8 {
            continue;
        }
        delta[axis] = 1.0 / f64::from(dir[axis]).abs();
        let frac = f64::from(origin[axis]) - f64::from(cell[axis]);
        next[axis] = delta[axis] * if dir[axis] < 0.0 { frac } else { 1.0 - frac };
    }
    let mut face = Face::Top;
    let mut distance = 0.0;
    while distance < f64::from(reach) {
        let pos = BlockPos::new(cell.x, cell.y, cell.z);
        let block = get(pos).into()?;
        if block != BlockId::AIR && !block.def().is_fluid {
            let shape = block.def().render_shape;
            if !matches!(shape, RenderShape::Slab | RenderShape::Stairs) {
                return Some(RayHit {
                    pos,
                    face,
                    block,
                    distance: distance as f32,
                });
            }
            if let Some((distance, face)) = shape
                .boxes()
                .iter()
                .filter_map(|bounds| intersect_bounds(*bounds, origin - pos.as_vec3(), dir))
                .filter(|(d, _)| *d < reach)
                .min_by(|a, b| a.0.total_cmp(&b.0))
            {
                return Some(RayHit {
                    pos,
                    face,
                    block,
                    distance,
                });
            }
        }
        let axis = if next[0] <= next[1] && next[0] <= next[2] {
            0
        } else if next[1] <= next[2] {
            1
        } else {
            2
        };
        let positive = dir[axis] > 0.0;
        cell[axis] = cell[axis].checked_add(if positive { 1 } else { -1 })?;
        face = if positive {
            NEGATIVE[axis]
        } else {
            POSITIVE[axis]
        };
        distance = next[axis];
        next[axis] += delta[axis];
    }
    None
}

#[derive(Clone, Copy, Debug)]
pub struct CollisionResult {
    pub position: Vec3,
    pub velocity: Vec3,
    pub grounded: bool,
    pub hit_ceiling: bool,
    pub hit_wall: bool,
}

pub fn collides_with_world(bounds: Aabb, mut get: impl FnMut(BlockPos) -> BlockId) -> bool {
    let min = BlockPos::from_point(bounds.min);
    let max = BlockPos::from_point(bounds.max);
    for y in min.y..=max.y {
        for z in min.z..=max.z {
            for x in min.x..=max.x {
                let p = BlockPos::new(x, y, z);
                let def = get(p).def();
                if def.is_solid
                    && def
                        .render_shape
                        .boxes()
                        .iter()
                        .any(|b| bounds.overlaps(b.translated(p.as_vec3())))
                {
                    return true;
                }
            }
        }
    }
    false
}

/// Resolve Y, X, Z in order. Substeps keep thin surfaces from being skipped
/// when a frame stalls. Binary search is only needed on a colliding substep.
pub fn move_and_collide(
    bounds: Aabb,
    velocity: Vec3,
    dt: f32,
    mut get: impl FnMut(BlockPos) -> BlockId,
) -> CollisionResult {
    const EPSILON: f32 = 0.001;
    let mut result = CollisionResult {
        position: bounds.center(),
        velocity,
        grounded: false,
        hit_ceiling: false,
        hit_wall: false,
    };
    let movement = velocity * dt;
    if !movement.is_finite() || dt <= 0.0 {
        return result;
    }
    for axis in [1, 0, 2] {
        let mut remaining = movement[axis];
        while remaining.abs() > EPSILON {
            let step = remaining.clamp(-0.5, 0.5);
            let mut target = result.position;
            target[axis] += step;
            if !collides_with_world(Aabb::from_center_size(target, bounds.size()), &mut get) {
                // Subtracting 0.5 may stop making progress at f32 extremes.
                if target[axis] == result.position[axis] || remaining == remaining - step {
                    break;
                }
                result.position = target;
                remaining -= step;
                continue;
            }
            let mut near = result.position[axis];
            let mut far = target[axis];
            for _ in 0..16 {
                if (far - near).abs() <= EPSILON {
                    break;
                }
                target[axis] = (far + near) * 0.5;
                if collides_with_world(Aabb::from_center_size(target, bounds.size()), &mut get) {
                    far = target[axis];
                } else {
                    near = target[axis];
                }
            }
            result.position[axis] = near - step.signum() * EPSILON;
            result.velocity[axis] = 0.0;
            if axis == 1 {
                result.grounded = step < 0.0;
                result.hit_ceiling = step > 0.0;
            } else {
                result.hit_wall = true;
            }
            break;
        }
    }
    result
}

pub fn is_on_ground(bounds: Aabb, get: impl FnMut(BlockPos) -> BlockId) -> bool {
    let probe = Aabb {
        min: bounds.min + Vec3::new(0.01, -0.05, 0.01),
        max: Vec3::new(bounds.max.x - 0.01, bounds.min.y, bounds.max.z - 0.01),
    };
    collides_with_world(probe, get)
}

pub fn ground_level(x: f32, z: f32, get: impl FnMut(BlockPos) -> BlockId) -> i32 {
    ground_level_in(WorldBounds::Legacy, x, z, get)
}

pub fn ground_level_in(
    bounds: WorldBounds,
    x: f32,
    z: f32,
    mut get: impl FnMut(BlockPos) -> BlockId,
) -> i32 {
    (bounds.min_y()..bounds.max_y_exclusive())
        .rev()
        .find(|&y| {
            get(BlockPos::new(x.floor() as i32, y, z.floor() as i32))
                .def()
                .is_solid
        })
        .map_or(bounds.min_y(), |y| y + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ray_handles_parallel_and_boundary_origin() {
        for (origin, direction, hit) in [
            (Vec3::new(-1., 0.5, 0.5), Vec3::X, true),
            (Vec3::new(0., 0.5, 0.5), Vec3::X, true),
            (Vec3::new(1., 0.5, 0.5), Vec3::X, true),
            (Vec3::new(0.5, 2., 0.5), Vec3::X, false),
            (Vec3::new(0.5, 0.5, -4.), Vec3::Z, true),
            (Vec3::new(0.5, 0.5, 4.), Vec3::NEG_Z, true),
            (Vec3::splat(2.), Vec3::Y, false),
        ] {
            assert_eq!(Aabb::UNIT.intersect_ray(origin, direction).is_some(), hit);
        }
    }

    #[test]
    fn target_ignores_water_and_limits_reach() {
        fn sample(p: BlockPos) -> BlockId {
            match p.x {
                -3 => BlockId::STONE,
                -2 => BlockId::WATER,
                _ => BlockId::AIR,
            }
        }
        let hit = raycast(Vec3::ZERO, Vec3::NEG_X, 2.5, sample).unwrap();
        assert_eq!(hit.pos, BlockPos::new(-3, 0, 0));
        assert_eq!(hit.face, Face::East);
        assert_eq!(hit.distance, 2.);
        assert!(raycast(Vec3::ZERO, Vec3::NEG_X, 1.999, sample).is_none());
        assert!(raycast(Vec3::ZERO, Vec3::ZERO, 4., sample).is_none());
        assert!(raycast(Vec3::ZERO, Vec3::NAN, 4., sample).is_none());
        assert!(raycast(Vec3::ZERO, Vec3::X, f32::INFINITY, sample).is_none());
    }

    #[test]
    fn slab_collision_and_selection_follow_visible_bounds() {
        let terrain = |p: BlockPos| {
            if p.y == 0 {
                BlockId::STONE_SLAB
            } else {
                BlockId::AIR
            }
        };
        assert!(raycast(Vec3::new(0., 0.8, 0.), Vec3::X, 5., terrain).is_none());
        let hit = raycast(Vec3::new(0., 2., 0.), Vec3::NEG_Y, 5., terrain).unwrap();
        assert_eq!((hit.distance, hit.face), (1.5, Face::Top));
        let size = Vec3::new(0.6, 1.8, 0.6);
        let bounds = Aabb::from_center_size(Vec3::new(0., 3., 0.), size);
        let result = move_and_collide(bounds, Vec3::new(2., -30., 0.), 0.5, terrain);
        assert!(result.grounded && !result.hit_wall);
        assert_eq!(result.velocity.y, 0.);
        assert!((result.position.y - 1.4).abs() < 0.003);
        assert!(is_on_ground(
            Aabb::from_center_size(result.position, size),
            terrain
        ));
    }

    #[test]
    fn independent_axes_slide_along_walls_and_stop_at_ceiling() {
        let terrain = |p: BlockPos| {
            if p.x == 1 || p.y == 3 {
                BlockId::STONE
            } else {
                BlockId::AIR
            }
        };
        let bounds = Aabb::from_center_size(Vec3::new(0., 1., 0.), Vec3::ONE);
        let result = move_and_collide(bounds, Vec3::new(5., 6., 1.), 1., terrain);
        assert!(result.hit_wall && result.hit_ceiling && !result.grounded);
        assert_eq!(result.velocity, Vec3::Z);
        assert_eq!(result.position.z, 1.);
        assert_eq!(ground_level(0., 0., terrain), 4);
    }
}

use crate::{Controls, Event, TICK, Terrain};
use glam::Vec3;
use std::f32::consts::{FRAC_PI_2, TAU};
use zc_voxel::{Aabb, BlockId, BlockPos, Face, RayHit, move_and_collide, raycast};

pub const GRAVITY: f32 = 32.;
pub const TERMINAL_SPEED: f32 = 78.4;
pub const REACH: f32 = 5.;
const EYE: Vec3 = Vec3::new(0., 1.62, 0.);
const CENTER: Vec3 = Vec3::new(0., 0.9, 0.);
const SIZE: Vec3 = Vec3::new(0.6, 1.8, 0.6);
const WALK_SPEED: f32 = 4.317;
const FLIGHT_SPEED: f32 = 10.;
const GROUND_SPRINT_FACTOR: f32 = 1.3;
const FLIGHT_SPRINT_FACTOR: f32 = 5.;
// Two footfalls per full cycle of the walking sway.
pub(super) const STRIDE_PHASE: f32 = 1.8;

fn ankle(feet: Vec3) -> BlockPos {
    BlockPos::from_point(feet + Vec3::Y * 0.04)
}

// Both generators leave water above aquatic decorations, including stacked
// kelp. Follow the column so the same plants placed on land stay dry.
fn water_at(mut pos: BlockPos, block: impl Fn(BlockPos) -> Option<BlockId>) -> Option<bool> {
    // The callback returns air outside its world's vertical profile.
    while zc_voxel::WorldBounds::Tall.contains(pos.y) {
        match block(pos)? {
            BlockId::WATER => return Some(true),
            plant if plant.is_aquatic_plant() => pos = pos.neighbor(Face::Top),
            _ => return Some(false),
        }
    }
    Some(false)
}

#[derive(Clone, Debug)]
pub struct Player {
    /// World coordinates of the player's feet.
    pub position: Vec3,
    previous: Vec3,
    pub velocity: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub grounded: bool,
    pub flying: bool,
    pub creative: bool,
    pub noclip: bool,
    last_jump: Option<u64>,
    stride: f32,
}

impl Player {
    pub fn new(feet: Vec3) -> Self {
        Self {
            position: feet,
            previous: feet,
            velocity: Vec3::ZERO,
            yaw: -FRAC_PI_2,
            pitch: -35_f32.to_radians(),
            grounded: false,
            flying: true,
            creative: true,
            noclip: false,
            last_jump: None,
            stride: 0.,
        }
    }

    pub fn bounds(&self) -> Aabb {
        Aabb::from_center_size(self.position + CENTER, SIZE)
    }
    pub fn eye(&self) -> Vec3 {
        self.position + EYE
    }
    pub fn interpolated_eye(&self, fraction: f32) -> Vec3 {
        self.previous.lerp(self.position, fraction.clamp(0., 1.)) + EYE
    }
    pub(super) fn hold_pose(&mut self) {
        // Continuing to interpolate the last movement on every stationary
        // tick would make the camera bounce under a translucent overlay.
        self.previous = self.position;
        self.last_jump = None;
    }
    pub fn forward(&self) -> Vec3 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        Vec3::new(cy * cp, sp, sy * cp)
    }
    pub fn teleport(&mut self, feet: Vec3) {
        if feet.is_finite() {
            self.position = feet;
            self.previous = feet;
            self.velocity = Vec3::ZERO;
            self.grounded = false;
            self.stride = 0.;
        }
    }
    pub fn set_creative(&mut self, creative: bool) {
        self.creative = creative;
        self.set_flying(creative);
        self.last_jump = None;
    }
    pub fn set_flying(&mut self, flying: bool) {
        self.stride = 0.;
        self.flying = self.creative && flying;
        self.noclip &= self.flying;
        self.velocity = Vec3::ZERO;
    }
    /// One rescue flight over a void or deep ocean. This grants no creative
    /// controls; after landing, normal flight restrictions apply again.
    pub fn rescue_in_flight(&mut self, feet: Vec3) {
        self.teleport(feet);
        self.last_jump = None;
        self.noclip = false;
        self.flying = true;
    }
    pub(super) fn jump_pressed(&mut self, tick: u64) {
        if self.creative || self.flying {
            if self
                .last_jump
                .is_some_and(|last| tick.saturating_sub(last) < 18)
            {
                self.set_flying(!self.flying);
                self.last_jump = None;
            } else {
                self.last_jump = Some(tick);
            }
        }
    }

    pub(super) fn step(&mut self, world: &impl Terrain, controls: Controls) {
        self.previous = self.position;
        self.yaw = (self.yaw + controls.look.x).rem_euclid(TAU);
        let limit = 89_f32.to_radians();
        self.pitch = (self.pitch - controls.look.y).clamp(-limit, limit);

        let (sy, cy) = self.yaw.sin_cos();
        let movement = controls.movement.clamp_length_max(1.);
        let direction = Vec3::new(cy, 0., sy) * movement.y + Vec3::new(-sy, 0., cy) * movement.x;
        if self.flying {
            self.velocity = direction * FLIGHT_SPEED;
            if controls.jump {
                self.velocity.y = FLIGHT_SPEED;
            } else if controls.crouch {
                self.velocity.y = -FLIGHT_SPEED;
            }
            if controls.sprint {
                self.velocity *= FLIGHT_SPRINT_FACTOR;
            }
        } else {
            let speed = if controls.sprint && !controls.crouch {
                WALK_SPEED * GROUND_SPRINT_FACTOR
            } else {
                WALK_SPEED
            };
            let horizontal = direction * speed;
            self.velocity.x = horizontal.x;
            self.velocity.z = horizontal.z;
            self.velocity.y = if self.grounded && controls.jump {
                8.5
            } else {
                (self.velocity.y - GRAVITY * TICK as f32).max(-TERMINAL_SPEED)
            };
        }

        if self.noclip && self.flying {
            self.position += self.velocity * TICK as f32;
            self.grounded = false;
            return;
        }
        let result = move_and_collide(self.bounds(), self.velocity, TICK as f32, |p| {
            // A worker can finish between ticks. Hold the player at a missing
            // chunk edge instead of letting them fall through unloaded terrain.
            world.block(p).unwrap_or(BlockId::STONE)
        });
        self.position = result.position - CENTER;
        self.velocity = result.velocity;
        self.grounded = !self.flying && result.grounded;
    }

    pub fn ankles_in_water(&self, block: impl Fn(BlockPos) -> Option<BlockId>) -> Option<bool> {
        water_at(ankle(self.position), block)
    }

    /// Sample both ends of this resolved step in the same terrain. Loading a
    /// chunk, teleporting or editing water under stationary feet isn't a splash.
    pub(super) fn contact(&mut self, world: &impl Terrain, was_grounded: bool) -> Option<Event> {
        let from = ankle(self.previous);
        let to = ankle(self.position);
        let wet = water_at(to, |p| world.block(p));
        if from != to
            && let (Some(old), Some(entered)) = (water_at(from, |p| world.block(p)), wet)
            && old != entered
        {
            self.stride = 0.;
            return Some(Event::Water { entered });
        }
        if !self.grounded || wet == Some(true) {
            self.stride = 0.;
            return None;
        }
        if was_grounded {
            // A blocked axis can oscillate by the solver's separation epsilon.
            // Count actual travel along the wall, never that correction.
            let mut travel = (self.position - self.previous).with_y(0.);
            if self.velocity.x == 0. {
                travel.x = 0.;
            }
            if self.velocity.z == 0. {
                travel.z = 0.;
            }
            if travel == Vec3::ZERO {
                return None;
            }
            self.stride += travel.length() * STRIDE_PHASE;
            if self.stride < std::f32::consts::PI {
                return None;
            }
            self.stride -= std::f32::consts::PI;
        } else {
            self.stride = 0.;
        }
        self.support(world).map(if was_grounded {
            Event::Footstep
        } else {
            Event::Landed
        })
    }

    fn support(&self, world: &impl Terrain) -> Option<BlockId> {
        // Prefer the centre, then the other cells under this sub-block footprint.
        // A solid cell may only contain a lower slab or the low side of a stair.
        let probe = Aabb::from_center_size(self.position - Vec3::Y * 0.02, SIZE.with_y(0.04));
        let r = SIZE.x * 0.5;
        [(0., 0.), (r, r), (-r, r), (r, -r), (-r, -r)]
            .into_iter()
            .find_map(|(x, z)| {
                let pos = BlockPos::from_point(self.position + Vec3::new(x, -0.04, z));
                let id = world.block(pos)?;
                let def = id.def();
                (def.is_solid
                    && def
                        .render_shape
                        .boxes()
                        .iter()
                        .any(|b| probe.overlaps(b.translated(pos.as_vec3()))))
                .then_some(id)
            })
    }

    pub fn target(&self, world: &impl Terrain) -> Option<RayHit> {
        raycast(self.eye(), self.forward(), REACH, |p| {
            if !world.world_bounds().contains(p.y) {
                Some(BlockId::AIR)
            } else {
                world.block(p)
            }
        })
    }

    pub fn can_place(&self, world: &impl Terrain, pos: BlockPos) -> bool {
        world.world_bounds().contains(pos.y)
            && world
                .block(pos)
                .is_some_and(|old| old == BlockId::AIR || old.def().is_fluid)
            && !self
                .bounds()
                .intersects(Aabb::UNIT.translated(pos.as_vec3()))
    }
}

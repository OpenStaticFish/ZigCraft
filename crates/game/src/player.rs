use crate::{Controls, TICK, Terrain};
use glam::Vec3;
use std::f32::consts::{FRAC_PI_2, TAU};
use zc_voxel::{Aabb, BlockId, BlockPos, RayHit, move_and_collide, raycast};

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
        }
    }
    pub fn set_creative(&mut self, creative: bool) {
        self.creative = creative;
        self.set_flying(creative);
        self.last_jump = None;
    }
    pub fn set_flying(&mut self, flying: bool) {
        self.flying = self.creative && flying;
        self.noclip &= self.flying;
        self.velocity = Vec3::ZERO;
    }
    pub(super) fn jump_pressed(&mut self, tick: u64) {
        if self.creative {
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

    pub fn target(&self, world: &impl Terrain) -> Option<RayHit> {
        raycast(self.eye(), self.forward(), REACH, |p| {
            if p.local().is_none() {
                Some(BlockId::AIR)
            } else {
                world.block(p)
            }
        })
    }

    pub fn can_place(&self, world: &impl Terrain, pos: BlockPos) -> bool {
        pos.local().is_some()
            && world
                .block(pos)
                .is_some_and(|old| old == BlockId::AIR || old.def().is_fluid)
            && !self
                .bounds()
                .intersects(Aabb::UNIT.translated(pos.as_vec3()))
    }
}

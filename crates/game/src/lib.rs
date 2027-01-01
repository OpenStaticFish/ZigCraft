//! Fixed-step game rules. The host supplies block access, elapsed time and
//! player intent. No input device, GPU or wall clock participates in a tick.
#![forbid(unsafe_code)]

pub mod actors;
mod inventory;
mod motion;
mod player;
pub mod scenes;

pub use inventory::{HOTBAR, Inventory, SLOTS, STACK_SIZE, Stack};
pub use player::{Player, REACH};

use actors::Actors;
use glam::{Vec2, Vec3};
use serde::{Deserialize, Serialize};
use zc_environment::{
    Environment,
    weather::{Climate, WeatherProfile},
};
use zc_voxel::{BlockId, BlockPos, ChunkPos, RayHit};

pub const TICK: f64 = 1. / 60.;
const MAX_STEPS: u32 = 8;

pub enum FallRecovery {
    Ground(Vec3),
    Hover(Vec3),
}

/// A replay, a miniature test level and a streaming world use the same rules.
/// Absence is distinct from air at the streaming boundary.
pub trait Terrain {
    fn world_bounds(&self) -> zc_voxel::WorldBounds {
        zc_voxel::WorldBounds::Legacy
    }
    /// A single read distinguishes unavailable terrain from known air.
    fn block(&self, pos: BlockPos) -> Option<BlockId>;
    fn edit(&mut self, pos: BlockPos, block: BlockId) -> anyhow::Result<bool>;

    /// Query only resident terrain. Worlds without a fall limit keep their
    /// existing behavior.
    fn fall_recovery(&self, _x: i32, _z: i32) -> Option<FallRecovery> {
        None
    }

    /// Column climate is independent of vertical position and resident
    /// chunks. A level without a climate model can use the session's input.
    fn climate(&self, _x: i32, _z: i32) -> Option<Climate> {
        None
    }
}

#[derive(Debug, Default, Copy, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Controls {
    /// Right and forward in the player's horizontal plane.
    pub movement: Vec2,
    /// Yaw and downward pitch deltas in radians, integrated once per frame.
    pub look: Vec2,
    pub jump: bool,
    pub crouch: bool,
    pub sprint: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Command {
    Jump,
    ToggleCreative,
    ToggleFlight,
    ToggleNoclip,
    ToggleClock,
    Select(usize),
    Scroll(i32),
    Swap(usize, usize),
    Break,
    Place,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Edited {
        pos: BlockPos,
        before: BlockId,
        after: BlockId,
    },
    Landed(BlockId),
    Footstep(BlockId),
    Water {
        entered: bool,
    },
}

/// Frames feed commands to a FIFO until simulation time advances. Held inputs
/// persist across catch-up steps. Mouse motion and button edges never repeat.
#[derive(Clone, Default, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Input {
    pub controls: Controls,
    pub commands: Vec<Command>,
}

pub struct Session {
    pub player: Player,
    pub inventory: Inventory,
    pub actors: Actors,
    pub environment: Environment,
    pub target: Option<RayHit>,
    pub ticks: u64,
    hand: motion::Hand,
    presented_item: (usize, BlockId),
    interrupted: bool,
    climate_column: Option<(i32, i32)>,
    accumulator: f64,
    pending: Input,
    events: Vec<Event>,
}

impl Session {
    pub fn new(seed: u64, feet: Vec3, profile: WeatherProfile) -> Self {
        let inventory = Inventory::default();
        Self {
            player: Player::new(feet),
            presented_item: (inventory.selected(), inventory.held().block),
            inventory,
            interrupted: false,
            actors: Actors::default(),
            environment: Environment::new(seed, profile),
            target: None,
            ticks: 0,
            hand: Default::default(),
            climate_column: None,
            accumulator: 0.,
            pending: Input::default(),
            events: Vec::new(),
        }
    }

    pub fn center(&self) -> ChunkPos {
        BlockPos::from_point(self.player.position).chunk()
    }

    pub fn eye(&self) -> Vec3 {
        self.player.interpolated_eye(self.fraction())
    }

    /// Continuous simulation time, independent of the settable day clock.
    pub fn elapsed_seconds(&self) -> f64 {
        self.ticks as f64 * TICK + self.accumulator
    }

    fn fraction(&self) -> f32 {
        (self.accumulator / TICK) as f32
    }

    pub fn visible_actors(&self) -> Vec<(actors::Transform, actors::Appearance)> {
        self.actors.sample(self.fraction())
    }

    /// Screen displacement, depth displacement and roll in radians.
    pub fn hand_pose(&self) -> glam::Vec4 {
        // A backpack change can be visible before the first resumed tick.
        if self.inventory.held().is_empty() {
            return glam::Vec4::ZERO;
        }
        if self.hand_item() != self.presented_item {
            return motion::EQUIP_START;
        }
        self.hand.sample(self.fraction())
    }

    /// Count successful edits without consuming their feedback events.
    pub fn pending_edits(&self) -> usize {
        self.events
            .iter()
            .filter(|event| matches!(event, Event::Edited { .. }))
            .count()
    }

    pub fn drain_events(&mut self) -> impl Iterator<Item = Event> + '_ {
        self.events.drain(..)
    }

    /// A pause, menu or focus change cancels unconsumed pointer input.
    pub fn release_input(&mut self) {
        self.pending = Input::default();
        self.hand = Default::default();
        self.actors.reset_motion();
    }

    /// An unfocused but visible window can keep simulating. Discard pending
    /// input throughout the interruption, but snap motion only on entry.
    pub fn set_input_interrupted(&mut self, interrupted: bool) {
        if interrupted && !self.interrupted {
            self.release_input();
        }
        self.interrupted = interrupted;
    }

    pub fn toggle_creative(&mut self) {
        self.player.set_creative(!self.player.creative);
    }

    pub fn toggle_clock(&mut self) {
        self.environment.clock.frozen ^= true;
    }

    /// Refresh after movement, including scripted teleports. A long frame
    /// can contain several simulation steps crossing different columns.
    pub fn refresh_climate(&mut self, terrain: &impl Terrain) {
        if !self.environment.profile.dynamic {
            self.climate_column = None;
            return;
        }
        let BlockPos { x, z, .. } = BlockPos::from_point(self.player.position);
        // A streaming miss keeps the last known climate. Retry the same
        // position on the next tick, including after a stationary teleport.
        if self.climate_column != Some((x, z))
            && let Some(climate) = terrain.climate(x, z)
        {
            self.environment.climate = climate;
            self.climate_column = Some((x, z));
        }
    }

    pub fn advance(
        &mut self,
        terrain: &mut impl Terrain,
        elapsed: f64,
        input: Input,
    ) -> anyhow::Result<u32> {
        if self.interrupted {
            // Entry cleared the FIFO. Keep simulating with neutral controls
            // even if a caller submits fresh commands while blocked.
            return self.advance_ticks(terrain, elapsed, true);
        }
        let previous = self.pending.controls.look;
        self.pending.controls = input.controls;
        if !self.pending.controls.movement.is_finite() {
            self.pending.controls.movement = Vec2::ZERO;
        }
        self.pending.controls.look = previous
            + if input.controls.look.is_finite() {
                input.controls.look
            } else {
                Vec2::ZERO
            };
        self.pending.commands.extend(input.commands);
        self.advance_ticks(terrain, elapsed, true)
    }

    /// Inventory and map capture the player's controls. The rest of the
    /// simulation keeps the same clock, including fractional ticks.
    pub fn advance_without_player(
        &mut self,
        terrain: &mut impl Terrain,
        elapsed: f64,
    ) -> anyhow::Result<u32> {
        // Actor time continues under overlays, including sub-tick frames.
        self.pending = Input::default();
        self.hand = Default::default();
        self.player.hold_pose();
        self.advance_ticks(terrain, elapsed, false)
    }

    fn advance_ticks(
        &mut self,
        terrain: &mut impl Terrain,
        elapsed: f64,
        player_active: bool,
    ) -> anyhow::Result<u32> {
        if elapsed.is_finite() {
            self.accumulator += elapsed.clamp(0., TICK * f64::from(MAX_STEPS));
        }
        let mut steps = 0;
        while self.accumulator + 1e-12 >= TICK && steps < MAX_STEPS {
            self.accumulator = (self.accumulator - TICK).max(0.);
            if player_active {
                self.tick_player(terrain)?;
                self.recover_fall(terrain);
            }
            self.actors.step(terrain);
            self.refresh_climate(terrain);
            self.environment.advance(TICK);
            self.ticks += 1;
            steps += 1;
        }
        Ok(steps)
    }

    /// Apply the same recovery on reopen and at each fixed tick, before the
    /// next movement or climate sample can use the out-of-world position.
    pub fn recover_fall(&mut self, terrain: &impl Terrain) {
        if self.player.flying || self.player.position.y >= terrain.world_bounds().min_y() as f32 {
            return;
        }
        let BlockPos { x, z, .. } = BlockPos::from_point(self.player.position);
        match terrain.fall_recovery(x, z) {
            Some(FallRecovery::Ground(feet)) => self.player.teleport(feet),
            Some(FallRecovery::Hover(feet)) => self.player.rescue_in_flight(feet),
            None => return,
        }
        self.target = None;
    }

    fn tick_player(&mut self, terrain: &mut impl Terrain) -> anyhow::Result<()> {
        let mut controls = self.pending.controls;
        self.pending.controls.look = Vec2::ZERO;
        let commands = std::mem::take(&mut self.pending.commands);
        for command in &commands {
            match command {
                Command::Jump => {
                    controls.jump = true;
                    self.player.jump_pressed(self.ticks);
                }
                Command::ToggleCreative => self.toggle_creative(),
                Command::ToggleFlight => self.player.set_flying(!self.player.flying),
                Command::ToggleNoclip if self.player.flying && self.player.creative => {
                    self.player.noclip ^= true
                }
                Command::ToggleClock => self.toggle_clock(),
                _ => {}
            }
        }
        let grounded = self.player.grounded;
        self.player.step(terrain, controls);
        if let Some(event) = self.player.contact(terrain, grounded) {
            self.events.push(event);
        }
        self.target = self.player.target(terrain);
        let mut action = None;
        for command in commands {
            match command {
                Command::Select(idx) => self.inventory.select(idx),
                Command::Scroll(delta) => self.inventory.scroll(delta),
                Command::Swap(a, b) => self.inventory.swap(a, b),
                Command::Break | Command::Place => {
                    let breaking = command == Command::Break;
                    let contact = match self.target {
                        Some(hit) => self.interact(terrain, hit, breaking)?,
                        None => false,
                    };
                    action = Some((self.hand_item(), motion::Action { breaking, contact }));
                }
                _ => {}
            }
        }
        let held = self.hand_item();
        self.hand.step(
            &self.player,
            !grounded && self.player.grounded,
            held != self.presented_item,
            action.filter(|(item, _)| *item == held).map(|(_, a)| a),
            self.inventory.held().is_empty(),
        );
        self.presented_item = held;
        Ok(())
    }

    fn hand_item(&self) -> (usize, BlockId) {
        (self.inventory.selected(), self.inventory.held().block)
    }

    fn interact(
        &mut self,
        terrain: &mut impl Terrain,
        hit: RayHit,
        breaking: bool,
    ) -> anyhow::Result<bool> {
        let (pos, after) = if breaking {
            (hit.pos, BlockId::AIR)
        } else {
            let slot = self.inventory.held();
            let pos = hit.pos.neighbor(hit.face);
            if slot.is_empty() || !self.player.can_place(terrain, pos) {
                return Ok(false);
            }
            (pos, slot.block)
        };
        let Some(before) = terrain.block(pos) else {
            return Ok(false);
        };
        // Both legacy game modes provide unlimited blocks. Consumption belongs
        // here if survival rules are added, after a successful mutation.
        let edited = terrain.edit(pos, after)?;
        if edited {
            self.events.push(Event::Edited { pos, before, after });
            self.target = self.player.target(terrain);
        }
        Ok(edited)
    }
}

#[cfg(test)]
mod tests;

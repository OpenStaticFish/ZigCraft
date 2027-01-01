use super::{
    Error, MeshChange, Resident, Result, Revision, Ticket, World, WorldStats,
    jobs::{Completed, DIRECTIONS, MeshInputs, Output, Task, Work},
};
use glam::Vec2;
use std::collections::BTreeSet;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use zc_voxel::ChunkPos;
use zc_world_store::SaveWorker;

impl World {
    fn base_bytes(&self) -> usize {
        let climate = self
            .generator
            .continents()
            .map_or(0, |_| size_of::<zc_worldgen::continents::ClimateColumns>());
        self.bounds().volume() * 3 + 8192 + climate
    }
}

fn disk_count(radius: i32) -> usize {
    let r = i64::from(radius);
    (-r..=r)
        .map(|z| (r * r - z * z).isqrt() as usize * 2 + 1)
        .sum()
}

/// Fit before building the target list. A disk of radius r always contains
/// at least r² chunks, so even i32::MAX never drives the search or a loop
/// over coordinates. The upper bound depends only on the memory budget.
fn fit_disk(requested: i32, capacity: usize) -> i32 {
    let mut low = 0;
    let mut high = requested.min(capacity.isqrt().min(i32::MAX as usize) as i32);
    if disk_count(high) <= capacity {
        return high;
    }
    while low < high {
        let mid = low + (high - low + 1) / 2;
        if disk_count(mid) <= capacity {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    low
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Plan {
    Square(i32),
    Disk(i32),
    Arrival(i32, Vec2),
}

impl Plan {
    fn radius(self) -> i32 {
        match self {
            Self::Square(r) | Self::Disk(r) | Self::Arrival(r, _) => r,
        }
    }

    fn contains(self, dx: i32, dz: i32) -> bool {
        let d2 = i64::from(dx).pow(2) + i64::from(dz).pow(2);
        match self {
            Self::Square(_) => true,
            Self::Disk(r) => d2 <= i64::from(r).pow(2),
            Self::Arrival(r, forward) => {
                let offset = Vec2::new(dx as f32, dz as f32);
                d2 <= i64::from(r).pow(2)
                    && (d2 <= 2
                        || (forward.dot(offset) > 0. && forward.perp_dot(offset).abs() <= 1.5))
            }
        }
    }
}

fn distance(a: ChunkPos, b: ChunkPos) -> i64 {
    let x = i64::from(a.x) - i64::from(b.x);
    let z = i64::from(a.z) - i64::from(b.z);
    x * x + z * z
}

fn valid(pos: ChunkPos) -> bool {
    // Reserve one neighboring cell around every resident for light queries.
    [pos.x, pos.z]
        .into_iter()
        .all(|v| v > i32::MIN / 16 && v < i32::MAX / 16)
}

impl World {
    /// May be smaller than the player's preference if this session is
    /// constrained by its resident CPU memory budget.
    pub fn active_render_distance(&self) -> i32 {
        self.plan.map_or(self.config.render_distance, Plan::radius)
    }

    /// Horizontal clearance to the retained plan, even when streaming is
    /// paused or the interpolated camera trails the simulation by a chunk.
    pub fn stream_edge_distance(&self, eye: Vec2) -> f32 {
        let (Some(center), Some(plan)) = (self.center, self.plan) else {
            return 1.;
        };
        let (x, z) = center.origin();
        let offset = eye - Vec2::new(x as f32, z as f32) - Vec2::splat(8.);
        let radius = plan.radius();
        let edge = radius as f32 * 16. + 8.;
        let mut closest = (edge - offset.abs().max_element()).max(0.).powi(2);
        match plan {
            Plan::Square(_) => {}
            Plan::Disk(_) | Plan::Arrival(0..=1, _) => {
                // Reflect into one quadrant. Only the first excluded Z
                // for each included X can be the nearest missing chunk.
                for x in 0..=radius {
                    let z = (i64::from(radius).pow(2) - i64::from(x).pow(2)).isqrt() + 1;
                    let delta =
                        Vec2::new(x as f32, z as f32) * 16. - offset.abs() - Vec2::splat(8.);
                    closest = closest.min(delta.max(Vec2::ZERO).length_squared());
                }
            }
            Plan::Arrival(_, _) => {
                // The directional preload only guarantees the central 3x3.
                closest = closest.min((24. - offset.abs().max_element()).max(0.).powi(2));
            }
        }
        closest.sqrt().max(1.)
    }

    fn budgeted_radius(&self) -> i32 {
        // Use measured mesh storage after the initial spawn square.
        // A cold world starts with room for 4096 vertices per chunk.
        let average = self
            .mesh_bytes
            .checked_div(self.chunks.len())
            .unwrap_or(4096 * size_of::<zc_meshing::Vertex>());
        // Recomputable atlas plans may use spare room but cannot determine
        // the persistent terrain radius after browsing a distant map.
        let available = self
            .config
            .memory_budget_bytes
            .saturating_sub(self.edits.bytes());
        let per_chunk = self.base_bytes().saturating_add(average);
        let radius = fit_disk(self.config.render_distance, available / per_chunk);
        self.trim_plans(self.edits.bytes() + disk_count(radius) * per_chunk);
        radius
    }

    fn plan_disk(&mut self, center: ChunkPos) -> Result<()> {
        let radius = match self.plan {
            Some(Plan::Disk(active)) => active,
            _ => self.budgeted_radius(),
        };
        self.plan(center, Plan::Disk(radius))
    }

    /// Replan at a lower radius when detailed terrain costs more than the
    /// startup estimate. Hysteresis prevents repeated eviction and generation
    /// of the same outer ring. An explicit settings change resets the limit.
    fn shrink(&mut self) -> Result<()> {
        let (Some(Plan::Disk(radius)), Some(center)) = (self.plan, self.center) else {
            return Err(Error::Capacity);
        };
        if radius == 0 {
            if self.chunks.values().any(|c| c.save_failed) {
                return Err(Error::Unsaved);
            }
            return Err(Error::Capacity);
        }
        let smaller = radius - (radius / 8).max(1);
        tracing::warn!(
            radius,
            smaller,
            "reducing streaming distance to fit the memory budget"
        );
        self.plan(center, Plan::Disk(smaller))
    }

    /// Release the outer ring under memory pressure from an external
    /// consumer. Dirty chunks retain their usual save and eviction barriers.
    /// Fixed-size fixture loads must instead report a capacity error.
    pub fn relieve_memory_pressure(&mut self) -> Result<()> {
        self.shrink()?;
        if let Some(atlas) = self.generator.continents() {
            atlas.clear_plans();
        }
        self.evict(usize::MAX);
        Ok(())
    }

    fn can_reclaim(&self) -> bool {
        self.chunks
            .iter()
            .any(|(p, c)| !self.wanted.contains(p) && !c.save_failed)
    }

    fn plan(&mut self, center: ChunkPos, plan: Plan) -> Result<()> {
        if self.center == Some(center) && self.plan == Some(plan) {
            return Ok(());
        }
        if !valid(center) {
            return Err(Error::Coordinate);
        }
        let radius = plan.radius();
        if radius < 0 {
            return Err(Error::Coordinate);
        }
        let capacity = self.config.memory_budget_bytes / self.base_bytes();
        if capacity == 0 || radius as usize > capacity.isqrt() {
            return Err(Error::Capacity);
        }
        let mut targets = Vec::new();
        for dz in -radius..=radius {
            for dx in -radius..=radius {
                let Some(pos) = center.checked_offset(dx, dz) else {
                    continue;
                };
                if !valid(pos) || !plan.contains(dx, dz) {
                    continue;
                }
                targets.push(pos);
                if targets.len() > capacity {
                    return Err(Error::Capacity);
                }
            }
        }
        let old = self.center.unwrap_or(center);
        let velocity = ((center.x - old.x).signum(), (center.z - old.z).signum());
        targets.sort_unstable_by_key(|&p| {
            let ahead = (p.x - center.x) * velocity.0 + (p.z - center.z) * velocity.1;
            (distance(p, center), -ahead, p)
        });
        self.wanted.clear();
        self.wanted.extend(targets.iter().copied());
        self.edit_seams.retain_mut(|group| {
            group.retain(|p| self.wanted.contains(p));
            group.len() > 1
        });
        self.targets = targets;
        self.center = Some(center);
        self.plan = Some(plan);
        self.generation_batch = None;
        self.tasks.retain(|pos, ticket| {
            if self.wanted.contains(pos) {
                return true;
            }
            ticket.cancelled.store(true, Ordering::Release);
            false
        });
        Ok(())
    }

    fn inputs(&self, pos: ChunkPos) -> [Option<Revision>; 5] {
        let mut stamps = [None; 5];
        stamps[0] = self.chunks.get(&pos).map(|c| c.revision);
        for (i, (dx, dz)) in DIRECTIONS.into_iter().enumerate() {
            stamps[i + 1] = pos
                .checked_offset(dx, dz)
                .and_then(|p| self.chunks.get(&p))
                .map(|c| c.revision);
        }
        stamps
    }

    fn invalidate_neighbors(&mut self, pos: ChunkPos) {
        for (dx, dz) in DIRECTIONS {
            if let Some(other) = pos
                .checked_offset(dx, dz)
                .and_then(|p| self.chunks.get_mut(&p))
            {
                other.dirty = u32::MAX;
            }
        }
    }

    fn evict(&mut self, limit: usize) {
        let leaving: Vec<_> = self
            .chunks
            .iter()
            .filter(|(pos, c)| !self.wanted.contains(pos) && !c.save_needed && c.saving.is_none())
            .map(|(p, _)| *p)
            .take(limit)
            .collect();
        if leaving.is_empty() {
            return;
        }
        let removed: Vec<_> = leaving
            .iter()
            .map(|p| {
                self.light_queue.discard(*p);
                let entry = self.chunks.remove(p).unwrap();
                if let Some(mesh) = entry.mesh {
                    self.mesh_bytes -= mesh.allocated_bytes() + entry.water.bytes();
                }
                entry.chunk
            })
            .collect();
        self.map_revision += 1;
        self.geometry_revision += 1;
        for source in removed {
            let key = source.pos;
            self.invalidate_neighbors(key);
            self.seams(&source, true);
            if self.published.contains(&key) {
                self.changed.insert(key);
            } else {
                self.changed.remove(&key);
            }
        }
    }

    fn schedule(&mut self) -> Result<()> {
        if self.pool.available() == 0 {
            return Ok(());
        }
        let bytes = self.terrain_bytes();
        let mut loading = self.generating();
        for &pos in &self.targets {
            if self.pool.available() == 0 {
                break;
            }
            if self.tasks.contains_key(&pos) {
                continue;
            }
            let (work, inputs) = if let Some(entry) = self.chunks.get(&pos) {
                if entry.dirty == 0 || !self.light_queue.settled(pos) {
                    continue;
                }
                let neighbors = DIRECTIONS.map(|(dx, dz)| pos.checked_offset(dx, dz).unwrap());
                if neighbors
                    .iter()
                    .any(|p| self.wanted.contains(p) && !self.chunks.contains_key(p))
                {
                    continue;
                }
                let mesh = MeshInputs {
                    center: entry.chunk.clone(),
                    neighbors: neighbors.map(|p| self.chunks.get(&p).map(|c| c.chunk.clone())),
                    previous: entry.mesh.clone(),
                    // Lighting and neighbor revisions cannot change local occupancy.
                    water: (entry.mesh.is_some() && entry.mesh_content == entry.revision.content)
                        .then(|| entry.water.clone()),
                    tiles: self.tiles.clone(),
                    dirty: entry.dirty,
                };
                (Work::Mesh(mesh), Some(self.inputs(pos)))
            } else {
                let required = bytes.saturating_add((loading + 1) * self.base_bytes());
                if required > self.config.memory_budget_bytes {
                    self.trim_plans(required);
                    if self.tasks.is_empty() && !self.can_reclaim() {
                        return Err(Error::Capacity);
                    }
                    break;
                }
                loading += 1;
                if self.generator.continents().is_some() {
                    self.generation_batch.get_or_insert_with(Arc::default);
                }
                (
                    Work::Generate(self.edits.get(pos), self.generation_batch.clone()),
                    None,
                )
            };
            self.serial += 1;
            let cancelled = Arc::new(AtomicBool::new(false));
            self.pool.submit(Task {
                pos,
                token: self.serial,
                cancelled: cancelled.clone(),
                work,
            })?;
            self.tasks.insert(
                pos,
                Ticket {
                    token: self.serial,
                    cancelled,
                    inputs,
                    tile_version: self.tile_version,
                },
            );
        }
        // Mesh work can fill the queue between groups of loads. End the
        // batch only after a scheduling pass has drained the plan.
        if self.tasks.is_empty() {
            self.generation_batch = None;
        }
        self.trim_plans(bytes + loading * self.base_bytes());
        Ok(())
    }

    fn accept(&mut self, done: Completed) -> Result<()> {
        let pos = done.pos;
        if self.tasks.get(&pos).is_none_or(|t| t.token != done.token) {
            self.discarded += 1;
            return Ok(());
        }
        let ticket = self.tasks.remove(&pos).unwrap();
        match done.output? {
            Output::Loaded(loaded) => {
                self.invalidate_neighbors(pos);
                self.seams(&loaded.chunk, false);
                self.chunks.insert(pos, Resident::new(loaded, done.token));
                self.map_revision += 1;
                self.geometry_revision += 1;
            }
            Output::Built(mesh, water) => {
                // Missing neighbors are part of the input. An arrival,
                // eviction, replacement, edit or atlas change discards it.
                if ticket.inputs != Some(self.inputs(pos))
                    || ticket.tile_version != self.tile_version
                {
                    self.discarded += 1;
                    return Ok(());
                }
                let entry = &self.chunks[&pos];
                let current =
                    entry.mesh.as_ref().map_or(0, |m| m.allocated_bytes()) + entry.water.bytes();
                let replacement = mesh.allocated_bytes() + water.bytes();
                let reserved = self
                    .tasks
                    .values()
                    .filter(|task| task.inputs.is_none())
                    .count()
                    * self.base_bytes();
                let required = self.terrain_bytes() - current + replacement + reserved;
                self.trim_plans(required);
                if required > self.config.memory_budget_bytes {
                    if self.can_reclaim() {
                        self.discarded += 1;
                        return Ok(());
                    }
                    return Err(Error::Capacity);
                }
                self.mesh_bytes = self.mesh_bytes - current + replacement;
                let entry = self.chunks.get_mut(&pos).unwrap();
                entry.mesh = Some(mesh);
                entry.water = water;
                entry.mesh_content = entry.revision.content;
                entry.mesh_revision = done.token;
                entry.dirty = 0;
                self.changed.insert(pos);
                self.trace_chunk(pos);
            }
            Output::Cancelled => self.discarded += 1,
        }
        Ok(())
    }

    /// Advance the streaming pipeline without waiting for a worker.
    pub fn tick(&mut self, center: ChunkPos) -> Result<()> {
        if !self.paused {
            self.plan_disk(center)?;
        }
        match self.pump() {
            Err(Error::Capacity) => self.shrink(),
            outcome => outcome,
        }?;
        if !self.entered
            && self
                .chunks
                .get(&center)
                .is_some_and(|entry| entry.mesh.is_some())
        {
            self.entered = true;
        }
        Ok(())
    }

    fn pump(&mut self) -> Result<()> {
        let budget = self.config.integration_budget.max(1);
        self.autosave()?;
        self.evict(budget);
        for _ in 0..budget {
            let Some(done) = self.pool.next(false)? else {
                break;
            };
            self.accept(done)?;
        }
        self.process_light(self.config.lighting_budget.max(1));
        if !self.paused {
            self.schedule()?;
        }
        Ok(())
    }

    /// Blocking boot and fixture path. The same workers, visibility rules and
    /// validation as normal streaming are used, without a per-frame budget.
    pub fn load_square(&mut self, center: ChunkPos, radius: i32) -> Result<()> {
        self.plan(center, Plan::Square(radius))?;
        self.settle_loaded()
    }

    /// Cold arrival after a teleport. Load the nearby collision surface and
    /// a strip toward the horizon. The next regular tick fills in the disk.
    /// Facing straight up or down only needs the immediate neighborhood.
    pub fn load_arrival(&mut self, center: ChunkPos, forward_xz: Vec2) -> Result<()> {
        let direction = forward_xz.normalize_or_zero();
        self.plan(center, Plan::Arrival(self.budgeted_radius(), direction))?;
        self.settle_loaded()
    }

    pub fn settle(&mut self, center: ChunkPos) -> Result<()> {
        self.plan_disk(center)?;
        self.settle_loaded()
    }

    pub fn settle_loaded(&mut self) -> Result<()> {
        loop {
            match self.settle_plan() {
                Err(Error::Capacity) => self.shrink()?,
                Ok(()) => {
                    self.entered = true;
                    return Ok(());
                }
                outcome => return outcome,
            }
        }
    }

    fn settle_plan(&mut self) -> Result<()> {
        if self
            .chunks
            .iter()
            .any(|(pos, c)| !self.wanted.contains(pos) && c.save_needed)
        {
            self.flush()?;
        }
        self.evict(usize::MAX);
        loop {
            self.process_light(usize::MAX);
            self.schedule()?;
            let Some(done) = self.pool.next(true)? else {
                break;
            };
            self.accept(done)?;
            while let Some(done) = self.pool.next(false)? {
                self.accept(done)?;
            }
        }
        if self.unfinished_targets() {
            return Err(Error::Capacity);
        }
        Ok(())
    }

    fn unfinished_targets(&self) -> bool {
        self.targets
            .iter()
            .any(|p| self.chunks.get(p).is_none_or(|c| c.dirty != 0))
    }

    /// Includes mesh publication, but excludes autosaves and map jobs. Check
    /// queues first so the common busy case never walks a large target list.
    pub fn terrain_pending(&self) -> bool {
        !self.changed.is_empty()
            || self.light_queue.len() != 0
            || self.pool.outstanding() != 0
            || self.unfinished_targets()
    }

    pub fn drain_meshes(&mut self) -> Vec<MeshChange> {
        self.drain_meshes_budget(usize::MAX)
    }

    pub(super) fn link_edit(&mut self, a: ChunkPos, b: ChunkPos) {
        // Many light samples can change along the same edge in one tick.
        if self
            .edit_seams
            .iter()
            .any(|g| g.contains(&a) && g.contains(&b))
        {
            return;
        }
        // Coalesce overlapping edits, including both edges of a corner.
        let mut group = BTreeSet::from([a, b]);
        self.edit_seams.retain_mut(|other| {
            if other.contains(&a) || other.contains(&b) {
                group.append(other);
                false
            } else {
                true
            }
        });
        self.edit_seams.push(group);
    }

    fn upload_order(&mut self, bytes: usize) -> Vec<(ChunkPos, ChunkPos)> {
        let mut keys = Vec::with_capacity(self.changed.len());
        let mut grouped = BTreeSet::new();
        let mut remaining = bytes;
        let priority = |p| (self.center.map_or(0, |center| distance(center, p)), p);
        self.edit_seams.retain_mut(|group| {
            group.retain(|p| self.wanted.contains(p) && self.chunks.contains_key(p));
            if group.len() < 2 {
                return false;
            }
            let size = group.iter().try_fold(0usize, |total, pos| {
                let entry = &self.chunks[pos];
                if entry.dirty != 0 || !self.light_queue.settled(*pos) {
                    return None;
                }
                Some(total + entry.mesh.as_ref()?.bytes())
            });
            // A group larger than an entire frame must still make progress
            // under the normal per-mesh budget once all members are ready.
            if size.is_some_and(|n| n > bytes) && bytes != 0 {
                return false;
            }
            grouped.extend(group.iter().copied());
            if let Some(n) = size
                && n <= remaining
                && bytes != 0
            {
                remaining -= n;
                let anchor = group.iter().copied().min_by_key(|&p| priority(p)).unwrap();
                keys.extend(group.iter().map(|&p| (p, anchor)));
                return false;
            }
            true
        });
        // Keep groups contiguous, nearest first, ahead of ordinary uploads.
        keys.sort_unstable_by_key(|&(pos, anchor)| (priority(anchor), priority(pos)));
        let first = keys.len();
        keys.extend(self.changed.difference(&grouped).map(|&p| (p, p)));
        if self.center.is_some() {
            keys[first..].sort_unstable_by_key(|&(p, _)| priority(p));
        }
        keys
    }

    /// Coalesce updates by coordinate. Removals cost no upload budget. An
    /// individual mesh larger than the budget may proceed alone to avoid
    /// starving a high-detail chunk indefinitely.
    pub fn drain_meshes_budget(&mut self, bytes: usize) -> Vec<MeshChange> {
        let mut out = Vec::new();
        let mut used = 0;
        for (pos, upload_group) in self.upload_order(bytes) {
            let (mesh, water, revision) = if let Some(entry) = self.chunks.get(&pos) {
                if entry.dirty != 0 || !self.light_queue.settled(pos) {
                    continue;
                }
                let Some(mesh) = &entry.mesh else {
                    continue;
                };
                if bytes == 0 || (used != 0 && mesh.bytes() > bytes.saturating_sub(used)) {
                    continue;
                }
                used += mesh.bytes();
                self.published.insert(pos);
                (Some(mesh.clone()), entry.water.clone(), entry.mesh_revision)
            } else {
                self.published.remove(&pos);
                (None, Default::default(), 0)
            };
            self.changed.remove(&pos);
            out.push(MeshChange {
                pos,
                upload_group,
                mesh,
                water,
                revision,
                session: self.session,
            });
        }
        out
    }

    pub fn mesh_is_current(&self, change: &MeshChange) -> bool {
        if self.session != change.session {
            return false;
        }
        match self.chunks.get(&change.pos) {
            Some(entry) => {
                entry.mesh_revision == change.revision
                    && entry.dirty == 0
                    && self.light_queue.settled(change.pos)
                    && entry
                        .mesh
                        .as_ref()
                        .zip(change.mesh.as_ref())
                        .is_some_and(|(a, b)| Arc::ptr_eq(a, b))
            }
            None => change.mesh.is_none(),
        }
    }

    pub fn retry_upload(&mut self, change: &MeshChange) {
        if self.mesh_is_current(change) {
            self.changed.insert(change.pos);
            // Retry in drain order: the anchor is the first member.
            if change.pos != change.upload_group && self.changed.contains(&change.upload_group) {
                self.link_edit(change.upload_group, change.pos);
            }
        }
    }

    fn terrain_bytes(&self) -> usize {
        self.chunks.len() * self.base_bytes() + self.mesh_bytes + self.edits.bytes()
    }

    fn trim_plans(&self, required: usize) {
        if let Some(atlas) = self.generator.continents() {
            let available = self.config.memory_budget_bytes.saturating_sub(required);
            atlas.trim_plans(available, self.center.map_or((0, 0), |p| p.origin()));
        }
    }

    fn generating(&self) -> usize {
        self.tasks.values().filter(|r| r.inputs.is_none()).count()
    }

    pub fn stats(&self) -> WorldStats {
        let generating = self.generating();
        let mut stats = WorldStats {
            requested_distance: self.config.render_distance,
            active_distance: self.active_render_distance(),
            budget_limited: matches!(self.plan, Some(Plan::Disk(active) | Plan::Arrival(active, _)) if active < self.config.render_distance),
            in_flight: self.pool.outstanding(),
            generating,
            meshing: self.tasks.len() - generating,
            resident: self.chunks.len(),
            bytes: self.terrain_bytes() + self.generator.cache_bytes(),
            upload_queue: self.changed.len(),
            light_queue: self.light_queue.len(),
            save_failures: self.save_failures(),
            save_queue: self.store.as_ref().map_or(0, SaveWorker::pending),
            discarded_jobs: self.discarded,
            ..WorldStats::default()
        };
        for pos in &self.targets {
            if let Some(chunk) = self.chunks.get(pos) {
                if chunk.dirty != 0 {
                    stats.mesh_queue += 1;
                } else {
                    stats.ready += 1;
                }
                if let Some(mesh) = &chunk.mesh {
                    stats.vertices += mesh.len();
                }
            } else {
                stats.gen_queue += 1;
            }
        }
        stats.queued = stats.gen_queue + stats.mesh_queue + stats.light_queue + stats.upload_queue;
        stats
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::WorldConfig;
    use zc_voxel::{BlockId, GeneratorId};

    #[test]
    fn constrained_continents_traversal_reuses_the_active_basin() -> Result<()> {
        let mut world = World::new(WorldConfig {
            generator: GeneratorId::Continents,
            seed: 8675309,
            workers: 1,
            render_distance: 2,
            ..Default::default()
        })?;
        let center = ChunkPos::from_world(-1608, -897);
        world.settle(center)?;
        let mut budget = world.terrain_bytes();
        for dx in 1..=4 {
            world.settle(center.checked_offset(dx, 0).unwrap())?;
            budget = budget.max(world.terrain_bytes());
        }
        // Traverse the same strip backwards with barely enough memory for
        // the largest settled disk. Each move needs five fresh chunks.
        world.config.memory_budget_bytes = budget + 4096;
        world.generator().continents().unwrap().clear_plans();
        for dx in (0..4).rev() {
            let entering = center.checked_offset(dx - 2, 0).unwrap();
            assert!(world.chunk(entering).is_none());
            let solves = world.generator().continents().unwrap().basin_solves();
            world.settle(center.checked_offset(dx, 0).unwrap())?;
            let stats = world.stats();
            let delta = world.generator().continents().unwrap().basin_solves() - solves;
            assert!(world.generation_batch.is_none());
            assert!(world.chunk(entering).is_some());
            assert_eq!(stats.active_distance, 2);
            assert_eq!(stats.ready, disk_count(2));
            assert!(stats.bytes <= world.config.memory_budget_bytes);
            assert!(delta <= 1, "{delta} basin solves for step {dx}");
        }
        Ok(())
    }

    #[test]
    fn distant_continents_plans_yield_to_resident_terrain() -> Result<()> {
        let mut world = World::new(WorldConfig {
            generator: GeneratorId::Continents,
            seed: 42,
            workers: 1,
            render_distance: 2,
            ..Default::default()
        })?;
        let center = ChunkPos::from_world(705, -8);
        world.settle(center)?;
        let radius = world.active_render_distance();
        assert_eq!(radius, 2);
        let budget = world.terrain_bytes() + 4096;
        world.config.memory_budget_bytes = budget;
        let warm_map = |world: &World| {
            for x in 1..=8 {
                world.generator().sample_at(x * 8192, -16384);
            }
            assert!(world.stats().bytes > budget);
        };
        warm_map(&world);
        assert_eq!(world.budgeted_radius(), radius);
        assert!(world.stats().bytes <= budget);
        warm_map(&world);
        world.set_tiles([[1; 3]; 256]);
        world.settle(center)?;
        let stats = world.stats();
        assert_eq!(stats.active_distance, radius);
        assert_eq!(stats.ready, disk_count(radius));
        assert!(stats.bytes <= budget);
        Ok(())
    }

    #[test]
    fn arrival_one_excludes_diagonal_chunks() -> Result<()> {
        let mut world = World::new(WorldConfig {
            generator: GeneratorId::Flat,
            workers: 1,
            render_distance: 1,
            ..Default::default()
        })?;
        world.load_arrival(ChunkPos::new(0, 0), Vec2::X)?;
        assert_eq!(world.stream_edge_distance(Vec2::splat(8.)), 128_f32.sqrt());
        Ok(())
    }

    #[test]
    fn stream_edge_tracks_the_retained_disk_during_flight() -> Result<()> {
        let mut world = World::new(WorldConfig {
            generator: GeneratorId::Flat,
            workers: 1,
            render_distance: 2,
            ..Default::default()
        })?;
        for x in [-0.01f32, 0.01, 15.99, 16.01] {
            world.plan_disk(ChunkPos::from_world(x.floor() as i32, -1))?;
            assert!((16.0..16.02).contains(&world.stream_edge_distance(Vec2::new(x, -0.01))));
        }
        world.plan_disk(ChunkPos::new(1, 0))?;
        assert!(world.stream_edge_distance(Vec2::new(24., 8.)) > 24.);
        let eye = Vec2::new(14., 0.);
        assert_eq!(world.stream_edge_distance(eye), 14.);
        world.set_paused(true);
        world.tick(ChunkPos::new(0, 0))?;
        assert_eq!(world.stream_edge_distance(eye), 14.);
        Ok(())
    }

    #[test]
    fn disk_fit_is_exact_at_ring_boundaries_and_ignores_unaffordable_excess() {
        for radius in [1, 2, 16, 64, 65, 120, 220] {
            let capacity = disk_count(radius);
            assert_eq!(fit_disk(i32::MAX, capacity), radius);
            assert_eq!(fit_disk(i32::MAX, capacity - 1), radius - 1);
            assert_eq!(fit_disk(radius - 1, capacity), radius - 1);
        }
        assert_eq!(fit_disk(i32::MAX, 0), 0);
    }

    #[test]
    #[cfg(target_pointer_width = "64")]
    fn a_large_budget_can_plan_beyond_the_old_ceiling_without_generating_chunks() -> Result<()> {
        let mut world = World::new(WorldConfig {
            generator: GeneratorId::Flat,
            workers: 1,
            render_distance: 72,
            memory_budget_bytes: 8 << 30,
            ..Default::default()
        })?;
        let center = ChunkPos::new(-100, 100);
        world.plan_disk(center)?;
        assert_eq!(world.active_render_distance(), 72);
        assert!(!world.stats().budget_limited);
        assert_eq!(world.targets.len(), disk_count(72));
        assert!(world.wanted.contains(&ChunkPos::new(-172, 100)));
        assert_eq!(world.stats().in_flight, 0);
        Ok(())
    }

    #[test]
    #[cfg(target_pointer_width = "64")]
    fn long_arrival_publishes_terrain_beyond_64_without_materializing_a_disk() -> Result<()> {
        let mut world = World::new(WorldConfig {
            generator: GeneratorId::Flat,
            workers: 1,
            render_distance: 72,
            memory_budget_bytes: 8 << 30,
            ..Default::default()
        })?;
        let center = ChunkPos::new(-100, 100);
        world.load_arrival(center, Vec2::NEG_X)?;
        let stats = world.stats();
        assert_eq!(stats.active_distance, 72);
        assert_eq!(stats.ready, stats.resident);
        assert!(stats.resident < 240 && stats.bytes < 64 << 20);
        let edge = ChunkPos::new(-172, 100);
        let changes = world.drain_meshes();
        let far = changes.iter().find(|change| change.pos == edge).unwrap();
        assert!(world.mesh_is_current(far));
        assert!(far.mesh.as_ref().is_some_and(|mesh| !mesh.is_empty()));
        Ok(())
    }

    #[test]
    fn loading_covers_streaming_and_publication() -> Result<()> {
        let mut world = World::new(WorldConfig {
            generator: GeneratorId::Flat,
            workers: 1,
            render_distance: 1,
            ..Default::default()
        })?;
        let center = ChunkPos::new(0, 0);
        world.tick(center)?;
        assert!(world.terrain_pending());
        let stats = world.stats();
        assert!(stats.generating > 0 && stats.generating <= stats.gen_queue);
        assert_eq!(stats.meshing, 0);
        world.settle(center)?;
        assert!(world.terrain_pending());
        let stats = world.stats();
        assert_eq!((stats.generating, stats.meshing), (0, 0));
        assert_eq!(stats.ready, disk_count(1));
        world.drain_meshes();
        assert!(!world.terrain_pending());
        Ok(())
    }

    #[test]
    fn arrival_is_a_bounded_strip_and_the_following_tick_resumes_disk_streaming() -> Result<()> {
        let mut world = World::new(WorldConfig {
            generator: GeneratorId::Flat,
            workers: 2,
            render_distance: 6,
            ..WorldConfig::default()
        })?;
        let center = ChunkPos::new(-96, 64);
        world.load_arrival(center, Vec2::new(-3., 0.))?;
        let narrow = world.stats();
        assert_eq!(narrow.ready, narrow.resident);
        assert!(narrow.resident < disk_count(6) / 2);
        assert!(world.chunk(ChunkPos::new(-102, 64)).is_some());
        assert!(world.chunk(ChunkPos::new(-94, 64)).is_none());
        assert!(world.chunk(ChunkPos::new(-102, 63)).is_none());
        assert!(world.chunk(ChunkPos::new(-95, 65)).is_some());
        world.tick(center)?;
        world.settle_loaded()?;
        assert_eq!(world.stats().ready, disk_count(6));
        world.load_arrival(center, Vec2::ZERO)?;
        assert_eq!(world.stats().ready, 9);
        Ok(())
    }

    #[test]
    fn a_delayed_border_mesh_keeps_both_old_sides_visible() -> Result<()> {
        let mut world = World::new(WorldConfig {
            workers: 1,
            generator: GeneratorId::Flat,
            render_distance: 1,
            ..Default::default()
        })?;
        let center = ChunkPos::new(0, 0);
        let east = ChunkPos::new(1, 0);
        world.settle(center)?;
        world.drain_meshes();
        for (x, block) in [15, 14]
            .into_iter()
            .flat_map(|x| [(x, BlockId::GLOWSTONE), (x, BlockId::AIR)])
        {
            world.set_block(x, 70, 8, block)?;
            world.process_light(usize::MAX);
            assert_eq!(
                world.light(16, 70, 8).rgb()[0] > 0,
                block == BlockId::GLOWSTONE
            );
            // Accept just one completion, independent of worker speed.
            world.schedule()?;
            let first = world.pool.next(true)?.unwrap();
            assert_eq!(first.pos, center);
            world.accept(first)?;
            assert!(!world.changed.contains(&east));
            assert!(world.changed.contains(&center));
            assert!(world.drain_meshes().is_empty());
            world.settle_loaded()?;
            assert!(world.drain_meshes_budget(0).is_empty());
            let changes = world.drain_meshes_budget(16 << 20);
            for pos in [center, east] {
                assert!(
                    changes.iter().any(|c| c.pos == pos
                        && c.upload_group == center
                        && world.mesh_is_current(c))
                );
            }
        }
        Ok(())
    }

    #[test]
    fn upload_budget_defers_an_entire_second_edge_but_never_starves_it() -> Result<()> {
        let mut world = World::new(WorldConfig {
            workers: 1,
            generator: GeneratorId::Flat,
            render_distance: 2,
            ..Default::default()
        })?;
        world.settle(ChunkPos::new(0, 0))?;
        world.drain_meshes();
        for x in [15, -17] {
            world.set_block(x, 70, 8, BlockId::GLASS)?;
        }
        world.settle_loaded()?;
        let size = |x| {
            world.chunks[&ChunkPos::new(x, 0)]
                .mesh
                .as_ref()
                .unwrap()
                .bytes()
        };
        // Either pair fits, but accepting a third mesh would split the second pair.
        let budget = size(0) + size(1) + size(-1) + size(-2) - 1;
        let first = world.drain_meshes_budget(budget);
        assert_eq!(first.len(), 2);
        assert!(first.iter().all(|c| c.pos.x >= 0));
        // A budget smaller than a single mesh retains the existing one-at-a-time fallback.
        for _ in 0..2 {
            let next = world.drain_meshes_budget(1);
            assert_eq!(next.len(), 1);
            assert!(next[0].pos.x < 0);
        }
        assert!(!world.terrain_pending());
        Ok(())
    }

    #[test]
    fn an_evicted_edit_partner_does_not_block_the_remaining_mesh() -> Result<()> {
        let mut world = World::new(WorldConfig {
            workers: 1,
            generator: GeneratorId::Flat,
            render_distance: 1,
            ..Default::default()
        })?;
        let center = ChunkPos::new(0, 0);
        world.settle(center)?;
        world.drain_meshes();
        world.set_block(15, 70, 15, BlockId::GLOWSTONE)?;
        world.set_render_distance(0);
        world.settle(center)?;
        let changes = world.drain_meshes_budget(1);
        assert_eq!(changes.len(), 5);
        assert!(changes.iter().any(|c| c.pos == center && c.mesh.is_some()));
        assert!(!world.terrain_pending());
        Ok(())
    }

    #[test]
    fn in_flight_mesh_cannot_commit_over_an_edit_or_texture_change() {
        let mut world = World::new(WorldConfig {
            workers: 1,
            generator: GeneratorId::Flat,
            render_distance: 0,
            ..Default::default()
        })
        .unwrap();
        let pos = ChunkPos::new(0, 0);
        world.settle(pos).unwrap();
        world.drain_meshes();
        world.set_block(0, 72, 0, BlockId::GLASS).unwrap();
        world.schedule().unwrap();
        world.set_block(1, 72, 0, BlockId::GLASS).unwrap();
        let old = world.pool.next(true).unwrap().unwrap();
        world.accept(old).unwrap();
        assert!(world.drain_meshes().is_empty());
        world.schedule().unwrap();
        world.set_tiles([[42; 3]; 256]);
        let old = world.pool.next(true).unwrap().unwrap();
        world.accept(old).unwrap();
        assert_eq!(world.stats().discarded_jobs, 2);
        world.settle_loaded().unwrap();
        let changes = world.drain_meshes();
        assert_eq!(changes.len(), 1);
        assert!(world.mesh_is_current(&changes[0]));
    }
}

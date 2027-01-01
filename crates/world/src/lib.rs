//! A world is the sole writer of resident chunks. Loaders and mesh jobs receive
//! owned inputs. Their results are checked against the current neighborhood
//! before they can become visible. No SDL, graphics or platform handles here.
#![forbid(unsafe_code)]

mod diagnostics;
mod edits;
mod jobs;
pub mod lighting;
mod lpv;
mod map;
mod persistence;
mod stream;
mod water;

pub use diagnostics::{
    BoundaryReport, ChunkReport, ChunkState, DiagnosticRegion, RegionParseError,
};
use jobs::{Loaded, Pool};
pub use lpv::{LpvGrid, PointLight};
pub use map::{MapImage, MapPass, MapView};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use std::time::Instant;
pub use water::WaterMask;
use zc_meshing::{Mesh, Tiles};
use zc_voxel::{
    BlockId, BlockPos, CHUNK_AREA, Chunk, ChunkPos, GeneratorId, LocalPos, PackedLight,
};
use zc_world_store::{Level, PlayerMode, SaveWorker};
use zc_worldgen::{Generator, GeneratorOptions};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Storage(#[from] zc_world_store::Error),
    #[error("world worker startup failed: {0}")]
    Startup(#[from] std::io::Error),
    #[error("world worker stopped unexpectedly")]
    Pool,
    #[error("world job failed at {0:?}")]
    Job(ChunkPos),
    #[error("requested world exceeds the configured resident memory budget")]
    Capacity,
    #[error("the world has unsaved chunks after an I/O failure")]
    Unsaved,
    #[error("chunk coordinate is outside the block address space")]
    Coordinate,
    #[error("invalid light propagation volume dimensions")]
    LpvDimensions,
    #[error("invalid map view")]
    MapView,
}

pub type Result<T> = std::result::Result<T, Error>;

pub enum NewSave<'a> {
    Library(&'a zc_world_store::Catalog),
    Directory(PathBuf),
}

#[derive(Clone, Debug)]
pub struct WorldConfig {
    pub generator: GeneratorId,
    pub options: GeneratorOptions,
    pub seed: u64,
    pub render_distance: i32,
    pub save_dir: Option<PathBuf>,
    pub name: String,
    pub workers: usize,
    pub memory_budget_bytes: usize,
    pub integration_budget: usize,
    pub lighting_budget: usize,
}

impl Default for WorldConfig {
    fn default() -> Self {
        Self {
            generator: GeneratorId::Overworld,
            options: GeneratorOptions::default(),
            seed: 12345,
            render_distance: 8,
            save_dir: None,
            name: "World".into(),
            workers: std::thread::available_parallelism()
                .map_or(2, |count| count.get().saturating_sub(1).clamp(1, 7)),
            memory_budget_bytes: 1024 * 1024 * 1024,
            integration_budget: 8,
            lighting_budget: 8192,
        }
    }
}

#[derive(Default, Debug, Clone, Copy)]
pub struct WorldStats {
    pub requested_distance: i32,
    pub active_distance: i32,
    pub budget_limited: bool,
    /// Actual queued or running jobs. The per-stage queue counters below
    /// include work waiting to become eligible or to enter the bounded pool.
    pub in_flight: usize,
    /// Subsets of gen_queue and mesh_queue with a pending worker ticket.
    /// Cancelled jobs outside the current plan are excluded.
    pub generating: usize,
    pub meshing: usize,
    pub resident: usize,
    pub ready: usize,
    pub queued: usize,
    pub gen_queue: usize,
    pub mesh_queue: usize,
    pub light_queue: usize,
    pub upload_queue: usize,
    pub save_queue: usize,
    pub save_failures: usize,
    pub vertices: usize,
    pub bytes: usize,
    pub discarded_jobs: usize,
}

#[derive(Clone, Debug)]
pub struct MeshChange {
    pub pos: ChunkPos,
    /// Consecutive changes with the same anchor must be published or retried
    /// together. A standalone upload or removal anchors itself.
    pub upload_group: ChunkPos,
    pub mesh: Option<Arc<Mesh>>,
    pub water: WaterMask,
    pub revision: u64,
    session: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Revision {
    residency: u64,
    content: u64,
    light: u64,
}

struct Resident {
    chunk: Arc<Chunk>,
    climate: Option<Box<zc_worldgen::continents::ClimateColumns>>,
    sun: Box<[lighting::SunColumn; CHUNK_AREA]>,
    surface: map::Surface,
    mesh: Option<Arc<Mesh>>,
    water: WaterMask,
    mesh_content: u64,
    mesh_revision: u64,
    dirty: u32,
    revision: Revision,
    persisted: bool,
    save_revision: u64,
    save_needed: bool,
    saving: Option<u64>,
    save_failed: bool,
}

impl Resident {
    fn new(loaded: Loaded, residency: u64) -> Self {
        Self {
            chunk: loaded.chunk,
            climate: loaded.climate,
            sun: loaded.sun,
            surface: loaded.surface,
            mesh: None,
            water: WaterMask::default(),
            mesh_content: 0,
            mesh_revision: 0,
            dirty: u32::MAX,
            revision: Revision {
                residency,
                content: 0,
                light: 0,
            },
            persisted: loaded.persisted,
            save_revision: 1,
            save_needed: loaded.migrate,
            saving: None,
            save_failed: false,
        }
    }

    fn modified_light(&mut self) {
        self.revision.light += 1;
        if self.persisted {
            self.save_revision += 1;
            self.save_needed = true;
        }
    }
}

struct Ticket {
    token: u64,
    cancelled: Arc<AtomicBool>,
    inputs: Option<[Option<Revision>; 5]>,
    tile_version: u64,
}

pub struct World {
    session: u64,
    config: WorldConfig,
    generator: Arc<Generator>,
    store: Option<SaveWorker>,
    // A failed spawn load never entered play. Avoid upgrading an imported
    // level or writing partial migration results on its way out.
    entered: bool,
    edits: edits::Edits,
    chunks: HashMap<ChunkPos, Resident>,
    mesh_bytes: usize,
    center: Option<ChunkPos>,
    targets: Vec<ChunkPos>,
    wanted: HashSet<ChunkPos>,
    plan: Option<stream::Plan>,
    generation_batch: Option<Arc<zc_worldgen::continents::GenerationBatch>>,
    diagnostic_region: Option<DiagnosticRegion>,
    pool: Pool,
    tasks: HashMap<ChunkPos, Ticket>,
    serial: u64,
    tiles: Arc<Tiles>,
    tile_version: u64,
    light_queue: lighting::Frontier,
    changed: BTreeSet<ChunkPos>,
    published: HashSet<ChunkPos>,
    /// Visible meshes sharing a changed block or light sample. Workers may
    /// finish in different frames, but the old pair can stay visible together.
    edit_seams: Vec<BTreeSet<ChunkPos>>,
    map_revision: u64,
    map_worker: Option<map::MapWorker>,
    geometry_revision: u64,
    last_save: Instant,
    autosaving: bool,
    paused: bool,
    discarded: usize,
}

impl World {
    pub fn new(config: WorldConfig) -> Result<Self> {
        let store = config
            .save_dir
            .as_ref()
            .map(|dir| {
                SaveWorker::open(dir, Level::new(&config.name, config.seed, config.generator))
            })
            .transpose()?;
        Self::with_store(config, store)
    }

    /// Keep a new Continents directory unpublished until the caller validates
    /// the walking start. Existing worlds must load under the writer lock.
    pub fn for_play(mut config: WorldConfig) -> Result<(Self, Option<PathBuf>)> {
        if config.generator == GeneratorId::Continents
            && let Some(dir) = &config.save_dir
        {
            let level = Level::new(&config.name, config.seed, config.generator);
            let store = SaveWorker::open_if_present(dir, level)?;
            let destination = if store.is_none() {
                config.save_dir.take()
            } else {
                None
            };
            return Ok((Self::with_store(config, store)?, destination));
        }
        Ok((Self::new(config)?, None))
    }

    fn with_store(mut config: WorldConfig, store: Option<SaveWorker>) -> Result<Self> {
        static NEXT_SESSION: AtomicU64 = AtomicU64::new(1);
        config.workers = config.workers.clamp(1, 32);
        config.render_distance = config.render_distance.max(0);
        // Only the level loaded under the writer lock knows whether this is
        // a pre-revision save. Pool, map and direct queries share its generator.
        let generator = Arc::new(Generator::with_revision(
            config.generator,
            config.seed,
            config.options,
            store
                .as_ref()
                .map(|s| s.level().overworld_revision)
                .unwrap_or_default(),
        ));
        let pool = Pool::new(
            config.workers,
            generator.clone(),
            store.as_ref().map(SaveWorker::reader),
        )?;
        Ok(Self {
            session: NEXT_SESSION.fetch_add(1, Ordering::Relaxed),
            config,
            generator,
            store,
            entered: false,
            edits: edits::Edits::default(),
            chunks: HashMap::new(),
            mesh_bytes: 0,
            center: None,
            targets: Vec::new(),
            wanted: HashSet::new(),
            plan: None,
            generation_batch: None,
            diagnostic_region: DiagnosticRegion::from_env(),
            pool,
            tasks: HashMap::new(),
            serial: 0,
            tiles: Arc::new([[0; 3]; 256]),
            tile_version: 0,
            light_queue: lighting::Frontier::default(),
            changed: BTreeSet::new(),
            published: HashSet::new(),
            edit_seams: Vec::new(),
            map_revision: 0,
            map_worker: None,
            geometry_revision: 0,
            last_save: Instant::now(),
            autosaving: false,
            paused: false,
            discarded: 0,
        })
    }

    pub fn generator(&self) -> &Generator {
        &self.generator
    }
    /// Worker-produced Continents weather. A miss must never plan terrain
    /// on the simulation thread, even when a map evicts the island's basin.
    pub fn resident_climate(&self, x: i32, z: i32) -> Option<(f32, f32)> {
        let pos = BlockPos::new(x, 0, z);
        let climate = self.chunks.get(&pos.chunk())?.climate.as_ref()?;
        Some(climate[pos.local()?.index()])
    }
    pub fn bounds(&self) -> zc_voxel::WorldBounds {
        self.generator.id().bounds()
    }
    pub fn level(&self) -> Option<&Level> {
        self.store.as_ref().map(SaveWorker::level)
    }
    /// Publish only a fresh, unedited world after checking the walking start.
    /// Keep the loaded spawn chunks and their workers for the first frame.
    pub fn publish_start(&mut self, destination: NewSave<'_>, feet: [f32; 3]) -> Result<()> {
        if self.store.is_some() || self.edits.bytes() != 0 || self.pool.outstanding() != 0 {
            return Err(zc_world_store::Error::Busy.into());
        }
        let mut level = Level::new(&self.config.name, self.config.seed, self.config.generator);
        level.record_position(feet, PlayerMode::WALKING_START);
        if level.player_position.is_none() {
            return Err(zc_world_store::Error::Metadata("invalid starting position").into());
        }
        let (dir, store) = match destination {
            NewSave::Library(catalog) => catalog.create_writer(level)?,
            NewSave::Directory(dir) => {
                let writer = SaveWorker::create_new(&dir, level)?;
                (dir, writer)
            }
        };
        self.pool.reader.get_or_init(|| store.reader());
        self.config.save_dir = Some(dir);
        self.store = Some(store);
        Ok(())
    }
    pub fn record_position(&mut self, position: [f32; 3], mode: PlayerMode) {
        if let Some(store) = &mut self.store
            && self.generator.id() == GeneratorId::Continents
        {
            store.record_position(position, mode);
            self.entered = true;
        }
    }
    pub fn render_distance(&self) -> i32 {
        self.config.render_distance
    }
    pub fn set_render_distance(&mut self, distance: i32) {
        let distance = distance.max(0);
        if self.config.render_distance != distance {
            self.config.render_distance = distance;
            self.plan = None;
        }
    }
    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        if paused {
            self.generation_batch = None;
        }
    }
    pub fn is_paused(&self) -> bool {
        self.paused
    }

    pub fn set_tiles(&mut self, tiles: Tiles) {
        let tiles = zc_meshing::terrain_tiles(tiles);
        if *self.tiles == tiles {
            return;
        }
        self.tiles = Arc::new(tiles);
        self.tile_version += 1;
        for ticket in self.tasks.values().filter(|t| t.inputs.is_some()) {
            ticket.cancelled.store(true, Ordering::Release);
        }
        for chunk in self.chunks.values_mut() {
            chunk.dirty = u32::MAX;
        }
    }

    pub fn chunk(&self, pos: ChunkPos) -> Option<&Chunk> {
        self.chunks
            .get(&pos)
            .map(|resident| resident.chunk.as_ref())
    }

    pub fn chunks(&self) -> impl Iterator<Item = &Chunk> {
        self.chunks.values().map(|r| r.chunk.as_ref())
    }

    pub fn block(&self, x: i32, y: i32, z: i32) -> BlockId {
        self.get(BlockPos::new(x, y, z))
    }

    pub fn get(&self, pos: BlockPos) -> BlockId {
        self.resident_block(pos).unwrap_or(BlockId::AIR)
    }

    /// Unknown columns have no value until loaded. Coordinates above and
    /// below a resident column are empty.
    pub fn resident_block(&self, pos: BlockPos) -> Option<BlockId> {
        let chunk = self.chunk(pos.chunk())?;
        Some(
            pos.local_in(chunk.bounds())
                .map_or(BlockId::AIR, |local| chunk.blocks[local.index()]),
        )
    }

    pub fn light(&self, x: i32, y: i32, z: i32) -> PackedLight {
        let pos = BlockPos::new(x, y, z);
        let Some(local) = pos.local_in(self.bounds()) else {
            return if y >= self.bounds().max_y_exclusive() {
                PackedLight::DAYLIGHT
            } else {
                PackedLight::DARK
            };
        };
        self.chunk(pos.chunk())
            .map_or(PackedLight::DARK, |chunk| chunk.light[local.index()])
    }

    /// None means that the caller should use the generator map. An empty
    /// resident column is distinct, carrying air one below its minimum Y.
    pub fn surface(&self, x: i32, z: i32) -> Option<(BlockId, i16)> {
        let pos = BlockPos::new(x, 0, z);
        Some(self.chunks.get(&pos.chunk())?.surface[pos.local()?.index()])
    }

    pub fn map_revision(&self) -> u64 {
        self.map_revision
    }

    /// Changes whenever resident geometry or block emissions can change.
    /// Independent of texture and propagated light updates.
    pub fn geometry_revision(&self) -> u64 {
        self.geometry_revision
    }

    pub fn set_block(&mut self, x: i32, y: i32, z: i32, block: BlockId) -> Result<bool> {
        let pos = BlockPos::new(x, y, z);
        let Some(local) = pos.local_in(self.bounds()) else {
            return Ok(false);
        };
        let key = pos.chunk();
        let Some(entry) = self.chunks.get_mut(&key) else {
            return Ok(false);
        };
        let i = local.index();
        let old = entry.chunk.blocks[i];
        if old == block {
            return Ok(false);
        }
        self.entered = true;
        if self.store.is_none() {
            self.edits.record(key, i, old, block);
        }
        let chunk = Arc::make_mut(&mut entry.chunk);
        chunk.blocks[i] = block;
        self.geometry_revision += 1;
        let column = i % CHUNK_AREA;
        let surface = jobs::map_cell(chunk, column);
        if entry.surface[column] != surface {
            Arc::make_mut(&mut entry.surface)[column] = surface;
            self.map_revision += 1;
        }
        // The generation heightmap excludes foliage and water. The live
        // surface above includes both. Recompute terrain after solid edits.
        if old.def().is_opaque() != block.def().is_opaque() {
            edits::update_height(chunk, column);
        }
        entry.revision.content += 1;
        entry.save_revision += 1;
        entry.persisted = self.store.is_some();
        entry.save_needed = entry.persisted;
        entry.save_failed = false;
        // Changing the cap can fill or drain an entire stack of plants.
        // Invalidate the same sections on both sides of a chunk seam.
        let mut mask = section_mask(local.y);
        let mut below = i;
        while below >= CHUNK_AREA && chunk.blocks[below - CHUNK_AREA].is_aquatic_plant() {
            below -= CHUNK_AREA;
            mask |= section_mask((below / CHUNK_AREA) as u16);
        }
        self.invalidate(key, local, mask);
        if old.def().is_opaque() != block.def().is_opaque()
            || old.def().light_emission != block.def().light_emission
            || old.light_attenuation() != block.light_attenuation()
        {
            self.relight_column(pos);
        }
        Ok(true)
    }

    fn invalidate(&mut self, key: ChunkPos, local: LocalPos, mask: u32) {
        let mask = mask & ((1 << self.bounds().sections()) - 1);
        self.chunks.get_mut(&key).unwrap().dirty |= mask;
        for pos in edge_neighbors(key, local) {
            if let Some(neighbor) = self.chunks.get_mut(&pos) {
                neighbor.dirty |= mask;
                // Propagation calls this same path when a changed sample
                // reaches an edge, even if the source was inside the chunk.
                if self.published.contains(&key) && self.published.contains(&pos) {
                    self.link_edit(key, pos);
                }
            }
        }
    }
}

fn edge_neighbors(key: ChunkPos, local: LocalPos) -> impl Iterator<Item = ChunkPos> {
    jobs::DIRECTIONS.into_iter().filter_map(move |(dx, dz)| {
        let edge = (dx < 0 && local.x == 0)
            || (dx > 0 && local.x == 15)
            || (dz < 0 && local.z == 0)
            || (dz > 0 && local.z == 15);
        if edge {
            key.checked_offset(dx, dz)
        } else {
            None
        }
    })
}

fn section_mask(y: u16) -> u32 {
    let mut mask = 1u32 << (y / 16);
    if y.is_multiple_of(16) {
        mask |= mask >> 1;
    }
    if y % 16 == 15 {
        mask |= mask << 1;
    }
    mask
}

impl Drop for World {
    fn drop(&mut self) {
        // Drop the map worker before flushing so all readers are finished
        // by the time we release this session's writer lock.
        drop(self.map_worker.take());
        self.pool.shutdown();
        if self.entered
            && let Err(e) = self.flush()
        {
            tracing::error!(%e,"could not flush world on shutdown");
        }
    }
}

//! Jobs own their inputs. Only immutable terrain snapshots cross the boundary.
//! A separate pair of bounded channels per World prevents results from being
//! delivered to another session after a return to the title screen.

use super::{Error, Result, WaterMask, edits::Overrides, lighting};
use crossbeam_channel::{Receiver, Sender, TryRecvError, bounded};
use std::panic::{self, AssertUnwindSafe};
use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicBool, Ordering},
};
use std::thread::{self, JoinHandle};
use zc_meshing::{Mesh, Neighbors, Tiles};
use zc_voxel::{BlockId, CHUNK_AREA, Chunk, ChunkPos};
use zc_world_store::Reader;
use zc_worldgen::{Generator, continents::GenerationBatch};

pub(super) struct Loaded {
    pub chunk: Arc<Chunk>,
    pub climate: Option<Box<zc_worldgen::continents::ClimateColumns>>,
    pub surface: super::map::Surface,
    pub sun: Box<[lighting::SunColumn; CHUNK_AREA]>,
    pub persisted: bool,
    pub migrate: bool,
}

impl Loaded {
    fn load(
        pos: ChunkPos,
        generator: &Generator,
        reader: Option<&Reader>,
        edits: Option<&Overrides>,
        batch: Option<&GenerationBatch>,
        cancelled: impl Fn() -> bool,
    ) -> Result<Option<Self>> {
        let record = reader.map(|r| r.load(pos)).transpose()?.flatten();
        if cancelled() {
            return Ok(None);
        }
        let persisted = record.is_some();
        let migrate = record.as_ref().is_some_and(|r| !r.lighting_current);
        let (mut chunk, climate) = match record {
            Some(r) => (
                r.chunk,
                generator
                    .continents()
                    .map(|a| a.climate_columns(pos, batch)),
            ),
            None => generator.generate_with_climate(pos, batch),
        };
        if cancelled() {
            return Ok(None);
        }
        if let Some(edits) = edits {
            edits.apply(&mut chunk);
        }
        // A valid saved light field can still reference an emitter in an
        // absent neighbor. Recreate local sources before exchanging seams.
        let sun = lighting::initialize(&mut chunk);
        let surface = Arc::new(std::array::from_fn(|i| map_cell(&chunk, i)));
        Ok(Some(Self {
            chunk: Arc::new(chunk),
            climate,
            surface,
            sun,
            persisted,
            migrate,
        }))
    }
}

pub(super) fn map_cell(chunk: &Chunk, column: usize) -> (BlockId, i16) {
    chunk
        .map_surface(column % 16, column / 16)
        .map_or((BlockId::AIR, chunk.bounds().empty_height()), |(y, id)| {
            (id, y)
        })
}

pub(super) const DIRECTIONS: [(i32, i32); 4] = [(0, -1), (0, 1), (1, 0), (-1, 0)];

pub(super) struct MeshInputs {
    pub center: Arc<Chunk>,
    pub neighbors: [Option<Arc<Chunk>>; 4],
    pub previous: Option<Arc<Mesh>>,
    pub water: Option<WaterMask>,
    pub tiles: Arc<Tiles>,
    pub dirty: u32,
}

impl MeshInputs {
    fn build(self, cancelled: impl Fn() -> bool) -> Option<Output> {
        let [north, south, east, west] = self.neighbors.each_ref().map(|chunk| chunk.as_deref());
        let mesh = Mesh::rebuild_cancellable(
            &self.center,
            Neighbors {
                north,
                south,
                east,
                west,
            },
            &self.tiles,
            self.previous.as_deref(),
            self.dirty,
            cancelled,
        )?;
        let water = self
            .water
            .unwrap_or_else(|| WaterMask::from_chunk(&self.center));
        Some(Output::Built(Arc::new(mesh), water))
    }
}

pub(super) enum Work {
    Generate(Option<Arc<Overrides>>, Option<Arc<GenerationBatch>>),
    Mesh(MeshInputs),
}

pub(super) enum Output {
    Loaded(Loaded),
    Built(Arc<Mesh>, WaterMask),
    Cancelled,
}

pub(super) struct Task {
    pub pos: ChunkPos,
    pub token: u64,
    pub cancelled: Arc<AtomicBool>,
    pub work: Work,
}

pub(super) struct Completed {
    pub pos: ChunkPos,
    pub token: u64,
    pub output: Result<Output>,
}

pub(super) struct Pool {
    // Menu creation validates the spawn before publishing its save. Workers
    // keep the same generator and gain a reader once that save exists.
    pub reader: Arc<OnceLock<Reader>>,
    jobs: Option<Sender<Task>>,
    results: Receiver<Completed>,
    threads: Vec<JoinHandle<()>>,
    stop: Arc<AtomicBool>,
    outstanding: usize,
    capacity: usize,
}

impl Pool {
    pub fn new(count: usize, generator: Arc<Generator>, reader: Option<Reader>) -> Result<Self> {
        let capacity = count * 2;
        let (jobs, work) = bounded::<Task>(capacity);
        let (complete, results) = bounded(capacity);
        let mut pool = Self {
            reader: Arc::new(OnceLock::new()),
            jobs: Some(jobs),
            results,
            threads: Vec::new(),
            stop: Arc::new(AtomicBool::new(false)),
            outstanding: 0,
            capacity,
        };
        if let Some(reader) = reader {
            pool.reader.get_or_init(|| reader);
        }
        for i in 0..count {
            let work = work.clone();
            let complete = complete.clone();
            let generator = generator.clone();
            let reader = pool.reader.clone();
            let stop = pool.stop.clone();
            let thread = thread::Builder::new()
                .name(format!("world-{i}"))
                .stack_size(4 * 1024 * 1024)
                .spawn(move || {
                    while let Ok(task) = work.recv() {
                        if stop.load(Ordering::Acquire) {
                            break;
                        }
                        let result = panic::catch_unwind(AssertUnwindSafe(|| {
                            let cancelled = || {
                                stop.load(Ordering::Acquire)
                                    || task.cancelled.load(Ordering::Acquire)
                            };
                            if cancelled() {
                                return Ok(Output::Cancelled);
                            }
                            match task.work {
                                Work::Generate(edits, batch) => Loaded::load(
                                    task.pos,
                                    &generator,
                                    reader.get(),
                                    edits.as_deref(),
                                    batch.as_deref(),
                                    cancelled,
                                )
                                .map(|loaded| loaded.map_or(Output::Cancelled, Output::Loaded)),
                                Work::Mesh(inputs) => {
                                    Ok(inputs.build(cancelled).unwrap_or(Output::Cancelled))
                                }
                            }
                        }))
                        .unwrap_or(Err(Error::Job(task.pos)));
                        if complete
                            .send(Completed {
                                pos: task.pos,
                                token: task.token,
                                output: result,
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                })?;
            pool.threads.push(thread);
        }
        Ok(pool)
    }

    pub fn available(&self) -> usize {
        self.capacity - self.outstanding
    }

    pub fn outstanding(&self) -> usize {
        self.outstanding
    }

    pub fn submit(&mut self, task: Task) -> Result<()> {
        debug_assert_ne!(self.available(), 0);
        self.jobs
            .as_ref()
            .ok_or(Error::Pool)?
            .send(task)
            .map_err(|_| Error::Pool)?;
        self.outstanding += 1;
        Ok(())
    }

    pub fn next(&mut self, wait: bool) -> Result<Option<Completed>> {
        if self.outstanding == 0 {
            return Ok(None);
        }
        let done = if wait {
            self.results.recv().map_err(|_| Error::Pool)?
        } else {
            match self.results.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => return Ok(None),
                Err(TryRecvError::Disconnected) => return Err(Error::Pool),
            }
        };
        self.outstanding -= 1;
        Ok(Some(done))
    }

    pub fn shutdown(&mut self) {
        self.stop.store(true, Ordering::Release);
        drop(self.jobs.take());
        for thread in self.threads.drain(..) {
            if thread.join().is_err() {
                tracing::error!("world worker panicked on shutdown");
            }
        }
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        self.shutdown();
    }
}

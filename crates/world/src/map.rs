//! One lazy worker per open world. There is at most one queued view, one
//! rendering view and one completed image. Only small, immutable surface
//! arrays are shared. No chunk or mesh is kept resident by a map request.

use super::{Error, Result, World};
use crossbeam_channel::{Receiver, Sender, TrySendError, bounded};
use std::collections::HashMap;
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
use std::thread::{self, JoinHandle};
use zc_voxel::{BlockId, BlockPos, CHUNK_AREA, ChunkPos};
pub use zc_worldgen::map::{MapPass, MapView};
use zc_worldgen::{Generator, map::render};

pub(super) type Surface = Arc<[(BlockId, i16); CHUNK_AREA]>;

#[derive(Debug)]
pub struct MapImage {
    pub request: u64,
    pub revision: u64,
    pub view: MapView,
    pub pass: MapPass,
    /// Tightly packed RGBA8, row zero toward negative Z.
    pub rgba: Vec<u8>,
}

#[derive(Clone, Copy)]
struct View {
    id: u64,
    revision: u64,
    view: MapView,
}

struct Request {
    key: View,
    overlay: HashMap<ChunkPos, Surface>,
}

struct Completed {
    id: u64,
    image: Option<MapImage>,
}

/// Each inbox has exactly one producer, so after discarding the older
/// value there is always a slot even if the consumer took it concurrently.
struct Latest<T> {
    send: Sender<T>,
    receiver: Receiver<T>,
}

impl<T> Latest<T> {
    fn channel() -> (Self, Receiver<T>) {
        let (send, receiver) = bounded(1);
        (
            Self {
                send,
                receiver: receiver.clone(),
            },
            receiver,
        )
    }

    fn replace(&self, value: T) {
        if let Err(TrySendError::Full(value)) = self.send.try_send(value) {
            let _ = self.receiver.try_recv();
            let _ = self.send.try_send(value);
        }
    }

    fn clear(&self) {
        let _ = self.receiver.try_recv();
    }
}

pub(super) struct MapWorker {
    requests: Option<Latest<Request>>,
    results: Receiver<Completed>,
    epoch: Arc<AtomicU64>,
    thread: Option<JoinHandle<()>>,
    active: Option<View>,
    rendering: bool,
}

impl MapWorker {
    fn new(generator: Arc<Generator>) -> Result<Self> {
        let (requests, jobs) = Latest::<Request>::channel();
        let (complete, results) = Latest::channel();
        let epoch = Arc::new(AtomicU64::new(0));
        let current = epoch.clone();
        let thread = thread::Builder::new()
            .name("world-map".into())
            .spawn(move || {
                let legacy = generator.id().bounds() == zc_voxel::WorldBounds::Legacy;
                while let Ok(Request { key, overlay }) = jobs.recv() {
                    let cancelled = || current.load(Ordering::Acquire) != key.id;
                    let lookup = |x: i32, z: i32| {
                        let pos = BlockPos::new(x, 0, z);
                        let (id, height) = overlay.get(&pos.chunk())?[pos.local()?.index()];
                        // Legacy pixels treated an empty column as Y=0. Tall
                        // maps use signed heights, including the −65 sentinel.
                        Some((if legacy { height.max(0) } else { height }, id))
                    };
                    for pass in [MapPass::Coarse, MapPass::Full] {
                        if pass == MapPass::Coarse && key.view.coarse_step() == 1 {
                            continue;
                        }
                        let pixels = render(&generator, key.view, pass, lookup, cancelled);
                        if cancelled() {
                            break;
                        }
                        let image = pixels.map(|rgba| MapImage {
                            request: key.id,
                            revision: key.revision,
                            view: key.view,
                            pass,
                            rgba,
                        });
                        complete.replace(Completed { id: key.id, image });
                    }
                }
            })?;
        Ok(Self {
            requests: Some(requests),
            results,
            epoch,
            thread: Some(thread),
            active: None,
            rendering: false,
        })
    }

    fn cancel(&mut self) {
        self.epoch.fetch_add(1, Ordering::AcqRel);
        self.active = None;
        self.rendering = false;
        if let Some(requests) = &self.requests {
            requests.clear();
        }
        let _ = self.results.try_recv();
    }

    fn check(&self) -> Result<()> {
        if self.thread.as_ref().is_none_or(JoinHandle::is_finished) {
            return Err(Error::Pool);
        }
        Ok(())
    }
}

impl Drop for MapWorker {
    fn drop(&mut self) {
        self.cancel();
        drop(self.requests.take());
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            tracing::error!("map worker panicked on shutdown");
        }
    }
}

impl World {
    /// Call each frame while the map is visible. Pan, zoom and resize cancel
    /// old work immediately. Resident changes wait for the current pass to
    /// finish, preventing continuous streaming from starving the map.
    pub fn request_map(&mut self, view: MapView) -> Result<u64> {
        if !view.is_valid() {
            return Err(Error::MapView);
        }
        if self.map_worker.is_none() {
            self.map_worker = Some(MapWorker::new(self.generator.clone())?);
        }
        let worker = self.map_worker.as_mut().unwrap();
        worker.check()?;
        if let Some(active) = worker.active
            && active.view == view
            && (worker.rendering || active.revision == self.map_revision)
        {
            return Ok(active.id);
        }
        let id = worker.epoch.fetch_add(1, Ordering::AcqRel) + 1;
        let key = View {
            id,
            revision: self.map_revision,
            view,
        };
        let overlay = self
            .chunks
            .iter()
            .map(|(pos, entry)| (*pos, entry.surface.clone()))
            .collect();
        worker
            .requests
            .as_ref()
            .ok_or(Error::Pool)?
            .replace(Request { key, overlay });
        worker.active = Some(key);
        worker.rendering = true;
        Ok(id)
    }

    /// Consume the newest image for the current request without waiting.
    /// A completed full render can supersede its coarse preview.
    pub fn poll_map(&mut self) -> Result<Option<MapImage>> {
        let Some(worker) = &mut self.map_worker else {
            return Ok(None);
        };
        worker.check()?;
        while let Ok(done) = worker.results.try_recv() {
            if worker.active.is_none_or(|active| active.id != done.id) {
                continue;
            }
            let Some(image) = done.image else {
                worker.active = None;
                worker.rendering = false;
                return Err(Error::Pool);
            };
            worker.rendering = image.pass != MapPass::Full;
            return Ok(Some(image));
        }
        Ok(None)
    }

    pub fn cancel_map(&mut self) {
        if let Some(worker) = &mut self.map_worker {
            worker.cancel();
        }
    }
}

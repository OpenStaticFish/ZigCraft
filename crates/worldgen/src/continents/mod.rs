//! Continents revision one. Coordinates stay integral up to the sampling boundary;
//! all geometric operations use double precision, including in the far world.
mod drainage;
mod ecology;
mod geography;
mod sites;
pub use sites::{Landmark, Site};
mod terrain;
mod underground;
pub(crate) use terrain::Sampler;
pub use terrain::{ClimateColumns, Feature, GenerationBatch, Surface};
pub mod survey;
use drainage::Basin;
pub use drainage::{Flow, Start};
use geography::Region;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

const TILE: i64 = 4096;
const REVISION: u64 = 1;
type Key = (i64, i64);

#[derive(Debug)]
struct Plans<T> {
    entries: Vec<(Key, Arc<T>, usize)>,
    payload: usize,
}

impl<T> Default for Plans<T> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            payload: 0,
        }
    }
}

impl<T> Plans<T> {
    fn get(&self, key: Key) -> Option<Arc<T>> {
        self.entries
            .iter()
            .rev()
            .find(|e| e.0 == key)
            .map(|e| e.1.clone())
    }

    fn bytes(&self) -> usize {
        self.payload + self.entries.capacity() * size_of::<(Key, Arc<T>, usize)>()
    }

    fn insert(
        &mut self,
        key: Key,
        plan: Arc<T>,
        bytes: usize,
        count_limit: usize,
        byte_limit: usize,
    ) -> Arc<T> {
        if let Some(old) = self.get(key) {
            return old;
        }
        if bytes <= byte_limit {
            while self.entries.len() >= count_limit || self.payload > byte_limit - bytes {
                self.payload -= self.entries.remove(0).2;
            }
            self.entries.push((key, plan.clone(), bytes));
            self.payload += bytes;
        }
        plan
    }

    fn reclaim(&mut self, excess: &mut usize, eligible: impl Fn(Key) -> bool) {
        if *excess == 0 {
            return;
        }
        let before = self.bytes();
        let mut removed = 0;
        self.entries.retain(|&(key, _, bytes)| {
            if removed < *excess && eligible(key) {
                removed += bytes;
                return false;
            }
            true
        });
        self.payload -= removed;
        if self.entries.is_empty() {
            self.entries = Vec::new();
        }
        *excess = excess.saturating_sub(before - self.bytes());
    }
}

fn mix(mut x: u64) -> u64 {
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
    x ^ (x >> 31)
}

fn id(seed: u64, (x, z): Key) -> u64 {
    mix(seed
        ^ (x as u64).wrapping_mul(0x9e3779b97f4a7c15).rotate_left(25)
        ^ (z as u64).wrapping_mul(0xd1b54a32d192ed03))
}

fn unit(bits: u64) -> f64 {
    (bits >> 11) as f64 / (1u64 << 53) as f64
}

fn smooth(t: f64) -> f64 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

fn noise(seed: u64, x: f64, z: f64, scale: f64) -> f64 {
    let (x, z) = (x / scale, z / scale);
    let (i, j) = (x.floor() as i64, z.floor() as i64);
    let t = smooth(x - i as f64);
    let row = |j| unit(id(seed, (i, j))) * (1. - t) + unit(id(seed, (i + 1, j))) * t;
    let r = smooth(z - j as f64);
    (row(j) * (1. - r) + row(j + 1) * r) * 2. - 1.
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Relief {
    pub owner: Key,
    /// Signed distance field, positive on land. Inland water never counts as ocean.
    pub coast: f64,
    pub height: f64,
    pub ridge: f64,
    pub temperature: f64,
    pub rainfall: f64,
}

#[derive(Debug)]
pub struct Atlas {
    seed: u64,
    regions: Mutex<Plans<Region>>,
    basins: Mutex<Plans<Basin>>,
    basin_solves: AtomicUsize,
    starts: OnceLock<[Option<Start>; 2]>,
}

impl Atlas {
    pub fn new(seed: u64) -> Self {
        Self {
            seed: mix(seed ^ mix(REVISION)),
            regions: Mutex::default(),
            basins: Mutex::default(),
            basin_solves: AtomicUsize::new(0),
            starts: OnceLock::new(),
        }
    }

    fn region(&self, x: i64, z: i64) -> Arc<Region> {
        let key = (x.div_euclid(TILE), z.div_euclid(TILE));
        if let Some(r) = self.regions.lock().unwrap().get(key) {
            return r;
        }
        let r = Arc::new(Region::new(self.seed, key));
        let bytes = r.bytes();
        self.regions
            .lock()
            .unwrap()
            .insert(key, r, bytes, 128, usize::MAX)
    }

    /// Includes duplicate cold solves from concurrent workers.
    pub fn basin_solves(&self) -> usize {
        self.basin_solves.load(Ordering::Relaxed)
    }

    pub fn cache_bytes(&self) -> usize {
        let regions = self.regions.lock().unwrap();
        let basins = self.basins.lock().unwrap();
        regions.bytes() + basins.bytes()
    }

    /// Prefer the neighborhood of the streaming center over distant map
    /// entries. Never sample terrain or solve a basin on the calling thread.
    pub fn trim_plans(&self, limit: usize, center: (i32, i32)) {
        let mut regions = self.regions.lock().unwrap();
        let mut basins = self.basins.lock().unwrap();
        let mut excess = (regions.bytes() + basins.bytes()).saturating_sub(limit);
        if excess == 0 {
            return;
        }
        let distant = |pitch| {
            let x = i64::from(center.0).div_euclid(pitch);
            let z = i64::from(center.1).div_euclid(pitch);
            move |(i, j): Key| i.abs_diff(x) > 1 || j.abs_diff(z) > 1
        };
        regions.reclaim(&mut excess, distant(TILE));
        basins.reclaim(&mut excess, distant(geography::PITCH));
        regions.reclaim(&mut excess, |_| true);
        basins.reclaim(&mut excess, |_| true);
    }

    /// Release retained plans under memory pressure. Workers with a snapshot
    /// can finish normally; the ranked start is independent of these caches.
    pub fn clear_plans(&self) {
        *self.regions.lock().unwrap() = Plans::default();
        *self.basins.lock().unwrap() = Plans::default();
    }

    pub fn relief(&self, x: i32, z: i32) -> Relief {
        self.region(x.into(), z.into()).relief(x.into(), z.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn distant_decoration_finishes_while_start_ranking_is_busy() {
        use std::{sync::mpsc, thread, time::Duration};
        use zc_voxel::{Chunk, ChunkPos, WorldBounds};
        let atlas = Atlas::new(42);
        atlas.prepare_arrival(-100_000, 16);
        assert!(atlas.starts.get().is_none());
        // Hold publication until a second worker finishes a decorated chunk.
        // The timeout releases the worker on regression instead of hanging CI.
        thread::scope(|scope| {
            let (tx, rx) = mpsc::channel();
            let mut finished = None;
            atlas.starts.get_or_init(|| {
                let atlas = &atlas;
                scope.spawn(move || {
                    let pos = ChunkPos::from_world(-100_000, 16);
                    let mut chunk = Chunk::with_bounds(pos, WorldBounds::Tall);
                    atlas.generate(&mut chunk, Default::default(), None, None);
                    let _ = tx.send(chunk);
                });
                finished = rx.recv_timeout(Duration::from_secs(5)).ok();
                [None; 2]
            });
            let chunk = finished.expect("distant decoration waited for start ranking");
            let mut reference = Chunk::with_bounds(chunk.pos, WorldBounds::Tall);
            let warm = Atlas::new(42);
            warm.prepare_arrival(705, -8);
            assert!(warm.starts.get().unwrap()[0].is_some());
            warm.generate(&mut reference, Default::default(), None, None);
            assert_eq!(chunk, reference);
        });
    }

    #[test]
    fn neighboring_plans_agree_at_signed_boundaries() {
        let atlas = Atlas::new(42);
        let mut shores = 0;
        for tile in -4..=4 {
            let x = tile * TILE;
            for row in -2..=2 {
                let z = row * TILE;
                let west = atlas.region(x - 1, z);
                let east = atlas.region(x, z);
                let mut previous = west.coast(x, z);
                for k in (0..TILE).step_by(31) {
                    let r = west.relief(x, z + k);
                    assert_eq!(r, east.relief(x, z + k));
                    shores += usize::from(r.coast.signum() != previous.signum());
                    previous = r.coast;
                }
            }
        }
        assert!(shores > 5);
    }

    #[test]
    fn trimming_reclaims_distant_basins_before_the_local_watershed() {
        let atlas = Atlas::new(42);
        let here = (705, -8);
        let home = atlas.relief(here.0, here.1).owner;
        let local = atlas.basin(home);
        let far = (0..64)
            .map(|i| atlas.relief(100_000 + 1024 * i, -80_000))
            .find(|r| r.coast > 0.)
            .unwrap()
            .owner;
        let distant = atlas.basin(far);
        let limit = atlas.cache_bytes() - distant.bytes();
        atlas.trim_plans(limit, here);
        assert!(atlas.cache_bytes() <= limit);
        let basins = atlas.basins.lock().unwrap();
        assert!(basins.get(far).is_none());
        assert!(Arc::ptr_eq(&basins.get(home).unwrap(), &local));
        assert_eq!(basins.payload, local.bytes());
        drop(basins);
        atlas.trim_plans(0, here);
        assert_eq!(atlas.cache_bytes(), 0);
    }

    #[test]
    fn upper_bits_and_far_world_survive_eviction() {
        let atlas = Atlas::new(42);
        let point = (i32::MIN, i32::MAX);
        let sample = atlas.relief(point.0, point.1);
        assert_ne!(sample, Atlas::new(42 + (1 << 32)).relief(point.0, point.1));
        assert_ne!(sample, atlas.relief(point.0 + 1, point.1));
        for i in 0..140 {
            atlas.relief(4096 * i, -1);
        }
        assert_eq!(atlas.regions.lock().unwrap().entries.len(), 128);
        assert_eq!(sample, atlas.relief(point.0, point.1));
    }
}

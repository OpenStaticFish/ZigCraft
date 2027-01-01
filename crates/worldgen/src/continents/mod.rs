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
pub use terrain::{ClimateColumns, Feature, Surface};
pub mod survey;
use drainage::Basin;
pub use drainage::{Flow, Start};
use geography::Region;
use std::sync::{Arc, Mutex, OnceLock};

const TILE: i64 = 4096;
const REVISION: u64 = 1;
type Key = (i64, i64);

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
    regions: Mutex<Vec<(Key, Arc<Region>)>>,
    basins: Mutex<Vec<(Key, Arc<Basin>)>>,
    starts: OnceLock<[Option<Start>; 2]>,
}

impl Atlas {
    pub fn new(seed: u64) -> Self {
        Self {
            seed: mix(seed ^ mix(REVISION)),
            regions: Mutex::default(),
            basins: Mutex::default(),
            starts: OnceLock::new(),
        }
    }

    fn region(&self, x: i64, z: i64) -> Arc<Region> {
        let key = (x.div_euclid(TILE), z.div_euclid(TILE));
        let lookup = |entries: &[(Key, Arc<Region>)]| {
            entries
                .iter()
                .rev()
                .find(|e| e.0 == key)
                .map(|e| e.1.clone())
        };
        if let Some(r) = lookup(&self.regions.lock().unwrap()) {
            return r;
        }
        let r = Arc::new(Region::new(self.seed, key));
        let mut entries = self.regions.lock().unwrap();
        if let Some(old) = lookup(&entries) {
            return old;
        }
        if entries.len() == 128 {
            entries.remove(0);
        }
        entries.push((key, r.clone()));
        r
    }

    pub fn cache_bytes(&self) -> usize {
        let entries = self.regions.lock().unwrap();
        let basins = self.basins.lock().unwrap();
        entries.capacity() * size_of::<(Key, Arc<Region>)>()
            + entries.iter().map(|e| e.1.bytes()).sum::<usize>()
            + basins.capacity() * size_of::<(Key, Arc<Basin>)>()
            + basins.iter().map(|e| e.1.bytes()).sum::<usize>()
    }

    /// Release retained plans under memory pressure. Workers with a snapshot
    /// can finish normally; the ranked start is independent of these caches.
    pub fn clear_plans(&self) {
        *self.regions.lock().unwrap() = Vec::new();
        *self.basins.lock().unwrap() = Vec::new();
    }

    pub fn relief(&self, x: i32, z: i32) -> Relief {
        self.region(x.into(), z.into()).relief(x.into(), z.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
    fn upper_bits_and_far_world_survive_eviction() {
        let atlas = Atlas::new(42);
        let point = (i32::MIN, i32::MAX);
        let sample = atlas.relief(point.0, point.1);
        assert_ne!(sample, Atlas::new(42 + (1 << 32)).relief(point.0, point.1));
        assert_ne!(sample, atlas.relief(point.0 + 1, point.1));
        for i in 0..140 {
            atlas.relief(4096 * i, -1);
        }
        assert_eq!(atlas.regions.lock().unwrap().len(), 128);
        assert_eq!(sample, atlas.relief(point.0, point.1));
    }
}

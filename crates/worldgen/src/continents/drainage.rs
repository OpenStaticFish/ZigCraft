//! Solve complete island groups. Ownership is continuous across cache tiles;
//! no edge of a cache tile can act as an outlet or reset discharge.
use super::{Atlas, Key, geography, id, unit};
use std::{
    cmp::Reverse,
    collections::{BinaryHeap, VecDeque},
    sync::Arc,
};

const STEP: i64 = 64;
const BIN: i64 = 256;
const MAX_BYTES: usize = 24 * 1024 * 1024;
const BANK: f64 = 64.;
const LAKE_RADIUS: f64 = 74.;
const BIN_MARGIN: i64 = (BANK + LAKE_RADIUS) as i64;
const NONE: usize = usize::MAX;
const START_RINGS: i32 = 16;
const START_STEP: i32 = 1536;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Start {
    pub x: i32,
    pub z: i32,
    pub area: u64,
    pub coast_distance: u32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Flow {
    pub level: i32,
    pub radius: f64,
    pub distance: f64,
    pub lake: bool,
    pub runoff: f64,
}

#[derive(Debug, Clone, Copy)]
struct Reach {
    from: Key,
    to: Key,
    up: i32,
    down: i32,
    runoff: f64,
    lake: bool,
}

impl Reach {
    fn sample(self, (x, z): Key) -> Flow {
        let (u, v) = ((x - self.from.0) as f64, (z - self.from.1) as f64);
        let (dx, dz) = (
            (self.to.0 - self.from.0) as f64,
            (self.to.1 - self.from.1) as f64,
        );
        let t = ((u * dx + v * dz) / (dx * dx + dz * dz).max(1.)).clamp(0., 1.);
        let level = self.up - ((self.up - self.down) as f64 * t).round() as i32;
        let distance = ((u - t * dx).powi(2) + (v - t * dz).powi(2)).sqrt();
        let radius = if self.lake {
            LAKE_RADIUS
        } else {
            (2. + self.runoff.sqrt() * 0.58).min(24.)
        };
        Flow {
            level,
            radius,
            distance,
            lake: self.lake,
            runoff: self.runoff,
        }
    }
}

#[derive(Debug)]
pub(super) struct Basin {
    climate: Grid,
    exposure: Vec<i8>,
    origin: Key,
    width: usize,
    bins: Vec<Vec<usize>>,
    reaches: Vec<Reach>,
    starts: Vec<Start>,
}

#[derive(Debug)]
struct Grid {
    width: usize,
    origin: Key,
    seed: u64,
}

impl Grid {
    fn pos(&self, i: usize) -> Key {
        let key = (
            self.origin.0 + (i % self.width) as i64,
            self.origin.1 + (i / self.width) as i64,
        );
        let jitter = |salt| (unit(id(self.seed ^ salt, key)) * 25.) as i64 - 12;
        (key.0 * STEP + jitter(103), key.1 * STEP + jitter(104))
    }
    // Only interior (owned) cells are expanded. The envelope includes
    // at least one complete guard ring even after jitter.
    fn neighbors(&self, i: usize) -> [usize; 8] {
        let w = self.width;
        [
            i - 1,
            i + 1,
            i - w,
            i + w,
            i - w - 1,
            i - w + 1,
            i + w - 1,
            i + w + 1,
        ]
    }
}

impl Basin {
    fn solve(atlas: &Atlas, key: Key) -> Self {
        let ((x0, x1), (z0, z1)) =
            geography::envelope(atlas.seed, key).expect("dry sample has an anchor");
        let w = (x1 - x0 + 1) as usize;
        let grid = Grid {
            width: w,
            origin: (x0, z0),
            seed: atlas.seed,
        };
        let n = w * (z1 - z0 + 1) as usize;
        let mut heights = vec![64; n];
        let mut land = vec![false; n];
        let mut rain = vec![0.; n];
        for i in 0..n {
            let (x, z) = grid.pos(i);
            let r = atlas.region(x, z).relief(x, z);
            if r.coast > 0. {
                heights[i] = (r.height.round() as i32).max(65);
                land[i] = r.owner == key;
                rain[i] = r.rainfall;
            }
        }
        let mut heap = BinaryHeap::new();
        let mut parent = vec![NONE; n];
        let mut level = heights.clone();
        let mut coast = vec![u32::MAX; n];
        let mut wave = VecDeque::new();
        let mut exposure = vec![0_i8; n];
        for i in 0..n {
            if !land[i] {
                continue;
            }
            // Bounded upwind fetch. A summit shelters its lee; onshore winds
            // reload moisture and the rising face receives extra runoff.
            let mut barrier = 64;
            let mut fetch = 0.;
            for k in [1, 3, 6, 10, 15, 22] {
                if k > i % w {
                    break;
                }
                let h = heights[i - k];
                if h == 64 {
                    fetch = 0.16;
                    break;
                }
                barrier = barrier.max(h);
            }
            let anomaly = fetch + ((heights[i] - barrier) as f64 * 0.004).clamp(-0.42, 0.18);
            exposure[i] = (anomaly * 250.).round() as i8;
            rain[i] = (rain[i] + anomaly).clamp(0.06, 1.);
            if let Some(j) = grid.neighbors(i).into_iter().find(|&j| heights[j] == 64) {
                parent[i] = j;
                heap.push(Reverse((level[i], i)));
                coast[i] = 1;
                wave.push_back(i);
            }
        }
        while let Some(i) = wave.pop_front() {
            for j in grid.neighbors(i) {
                if land[j] && coast[j] == u32::MAX {
                    coast[j] = coast[i] + 1;
                    wave.push_back(j);
                }
            }
        }
        let mut order = Vec::new();
        // Priority flood: first discovery fixes the spill. Pop order is a
        // secondary rank on flats, so reverse order always sees all tributaries.
        for i in 0..n {
            if i == 0 || (land[i] && parent[i] == NONE) {
                if i != 0 {
                    // An isolated component with no sampled marine neighbor.
                    parent[i] = i;
                    heap.push(Reverse((level[i], i)));
                }
                while let Some(Reverse((h, a))) = heap.pop() {
                    order.push(a);
                    for j in grid.neighbors(a) {
                        if land[j] && parent[j] == NONE {
                            parent[j] = a;
                            level[j] = h.max(heights[j]);
                            heap.push(Reverse((level[j], j)));
                        }
                    }
                }
            }
        }
        let mut reaches = Vec::new();
        for &i in order.iter().rev() {
            let j = parent[i];
            let here = grid.pos(i);
            let runoff = rain[i];
            if level[i] - heights[i] >= 4 {
                reaches.push(Reach {
                    from: here,
                    to: here,
                    up: level[i],
                    down: level[i],
                    runoff,
                    lake: true,
                });
            }
            if j == i {
                continue;
            }
            rain[j] += runoff;
            if runoff < 13. {
                continue;
            }
            let there = grid.pos(j);
            let (dx, dz) = (there.0 - here.0, there.1 - here.1);
            let bend = (unit(id(atlas.seed ^ 102, here)) - 0.5) * 0.32;
            let mid = (
                here.0 + dx / 2 + (dz as f64 * bend) as i64,
                here.1 + dz / 2 - (dx as f64 * bend) as i64,
            );
            let h = (level[i] + level[j]) / 2;
            reaches.push(Reach {
                from: here,
                to: mid,
                up: level[i],
                down: h,
                runoff,
                lake: false,
            });
            reaches.push(Reach {
                from: mid,
                to: there,
                up: h,
                down: level[j],
                runoff,
                lake: false,
            });
        }
        let mut starts = Vec::new();
        for i in 0..n {
            if !land[i] {
                continue;
            }
            let mut group = Vec::new();
            wave.push_back(i);
            land[i] = false;
            while let Some(a) = wave.pop_front() {
                group.push(a);
                for j in grid.neighbors(a).into_iter().take(4) {
                    if std::mem::take(&mut land[j]) {
                        wave.push_back(j);
                    }
                }
            }
            if group.len() < 512 {
                continue;
            }
            let area = group.len() as u64 * 4096;
            for a in group {
                if !(3..=16).contains(&coast[a])
                    || heights[a] > 118
                    || level[a] != heights[a]
                    || rain[a] >= 6.
                {
                    continue;
                }
                let (x, z) = grid.pos(a);
                if let (Ok(x), Ok(z)) = (x.try_into(), z.try_into()) {
                    starts.push(Start {
                        x,
                        z,
                        area,
                        coast_distance: coast[a] * 64,
                    });
                }
            }
        }
        let origin = (x0.div_euclid(4) - 1, z0.div_euclid(4) - 1);
        let width = (x1.div_euclid(4) - origin.0 + 2) as usize;
        let height = (z1.div_euclid(4) - origin.1 + 2) as usize;
        let mut bins = vec![Vec::new(); width * height];
        for (i, r) in reaches.iter().enumerate() {
            let span = |a: i64, b: i64| {
                (a.min(b) - BIN_MARGIN).div_euclid(BIN)..=(a.max(b) + BIN_MARGIN).div_euclid(BIN)
            };
            for z in span(r.from.1, r.to.1) {
                for x in span(r.from.0, r.to.0) {
                    bins[(z - origin.1) as usize * width + (x - origin.0) as usize].push(i);
                }
            }
        }
        Self {
            climate: grid,
            exposure,
            origin,
            width,
            bins,
            reaches,
            starts,
        }
    }

    pub(super) fn bytes(&self) -> usize {
        size_of::<Self>()
            + self.exposure.capacity()
            + self.bins.capacity() * size_of::<Vec<usize>>()
            + self
                .bins
                .iter()
                .map(|v| v.capacity() * size_of::<usize>())
                .sum::<usize>()
            + self.reaches.capacity() * size_of::<Reach>()
            + self.starts.capacity() * size_of::<Start>()
    }

    // Interpolate the bounded upwind transect before adding valley moisture.
    // The flood's accumulated runoff would make every large river tropical.
    pub(super) fn exposure(&self, x: i64, z: i64) -> f64 {
        let w = self.climate.width;
        let u = (x.div_euclid(STEP) - self.climate.origin.0) as usize;
        let v = (z.div_euclid(STEP) - self.climate.origin.1) as usize;
        let tx = super::smooth(x.rem_euclid(STEP) as f64 / STEP as f64);
        let tz = super::smooth(z.rem_euclid(STEP) as f64 / STEP as f64);
        let row =
            |i| f64::from(self.exposure[i]) * (1. - tx) + f64::from(self.exposure[i + 1]) * tx;
        (row(v * w + u) * (1. - tz) + row((v + 1) * w + u) * tz) / 250.
    }

    pub(super) fn flow(&self, x: i64, z: i64, height: f64, padding: f64) -> Option<Flow> {
        // Every bin already includes the bank. Only coarse preview pixels
        // extend beyond it; clamp their footprint to the finite basin.
        let extra = (padding - BANK).max(0.).ceil() as i64;
        let range = |p: i64, origin: i64, count: usize| {
            let cell = |v: i64| (v.div_euclid(BIN) - origin).clamp(0, count as i64 - 1) as usize;
            cell(p - extra)..=cell(p + extra)
        };
        let cols = range(x, self.origin.0, self.width);
        let rows = range(z, self.origin.1, self.bins.len() / self.width);
        rows.flat_map(|row| {
            cols.clone()
                .flat_map(move |col| &self.bins[row * self.width + col])
        })
        .map(|&i| {
            let mut f = self.reaches[i].sample((x, z));
            // Clip a pond to its spill contour, keeping a strip of dry bank
            // where finer relief could otherwise undercut the last wet cell.
            if f.lake && height >= f64::from(f.level) {
                let bank = 0.5 + (height - f64::from(f.level)) * 5.;
                f.distance = f.distance.max(f.radius + bank);
            }
            (i, f)
        })
        .filter(|(_, f)| f.distance <= f.radius + padding)
        .min_by(|(i, a), (j, b)| {
            // A wider tributary must not capture the rounded centerline of
            // its neighbor. Either axis rounds by at most half a block.
            let axis = |f: &Flow| !f.lake && f.distance <= 0.5;
            axis(b)
                .cmp(&axis(a))
                .then_with(|| (a.distance - a.radius).total_cmp(&(b.distance - b.radius)))
                .then(i.cmp(j))
        })
        .map(|(_, f)| f)
    }
}

impl Atlas {
    pub(super) fn basin(&self, key: Key) -> Arc<Basin> {
        if let Some(b) = self.basins.lock().unwrap().get(key) {
            return b;
        }
        self.basin_solves.fetch_add(1, super::Ordering::Relaxed);
        let b = Arc::new(Basin::solve(self, key));
        let bytes = b.bytes();
        self.basins
            .lock()
            .unwrap()
            .insert(key, b, bytes, usize::MAX, MAX_BYTES)
    }

    pub fn flow(&self, x: i32, z: i32) -> Option<Flow> {
        self.flow_near(x, z, BANK)
    }

    pub(super) fn flow_near(&self, x: i32, z: i32, padding: f64) -> Option<Flow> {
        let r = self.relief(x, z);
        if r.coast <= 0. {
            return None;
        }
        self.basin(r.owner)
            .flow(x.into(), z.into(), r.height, padding)
    }

    pub fn start(&self) -> Option<Start> {
        self.start_candidates().next()
    }

    /// Both the search probe and the candidate must belong to the same
    /// island. Outside that span decoration cannot touch the reservation.
    pub(super) fn start_near(&self, (x, z): Key, margin: i64) -> Option<Start> {
        let limit = i64::from(START_RINGS * START_STEP) + geography::OWNER_SPAN + margin;
        if x.abs() > limit || z.abs() > limit {
            return None;
        }
        self.start()
    }

    /// Keep the primary fixed for map markers and decoration reservations.
    /// Only the player may move to the alternate after inspecting the blocks.
    pub fn start_candidates(&self) -> impl Iterator<Item = Start> + use<> {
        // Like regional plans, rank outside the publication lock. Concurrent
        // cold callers may compute the same immutable result independently.
        let starts = self.starts.get().copied().unwrap_or_else(|| {
            let target = if self.seed % 5 == 1 { 768 } else { 384 };
            let mut seen = Vec::new();
            let mut ranked: [Option<(f64, Start)>; 2] = [None; 2];
            for ring in 0..=START_RINGS {
                for j in -ring..=ring {
                    for i in -ring..=ring {
                        if i.abs().max(j.abs()) != ring {
                            continue;
                        }
                        let r = self.relief(i * START_STEP, j * START_STEP);
                        if r.coast <= 0. || seen.contains(&r.owner) {
                            continue;
                        }
                        seen.push(r.owner);
                        let b = self.basin(r.owner);
                        for &s in &b.starts {
                            let (x, z) = (s.x, s.z);
                            let r = self.relief(x, z);
                            if b.flow(x.into(), z.into(), r.height, BANK).is_some() {
                                continue;
                            }
                            let slope = [(-12, 0), (12, 0), (0, -12), (0, 12)]
                                .into_iter()
                                .map(|(dx, dz)| {
                                    (self.relief(x + dx, z + dz).height - r.height).abs()
                                })
                                .fold(0., f64::max);
                            // Marginal terraces fill unused slots in traversal
                            // order but never outrank a preferred start.
                            let score = if slope > 2. || r.height < 68. {
                                f64::INFINITY
                            } else {
                                slope * 75.
                                    + s.coast_distance.abs_diff(target) as f64 * 0.16
                                    + ((x as f64).hypot(z as f64)) * 0.008
                                    + (r.rainfall - 0.56).abs() * 56.
                            };
                            if let Some(slot) = ranked
                                .iter()
                                .position(|v| v.is_none_or(|(old, _)| score < old))
                                && self.walkable(s)
                            {
                                ranked[slot..].rotate_right(1);
                                ranked[slot] = Some((score, s));
                            }
                        }
                    }
                }
                if ranked[0].is_some_and(|(score, _)| score.is_finite()) {
                    break;
                }
            }
            let starts = ranked.map(|v| v.map(|(_, s)| s));
            let _ = self.starts.set(starts);
            starts
        });
        starts.into_iter().flatten()
    }

    fn walkable(&self, s: Start) -> bool {
        let center = self.surface(s.x, s.z);
        center.water == crate::MapWater::None
            && center.feature != super::Feature::CaveMouth
            && center.height >= 65
            && [-6, 0, 6].into_iter().all(|dx| {
                [-6, 0, 6].into_iter().all(|dz| {
                    let at = self.surface(s.x + dx, s.z + dz);
                    at.water == crate::MapWater::None && at.height.abs_diff(center.height) <= 2
                })
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coarse_pixel_reaches_beyond_its_own_bin() {
        // The reach's western margin starts at X=262, beyond the first bin.
        let basin = Basin {
            climate: Grid {
                width: 0,
                origin: (0, 0),
                seed: 0,
            },
            exposure: vec![],
            origin: (0, 0),
            width: 2,
            bins: vec![vec![], vec![0]],
            starts: vec![],
            reaches: vec![Reach {
                from: (400, 80),
                to: (400, 160),
                up: 81,
                down: 79,
                runoff: 100.,
                lake: false,
            }],
        };
        assert!(basin.flow(254, 120, 84., BANK).is_none());
        let f = basin.flow(254, 120, 84., 256. * 0.55).unwrap();
        assert_eq!((f.distance, f.level), (146., 80));
        assert!(basin.flow(249, 120, 84., 256. * 0.55).is_none());
    }

    #[test]
    fn rounded_channels_reach_their_outlets_without_climbing() {
        let mut samples = 0;
        for seed in crate::report::REPRESENTATIVE_SEEDS {
            let atlas = Atlas::new(seed);
            let s = atlas.start().unwrap();
            let basin = atlas.basin(atlas.relief(s.x, s.z).owner);
            let mut sampler = super::super::Sampler::new(&atlas);
            for reach in basin.reaches.iter().filter(|r| !r.lake) {
                let (x, z) = reach.from;
                let (dx, dz) = (reach.to.0 - x, reach.to.1 - z);
                let steps = dx.abs().max(dz.abs());
                let mut last = i32::MAX;
                for i in 0..=steps {
                    let offset = |d: i64| (d * i + d.signum() * steps / 2) / steps;
                    let p = (x + offset(dx), z + offset(dz));
                    let surface = sampler.sample(p.0, p.1, 0.);
                    assert_ne!(
                        surface.water,
                        crate::MapWater::None,
                        "{seed} {p:?} {reach:?}"
                    );
                    assert!(surface.level > surface.height);
                    assert!(
                        surface.level <= last,
                        "{seed} {p:?} {reach:?} {last} -> {}",
                        surface.level
                    );
                    samples += 1;
                    if surface.water == crate::MapWater::Ocean {
                        break;
                    }
                    last = surface.level;
                }
            }
        }
        assert!(samples > 1000);
    }

    #[test]
    fn large_dry_starts_and_downhill_crossings() {
        let mut crossings = 0;
        let mut lakes = 0;
        for seed in crate::report::REPRESENTATIVE_SEEDS {
            let atlas = Atlas::new(seed);
            let s = atlas.start().unwrap();
            eprintln!("{seed}: {s:?}, {} bytes", atlas.cache_bytes());
            let alternate = atlas.start_candidates().nth(1).unwrap();
            assert_ne!((s.x, s.z), (alternate.x, alternate.z));
            assert!(atlas.walkable(alternate));
            assert_eq!(Atlas::new(seed).start_candidates().nth(1), Some(alternate));
            assert!(s.area >= 2_000_000);
            assert!(atlas.flow(s.x, s.z).is_none());
            let b = atlas.basin(atlas.relief(s.x, s.z).owner);
            for &r in &b.reaches {
                assert!(r.up >= r.down && r.down >= 64);
                lakes += usize::from(r.lake);
                let tile = |(x, z): Key| {
                    (
                        x.div_euclid(super::super::TILE),
                        z.div_euclid(super::super::TILE),
                    )
                };
                if tile(r.from) != tile(r.to) {
                    crossings += 1;
                    assert_eq!(r.sample(r.from).level, r.up);
                    assert_eq!(r.sample(r.to).level, r.down);
                }
            }
        }
        assert!(crossings > 0 && lakes > 0);
    }
}

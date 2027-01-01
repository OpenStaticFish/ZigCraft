use super::{Key, Relief, TILE, id, mix, noise, smooth, unit};

pub(super) const PITCH: i64 = 5888;
const ANCHOR_HALO: i64 = 4;
// Two tiles can share an anchor across both halos, plus one pitch for
// floor division. Samples may lie at opposite ends of those tiles.
pub(super) const OWNER_SPAN: i64 = (2 * ANCHOR_HALO + 1) * PITCH + 2 * TILE;
// Displacement <= 1472 along either axis; ocean depth saturates before
// 2048. Include the runner-up in the halo for the shared strait test.
const HALO: f64 = 1472. + 2048.;

#[derive(Debug)]
struct Segment {
    x: f64,
    z: f64,
    dx: f64,
    dz: f64,
    inv: f64,
    width: f64,
    taper: f64,
}

impl Segment {
    fn field(&self, x: f64, z: f64) -> (f64, f64) {
        let (x, z) = (x - self.x, z - self.z);
        let t = ((x * self.dx + z * self.dz) * self.inv).clamp(0., 1.);
        let (x, z) = (x - t * self.dx, z - t * self.dz);
        let distance = (x * x + z * z).sqrt();
        (self.width + t * self.taper - distance, distance)
    }
}

#[derive(Debug)]
struct Island {
    key: Key,
    uplift: f64,
    shelf: f64,
    segments: Vec<Segment>,
}

impl Island {
    fn new(seed: u64, key: Key) -> Option<Self> {
        let h = id(seed ^ 0xb011, key);
        let rand = |tag: u64| unit(mix(h ^ tag));
        if rand(0) < 0.16 {
            return None;
        }
        let (x, z) = center(key, h);
        let (sin, cos) = (rand(1) * std::f64::consts::TAU).sin_cos();
        let length = if rand(2) < 0.075 {
            5350.
        } else {
            1020. + rand(3) * 1840.
        };
        let width = 960. + rand(4) * 1160.;
        let bend = (rand(5) - 0.5) * length * 0.75;
        let point = |t: f64, v: f64| {
            let u = t * length;
            let v = v + bend * t * t;
            (x + cos * u - sin * v, z + sin * u + cos * v)
        };
        let mut segments = Vec::with_capacity(12);
        let mut add = |a: (f64, f64), b: (f64, f64), w: f64, end: f64| {
            let (dx, dz) = (b.0 - a.0, b.1 - a.1);
            segments.push(Segment {
                x: a.0,
                z: a.1,
                dx,
                dz,
                inv: 1. / (dx * dx + dz * dz),
                width: w,
                taper: end - w,
            });
        };
        let mut prev = point(-1., 0.);
        let mut w = width * (0.32 + rand(6) * 0.46);
        for i in 1..=5 {
            let t = i as f64 * 0.4 - 1.;
            let p = point(t, 420. * (rand(10 + i) - 0.5));
            let next = width * (1.04 - 0.57 * t * t) * (0.8 + rand(20 + i) * 0.4);
            add(prev, p, w, next);
            prev = p;
            w = next;
        }
        for i in 0..3 {
            let t = rand(30 + i) * 1.4 - 0.7;
            let side = if rand(40 + i) < 0.5 { -1. } else { 1. };
            let span = width * (0.85 + rand(50 + i) * 0.85) * side;
            let tip = t + (rand(60 + i) - 0.5) * 0.85;
            add(
                point(t, 0.),
                point(tip, span),
                width * 0.45,
                230. + rand(70 + i) * 450.,
            );
            if rand(80 + i) < 0.58 {
                let v = span + side * (940. + rand(90 + i) * 530.);
                add(
                    point(tip, v),
                    point(tip + 0.24, v + side * 240.),
                    180. + rand(100 + i) * 290.,
                    120.,
                );
            }
        }
        Some(Self {
            key,
            segments,
            uplift: rand(7),
            shelf: rand(8),
        })
    }
}

fn center(key: Key, h: u64) -> (f64, f64) {
    let axis = |k: i64, r| (k * PITCH) as f64 + (unit(mix(h ^ r)) - 0.5) * 3050.;
    (axis(key.0, 111), axis(key.1, 112))
}

/// Bounds of all possible dry samples, including the complete warp envelope
/// and a ring of ocean nodes. Independent of the atlas or chunk request.
pub(super) fn envelope(seed: u64, key: Key) -> Option<(Key, Key)> {
    let island = Island::new(seed, key)?;
    let axis = |x: bool| {
        let mut lo = f64::INFINITY;
        let mut hi = f64::NEG_INFINITY;
        for s in &island.segments {
            let (a, d) = if x { (s.x, s.dx) } else { (s.z, s.dz) };
            let width = s.width + s.taper.max(0.) + 1472.;
            lo = lo.min(a + d.min(0.) - width);
            hi = hi.max(a + d.max(0.) + width);
        }
        (
            (lo.floor() as i64).div_euclid(64) - 1,
            (hi.ceil() as i64).div_euclid(64) + 2,
        )
    };
    Some((axis(true), axis(false)))
}

#[derive(Debug)]
pub(super) struct Region {
    seed: u64,
    islands: Vec<Island>,
}

impl Region {
    pub(super) fn new(seed: u64, key: Key) -> Self {
        let (ox, oz) = (key.0 * TILE, key.1 * TILE);
        let mut islands = Vec::new();
        // Max anchor reach: 5350*1.365 along the axis, <8600 across,
        // plus 2871 radius, 1525 jitter and HALO. Cull by exact segment AABB.
        let anchors =
            |o: i64| o.div_euclid(PITCH) - ANCHOR_HALO..=(o + TILE).div_euclid(PITCH) + ANCHOR_HALO;
        for j in anchors(oz) {
            for i in anchors(ox) {
                if let Some(mut island) = Island::new(seed, (i, j)) {
                    island.segments.retain(|s| {
                        let pad = HALO + s.width + s.taper.max(0.);
                        let near = |v: f64, d: f64, o: i64| {
                            v + d.max(0.) + pad >= o as f64
                                && v + d.min(0.) - pad <= (o + TILE) as f64
                        };
                        near(s.x, s.dx, ox) && near(s.z, s.dz, oz)
                    });
                    if !island.segments.is_empty() {
                        islands.push(island);
                    }
                }
            }
        }
        Self { seed, islands }
    }

    pub(super) fn bytes(&self) -> usize {
        size_of::<Self>()
            + self.islands.capacity() * size_of::<Island>()
            + self
                .islands
                .iter()
                .map(|i| i.segments.capacity() * size_of::<Segment>())
                .sum::<usize>()
    }

    fn field(&self, x: f64, z: f64) -> (f64, Key, f64, f64, f64) {
        let warp = |k| {
            930. * noise(self.seed ^ k, x, z, 1931.)
                + 360. * noise(self.seed ^ (k + 1), x, z, 717.)
                + 126. * noise(self.seed ^ (k + 2), x, z, 256.)
                + 43. * noise(self.seed ^ (k + 3), x, z, 87.)
                + 12. * noise(self.seed ^ (k + 4), x, z, 26.)
        };
        let (u, v) = (x + warp(40), z + warp(50));
        let (mut first, mut second) = (-2048_f64, -2048_f64);
        let mut best = ((0, 0), 0., 0., 0.);
        for island in &self.islands {
            let mut score = -2048.;
            let mut distance = f64::INFINITY;
            for s in &island.segments {
                let (value, d) = s.field(u, v);
                if value > score {
                    score = value;
                }
                distance = distance.min(d + (830. - value - d).max(0.));
            }
            if score > first {
                second = first;
                first = score;
                best = (island.key, distance, island.uplift, island.shelf);
            } else {
                second = second.max(score);
            }
        }
        // Cut a channel where two independent groups would otherwise fuse.
        let gap = 175. + 300. * smooth(0.5 + noise(self.seed ^ 60, x, z, 1470.));
        let protected = (first - second) * 0.75 - gap;
        let coast = first.min(protected);
        (coast, best.0, best.1, best.2, best.3)
    }

    pub(super) fn coast(&self, x: i64, z: i64) -> f64 {
        self.field(x as f64, z as f64).0
    }

    pub(super) fn relief(&self, x: i64, z: i64) -> Relief {
        let (x, z) = (x as f64, z as f64);
        let n = |k, scale| noise(self.seed ^ k, x, z, scale);
        let (coast, owner, distance, uplift, shelf) = self.field(x, z);
        let inland = smooth(coast / 1100.);
        let temperature = (0.54 + 0.52 * n(70, 9300.) + 0.18 * n(71, 1960.)).clamp(0., 1.);
        let ridge = (1. - (distance / 930. + 0.33 * n(72, 490.)).abs())
            .max(0.)
            .powi(2)
            * inland;
        let height = if coast <= 0. {
            let d = -coast;
            let edge = 240.
                + (0.5 + 0.45 * n(83, 1230.) + (shelf - 0.5) * 0.45 * smooth(1. - d / 110.)) * 460.;
            let deep = smooth((d - edge) / 650.);
            let trench = smooth((n(73, 1650.) - 0.3) * 2.) * smooth((d - 980.) / 900.);
            63. - 21. * smooth(d / edge) - deep * (39. + 15. * n(74, 840.) + 33. * trench)
                + n(75, 90.) * 4. * smooth(d / 130.)
        } else {
            let hills = 23. + 16. * n(76, 750.) + 12. * n(77, 325.);
            let peaks = (45. + uplift * 155.) * (0.78 + 0.26 * n(78, 650.) + 0.12 * n(79, 195.));
            64. + 16. * smooth(coast / 425.)
                + inland * hills
                + ridge * peaks
                + n(80, 101.) * 3. * smooth(coast / 75.)
        };
        // Roll off the tallest ridges before the local folds are applied.
        // A hard ceiling here turns the entire summit into a flat terrace.
        let height = if height > 230. {
            230. + 40. * ((height - 230.) / 40.).tanh()
        } else {
            height
        };
        let temperature = (temperature - (height - 90.).max(0.) * 0.0038).max(0.);
        let rainfall =
            (0.54 + 0.45 * n(81, 2630.) + 0.2 * n(82, 812.) + 0.09 * (1. - inland)).clamp(0., 1.);
        Relief {
            owner,
            coast,
            height: height.clamp(-46., 275.),
            ridge,
            temperature,
            rainfall,
        }
    }
}

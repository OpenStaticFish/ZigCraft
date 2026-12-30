//! Tunnels can begin in neighbouring chunks. Replaying their local random
//! streams keeps both sides of a chunk boundary independent of load order.
use super::{
    noise::{Noise, smoothstep, unit},
    random::Random,
};
use zc_voxel::{BlockId as B, CHUNK_AREA, CHUNK_SIZE_X as SIDE, Chunk};

const MIN_COVER: i32 = 8;
const REGION_THRESHOLD: f32 = 0.42;

#[derive(Debug)]
pub(super) struct Caves {
    seed: u64,
    region: Noise,
    worm: Noise,
    cavity: Noise,
    intersection: [Noise; 2],
    cavern: Noise,
}

impl Caves {
    pub(super) fn new(seed: u64) -> Self {
        let mut rng = Random::new(seed.wrapping_add(0xCA7E5EED));
        Self {
            seed,
            region: Noise::new(rng.next()),
            worm: Noise::new(rng.next()),
            cavity: Noise::new(rng.next()),
            intersection: [1005, 1006].map(|offset| Noise::new(seed.wrapping_add(offset))),
            cavern: Noise::new(seed.wrapping_add(1007)),
        }
    }

    pub(super) fn region(&self, x: f32, z: f32) -> f32 {
        unit(self.region.sample(x, z, 900., 3) * 1.4)
    }

    fn cavity(&self, x: f32, y: f32, z: f32, region: f32) -> bool {
        if y < 32. && self.cavern.volume(x, y, z, [384., 128., 384.], 2) > 0.6 + (y / 32.) * 0.2 {
            return true;
        }
        if self.intersection[0].volume(x, y, z, [61.; 3], 3) > 0.5
            && self.intersection[1].volume(x, y, z, [67.; 3], 3) > 0.5
        {
            return true;
        }
        let band = smoothstep(15., 45., y) * (1. - smoothstep(120., 140., y));
        if band < 0.1 {
            return false;
        }
        let v = self.cavity.volume(x, y, z, [50., 40., 50.], 4);
        let region_factor = (region - REGION_THRESHOLD) / (1. - REGION_THRESHOLD);
        v > 0.62 - region_factor * 0.1 * band
    }

    pub(super) fn carve(&self, chunk: &mut Chunk, sea: i32) {
        let (ox, oz) = chunk.pos.origin();
        // Worm and noise carving are idempotent. Carve in-place before ores
        // instead of allocating and later scanning a second voxel volume.
        let mut target = Carver { chunk, ox, oz, sea };
        let center = target.chunk.pos;
        for cz in center.z.saturating_sub(3)..=center.z.saturating_add(3) {
            for cx in center.x.saturating_sub(3)..=center.x.saturating_add(3) {
                if self.region(world(cx, 8), world(cz, 8)) < REGION_THRESHOLD {
                    continue;
                }
                let seed = self
                    .seed
                    .wrapping_add((cx as u64).wrapping_mul(341873128712))
                    .wrapping_add((cz as u64).wrapping_mul(132897987541));
                let mut rng = Random::new(seed);
                for _ in 0..1 + rng.below(3) {
                    self.tunnel(cx, cz, &mut rng, &mut target);
                }
            }
        }
        for i in 0..CHUNK_AREA {
            let x = ox.saturating_add((i % SIDE) as i32) as f32;
            let z = oz.saturating_add((i / SIDE) as i32) as f32;
            let region = self.region(x, z);
            if region < REGION_THRESHOLD {
                continue;
            }
            for y in 1..=i32::from(target.chunk.heightmap[i]) - MIN_COVER {
                if self.cavity(x, y as f32, z, region) {
                    target.carve(i, y as usize);
                }
            }
        }
    }

    fn tunnel(&self, cx: i32, cz: i32, rng: &mut Random, target: &mut Carver<'_>) {
        let mut pos = [
            world(cx, rng.below(16)),
            (15 + rng.below(95)) as f32,
            world(cz, rng.below(16)),
        ];
        let mut dir = [
            rng.unit() * 2. - 1.,
            (rng.unit() * 2. - 1.) * 0.3,
            rng.unit() * 2. - 1.,
        ];
        normalize(&mut dir);
        let length = 80 + rng.below(101);
        let mut radius = 2.5 + rng.unit() * 2.5;
        for _ in 0..length {
            target.sphere(pos, radius);
            for i in 0..3 {
                pos[i] += dir[i] * 1.2;
            }
            let [x, y, z] = pos.map(|v| v * 0.05);
            dir[0] += self.worm.perlin3(x, y, z) * 0.12;
            dir[1] += self.worm.perlin3(x + 100., y, z) * 0.12 * 0.5;
            dir[2] += self.worm.perlin3(x, y + 100., z) * 0.12;
            dir[1] *= 0.95;
            normalize(&mut dir);
            if rng.unit() < 0.1 {
                radius = (radius + (rng.unit() - 0.5) * 0.5).clamp(2.5, 5.);
            }
            if pos[1] < 15. {
                dir[1] = dir[1].abs();
            }
            if pos[1] > 110. {
                dir[1] = -dir[1].abs();
            }
        }
    }
}

fn world(chunk: i32, offset: u32) -> f32 {
    (i64::from(chunk) * 16 + i64::from(offset)).clamp(i64::from(i32::MIN), i64::from(i32::MAX))
        as f32
}
fn normalize(v: &mut [f32; 3]) {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if len > 0.001 {
        for axis in v {
            *axis /= len;
        }
    }
}

struct Carver<'a> {
    chunk: &'a mut Chunk,
    ox: i32,
    oz: i32,
    sea: i32,
}

impl Carver<'_> {
    fn carve(&mut self, i: usize, y: usize) {
        let block = &mut self.chunk.blocks[i + y * CHUNK_AREA];
        if !matches!(*block, B::BEDROCK | B::WATER | B::AIR) {
            *block = if i32::from(self.chunk.heightmap[i]) < self.sea && (y as i32) < self.sea {
                B::WATER
            } else {
                B::AIR
            };
        }
    }

    fn sphere(&mut self, pos: [f32; 3], radius: f32) {
        let [cx, cy, cz] = pos.map(|v| v as i32);
        let r = radius.ceil() as i32;
        let in_bounds = |c: i32, origin: i32| {
            c.saturating_add(r) >= origin
                && c.saturating_sub(r) <= origin.saturating_add(SIDE as i32 - 1)
        };
        if !in_bounds(cx, self.ox) || !in_bounds(cz, self.oz) {
            return;
        }
        for dz in -r..=r {
            let z = cz.saturating_add(dz).saturating_sub(self.oz) as usize;
            if z >= SIDE {
                continue;
            }
            for dx in -r..=r {
                let x = cx.saturating_add(dx).saturating_sub(self.ox) as usize;
                if x >= SIDE {
                    continue;
                }
                let i = x + z * SIDE;
                let max_y = i32::from(self.chunk.heightmap[i]) - MIN_COVER;
                let planar = dx * dx + dz * dz;
                for y in (cy - r).max(1)..=(cy + r).min(max_y) {
                    if ((y - cy) * (y - cy) + planar) as f32 <= radius * radius {
                        self.carve(i, y as usize);
                    }
                }
            }
        }
    }
}

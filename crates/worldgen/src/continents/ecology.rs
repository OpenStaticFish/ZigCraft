use super::{Feature, Key, Sampler, Site, Surface, id, mix, noise, unit};
use crate::MapWater;
use zc_voxel::{Biome, BlockId as B, CHUNK_AREA, Chunk};

pub(super) fn cover(chunk: &mut Chunk, seed: u64, (x, z): Key, i: usize, s: Surface, water: bool) {
    let h = id(seed ^ 400, (x, z));
    let patch = noise(seed ^ 401, x as f64, z as f64, 14.);
    let base = i + (s.height + 65) as usize * CHUNK_AREA;
    if s.water != MapWater::None {
        let depth = s.level - s.height;
        if water && s.relief.temperature < 0.14 && depth <= 7 && patch > -0.25 {
            chunk.blocks[base + (depth - 1) as usize * CHUNK_AREA] = B::ICE;
            return;
        }
        if !water || !(3..=24).contains(&depth) {
            return;
        }
        if s.feature == Feature::Reef && patch > 0. && h % 5 < 4 {
            let count = (1 + (patch * 2.) as usize + (h % 2) as usize).min(depth as usize - 2);
            for j in 0..count {
                chunk.blocks[base + j * CHUNK_AREA] = B::CORAL_BLOCK;
            }
            chunk.blocks[base + count * CHUNK_AREA] = B::CORAL_FAN;
        } else if patch > 0.32 && h % 6 < 2 {
            let tall = depth > 7 && s.relief.temperature < 0.53;
            let count = if tall {
                (depth - 2).min(3 + (h % 9) as i32)
            } else {
                1
            };
            for j in 0..count {
                chunk.blocks[base + j as usize * CHUNK_AREA] =
                    if tall { B::KELP } else { B::SEAGRASS };
            }
        }
    } else if s.biome == Biome::Desert && patch > 0.52 && h.is_multiple_of(29) {
        for dy in 0..=1 + (mix(h) % 2) as usize {
            chunk.blocks[base + dy * CHUNK_AREA] = B::CACTUS;
        }
    } else if s.top == B::GRASS && patch > 0.12 && unit(h) < 0.12 + 0.28 * patch {
        chunk.blocks[base] = match mix(h) % 16 {
            0..=2 if patch > 0.47 => B::FLOWER_YELLOW,
            3..=4 if s.wetness > 0.55 => B::FLOWER_RED,
            _ => B::TALL_GRASS,
        };
    }
}

// Jitter is confined to the cell interior. Query the canopy halo even
// when the trunk is in the next chunk; emit only this chunk's intersection.
pub(super) fn stamp(
    chunk: &mut Chunk,
    (ox, oz): Key,
    sampler: &mut Sampler<'_>,
    site: Option<Site>,
    neighbor_site: impl Fn(&mut Sampler<'_>, Key) -> Option<Site>,
) {
    let seed = sampler.atlas.seed;
    // Farthest root from the chunk origin plus the start clearing.
    let start = sampler.atlas.start_near((ox, oz), 18 + 10);
    let home = Site::cell((ox, oz));
    let clear = |x: i64, z: i64, r: u64| {
        start.is_some_and(|p| x.abs_diff(p.x.into()) <= r && z.abs_diff(p.z.into()) <= r)
    };
    let mut put = |x: i64, y: i32, z: i64, b: B| {
        if !(ox..ox + 16).contains(&x) || !(oz..oz + 16).contains(&z) {
            return;
        }
        let i = (x - ox) as usize + (z - oz) as usize * 16 + (y + 64) as usize * CHUNK_AREA;
        if !chunk.blocks[i].def().is_solid || (chunk.blocks[i].is_leaves() && !b.is_leaves()) {
            chunk.blocks[i] = b;
        }
    };
    for j in (oz - 3).div_euclid(6)..=(oz + 18).div_euclid(6) {
        for i in (ox - 3).div_euclid(6)..=(ox + 18).div_euclid(6) {
            let key = id(seed ^ 410, (i, j));
            let x = i * 6 + 1 + (key % 4) as i64;
            let z = j * 6 + 1 + (mix(key) % 4) as i64;
            if !(ox - 3..=ox + 18).contains(&x)
                || !(oz - 3..=oz + 18).contains(&z)
                || clear(x, z, 10)
            {
                continue;
            }
            let s = sampler.sample(x, z, 0.);
            let (log, leaf, chance) = match s.biome {
                Biome::BirchForest => (B::BIRCH_LOG, B::BIRCH_LEAVES, 0.70),
                Biome::Forest if key % 5 == 1 => (B::BIRCH_LOG, B::BIRCH_LEAVES, 0.76),
                Biome::Forest => (B::WOOD, B::LEAVES, 0.84),
                Biome::Taiga | Biome::SnowyTaiga => (B::SPRUCE_LOG, B::SPRUCE_LEAVES, 0.68),
                Biome::Jungle => (B::JUNGLE_LOG, B::JUNGLE_LEAVES, 0.94),
                Biome::Savanna => (B::ACACIA_LOG, B::ACACIA_LEAVES, 0.13),
                Biome::MangroveSwamp => (B::MANGROVE_LOG, B::MANGROVE_LEAVES, 0.52),
                _ if s.top == B::GRASS => (B::WOOD, B::LEAVES, 0.018),
                _ => continue,
            };
            if unit(mix(key ^ 1)) > chance {
                continue;
            }
            // Buffered reservations stay inside their own 128-block cell,
            // but a crown can cross it. Every chunk must ask the root's cell.
            let reservation = if Site::cell((x, z)) == home {
                site
            } else {
                neighbor_site(sampler, (x, z))
            };
            if reservation.is_some_and(|p| p.reserves((x, z), 3)) {
                continue;
            }
            if matches!(s.biome, Biome::Forest | Biome::BirchForest | Biome::Taiga)
                && mix(key ^ 3).is_multiple_of(19)
            {
                // A fallen trunk lies flat only where every segment has support.
                if (-2..=2).all(|dx| {
                    let p = sampler.sample(x + dx, z, 0.);
                    p.height == s.height && p.water == MapWater::None
                }) {
                    for dx in -2..=2 {
                        put(x + dx, s.height + 1, z, log);
                    }
                    continue;
                }
            }
            if log == B::MANGROVE_LOG {
                for (dx, dz) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                    let foot = sampler.sample(x + dx, z + dz, 0.);
                    if foot.height.abs_diff(s.height) <= 2 {
                        for y in foot.height + 1..=s.height + 2 {
                            put(x + dx, y, z + dz, B::MANGROVE_ROOTS);
                        }
                    }
                }
            }
            let conifer = log == B::SPRUCE_LOG;
            let height = 4
                + (mix(key ^ 2) % 4) as i32
                + if conifer || log == B::JUNGLE_LOG {
                    3
                } else {
                    0
                };
            let top = s.height + height;
            for y in s.height + 1..=top {
                put(x, y, z, log);
            }
            for dy in (if conifer { -5 } else { -2 })..=1 {
                let radius = if dy == 1 {
                    1
                } else if conifer {
                    1 + (-dy % 2)
                } else if dy == 0 {
                    2
                } else {
                    3
                };
                for v in -radius..=radius {
                    for u in -radius..=radius {
                        let d = u * u + v * v;
                        if d <= radius * radius + 1
                            && (d < radius * radius || id(key ^ dy as u64, (u, v)) % 5 < 4)
                        {
                            put(x + u, top + dy as i32, z + v, leaf);
                        }
                    }
                }
            }
        }
    }
}

//! Folded strata and intersecting galleries. Each field is evaluated once
//! per horizontal column, then only its vertical intervals need testing.
use super::{Feature, Key, Surface, id, mix, noise, smooth};
use crate::{GeneratorOptions, MapWater};
use zc_voxel::{BlockId as B, CHUNK_AREA, Chunk};

struct Void {
    floor: i32,
    roof: i32,
    table: i32,
    fluid: B,
}

impl Void {
    fn new(y: f64, radius: f64, table: i32, fluid: B) -> Self {
        Self {
            floor: (y - radius).ceil() as i32,
            roof: (y + radius).floor() as i32,
            table,
            fluid,
        }
    }
}

pub(super) fn fill(
    chunk: &mut Chunk,
    seed: u64,
    (x, z): Key,
    i: usize,
    s: Surface,
    opts: GeneratorOptions,
) {
    let n = |k, scale| noise(seed ^ k, x as f64, z as f64, scale);
    let hash = id(seed ^ 300, (x, z));
    let province = n(301, 580.);
    let dip = (n(302, 157.) * 17. + n(303, 49.) * 3.).round() as i32;
    let soil = (3. + n(304, 28.) * 2. - s.relief.ridge * 4.).round() as i32;
    let bottom = -64 + (hash % 5) as i32;
    let lens = |k| id(seed ^ k, (x.div_euclid(5), z.div_euclid(5)));
    let mut rock = |y: i32| {
        let bed = (y + dip).rem_euclid(43);
        let host = match bed {
            0..=7 if province > 0.32 => B::TERRACOTTA,
            8..=10 if province > 0.32 => B::WHITE_TERRACOTTA,
            20..=26 if province < -0.38 => B::GRAY_TERRACOTTA,
            15..=17 if y > 40 && province > 0. => B::CLAY,
            _ => B::STONE,
        };
        chunk.blocks[i + (y + 64) as usize * CHUNK_AREA] = if y <= bottom {
            B::BEDROCK
        } else if y == s.height {
            s.top
        } else if y > s.height - soil {
            s.biome.filler_block()
        } else {
            host
        };
    };
    for y in -64..=s.height {
        rock(y);
    }
    for (k, ore, lo, span) in [
        (305, B::COAL_ORE, 30, 84),
        (306, B::IRON_ORE, -34, 102),
        (307, B::GOLD_ORE, -55, 49),
    ] {
        let key = lens(k);
        if key % 10 >= if ore == B::GOLD_ORE { 2 } else { 6 } {
            continue;
        }
        let y = lo + (mix(key) % span) as i32 + dip / 4;
        for y in y..=y + ((hash >> 12) % 3) as i32 {
            if y < -58 || y >= s.height - 3 {
                continue;
            }
            let b = &mut chunk.blocks[i + (y + 64) as usize * CHUNK_AREA];
            if *b == B::STONE {
                *b = ore;
            }
        }
    }
    if opts.water {
        for y in s.height + 1..=s.level {
            chunk.blocks[i + (y + 64) as usize * CHUNK_AREA] = B::WATER;
        }
    }
    if !opts.caves {
        return;
    }
    // Warped zero contours yield connected tubes with varying grade. A
    // separate chamber field widens junctions without flooding the network.
    let tube = |k, scale, span| {
        let d = n(k, scale) + 0.17 * n(k + 1, 23.);
        span * (1. - (d * 6.).powi(2)).max(0.).sqrt()
    };
    let deep = n(310, 105.) * 12. - 29.;
    let heat = smooth((n(311, 340.) - 0.47) * 4.);
    let hollow = smooth((n(312, 74.) - 0.40) * 2.5);
    let pool = n(313, 320.);
    let cuts = [
        Void::new(
            deep,
            tube(314, 86., 6.) + hollow * 14.,
            if heat > 0.6 { -42 } else { -64 },
            B::LAVA,
        ),
        Void::new(
            17. + n(316, 160.) * 18.,
            tube(317, 119., 8.) + hollow * 12.,
            if pool > 0.18 { 7 } else { -64 },
            B::WATER,
        ),
        Void::new(29. + n(319, 133.) * 24., tube(320, 53., 3.7), -64, B::AIR),
        Void::new(72. + n(322, 154.) * 24., tube(323, 82., 6.), -64, B::AIR),
        Void::new(
            71. + n(325, 46.) * 3.,
            if s.feature == Feature::Bluff {
                tube(326, 64., 5.)
            } else {
                0.
            },
            -64,
            B::AIR,
        ),
    ];
    let cover = if s.water != MapWater::None {
        9
    } else if matches!(s.feature, Feature::Bluff | Feature::Ridge | Feature::Hills) {
        1
    } else {
        5
    };
    for cut in cuts {
        if cut.floor >= cut.roof {
            continue;
        }
        for y in cut.floor.max(-57)..=cut.roof.min(s.height - cover) {
            let wet = y <= cut.table && (opts.water || cut.fluid != B::WATER);
            chunk.blocks[i + (y + 64) as usize * CHUNK_AREA] = if wet { cut.fluid } else { B::AIR };
        }
    }
}

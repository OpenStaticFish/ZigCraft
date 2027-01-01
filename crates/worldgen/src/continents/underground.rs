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

// The same tilted tube intersects both the hillside and its interior.
// Where the roof would meet open sky the floor becomes the natural top.
fn entrance(seed: u64, (x, z): Key, feature: Feature) -> Option<Void> {
    let n = |k, scale| noise(seed ^ k, x as f64, z as f64, scale);
    let (y, field) = match feature {
        Feature::Bluff => (72. + n(325, 46.) * 3., n(326, 64.) + 0.17 * n(327, 23.)),
        Feature::Hills | Feature::Ridge => {
            (113. + n(328, 238.) * 28., n(329, 93.) + 0.19 * n(330, 27.))
        }
        _ => return None,
    };
    let radius = 6. * (1. - (field * 7.).powi(2)).max(0.).sqrt();
    (radius >= 1.5).then(|| Void::new(y, radius, -64, B::AIR))
}

pub(super) fn mouth(seed: u64, p: Key, feature: Feature, height: i32) -> Option<i32> {
    let cut = entrance(seed, p, feature)?;
    (height >= cut.floor && height <= cut.roof && cut.floor > 65).then_some(cut.floor - 1)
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
        let cell = (x.div_euclid(12), z.div_euclid(12));
        let key = id(seed ^ k, cell);
        let radius = if key.is_multiple_of(17) { 5.8 } else { 2.9 };
        let u = (x.rem_euclid(12) - 6) as f64;
        let v = (z.rem_euclid(12) - 6) as f64;
        let section = 1. - (u * u + v * v * 1.6) / (radius * radius);
        if section <= 0. || (ore == B::GOLD_ORE && key % 5 > 1) {
            continue;
        }
        let uplift = if ore == B::GOLD_ORE {
            0
        } else {
            (s.relief.ridge * 42.) as i32
        };
        let y = lo + (mix(key) % span) as i32 + dip / 4 + uplift;
        for y in y..=y + (section.sqrt() * radius * 0.65) as i32 {
            if y < -58 || y >= s.height - 3 {
                continue;
            }
            let b = &mut chunk.blocks[i + (y + 64) as usize * CHUNK_AREA];
            if *b == B::STONE || (*b == B::GRAY_TERRACOTTA && ore == B::IRON_ORE) {
                *b = ore;
            }
        }
    }
    if opts.water && s.water != MapWater::None {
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
    // Each connected wet province has a flat table. A rock band wider
    // than one voxel separates the high springs from the lower galleries.
    let table = if pool > 0.55 {
        18
    } else if pool > 0.18 {
        7
    } else {
        -64
    };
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
            table,
            B::WATER,
        ),
        Void::new(29. + n(319, 133.) * 24., tube(320, 53., 3.7), -64, B::AIR),
        Void::new(72. + n(322, 154.) * 24., tube(323, 82., 6.), -64, B::AIR),
    ];
    let cover = if s.water != MapWater::None {
        9
    } else if matches!(s.feature, Feature::Bluff | Feature::Ridge | Feature::Hills) {
        1
    } else {
        5
    };
    // A narrow vertical fault joins the two upper systems. The undisturbed
    // roof above lowlands and wetlands keeps a continuous aquifer seal.
    let shaft = (n(331, 68.).abs() < 0.055 && n(332, 54.).abs() < 0.085)
        .then(|| Void::new(53., 32., -64, B::AIR));
    // A steep sheet of fractured rock. Evaluate the signed distance in XYZ
    // only in the height interval where a fracture can intersect this column.
    let fault = n(333, 129.) + n(334, 35.) * 0.2;
    if fault.abs() < 0.25 && s.height > 67 && pool < 0.12 {
        let offset = n(335, 54.);
        for y in -12..=(s.height - cover).min(64) {
            let distance = fault + offset * (y as f64 - 25.) * 0.0028;
            let radius = 0.034 + 0.02 * (y as f64 * 0.18 + offset * 3.).sin();
            if distance.abs() < radius {
                chunk.blocks[i + (y + 64) as usize * CHUNK_AREA] = B::AIR;
            }
        }
    }
    for cut in cuts
        .into_iter()
        .chain(shaft)
        .chain(entrance(seed, (x, z), s.feature))
    {
        if cut.floor >= cut.roof {
            continue;
        }
        for y in cut.floor.max(-57)..=cut.roof.min(s.height - cover) {
            // Leave a rock septum between the deep thermal and water systems.
            if y <= -39 && cut.fluid != B::LAVA {
                continue;
            }
            if (-38..=-37).contains(&y) && (heat > 0.15 || pool > 0.16) {
                continue;
            }
            if (-36..=7).contains(&y) && (pool - 0.18).abs() < 0.012 {
                continue;
            }
            if (8..=18).contains(&y) && (pool - 0.55).abs() < 0.012 {
                continue;
            }
            if y <= -42 && (heat - 0.6).abs() < 0.045 {
                continue;
            }
            let fluid = if opts.water && (-36..=table).contains(&y) {
                B::WATER
            } else if y <= cut.table && cut.fluid == B::LAVA {
                B::LAVA
            } else {
                B::AIR
            };
            chunk.blocks[i + (y + 64) as usize * CHUNK_AREA] = fluid;
        }
    }
    // Mineral growth is embedded into a dry ceiling. Check its actual host
    // after intersecting all voids so crystals cannot float over a junction.
    if hollow > 0.35 && province < 0.15 && hash.is_multiple_of(31) {
        for y in (-35..s.height.min(40)).rev() {
            let cell = i + (y + 64) as usize * CHUNK_AREA;
            if chunk.blocks[cell] == B::AIR && chunk.blocks[cell + CHUNK_AREA] == B::STONE {
                chunk.blocks[cell + CHUNK_AREA] = B::GLOWSTONE;
                break;
            }
        }
    }
}

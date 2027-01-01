use clap::Parser;
use std::io::{self, BufWriter, Write};
use zc_voxel::ChunkPos;
use zc_worldgen::report::{Area, REPRESENTATIVE_SEEDS, TerrainReport};
use zc_worldgen::{Generator, GeneratorId, OverworldRevision};

/// Survey terrain and compare the five region roles.
#[derive(Parser)]
struct Args {
    #[arg(long, default_value="overworld",value_parser=["overworld","continents"])]
    generator: String,
    /// Report ranked Continents starts separately from the two fixed survey windows.
    #[arg(long)]
    starts: bool,
    /// Survey revision 3, as used by saves without revision metadata.
    #[arg(long)]
    legacy: bool,
    /// Time full chunk generation near spawn separately from the column survey.
    #[arg(long)]
    time_chunks: bool,
    /// Compare both generators at their respective starts, without lighting.
    #[arg(long)]
    compare: bool,
    /// Nearest exploration targets on a fixed grid around the ranked start.
    #[arg(long)]
    route: bool,
    /// Split submerged terrain into ocean and inland water, excluding dry banks.
    #[arg(long)]
    water_coverage: bool,
    /// Defaults to five Overworld seeds or 32 Continents seeds. Repeat to survey more seeds.
    #[arg(long)]
    seed: Vec<u64>,
    #[arg(long,default_value_t = -256,allow_negative_numbers = true)]
    origin_x: i32,
    #[arg(long,default_value_t = -256,allow_negative_numbers = true)]
    origin_z: i32,
    #[arg(long, default_value_t = 512)]
    width: u32,
    #[arg(long, default_value_t = 512)]
    depth: u32,
}

fn main() -> io::Result<()> {
    let args = Args::parse();
    if args.compare || args.route {
        let seeds = if args.seed.is_empty() {
            &REPRESENTATIVE_SEEDS[..]
        } else {
            &args.seed
        };
        for &seed in seeds {
            if args.compare {
                for id in [GeneratorId::Overworld, GeneratorId::Continents] {
                    measure(seed, id);
                }
            }
            if args.route {
                route(seed)?;
            }
        }
        return Ok(());
    }
    if args.generator == "continents" {
        if args.legacy
            || args.time_chunks
            || args.water_coverage
            || args.width != 512
            || args.depth != 512
            || args.origin_x != -256
            || args.origin_z != -256
        {
            return Err(io::Error::other(
                "Continents surveys use fixed windows; only --starts and --seed apply",
            ));
        }
        return zc_worldgen::continents::survey::report(
            &args.seed,
            args.starts,
            &mut io::stdout().lock(),
        );
    }
    if args.starts {
        return Err(io::Error::other("--starts requires --generator continents"));
    }
    let area = Area {
        origin_x: args.origin_x,
        origin_z: args.origin_z,
        width: args.width,
        depth: args.depth,
    };
    let seeds = if args.seed.is_empty() {
        &REPRESENTATIVE_SEEDS[..]
    } else {
        &args.seed
    };
    let mut out = BufWriter::new(io::stdout().lock());
    let revision = if args.legacy {
        OverworldRevision::V3
    } else {
        OverworldRevision::default()
    };
    for (i, &seed) in seeds.iter().enumerate() {
        if i > 0 {
            writeln!(out)?;
        }
        let report = TerrainReport::sample_revision(seed, area, revision)?;
        report.write(&mut out)?;
        if args.water_coverage {
            let stats = &report.statistics;
            writeln!(
                out,
                "submerged: ocean={:.2}% inland={:.2}%",
                stats.ocean_water_ratio * 100.,
                stats.inland_water_ratio * 100.
            )?;
        }
        if args.time_chunks {
            let generator = Generator::with_revision(
                GeneratorId::Overworld,
                seed,
                Default::default(),
                revision,
            );
            let start = std::time::Instant::now();
            for z in -4..4 {
                for x in -4..4 {
                    std::hint::black_box(generator.generate(ChunkPos::new(x, z)));
                }
            }
            writeln!(
                out,
                "64 chunks: {:.3} ms/chunk",
                start.elapsed().as_secs_f64() * 1000. / 64.
            )?;
        }
    }
    out.flush()
}

fn measure(seed: u64, id: GeneratorId) {
    use std::time::Instant;
    use zc_worldgen::map::{self, MapPass, MapView};
    let start = Instant::now();
    let generator = Generator::new(id, seed);
    let (x, z) = generator.spawn().unwrap_or((8, 8));
    let center = ChunkPos::from_world(x, z);
    std::hint::black_box(generator.generate(center));
    let cold = start.elapsed();
    let mut samples = Vec::new();
    for dz in -8..8 {
        for dx in -8..8 {
            let now = Instant::now();
            std::hint::black_box(generator.generate(ChunkPos::new(center.x + dx, center.z + dz)));
            samples.push(now.elapsed().as_micros());
        }
    }
    samples.sort_unstable();
    let view = MapView {
        center_x: x as f32,
        center_z: z as f32,
        scale: 2.,
        width: 512,
        height: 512,
    };
    let before = Instant::now();
    std::hint::black_box(
        map::render(&generator, view, MapPass::Full, |_, _| None, || false).unwrap(),
    );
    println!(
        "{seed} {id} cold_us={} p50_us={} p95_us={} map_us={} cache_bytes={}",
        cold.as_micros(),
        samples[127],
        samples[243],
        before.elapsed().as_micros(),
        generator.cache_bytes()
    );
}

fn route(seed: u64) -> io::Result<()> {
    use std::collections::BTreeMap;
    use zc_voxel::Biome;
    use zc_worldgen::continents::{Atlas, Feature};
    let atlas = Atlas::new(seed);
    let start = atlas
        .start()
        .ok_or_else(|| io::Error::other("no ranked start"))?;
    let origin = atlas.surface(start.x, start.z);
    println!(
        "{seed} Start {} {} {} {:?}",
        start.x, origin.height, start.z, origin.biome
    );
    let mut nearest = BTreeMap::new();
    let mut openings = Vec::new();
    let mut summit = (origin.height, start.x, start.z);
    for z in (-3072..=3072).step_by(128) {
        for x in (-3072..=3072).step_by(128) {
            if let Some(site) = atlas.site(start.x + x, start.z + z) {
                let (x, z) = (site.center.0 as i32, site.center.1 as i32);
                let distance = (x - start.x).pow(2) + (z - start.z).pow(2);
                let candidate = (distance, x, site.floor, z, atlas.surface(x, z).level);
                let old = nearest
                    .entry(format!("{:?}", site.kind))
                    .or_insert(candidate);
                *old = (*old).min(candidate);
            }
        }
    }
    for dz in (-3072..=3072).step_by(16) {
        for dx in (-3072..=3072).step_by(16) {
            let (x, z) = (start.x + dx, start.z + dz);
            let s = atlas.surface(x, z);
            if s.relief.owner != origin.relief.owner && s.water != zc_worldgen::MapWater::Ocean {
                continue;
            }
            summit = summit.max((s.height, x, z));
            let what = match s.feature {
                Feature::River
                | Feature::CaveMouth
                | Feature::Lake
                | Feature::Reef
                | Feature::Bluff
                | Feature::Pass
                | Feature::Beach
                | Feature::Ridge
                | Feature::Estuary => format!("{:?}", s.feature),
                _ if matches!(
                    s.biome,
                    Biome::Forest | Biome::BirchForest | Biome::Taiga | Biome::Jungle
                ) =>
                {
                    "Forest".into()
                }
                _ => continue,
            };
            let candidate = (dx * dx + dz * dz, x, s.height, z, s.level);
            if s.feature == Feature::CaveMouth {
                openings.push(candidate);
                continue;
            }
            let old = nearest.entry(what).or_insert(candidate);
            *old = (*old).min(candidate);
        }
    }
    for (name, (_, x, y, z, level)) in nearest {
        println!("{seed} {name} {x} {y} {z} level={level}");
    }
    let (y, x, z) = summit;
    println!("{seed} Summit {x} {y} {z}");
    let generator = Generator::new(GeneratorId::Continents, seed);
    // A skylight or a shallow rock shelf can also expose the floor of a
    // tube. Only recommend an approach that actually leads under the hill.
    openings.sort_unstable();
    for (_, x, y, z, _) in openings {
        if let Some(yaw) = tunnel(&generator, x, y, z) {
            println!("{seed} CaveMouth {x} {y} {z} yaw={yaw}");
            break;
        }
    }
    // Find a dry, naturally lit gallery with a clear line of sight. Keep
    // the camera below zero and record its yaw for repeatable comparisons.
    for dz in (-768..=768).step_by(64) {
        for dx in (-768..=768).step_by(64) {
            let pos = ChunkPos::from_world(start.x + dx, start.z + dz);
            let c = generator.generate(pos);
            for i in 16 * 256..64 * 256 {
                use zc_voxel::BlockId as B;
                if c.blocks[i] != B::GLOWSTONE {
                    continue;
                }
                let (x, y, z) = ((i % 16) as i32, (i / 256) as i32, ((i / 16) % 16) as i32);
                for (u, v, yaw) in [(1, 0, 180), (-1, 0, 0), (0, 1, -90), (0, -1, 90)] {
                    if (0..=6).all(|n| {
                        let (a, b) = (x + n * u, z + n * v);
                        (0..16).contains(&a)
                            && (0..16).contains(&b)
                            && (1..=4).all(|h| {
                                c.block(a as usize, (y - h) as usize, b as usize) == B::AIR
                            })
                    }) {
                        println!(
                            "{seed} Gallery {} {} {} yaw={yaw}",
                            pos.x * 16 + x + 6 * u,
                            y - 68,
                            pos.z * 16 + z + 6 * v
                        );
                        return Ok(());
                    }
                }
            }
        }
    }
    Ok(())
}

fn tunnel(g: &Generator, x: i32, y: i32, z: i32) -> Option<i32> {
    use zc_voxel::BlockId as B;
    let mut chunks = std::collections::HashMap::new();
    'direction: for (dx, dz, yaw) in [(1, 0, 0), (-1, 0, 180), (0, 1, 90), (0, -1, -90)] {
        if g.sample_at(x + 12 * dx, z + 12 * dz).terrain_height < y + 5 {
            continue;
        }
        let mut floor = y;
        for n in 0..=12 {
            let (x, z) = (x + n * dx, z + n * dz);
            let pos = ChunkPos::from_world(x, z);
            let c = chunks.entry(pos).or_insert_with(|| g.generate(pos));
            let (u, v) = (x.rem_euclid(16) as usize, z.rem_euclid(16) as usize);
            let block = |h: i32| c.block(u, (h + 64) as usize, v);
            let Some(h) = (floor - 1..=floor + 1).find(|&h| {
                block(h).def().is_solid && block(h + 1) == B::AIR && block(h + 2) == B::AIR
            }) else {
                continue 'direction;
            };
            floor = h;
            if n >= 8 && i32::from(c.heightmap[u + 16 * v]) < floor + 6 {
                continue 'direction;
            }
        }
        return Some(yaw);
    }
    None
}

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
    for dz in (-3072..=3072).step_by(16) {
        for dx in (-3072..=3072).step_by(16) {
            let (x, z) = (start.x + dx, start.z + dz);
            let s = atlas.surface(x, z);
            if s.relief.owner != origin.relief.owner && s.water != zc_worldgen::MapWater::Ocean {
                continue;
            }
            let what = match s.feature {
                Feature::River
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
            let old = nearest.entry(what).or_insert(candidate);
            *old = (*old).min(candidate);
        }
    }
    for (name, (_, x, y, z, level)) in nearest {
        println!("{seed} {name} {x} {y} {z} level={level}");
    }
    Ok(())
}

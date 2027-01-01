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

use clap::Parser;
use std::io::{self, BufWriter, Write};
use zc_worldgen::report::{Area, REPRESENTATIVE_SEEDS, TerrainReport};

/// Survey terrain and compare the five region roles.
#[derive(Parser)]
struct Args {
    /// Defaults to all five representative seeds. Repeat to survey more seeds.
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
    for (i, &seed) in seeds.iter().enumerate() {
        if i > 0 {
            writeln!(out)?;
        }
        TerrainReport::sample(seed, area)?.write(&mut out)?;
    }
    out.flush()
}

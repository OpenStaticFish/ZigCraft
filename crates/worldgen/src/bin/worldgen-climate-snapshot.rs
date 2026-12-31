use anyhow::{Context, Result};
use clap::{Parser, ValueEnum};
use std::io::{self, BufWriter, Write};
use std::path::PathBuf;
use zc_worldgen::OverworldRevision;
use zc_worldgen::climate::{ClimateGrid, Field};

#[derive(Clone, Copy, ValueEnum)]
enum Format {
    Json,
    Ppm,
}

/// Export deterministic overworld climate samples as JSON or a PPM heatmap.
#[derive(Parser)]
struct Args {
    /// Sample revision 3, as used by saves without revision metadata.
    #[arg(long)]
    legacy: bool,
    #[arg(long, default_value_t = 42)]
    seed: u64,
    #[arg(long,default_value_t=-256,allow_negative_numbers=true)]
    origin_x: i32,
    #[arg(long,default_value_t=-256,allow_negative_numbers=true)]
    origin_z: i32,
    #[arg(long, default_value_t = 128)]
    width: u32,
    #[arg(long, default_value_t = 128)]
    depth: u32,
    #[arg(long, default_value_t = 4.)]
    step: f32,
    #[arg(long, default_value_t = 0)]
    reduction: u8,
    #[arg(long, value_enum, default_value = "json")]
    format: Format,
    /// One of temperature, humidity, continentalness, erosion, ruggedness,
    /// river_mask, ridge_mask, cave_region, elevation or height.
    #[arg(long, default_value = "temperature")]
    field: String,
    /// Use "-" to write to stdout.
    #[arg(long, default_value = "target/worldgen-climate-snapshot.json")]
    output: PathBuf,
}

fn main() -> Result<()> {
    let args = Args::parse();
    let field = Field::parse(&args.field).context("unknown heatmap field")?;
    let snapshot = ClimateGrid {
        seed: args.seed,
        origin_x: args.origin_x,
        origin_z: args.origin_z,
        width: args.width,
        depth: args.depth,
        step: args.step,
        reduction: args.reduction,
    }
    .capture_revision(if args.legacy {
        OverworldRevision::V3
    } else {
        OverworldRevision::default()
    })?;
    let writer: Box<dyn Write> = if args.output.as_os_str() == "-" {
        Box::new(io::stdout().lock())
    } else {
        if let Some(dir) = args.output.parent() {
            std::fs::create_dir_all(dir)?;
        }
        Box::new(std::fs::File::create(&args.output)?)
    };
    let mut out = BufWriter::new(writer);
    match args.format {
        Format::Json => snapshot.write_json(&mut out)?,
        Format::Ppm => snapshot.write_ppm(&mut out, field)?,
    }
    out.flush()?;
    Ok(())
}

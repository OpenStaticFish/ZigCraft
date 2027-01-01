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
    #[arg(long,default_value="overworld",value_parser=["overworld","continents"])]
    generator: String,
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
    #[arg(long, default_value = "4")]
    step: String,
    #[arg(long, default_value_t = 0)]
    reduction: u8,
    #[arg(long, value_enum, default_value = "json")]
    format: Format,
    /// One of temperature, humidity, continentalness, erosion, ruggedness,
    /// river_mask, ridge_mask, cave_region, elevation or height. Continents:
    /// terrain, ownership, depth, climate, temperature, ridges, drainage,
    /// spawn or game-map (the playable full map pass).
    #[arg(long, default_value = "temperature")]
    field: String,
    /// Use "-" to write to stdout.
    #[arg(long, default_value = "target/worldgen-climate-snapshot.json")]
    output: PathBuf,
}

fn main() -> Result<()> {
    let args = Args::parse();
    if args.generator == "continents" {
        anyhow::ensure!(
            !args.legacy && args.reduction == 0,
            "Continents has no legacy revision or reduction"
        );
        anyhow::ensure!(
            matches!(args.format, Format::Ppm),
            "Continents preview requires --format ppm"
        );
        return preview(&args);
    }
    let field = Field::parse(&args.field).context("unknown heatmap field")?;
    let snapshot = ClimateGrid {
        seed: args.seed,
        origin_x: args.origin_x,
        origin_z: args.origin_z,
        width: args.width,
        depth: args.depth,
        step: args.step.parse().context("invalid Overworld step")?,
        reduction: args.reduction,
    }
    .capture_revision(if args.legacy {
        OverworldRevision::V3
    } else {
        OverworldRevision::default()
    })?;
    let mut out = writer(&args)?;
    match args.format {
        Format::Json => snapshot.write_json(&mut out)?,
        Format::Ppm => snapshot.write_ppm(&mut out, field)?,
    }
    out.flush()?;
    Ok(())
}

fn writer(args: &Args) -> Result<BufWriter<Box<dyn Write>>> {
    let writer: Box<dyn Write> = if args.output.as_os_str() == "-" {
        Box::new(io::stdout().lock())
    } else {
        if let Some(dir) = args.output.parent() {
            std::fs::create_dir_all(dir)?;
        }
        Box::new(std::fs::File::create(&args.output)?)
    };
    Ok(BufWriter::new(writer))
}

fn preview(args: &Args) -> Result<()> {
    use zc_worldgen::continents::{Atlas, survey::Layer};
    let atlas = Atlas::new(args.seed);
    let step: i32 = args.step.parse().context("use a positive integer step")?;
    anyhow::ensure!(step > 0, "use a positive integer step");
    for (size, origin) in [(args.width, args.origin_x), (args.depth, args.origin_z)] {
        anyhow::ensure!(
            (1..=8192).contains(&size)
                && i64::from(origin) + i64::from(size - 1) * i64::from(step) <= i32::MAX as i64,
            "preview outside world or image bounds"
        );
    }
    if args.field == "game-map" {
        use zc_worldgen::{
            Generator, GeneratorId,
            map::{self, MapPass, MapView},
        };
        let generator = Generator::new(GeneratorId::Continents, args.seed);
        let view = MapView {
            center_x: args.origin_x as f32 + args.width as f32 * step as f32 * 0.5,
            center_z: args.origin_z as f32 + args.depth as f32 * step as f32 * 0.5,
            scale: step as f32,
            width: args.width,
            height: args.depth,
        };
        let pixels = map::render(&generator, view, MapPass::Full, |_, _| None, || false)
            .context("invalid game map view")?;
        let mut out = writer(args)?;
        writeln!(out, "P6\n{} {}\n255", args.width, args.depth)?;
        for pixel in pixels.as_chunks::<4>().0 {
            out.write_all(&pixel[..3])?;
        }
        return Ok(out.flush()?);
    }
    let layer = Layer::from_str(&args.field, false).map_err(anyhow::Error::msg)?;
    let mut out = writer(args)?;
    writeln!(out, "P6\n{} {}\n255", args.width, args.depth)?;
    let coord = |o: i32, i: u32| (i64::from(o) + i64::from(i) * i64::from(step)) as i32;
    for j in 0..args.depth {
        for i in 0..args.width {
            let x = coord(args.origin_x, i);
            let z = coord(args.origin_z, j);
            out.write_all(&layer.color(&atlas, x, z, step))?;
        }
    }
    Ok(out.flush()?)
}

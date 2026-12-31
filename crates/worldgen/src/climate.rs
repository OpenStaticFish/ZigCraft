//! Raster diagnostics over the exact original overworld column sampler.
use crate::{GeneratorOptions, Overworld, OverworldRevision, decimal, overworld::biome};
use std::io::{self, Write};
use zc_voxel::Biome;

#[derive(Clone, Copy, Debug)]
pub struct ClimateGrid {
    pub seed: u64,
    pub origin_x: i32,
    pub origin_z: i32,
    pub width: u32,
    pub depth: u32,
    pub step: f32,
    pub reduction: u8,
}

impl Default for ClimateGrid {
    fn default() -> Self {
        Self {
            seed: 42,
            origin_x: -256,
            origin_z: -256,
            width: 128,
            depth: 128,
            step: 4.,
            reduction: 0,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ClimateSample {
    pub world_x: f32,
    pub world_z: f32,
    pub height: i32,
    pub temperature: f32,
    pub humidity: f32,
    pub continentalness: f32,
    pub erosion: f32,
    pub ruggedness: f32,
    pub river_mask: f32,
    pub ridge_mask: f32,
    pub cave_region: f32,
    pub elevation: f32,
    pub biome: Biome,
    pub is_ocean: bool,
}

macro_rules! fields {
    ($($name:ident => $member:ident),+) => {
        #[derive(Clone, Copy,Debug, PartialEq, Eq)]
        pub enum Field {$($name),+}
        impl Field {
            pub const fn name(self)->&'static str {
                match self {$(Self::$name=>stringify!($member)),+}
            }
            pub fn parse(s:&str)->Option<Self>{
                match s {$(stringify!($member)=>Some(Self::$name)),+,_=>None}
            }
            fn value(self,s:&ClimateSample)->f32 {
                match self {$(Self::$name=>s.$member as f32),+}
            }
        }
    };
}

fields!(Temperature=>temperature,Humidity=>humidity,Continentalness=>continentalness,
    Erosion=>erosion,Ruggedness=>ruggedness,RiverMask=>river_mask,RidgeMask=>ridge_mask,
    CaveRegion=>cave_region,Elevation=>elevation,Height=>height);

pub struct Snapshot {
    grid: ClimateGrid,
    pub samples: Vec<ClimateSample>,
}

impl ClimateGrid {
    pub fn capture(self) -> io::Result<Snapshot> {
        self.capture_revision(OverworldRevision::default())
    }

    pub fn capture_revision(self, revision: OverworldRevision) -> io::Result<Snapshot> {
        let [far_x, far_z] = [(self.origin_x, self.width), (self.origin_z, self.depth)]
            .map(|(n, len)| n as f32 + len.saturating_sub(1) as f32 * self.step);
        if self.width == 0
            || self.depth == 0
            || self.reduction > 4
            || !(self.step > 0. && self.step.is_finite())
            || far_x > i32::MAX as f32
            || far_z > i32::MAX as f32
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid climate grid, step or reduction",
            ));
        }
        let count = self
            .width
            .checked_mul(self.depth)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "grid is too large"))?;
        let mut samples = Vec::new();
        samples
            .try_reserve_exact(count as usize)
            .map_err(io::Error::other)?;
        let terrain = Overworld::new(self.seed, GeneratorOptions::default(), revision);
        for z in 0..self.depth {
            for x in 0..self.width {
                let world_x = self.origin_x as f32 + x as f32 * self.step;
                let world_z = self.origin_z as f32 + z as f32 * self.step;
                let s = terrain.sample(world_x, world_z, self.reduction);
                samples.push(ClimateSample {
                    world_x,
                    world_z,
                    height: s.height,
                    temperature: s.temperature,
                    humidity: s.humidity,
                    continentalness: s.continentalness,
                    erosion: s.erosion,
                    ruggedness: 1. - s.erosion,
                    river_mask: s.river,
                    ridge_mask: s.ridge,
                    cave_region: terrain.cave_region(world_x, world_z),
                    elevation: biome::elevation(s.height),
                    biome: s.biome(0),
                    is_ocean: s.ocean,
                });
            }
        }
        Ok(Snapshot {
            grid: self,
            samples,
        })
    }
}

impl Snapshot {
    pub fn write_json(&self, mut w: impl Write) -> io::Result<()> {
        let g = self.grid;
        writeln!(
            w,
            r#"{{
  "schema": "zigcraft.worldgen.climate_snapshot.v1",
  "seed": {},
  "origin": {{ "x": {}, "z": {} }},
  "size": {{ "width": {}, "depth": {} }},
  "step": {:.6},
  "reduction": {},
  "fields": ["world_x", "world_z", "height", "temperature", "humidity", "continentalness", "erosion", "ruggedness", "river_mask", "ridge_mask", "cave_region", "elevation", "biome", "is_ocean"],
  "samples": ["#,
            g.seed,
            g.origin_x,
            g.origin_z,
            g.width,
            g.depth,
            decimal(g.step, 1e6),
            g.reduction
        )?;
        for (i, s) in self.samples.iter().enumerate() {
            if i > 0 {
                writeln!(w, ",")?;
            }
            write!(
                w,
                r#"    {{ "world_x": {:.3}, "world_z": {:.3}, "height": {}, "temperature": {:.6}, "humidity": {:.6}, "continentalness": {:.6}, "erosion": {:.6}, "ruggedness": {:.6}, "river_mask": {:.6}, "ridge_mask": {:.6}, "cave_region": {:.6}, "elevation": {:.6}, "biome": "{}", "is_ocean": {} }}"#,
                decimal(s.world_x, 1e3),
                decimal(s.world_z, 1e3),
                s.height,
                decimal(s.temperature, 1e6),
                decimal(s.humidity, 1e6),
                decimal(s.continentalness, 1e6),
                decimal(s.erosion, 1e6),
                decimal(s.ruggedness, 1e6),
                decimal(s.river_mask, 1e6),
                decimal(s.ridge_mask, 1e6),
                decimal(s.cave_region, 1e6),
                decimal(s.elevation, 1e6),
                s.biome.name(),
                s.is_ocean
            )?;
        }
        w.write_all(b"\n  ]\n}\n")
    }

    pub fn write_ppm(&self, mut w: impl Write, field: Field) -> io::Result<()> {
        writeln!(
            w,
            "P3\n# ZigCraft climate snapshot {}\n{} {}\n255",
            field.name(),
            self.grid.width,
            self.grid.depth
        )?;
        let (low, high) = if field == Field::Height {
            self.samples
                .iter()
                .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), s| {
                    (lo.min(s.height as f32), hi.max(s.height as f32))
                })
        } else {
            (0., 1.)
        };
        for row in self.samples.chunks(self.grid.width as usize) {
            for (i, s) in row.iter().enumerate() {
                let t = if high <= low {
                    0.
                } else {
                    ((field.value(s) - low) / (high - low)).clamp(0., 1.)
                };
                let [r, g, b] = [1.5 * t - 0.25, 1. - (t - 0.5).abs() * 2., 1.25 - 1.5 * t]
                    .map(|v| (v.clamp(0., 1.) * 255.) as u8);
                if i != 0 {
                    w.write_all(b" ")?;
                }
                write!(w, "{r} {g} {b}")?;
            }
            writeln!(w)?;
        }
        Ok(())
    }
}

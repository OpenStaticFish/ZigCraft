//! Overworld V2, adapted from Craftination's Luanti v7 port.
//!
//! Terrain equations, default noise parameters, rivers, mountain density and
//! cave intersections derive from Luanti's mapgen v7, LGPL-2.1-or-later.
//! <https://github.com/luanti-org/luanti/blob/master/src/mapgen/mapgen_v7.cpp>
//! The associated noise helpers are BSD-style licensed.
mod noise;
mod vegetation;

use crate::{Column, GeneratorOptions};
use noise::Field;
use zc_voxel::{Biome, BlockId as B, CHUNK_SIZE_X, CHUNK_SIZE_Y, CHUNK_SIZE_Z, Chunk};

const SEA: i32 = 64;
const HEIGHT_SHIFT: i32 = SEA - 1;
const BASE: Field = Field::new(82341, 4.0, 70.0, 600., 5, 0.6);
const ALT: Field = Field::new(5934, 4.0, 25.0, 600., 5, 0.6);
const PERSIST: Field = Field::new(539, 0.6, 0.1, 2000., 3, 0.6);
const SELECT: Field = Field::new(4213, -8.0, 16.0, 500., 6, 0.7);
const FILLER: Field = Field::new(261, 0., 1.2, 150., 3, 0.7);
const MOUNT_HEIGHT: Field = Field::new(72449, 256., 112., 1000., 3, 0.6);
const UNDERWATER: Field = Field::new(85039, 0., 1., 1000., 5, 0.6);
const MOUNTAIN: Field = Field::new(5333, -0.6, 1., 250., 5, 0.63);
const RIDGE: Field = Field::new(6467, 0., 1., 100., 4, 0.75);
const CAVE1: Field = Field::new(52534, 0., 12., 61., 3, 0.5);
const CAVE2: Field = Field::new(10325, 0., 12., 67., 3, 0.5);
const TEMPERATURE: Field = Field::new(9130, 0., 1., 1400., 3, 0.55);
const HUMIDITY: Field = Field::new(9171, 0., 1., 1200., 3, 0.55);

fn base(seed: u32, x: f32, z: f32) -> i32 {
    let select = SELECT.sample(seed, x, z).clamp(0., 1.);
    let persist = PERSIST.sample(seed, x, z);
    let a = Field { persist, ..BASE }.sample(seed, x, z);
    let b = Field { persist, ..ALT }.sample(seed, x, z);
    let h = if b > a {
        b
    } else {
        a * select + b * (1. - select)
    };
    (h + HEIGHT_SHIFT as f32).floor() as i32
}

/// Share all altitude-independent terms across a full vertical scan.
struct Profile {
    seed: u32,
    x: f32,
    z: f32,
    base: i32,
    mount: f32,
    channel: f32,
}

impl Profile {
    fn new(seed: u32, x: i32, z: i32) -> Self {
        let (x, z) = (x as f32, z as f32);
        Self {
            seed,
            x,
            z,
            base: base(seed, x, z),
            mount: MOUNT_HEIGHT.sample(seed, x, z).max(1.),
            channel: UNDERWATER.sample(seed, x, z).abs() * 2.0,
        }
    }

    fn stone(&self, y: i32) -> bool {
        let ly = (y - HEIGHT_SHIFT) as f32;
        if self.channel <= 0.2 {
            let altitude = (y - SEA) as f32;
            let ridge =
                RIDGE.volume(self.seed, self.x, ly, self.z, RIDGE.spread) * altitude.max(0.) / 7.;
            if ridge + (0.2 - self.channel) * ((altitude + 17.) / 2.5) >= 0.6 {
                return false;
            }
        }
        y <= self.base
            || MOUNTAIN.volume(self.seed, self.x, ly, self.z, 350.) - ly / self.mount >= 0.
    }

    fn cave(&self, y: i32) -> bool {
        let d = |field: Field| {
            (1. - field
                .volume(
                    self.seed,
                    self.x,
                    (y - HEIGHT_SHIFT) as f32,
                    self.z,
                    field.spread,
                )
                .abs())
            .max(0.)
        };
        let first = d(CAVE1);
        first > 0.09 && first * d(CAVE2) > 0.09
    }

    fn biome(&self, height: i32, river: bool, t: f32, h: f32) -> Biome {
        use Biome::*;
        if river {
            return if t < 0.22 { FrozenRiver } else { River };
        }
        if height < SEA - 24 {
            return if t < 0.2 { FrozenOcean } else { DeepOcean };
        }
        if height < SEA - 2 {
            return if t < 0.2 { ColdOcean } else { Ocean };
        }
        if (SEA - 1..=SEA + 1).contains(&height) {
            for (dx, dz) in [
                (-6, 0),
                (6, 0),
                (0, -6),
                (0, 6),
                (-8, -8),
                (8, -8),
                (-8, 8),
                (8, 8),
            ] {
                let nx = (self.x as i32).saturating_add(dx);
                let nz = (self.z as i32).saturating_add(dz);
                if base(self.seed, nx as f32, nz as f32) < SEA - 1 {
                    return if t < 0.18 { SnowyBeach } else { Beach };
                }
            }
        }
        if height > SEA + 95 {
            if t < 0.35 { FrozenPeaks } else { JaggedPeaks }
        } else if height > SEA + 62 {
            if t < 0.28 { SnowySlopes } else { Mountains }
        } else if t < 0.18 {
            SnowTundra
        } else if t < 0.30 {
            if h > 0.55 { Taiga } else { SnowyTaiga }
        } else if t > 0.78 && h < 0.30 {
            Desert
        } else if t > 0.70 && h > 0.68 {
            Jungle
        } else if t > 0.66 && h < 0.45 {
            Savanna
        } else if h > 0.70 {
            Forest
        } else {
            Plains
        }
    }

    fn column(&self, height: i32) -> Column {
        let temperature =
            ((TEMPERATURE.sample(self.seed, self.x, self.z) + 1.) * 0.5).clamp(0., 1.);
        let humidity =
            ((HUMIDITY.sample(self.seed, self.x + 913., self.z - 719.) + 1.) * 0.5).clamp(0., 1.);
        let river = self.channel <= 0.2 && (SEA - 18..=SEA + 1).contains(&height);
        let biome = self.biome(height, river, temperature, humidity);
        let continentalness = (((height - SEA) as f32 + 56.) / 150.).clamp(0., 1.);
        Column {
            height,
            biome,
            is_ocean: height < SEA - 2,
            temperature,
            humidity,
            continentalness,
        }
    }
}

pub fn column(seed: u64, x: f32, z: f32) -> Column {
    let profile = Profile::new(seed as u32, x.floor() as i32, z.floor() as i32);
    let height = (1..CHUNK_SIZE_Y as i32)
        .rev()
        .find(|&y| profile.stone(y))
        .unwrap_or(0);
    profile.column(height)
}

pub fn generate(chunk: &mut Chunk, seed: u64, options: GeneratorOptions) {
    let (ox, oz) = chunk.pos.origin();
    for z in 0..CHUNK_SIZE_Z {
        for x in 0..CHUNK_SIZE_X {
            let profile = Profile::new(
                seed as u32,
                ox.saturating_add(x as i32),
                oz.saturating_add(z as i32),
            );
            let mut height = 0;
            chunk.set_block(x, 0, z, B::BEDROCK);
            for y in 1..CHUNK_SIZE_Y {
                if profile.stone(y as i32) {
                    chunk.set_block(x, y, z, B::STONE);
                    height = y;
                } else if y <= SEA as usize && options.water {
                    chunk.set_block(x, y, z, B::WATER);
                }
            }
            let column = profile.column(height as i32);
            let depth = (4. + FILLER.sample(profile.seed, profile.x, profile.z))
                .floor()
                .max(2.) as usize;
            let mut layer = 0;
            let mut underwater = height < SEA as usize && options.water;
            let mut top = 0;
            for y in (1..=height).rev() {
                let mut block = chunk.block(x, y, z);
                if block != B::STONE {
                    layer = 0;
                    underwater = block == B::WATER;
                    continue;
                }
                if layer == 0 {
                    block = surface(&column, underwater);
                } else if layer <= depth {
                    block = filler(column.biome);
                }
                layer += 1;
                if options.caves && profile.cave(y as i32) {
                    block = B::AIR;
                }
                if top == 0 && block != B::AIR {
                    top = y;
                }
                chunk.set_block(x, y, z, block);
            }
            let i = x + z * CHUNK_SIZE_X;
            chunk.biomes[i] = column.biome;
            chunk.heightmap[i] = top as i16;
        }
    }
    if options.decorations {
        vegetation::place(chunk, seed as u32);
    }
}

fn surface(c: &Column, underwater: bool) -> B {
    use Biome::*;
    if underwater {
        return match c.biome {
            DeepOcean | ColdOcean | FrozenOcean => B::GRAVEL,
            _ => B::SAND,
        };
    }
    match c.biome {
        Beach | Desert | River => B::SAND,
        SnowyBeach | SnowTundra | SnowyTaiga | SnowySlopes => B::SNOW_BLOCK,
        FrozenRiver => B::GRAVEL,
        JaggedPeaks | StonyPeaks | Mountains => {
            if c.height > SEA + 82 {
                B::STONE
            } else {
                B::GRASS
            }
        }
        FrozenPeaks => B::PACKED_ICE,
        Taiga | Forest | Jungle | Savanna | Plains => B::GRASS,
        _ => c.biome.surface_block(),
    }
}

fn filler(biome: Biome) -> B {
    use Biome::*;
    match biome {
        Beach | SnowyBeach | Desert | River => B::SAND,
        FrozenRiver => B::GRAVEL,
        JaggedPeaks | FrozenPeaks | StonyPeaks | Mountains => B::STONE,
        _ => biome.filler_block(),
    }
}

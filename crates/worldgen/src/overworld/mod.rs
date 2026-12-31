//! Normal Overworld. Revision 3 additionally shapes relief with a second
//! pass blending the terrain modifiers of surrounding biomes.
pub mod biome;
mod caves;
mod decorate;
mod noise;
mod random;
pub mod region;
pub mod report;
mod schematics;
mod surface;
mod terrain;

use crate::{Column, GeneratorOptions, MapSample, MapWater, OverworldRevision};
use biome::{TerrainModifier, biome_definition};
use caves::Caves;
use noise::Fields;
use region::Controls;
use zc_voxel::Biome;

#[derive(Debug)]
pub(crate) struct Overworld {
    pub(super) revision: OverworldRevision,
    seed: u64,
    options: GeneratorOptions,
    fields: Fields,
    caves: Caves,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Sample {
    pub height: i32,
    pub raw_height: f32,
    pub continentalness: f32,
    pub erosion: f32,
    pub river: f32,
    pub temperature: f32,
    pub humidity: f32,
    pub ridge: f32,
    pub ocean: bool,
}

impl Sample {
    pub fn biome(self, slope: i32) -> Biome {
        biome::select(
            self.height,
            slope,
            [
                self.temperature,
                self.humidity,
                biome::elevation(self.height),
                self.continentalness,
                1. - self.erosion,
                self.ridge,
            ],
            self.river,
        )
    }

    fn column(self) -> Column {
        Column {
            height: self.height,
            biome: self.biome(1),
            is_ocean: self.ocean,
            temperature: self.temperature,
            humidity: self.humidity,
            continentalness: self.continentalness,
        }
    }
}

pub(crate) fn lerp(a: f32, b: f32, t: f32) -> f32 {
    (b - a).mul_add(t, a)
}
const OFFSETS: [(i32, i32); 9] = [
    (0, 0),
    (-8, 0),
    (8, 0),
    (0, -8),
    (0, 8),
    (-8, -8),
    (8, -8),
    (-8, 8),
    (8, 8),
];

impl Overworld {
    pub(crate) fn generate(&self, chunk: &mut zc_voxel::Chunk, blend_edges: bool) {
        let columns = self.fill(chunk, self.revision != OverworldRevision::V3 || blend_edges);
        if self.options.caves {
            self.caves.carve(chunk, self.sea());
        }
        if self.options.decorations {
            self.decorate(chunk, &columns);
        }
    }
    pub fn new(seed: u64, options: GeneratorOptions, revision: OverworldRevision) -> Self {
        Self {
            revision,
            seed,
            options,
            fields: Fields::new(seed),
            caves: Caves::new(seed),
        }
    }

    fn region_seed(&self) -> u64 {
        self.seed.wrapping_add(20)
    }

    pub fn region(&self, x: i32, z: i32) -> region::Region {
        region::Region::at(self.region_seed(), x, z)
    }

    pub fn cave_region(&self, x: f32, z: f32) -> f32 {
        self.caves.region(x, z)
    }

    fn sea(&self) -> i32 {
        if self.options.water { 64 } else { -1 }
    }

    fn modifier_at(&self, x: f32, z: f32, r: u8) -> TerrainModifier {
        let controls = Controls::blended(self.region_seed(), x.floor() as i32, z.floor() as i32);
        let sample = self.terrain(x, z, r, controls, None);
        biome_definition(sample.biome(1)).terrain
    }

    pub(crate) fn sample(&self, x: f32, z: f32, r: u8) -> Sample {
        let controls = Controls::blended(self.region_seed(), x.floor() as i32, z.floor() as i32);
        if self.revision != OverworldRevision::V3 {
            return self.terrain(x, z, r, controls, None);
        }
        let modifier = if r >= 2 {
            self.modifier_at(x, z, r)
        } else {
            TerrainModifier::blend(
                OFFSETS.map(|(dx, dz)| self.modifier_at(x + dx as f32, z + dz as f32, r)),
            )
        };
        self.terrain(x, z, r, controls, Some(modifier))
    }

    pub fn column(&self, x: f32, z: f32, r: u8) -> Column {
        self.sample(x, z, r).column()
    }

    pub fn map(&self, x: f32, z: f32, r: u8) -> MapSample {
        let s = if self.revision == OverworldRevision::V3 {
            let controls =
                Controls::blended(self.region_seed(), x.floor() as i32, z.floor() as i32);
            self.terrain(x, z, r, controls, Some(self.modifier_at(x, z, r)))
        } else {
            self.sample(x, z, r)
        };
        let water = if s.raw_height >= self.sea() as f32 {
            MapWater::None
        } else if s.ocean {
            MapWater::Ocean
        } else {
            MapWater::Inland
        };
        MapSample {
            terrain_height: s.height,
            biome: s.biome(1),
            water,
            sea_level: self.sea(),
            temperature: s.temperature,
            humidity: s.humidity,
            continentalness: s.continentalness,
            river_mask: s.river,
            ridge_mask: s.ridge,
        }
    }
}

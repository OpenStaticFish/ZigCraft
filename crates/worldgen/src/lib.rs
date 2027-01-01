//! Deterministic world generation and nonresident map queries.
#![forbid(unsafe_code)]
mod overworld;
mod shadow;
use overworld::Overworld;
pub use overworld::biome::{BiomeColors, BiomeDefinition, biome_definition};
pub use overworld::region::{Focus, Mood, Region, Role};
pub use overworld::report;
use std::sync::Arc;
pub mod climate;
pub mod continents;
pub mod map;
mod v2;
use zc_voxel::{Biome, BlockId, CHUNK_AREA, Chunk, ChunkPos};
pub use zc_voxel::{GeneratorId, OverworldRevision};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ShadowVariant {
    #[default]
    Bend,
    DugCave,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GeneratorOptions {
    pub water: bool,
    pub caves: bool,
    pub decorations: bool,
    pub shadow_variant: ShadowVariant,
}

impl Default for GeneratorOptions {
    fn default() -> Self {
        Self {
            water: true,
            caves: true,
            decorations: true,
            shadow_variant: ShadowVariant::Bend,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Column {
    pub height: i32,
    pub biome: Biome,
    pub is_ocean: bool,
    pub temperature: f32,
    pub humidity: f32,
    pub continentalness: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapWater {
    None,
    Ocean,
    Inland,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MapSample {
    pub terrain_height: i32,
    pub biome: Biome,
    pub water: MapWater,
    pub sea_level: i32,
    pub temperature: f32,
    pub humidity: f32,
    pub continentalness: f32,
    pub river_mask: f32,
    pub ridge_mask: f32,
}

#[derive(Clone, Debug)]
pub struct Generator {
    id: GeneratorId,
    seed: u64,
    options: GeneratorOptions,
    overworld: Option<Arc<Overworld>>,
    continents: Option<Arc<continents::Atlas>>,
}

impl Generator {
    pub fn new(id: GeneratorId, seed: u64) -> Self {
        Self::with_options(id, seed, GeneratorOptions::default())
    }

    pub fn with_options(id: GeneratorId, seed: u64, options: GeneratorOptions) -> Self {
        Self::with_revision(id, seed, options, OverworldRevision::default())
    }

    pub fn with_revision(
        id: GeneratorId,
        seed: u64,
        options: GeneratorOptions,
        revision: OverworldRevision,
    ) -> Self {
        Self {
            id,
            seed,
            options,
            continents: (id == GeneratorId::Continents)
                .then(|| Arc::new(continents::Atlas::new(seed))),
            overworld: (id == GeneratorId::Overworld)
                .then(|| Arc::new(Overworld::new(seed, options, revision))),
        }
    }

    pub fn id(&self) -> GeneratorId {
        self.id
    }
    pub fn continents(&self) -> Option<&continents::Atlas> {
        self.continents.as_deref()
    }
    pub fn spawn(&self) -> Option<(i32, i32)> {
        self.continents()?.start().map(|s| (s.x, s.z))
    }
    pub fn cache_bytes(&self) -> usize {
        self.continents().map_or(0, continents::Atlas::cache_bytes)
    }

    pub fn sample_at(&self, x: i32, z: i32) -> MapSample {
        self.continents().map_or_else(
            || self.map_sample(x as f32, z as f32, 0),
            |a| {
                continents::Sampler::new(a)
                    .caves(self.options.caves)
                    .sample(x.into(), z.into(), 0.)
                    .map(self.options.water)
            },
        )
    }
    pub fn overworld_revision(&self) -> Option<OverworldRevision> {
        self.overworld.as_ref().map(|terrain| terrain.revision)
    }
    pub fn seed(&self) -> u64 {
        self.seed
    }
    pub fn options(&self) -> GeneratorOptions {
        self.options
    }

    /// The frame HUD needs only a role. Avoid computing focus and mood,
    /// which can require a full drainage plan on Continents.
    pub fn region_role(&self, x: i32, z: i32) -> Role {
        if let Some(terrain) = &self.overworld {
            terrain.region(x, z).role
        } else if self.id == GeneratorId::Flat {
            Role::Transit
        } else {
            Role::Destination
        }
    }

    pub fn region(&self, x: i32, z: i32) -> Region {
        if let Some(terrain) = self.overworld.as_ref() {
            return terrain.region(x, z);
        }
        let mut region = Region {
            mood: Mood::Calm,
            role: self.region_role(x, z),
            focus: Focus::None,
            center_x: x,
            center_z: z,
        };
        if matches!(self.id, GeneratorId::OverworldV2 | GeneratorId::Continents) {
            let c = self.sample_at(x, z);
            region.focus = if matches!(c.biome, Biome::River | Biome::FrozenRiver) {
                Focus::Lake
            } else if c.terrain_height > 124 {
                Focus::Mountain
            } else {
                Focus::None
            };
            region.mood = if c.water == MapWater::Ocean {
                Mood::Sparse
            } else if c.humidity > 0.7 {
                Mood::Lush
            } else if c.terrain_height > 134 {
                Mood::Wild
            } else {
                Mood::Calm
            };
        }
        region
    }

    pub fn column(&self, x: f32, z: f32) -> Column {
        self.column_reduced(x, z, 0)
    }

    pub fn column_reduced(&self, x: f32, z: f32, reduction: u8) -> Column {
        match self.id {
            GeneratorId::Continents => {
                let s = self.sample_at(x.floor() as i32, z.floor() as i32);
                Column {
                    height: s.terrain_height,
                    biome: s.biome,
                    is_ocean: s.water == MapWater::Ocean,
                    temperature: s.temperature,
                    humidity: s.humidity,
                    continentalness: s.continentalness,
                }
            }
            GeneratorId::Flat | GeneratorId::ShadowTest => Column {
                height: if self.id == GeneratorId::Flat { 64 } else { 63 },
                biome: Biome::Plains,
                is_ocean: false,
                temperature: 0.5,
                humidity: 0.5,
                continentalness: 0.5,
            },
            GeneratorId::OverworldV2 => {
                let mut column = v2::column(self.seed, x, z);
                column.is_ocean &= self.options.water;
                column
            }
            GeneratorId::Overworld => {
                self.overworld
                    .as_ref()
                    .unwrap()
                    .column(x, z, reduction.min(4))
            }
        }
    }

    pub fn map_sample(&self, x: f32, z: f32, reduction: u8) -> MapSample {
        if self.continents.is_some() {
            return self.sample_at(x.floor() as i32, z.floor() as i32);
        }
        if let Some(terrain) = self.overworld.as_ref() {
            return terrain.map(x, z, reduction.min(4));
        }
        let c = self.column_reduced(x, z, reduction);
        let sea_level = if self.id == GeneratorId::OverworldV2 && !self.options.water {
            -1
        } else {
            64
        };
        MapSample {
            terrain_height: c.height,
            biome: c.biome,
            water: if c.height >= sea_level {
                MapWater::None
            } else if c.is_ocean {
                MapWater::Ocean
            } else {
                MapWater::Inland
            },
            sea_level,
            temperature: c.temperature,
            humidity: c.humidity,
            continentalness: c.continentalness,
            river_mask: 0.,
            ridge_mask: 0.,
        }
    }

    /// Generate an isolated chunk including terrain, ores and decorations.
    /// Each request uses the original generator's initial centre. A cache
    /// shared by workers would make the biome depend on which job ran first.
    /// Runtime lighting is resolved separately, after surrounding chunks load.
    pub fn generate(&self, pos: ChunkPos) -> Chunk {
        self.ordered_replay().generate(pos)
    }

    /// The streaming worker keeps weather samples with the resident column.
    /// Collect them in the same pass as the surface and biome data.
    pub fn generate_with_climate(
        &self,
        pos: ChunkPos,
        batch: Option<&continents::GenerationBatch>,
    ) -> (Chunk, Option<Box<continents::ClimateColumns>>) {
        let mut climate = self.continents().map(|_| Box::new([(0., 0.); CHUNK_AREA]));
        let chunk = self
            .ordered_replay()
            .generate_inner(pos, climate.as_deref_mut(), batch);
        (chunk, climate)
    }

    /// Recreate request-order-sensitive edges for recorded legacy traces.
    /// Normal workers should use [Self::generate] for scheduling independence.
    pub fn ordered_replay(&self) -> OrderedReplay<'_> {
        OrderedReplay {
            generator: self,
            center: (0, 0),
        }
    }
}

/// A single legacy generator's request history. Construct with
/// [Generator::ordered_replay] and submit positions in their original order.
pub struct OrderedReplay<'a> {
    generator: &'a Generator,
    center: (i32, i32),
}

impl OrderedReplay<'_> {
    fn blend_edges(&mut self, pos: ChunkPos) -> bool {
        // Legacy Overworld v3 measured both radii from the chunk's minimum
        // block coordinates. At exactly either radius it skipped transitions.
        const RECENTER: i128 = 512;
        const EDGE_RADIUS: i128 = 256;
        let (x, z) = pos.origin();
        let dx = i128::from(x) - i128::from(self.center.0);
        let dz = i128::from(z) - i128::from(self.center.1);
        let d2 = dx * dx + dz * dz;
        if d2 > RECENTER * RECENTER {
            self.center = (x, z);
            true
        } else {
            d2 < EDGE_RADIUS * EDGE_RADIUS
        }
    }

    pub fn generate(&mut self, pos: ChunkPos) -> Chunk {
        self.generate_inner(pos, None, None)
    }

    fn generate_inner(
        &mut self,
        pos: ChunkPos,
        climate: Option<&mut continents::ClimateColumns>,
        batch: Option<&continents::GenerationBatch>,
    ) -> Chunk {
        let g = self.generator;
        let mut chunk = Chunk::with_bounds(pos, g.id.bounds());
        match g.id {
            GeneratorId::Continents => g
                .continents()
                .unwrap()
                .generate(&mut chunk, g.options, climate, batch),
            GeneratorId::OverworldV2 => v2::generate(&mut chunk, g.seed, g.options),
            GeneratorId::Flat => flat(&mut chunk),
            GeneratorId::ShadowTest => shadow::generate(&mut chunk, g.options.shadow_variant),
            GeneratorId::Overworld => g
                .overworld
                .as_ref()
                .unwrap()
                .generate(&mut chunk, self.blend_edges(pos)),
        }
        chunk
    }
}

fn flat(chunk: &mut Chunk) {
    chunk.blocks[..CHUNK_AREA].fill(BlockId::BEDROCK);
    chunk.blocks[CHUNK_AREA..61 * CHUNK_AREA].fill(BlockId::STONE);
    chunk.blocks[61 * CHUNK_AREA..64 * CHUNK_AREA].fill(BlockId::DIRT);
    chunk.blocks[64 * CHUNK_AREA..65 * CHUNK_AREA].fill(BlockId::GRASS);
    chunk.heightmap.fill(64);
    chunk.biomes.fill(Biome::Plains);
}

// The original report and snapshot formatter rounds the shortest decimal representation of each float
// half up. Formatting binary floats directly would change a final digit
// for e.g. 0.4527815, which is stored just below the decimal half.
pub(crate) fn decimal(value: impl ToString, scale: f64) -> f64 {
    let shortest = value.to_string().parse::<f64>().expect("finite field");
    let scaled = shortest.abs() * scale;
    // A decimal half may round down by one ULP during the conversion.
    if scaled >= 1e15 {
        return shortest;
    }
    (scaled.next_up().round() / scale).copysign(shortest)
}

/// Only unsigned decimal strings encode numeric seeds. Text and overflow
/// use the same FNV-1a mapping as the original create-world screen.
pub fn parse_seed(text: &str) -> u64 {
    let text = text.trim_matches([' ', '\t']);
    if text.bytes().all(|b| b.is_ascii_digit())
        && let Ok(n) = text.parse::<u64>()
    {
        return n;
    }
    text.bytes().fold(14695981039346656037, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(1099511628211)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replay_uses_strict_euclidean_radii_and_recenters_before_blending() {
        let generator = Generator::new(GeneratorId::Overworld, 42);
        let mut trace = generator.ordered_replay();
        // Chunks are 16 blocks wide. Test both boundaries and diagonals
        // where an axis-aligned distance check would give the wrong answer.
        for (x, z, blend) in [
            (-15, 0, true),
            (-16, 0, false),
            (12, -12, false),
            (0, 32, false),
        ] {
            assert_eq!(trace.blend_edges(ChunkPos::new(x, z)), blend);
            assert_eq!(trace.center, (0, 0));
        }
        let moved = ChunkPos::new(32, -1);
        assert!(trace.blend_edges(moved));
        assert_eq!(trace.center, moved.origin());
        assert!(trace.blend_edges(ChunkPos::new(17, -1)));
        assert!(!trace.blend_edges(ChunkPos::new(16, -1)));
        // The entire block coordinate range can be crossed in one request.
        for n in [i32::MIN, i32::MAX] {
            let far = ChunkPos::from_world(n, n);
            assert!(trace.blend_edges(far));
            assert_eq!(trace.center, far.origin());
        }
    }
}

//! Materialize terrain in two passes. The first selects biomes from the
//! unmodified height field. The second shapes relief and paints the surface.
use super::{Controls, OFFSETS, Overworld, Sample, TerrainModifier, biome_definition};
use crate::OverworldRevision;
use zc_voxel::{Biome, BlockId as B, CHUNK_AREA, CHUNK_SIZE_X as SIDE, Chunk};

/// Reuse the nine neighbouring biome samples shared by adjacent columns.
/// The same blend is used for diagnostic reports and production terrain.
pub(super) struct ModifierGrid {
    width: usize,
    modifiers: Vec<TerrainModifier>,
}

impl ModifierGrid {
    pub(super) fn new(terrain: &Overworld, ox: i32, oz: i32, width: usize, depth: usize) -> Self {
        let width = width + 16;
        let mut modifiers = Vec::with_capacity(width * (depth + 16));
        for z in 0..depth + 16 {
            for x in 0..width {
                let wx = ox.saturating_add(x as i32 - 8);
                let wz = oz.saturating_add(z as i32 - 8);
                modifiers.push(terrain.modifier_at(wx as f32, wz as f32, 0));
            }
        }
        Self { width, modifiers }
    }

    pub(super) fn blend(&self, x: usize, z: usize) -> TerrainModifier {
        TerrainModifier::blend(OFFSETS.map(|(dx, dz)| {
            let offset = (8 + dx) as usize + (8 + dz) as usize * self.width;
            self.modifiers[x + z * self.width + offset]
        }))
    }
}

pub(super) fn slope(columns: &[Sample], width: usize, i: usize) -> i32 {
    let distance = |j: usize| (columns[i].height - columns[j].height).abs();
    let mut max = 0;
    if !i.is_multiple_of(width) {
        max = distance(i - 1);
    }
    if i % width + 1 < width {
        max = max.max(distance(i + 1));
    }
    if i >= width {
        max = max.max(distance(i - width));
    }
    if i + width < columns.len() {
        max = max.max(distance(i + width));
    }
    max
}

fn transition(a: Biome, b: Biome) -> Option<Biome> {
    use Biome::*;
    fn directed(a: Biome, b: Biome) -> Option<Biome> {
        Some(match (a, b) {
            (
                Desert | Badlands | WoodedBadlands | ErodedBadlands,
                Forest | BirchForest | DarkForest | FlowerForest | Plains,
            ) => DryPlains,
            (Desert, Taiga | SnowyTaiga | OldGrowthTaiga) => DryPlains,
            (Desert | Badlands | WoodedBadlands | ErodedBadlands, Jungle | SparseJungle) => Savanna,
            (
                Savanna | WindsweptSavanna | SavannaPlateau,
                Forest | BirchForest | DarkForest | FlowerForest,
            ) => DryPlains,
            (SavannaPlateau, Mountains) => Foothills,
            (Jungle | BambooJungle, Plains | Forest) => SparseJungle,
            (SnowTundra, Plains | Forest | BirchForest | FlowerForest)
            | (OldGrowthTaiga, DarkForest) => Taiga,
            (SnowTundra, DarkForest | OldGrowthTaiga) => SnowyTaiga,
            (FrozenOcean, Ocean) => ColdOcean,
            (ColdOcean, WarmOcean) => Ocean,
            (Beach, SnowTundra) => SnowyBeach,
            (
                Beach,
                SnowyBeach | Taiga | Plains | Forest | BirchForest | FlowerForest | Swamp
                | MangroveSwamp | Tropical,
            ) => CoastalPlains,
            (Swamp, Forest | BirchForest | DarkForest | FlowerForest | Plains) => Marsh,
            (
                Mountains,
                Plains | Forest | BirchForest | DarkForest | FlowerForest | OldGrowthTaiga | Meadow
                | Swamp,
            )
            | (SnowyMountains, Taiga | SnowyTaiga | OldGrowthTaiga | SnowTundra)
            | (JaggedPeaks | StonyPeaks, Plains | Forest)
            | (FrozenPeaks, SnowTundra | SnowyTaiga) => Foothills,
            _ => return None,
        })
    }
    directed(a, b).or_else(|| directed(b, a))
}

#[test]
fn legacy_transition_matrix() {
    // From biome_edge_detector.zig at 6346dc24. Encode the transition ID
    // for each ordered pair of save IDs, with 255 for absent rules.
    let mut table = Vec::new();
    for a in Biome::ALL {
        for b in Biome::ALL {
            let edge = transition(a, b);
            assert_eq!(edge, transition(b, a), "{a:?} and {b:?}");
            table.push(edge.map_or(u8::MAX, |biome| biome as u8));
        }
    }
    assert_eq!(table.iter().filter(|&&id| id != u8::MAX).count(), 90 * 2);
    assert_eq!(crc32fast::hash(&table), 0xda316408);
}

struct Surface {
    height: i32,
    sea: i32,
    underwater: bool,
    ocean: bool,
    beach: bool,
    biome: Biome,
    depth: i32,
}

impl Surface {
    fn at(&self, y: i32) -> B {
        let h = self.height;
        let water_depth = self.sea - h;
        if y == 0 {
            return B::BEDROCK;
        }
        if y > h {
            if y == self.sea && matches!(self.biome, Biome::FrozenOcean | Biome::FrozenRiver) {
                return B::ICE;
            }
            return if y <= self.sea { B::WATER } else { B::AIR };
        }
        if self.beach && y > h - self.depth.max(3) {
            return B::SAND;
        }
        if self.underwater && self.ocean && water_depth <= 5 && y > h - 3 {
            return B::SAND;
        }
        let def = biome_definition(self.biome);
        if y < h {
            return if y > h - self.depth {
                def.surface.filler
            } else {
                B::STONE
            };
        }
        if self.underwater {
            return match (self.ocean, water_depth) {
                (true, ..=30) | (false, 21..) => B::CLAY,
                (false, ..=8) => B::DIRT,
                _ => B::GRAVEL,
            };
        }
        use Biome::*;
        match self.biome {
            Plains if y > 110 => B::STONE,
            Plains if y > 90 => B::GRAVEL,
            Forest | BirchForest | DarkForest | FlowerForest if y > 120 => B::STONE,
            SnowyMountains | SnowTundra | SnowyTaiga | SnowySlopes | SnowyBeach => B::SNOW_BLOCK,
            FrozenOcean => B::PACKED_ICE,
            FrozenRiver => B::ICE,
            _ => def.surface.top,
        }
    }
}

impl Overworld {
    fn edge_at(&self, x: i32, z: i32, base: Biome) -> Option<(Biome, f32)> {
        for (r, blend) in [(4, 0.3), (8, 0.2), (12, 0.1)] {
            for (dx, dz) in [(r, 0), (-r, 0), (0, r), (0, -r)] {
                let (wx, wz) = (x.saturating_add(dx), z.saturating_add(dz));
                let control = Controls::blended(self.region_seed(), wx, wz);
                let neighbor = self
                    .terrain(wx as f32, wz as f32, 0, control, None)
                    .biome(1);
                if let Some(biome) = transition(base, neighbor) {
                    return Some((biome, blend));
                }
            }
        }
        None
    }

    fn paint_edges(&self, chunk: &mut Chunk, depths: &mut [i32; CHUNK_AREA]) {
        let (ox, oz) = chunk.pos.origin();
        for z in (0..SIDE).step_by(4) {
            for x in (0..SIDE).step_by(4) {
                let base = chunk.biome(x + 2, z + 2);
                let Some((edge, blend)) = self.edge_at(
                    ox.saturating_add(x as i32 + 2),
                    oz.saturating_add(z as i32 + 2),
                    base,
                ) else {
                    continue;
                };
                for row in z..z + 4 {
                    for col in x..x + 4 {
                        let i = col + row * SIDE;
                        let wx = ox.saturating_add(col as i32) as f32;
                        let wz = oz.saturating_add(row as i32) as f32;
                        let dither = self.fields.detail.perlin2(wx * 0.02, wz * 0.02) * 0.5 + 0.5;
                        depths[i] = biome_definition(edge).surface.depth;
                        if dither >= blend {
                            chunk.biomes[i] = edge;
                        }
                    }
                }
            }
        }
    }

    fn beach_at(&self, x: i32, z: i32, sample: Sample, slope: i32) -> bool {
        if !self.options.water
            || !(63..=67).contains(&sample.height)
            || slope > 1
            || !(0.37..0.37 + 0.035).contains(&sample.continentalness)
        {
            return false;
        }
        // Every point below the ocean threshold has an underwater seabed.
        // Only columns in the beach band need the additional coast samples.
        (-2..=2).any(|dz| {
            (-2..=2).any(|dx| {
                if dx == 0 && dz == 0 {
                    return false;
                }
                let (wx, wz) =
                    self.fields
                        .warp(x.saturating_add(dx) as f32, z.saturating_add(dz) as f32, 0);
                self.fields.continentalness(wx, wz, 0) < 0.37
            })
        })
    }

    pub(super) fn fill(&self, chunk: &mut Chunk, blend_edges: bool) {
        let (ox, oz) = chunk.pos.origin();
        let legacy = self.revision == OverworldRevision::V3;
        let grid = Controls::grid(self.region_seed(), ox, oz);
        let controls = |x, z| {
            if legacy {
                grid(x, z)
            } else {
                Controls::blended(self.region_seed(), x, z)
            }
        };
        let coords = |i: usize| {
            (
                ox.saturating_add((i % SIDE) as i32),
                oz.saturating_add((i / SIDE) as i32),
            )
        };
        let mut columns: [Sample; CHUNK_AREA] = std::array::from_fn(|i| {
            let (x, z) = coords(i);
            self.terrain(x as f32, z as f32, 0, controls(x, z), None)
        });
        for (i, sample) in columns.iter().enumerate() {
            chunk.biomes[i] = sample.biome(slope(&columns, SIDE, i));
        }
        let mut depths = std::array::from_fn(|i| biome_definition(chunk.biomes[i]).surface.depth);
        if blend_edges {
            self.paint_edges(chunk, &mut depths);
        }
        if legacy {
            let modifiers = ModifierGrid::new(self, ox, oz, SIDE, SIDE);
            for (i, sample) in columns.iter_mut().enumerate() {
                let (x, z) = coords(i);
                let m = modifiers.blend(i % SIDE, i / SIDE);
                *sample = self.terrain(x as f32, z as f32, 0, controls(x, z), Some(m));
            }
        }
        for (i, &s) in columns.iter().enumerate() {
            chunk.heightmap[i] = s.height as i16;
            let (x, z) = coords(i);
            let surface = Surface {
                height: s.height,
                sea: self.sea(),
                underwater: s.raw_height < self.sea() as f32,
                ocean: s.ocean,
                beach: self.beach_at(x, z, s, slope(&columns, SIDE, i)),
                biome: chunk.biomes[i],
                depth: depths[i],
            };
            for y in 0..=s.height.max(self.sea()) {
                chunk.blocks[i + y as usize * CHUNK_AREA] = surface.at(y);
            }
        }
    }
}

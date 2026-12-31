//! Revisions 3 and 4 consume one row-major random stream. Preserve matching,
//! failed placement and spacing checks in order so a rejected tree cannot
//! change every later plant in the chunk.
mod patches;

use super::{
    Controls, Overworld, Sample,
    biome::{Decoration, Tree, biome_definition},
    random::Random,
    schematics::*,
};
use zc_voxel::{Biome, BlockId as B, CHUNK_SIZE_X as SIDE, CHUNK_SIZE_Y as HEIGHT, Chunk};

fn ore_veins(chunk: &mut Chunk, seed: u64) {
    let mut rng = Random::new(
        seed.wrapping_add(30)
            .wrapping_add((chunk.pos.x as u64).wrapping_mul(59381))
            .wrapping_add((chunk.pos.z as u64).wrapping_mul(28411)),
    );
    for (ore, count, size, min_y, max_y) in [
        (B::COAL_ORE, 20, 6, 10, 128),
        (B::IRON_ORE, 10, 4, 5, 64),
        (B::GOLD_ORE, 3, 3, 2, 32),
        (B::GLOWSTONE, 8, 4, 5, 40),
    ] {
        for _ in 0..count {
            let cx = rng.below(16);
            let cz = rng.below(16);
            let cy = min_y + rng.below(max_y - min_y);
            for _ in 0..rng.below(size) + 2 {
                let [x, y, z] = [cx, cy, cz].map(|v| (v as i32 + rng.below(4) as i32 - 2) as usize);
                if x < SIDE && z < SIDE && y < HEIGHT && chunk.block(x, y, z) == B::STONE {
                    chunk.set_block(x, y, z, ore);
                }
            }
        }
    }
}

struct TreeSpec {
    shape: &'static [Voxel],
    chance: f32,
    radius: usize,
    ground: &'static [B],
    variant: Option<[f32; 2]>,
}

impl Tree {
    fn spec(self) -> TreeSpec {
        use Tree::*;
        let (shape, chance, radius, variant) = match self {
            Oak => (OAK_TREE, 0.02, 3, Some([-0.4, 0.4])),
            Birch => (BIRCH_TREE, 0.015, 3, Some([0., 0.6])),
            Spruce => (SPRUCE_TREE, 0.08, 3, None),
            SwampOak => (SWAMP_OAK, 0.05, 4, None),
            Mangrove => (MANGROVE_TREE, 0.12, 3, None),
            Jungle => (JUNGLE_TREE, 0.15, 2, None),
            Acacia => (ACACIA_TREE, 0.015, 5, None),
            HugeRedMushroom => (HUGE_RED_MUSHROOM, 0.03, 4, None),
            HugeBrownMushroom => (HUGE_BROWN_MUSHROOM, 0.03, 4, None),
            DenseOak => (OAK_TREE, 0.10, 2, Some([0.4, 1.])),
            SparseOak => (OAK_TREE, 0.002, 4, None),
            DenseBirch => (BIRCH_TREE, 0.09, 2, None),
            DenseSpruce => (SPRUCE_TREE, 0.14, 2, None),
        };
        let ground: &[B] = match self {
            Spruce | DenseSpruce => &[B::GRASS, B::DIRT, B::SNOW_BLOCK],
            Mangrove => &[B::MUD, B::GRASS],
            HugeRedMushroom | HugeBrownMushroom => &[B::MYCELIUM],
            _ => &[B::GRASS, B::DIRT],
        };
        TreeSpec {
            shape,
            chance,
            radius,
            ground,
            variant,
        }
    }
}

fn area_clear(chunk: &Chunk, [x, y, z]: [usize; 3], radius: usize) -> bool {
    for row in z.saturating_sub(radius)..=(z + radius).min(SIDE - 1) {
        for col in x.saturating_sub(radius)..=(x + radius).min(SIDE - 1) {
            if (col, row) == (x, z) {
                continue;
            }
            for h in y..(y + 3).min(HEIGHT) {
                if matches!(
                    chunk.block(col, h, row),
                    B::WOOD
                        | B::LEAVES
                        | B::BIRCH_LOG
                        | B::BIRCH_LEAVES
                        | B::SPRUCE_LOG
                        | B::SPRUCE_LEAVES
                        | B::JUNGLE_LOG
                        | B::JUNGLE_LEAVES
                        | B::ACACIA_LOG
                        | B::ACACIA_LEAVES
                        | B::MANGROVE_LOG
                        | B::MANGROVE_LEAVES
                ) {
                    return false;
                }
            }
        }
    }
    true
}

fn plant_tree(chunk: &mut Chunk, root: [usize; 3], shape: &[Voxel], rng: &mut Random) {
    for &Voxel(offset, id, chance) in shape {
        if chance < 1. && rng.unit() >= chance {
            continue;
        }
        let [x, y, z]: [usize; 3] =
            std::array::from_fn(|i| root[i].wrapping_add_signed(offset[i] as isize));
        if x < SIDE && z < SIDE && y < HEIGHT && chunk.block(x, y, z).def().is_transparent {
            chunk.set_block(x, y, z, id);
        }
    }
}

/// Shared rules run before each biome's local palette. A matching rule owns
/// the attempt even when another decoration already occupies the location.
struct SharedRule {
    biomes: &'static [Biome],
    plant: Decoration,
    variant: Option<[f32; 2]>,
}

const SHARED: &[SharedRule] = {
    use Biome::*;
    const SEA: &[Biome] = &[Ocean, ColdOcean, WarmOcean, Tropical];
    const FLOWERS: &[Biome] = &[Plains, Forest, BirchForest, FlowerForest];
    const SEABED: &[B] = &[B::SAND, B::GRAVEL, B::CLAY];
    &[
        SharedRule {
            biomes: &[
                Plains,
                Forest,
                BirchForest,
                DarkForest,
                FlowerForest,
                Savanna,
                Swamp,
                Jungle,
                BambooJungle,
                SparseJungle,
                Taiga,
                SnowyTaiga,
                OldGrowthTaiga,
            ],
            plant: Decoration::new(B::TALL_GRASS, &[B::GRASS], 0.5),
            variant: None,
        },
        SharedRule {
            biomes: FLOWERS,
            plant: Decoration::new(B::FLOWER_RED, &[B::GRASS], 0.02),
            variant: Some([-0.6, 1.]),
        },
        SharedRule {
            biomes: FLOWERS,
            plant: Decoration::new(B::FLOWER_YELLOW, &[B::GRASS], 0.4),
            variant: Some([-1., -0.6]),
        },
        SharedRule {
            biomes: &[Desert, Badlands, WoodedBadlands, ErodedBadlands],
            plant: Decoration::new(B::DEAD_BUSH, &[B::SAND, B::RED_SAND], 0.02),
            variant: None,
        },
        SharedRule {
            biomes: &[Desert],
            plant: Decoration::new(B::CACTUS, &[B::SAND], 0.01),
            variant: None,
        },
        SharedRule {
            biomes: SEA,
            plant: Decoration {
                water: [2, 12],
                ..Decoration::new(B::SEAGRASS, SEABED, 0.08)
            },
            variant: None,
        },
        SharedRule {
            biomes: SEA,
            plant: Decoration {
                water: [4, 14],
                ..Decoration::new(B::TALL_SEAGRASS, SEABED, 0.04)
            },
            variant: None,
        },
        SharedRule {
            biomes: &[Ocean, ColdOcean, WarmOcean],
            plant: Decoration {
                water: [6, 30],
                ..Decoration::new(B::KELP, SEABED, 0.04)
            },
            variant: None,
        },
        SharedRule {
            biomes: &[WarmOcean, Tropical],
            plant: Decoration {
                water: [2, 10],
                ..Decoration::new(B::CORAL_FAN, &[B::SAND, B::GRAVEL, B::CORAL_BLOCK], 0.035)
            },
            variant: None,
        },
        SharedRule {
            biomes: &[Plains, Mountains, Taiga, OldGrowthTaiga, WindsweptSavanna],
            plant: Decoration::new(B::COBBLESTONE, &[B::GRASS], 0.05),
            variant: Some([0.6, 1.]),
        },
    ]
};

struct Site {
    root: [usize; 3],
    ground: B,
    depth: u8,
    vegetation: f32,
    variant: Option<f32>,
    palette_rocks: bool,
}

impl Site {
    fn allows(&self, range: Option<[f32; 2]>) -> bool {
        range.is_none_or(|[low, high]| self.variant.is_some_and(|v| (low..=high).contains(&v)))
    }

    fn try_plant(&self, chunk: &mut Chunk, plant: &Decoration, rng: &mut Random) -> Option<bool> {
        let [x, y, z] = self.root;
        if (!self.palette_rocks && matches!(plant.block, B::COBBLESTONE | B::MOSSY_COBBLESTONE))
            || !plant.place_on.contains(&self.ground)
            || (y as i32) < plant.min_y
            || !(plant.water[0]..=plant.water[1]).contains(&self.depth)
            || rng.unit() >= plant.chance * self.vegetation
        {
            return None;
        }
        let required = if plant.water[0] > 0 { B::WATER } else { B::AIR };
        let available = chunk.block(x, y, z) == required;
        if available {
            chunk.set_block(x, y, z, plant.block);
        }
        Some(available)
    }

    fn ground_cover(&self, chunk: &mut Chunk, biome: Biome, rng: &mut Random) {
        for rule in SHARED {
            if rule.biomes.contains(&biome)
                && self.allows(rule.variant)
                && self.try_plant(chunk, &rule.plant, rng).is_some()
            {
                break;
            }
        }
        let def = biome_definition(biome);
        for plant in def.decorations {
            if self.try_plant(chunk, plant, rng) == Some(true) {
                break;
            }
        }
    }

    fn decorate(&self, chunk: &mut Chunk, biome: Biome, rng: &mut Random) {
        self.ground_cover(chunk, biome, rng);
        for kind in biome_definition(biome).trees {
            let spec = kind.spec();
            if spec.ground.contains(&self.ground)
                && self.allows(spec.variant)
                && rng.unit() < spec.chance * self.vegetation
                && area_clear(chunk, self.root, spec.radius)
            {
                plant_tree(chunk, self.root, spec.shape, rng);
                break;
            }
        }
    }
}

impl Overworld {
    pub(super) fn decorate(&self, chunk: &mut Chunk, columns: &[Sample]) {
        ore_veins(chunk, self.seed);
        if self.revision == crate::OverworldRevision::V5 {
            self.patches(chunk, columns);
            return;
        }
        let mut rng =
            Random::new(self.region_seed() ^ chunk.pos.x as u64 ^ ((chunk.pos.z as u64) << 32));
        let (ox, oz) = chunk.pos.origin();
        let controls = Controls::grid(self.region_seed(), ox, oz);
        for z in 0..SIDE {
            for x in 0..SIDE {
                let h = chunk.heightmap[x + z * SIDE] as usize;
                if !(1..HEIGHT - 1).contains(&h) {
                    continue;
                }
                let biome = chunk.biome(x, z);
                let wx = ox.saturating_add(x as i32);
                let wz = oz.saturating_add(z as i32);
                let ctrl = controls(wx, wz);
                let depth = if matches!(
                    biome,
                    Biome::Ocean | Biome::ColdOcean | Biome::WarmOcean | Biome::Tropical
                ) {
                    (h + 1..HEIGHT)
                        .take(30)
                        .take_while(|&y| chunk.block(x, y, z) == B::WATER)
                        .count() as u8
                } else {
                    0
                };
                let site = Site {
                    root: [x, h + 1, z],
                    ground: chunk.block(x, h, z),
                    depth,
                    vegetation: ctrl.vegetation,
                    palette_rocks: true,
                    variant: (ctrl.subbiome > 0.5)
                        .then(|| self.fields.variant.sample(wx as f32, wz as f32, 250., 3)),
                };
                site.decorate(chunk, biome, &mut rng);
            }
        }
    }
}

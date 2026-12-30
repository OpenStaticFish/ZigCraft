use super::{B, Biome, CHUNK_SIZE_X, CHUNK_SIZE_Y, CHUNK_SIZE_Z, Chunk, SEA};

/// Stateless per-column random streams let trees and ground plants be sampled
/// independently of where the player enters the world.
struct Scatter {
    x: i32,
    z: i32,
    seed: u32,
}

impl Scatter {
    fn hash(&self, salt: u32) -> u32 {
        let n = (self.x as u32)
            .wrapping_mul(374761393)
            .wrapping_add((self.z as u32).wrapping_mul(668265263))
            .wrapping_add(self.seed.wrapping_add(salt).wrapping_mul(2246822519));
        let n = (n ^ (n >> 13)).wrapping_mul(1274126177);
        n ^ (n >> 16)
    }

    fn unit(&self, salt: u32) -> f32 {
        self.hash(salt) as f32 / u32::MAX as f32
    }

    fn tree(&self, biome: Biome) -> Option<Tree> {
        use Biome::*;
        let density = match biome {
            Forest => 0.72,
            BirchForest => 0.68,
            DarkForest => 0.92,
            FlowerForest => 0.42,
            Taiga | SnowyTaiga => 0.58,
            OldGrowthTaiga => 0.82,
            Grove => 0.46,
            Jungle | BambooJungle => 0.86,
            SparseJungle => 0.48,
            Swamp | MangroveSwamp => 0.42,
            Savanna | SavannaPlateau | WindsweptSavanna => 0.30,
            Plains | CoastalPlains | Foothills => 0.14,
            Mountains => 0.08,
            _ => return None,
        };
        let spacing = match biome {
            Jungle => 4,
            Forest | Taiga | SnowyTaiga => 5,
            Savanna => 7,
            _ => 6,
        };
        if self.x.rem_euclid(spacing) != (self.hash(4101) as i32).rem_euclid(spacing)
            || self.z.rem_euclid(spacing) != (self.hash(4109) as i32).rem_euclid(spacing)
            || self.unit(4127) > density
        {
            return None;
        }
        Some(match biome {
            Taiga | SnowyTaiga | SnowTundra | OldGrowthTaiga | Grove => Tree::Spruce,
            Jungle | BambooJungle | SparseJungle => Tree::Jungle,
            Savanna | SavannaPlateau | WindsweptSavanna => Tree::Acacia,
            BirchForest => Tree::Birch,
            Forest | FlowerForest if self.unit(4133) < 0.25 => Tree::Birch,
            _ => Tree::Oak,
        })
    }

    fn ground(&self, biome: Biome, surface: B) -> Option<(B, usize)> {
        use Biome::*;
        let variant = self.unit(5101);
        let chance = self.unit(5107);
        let flower = |threshold| {
            if variant < threshold * 0.5 {
                B::FLOWER_RED
            } else if variant < threshold {
                B::FLOWER_YELLOW
            } else {
                B::TALL_GRASS
            }
        };
        let block = match (biome, surface) {
            (Plains, B::GRASS) if chance < 0.58 => flower(0.10),
            (Forest, B::GRASS) if chance < 0.44 => flower(0.06),
            (Taiga, B::GRASS) if chance < 0.24 => B::TALL_GRASS,
            (SnowyTaiga | SnowTundra | SnowySlopes, B::SNOW_BLOCK) if chance < 0.18 => {
                B::SNOW_LAYER
            }
            (Jungle, B::GRASS) if chance < 0.72 => {
                if variant < 0.22 {
                    B::BAMBOO
                } else {
                    B::TALL_GRASS
                }
            }
            (Savanna, B::GRASS) if chance < 0.34 => B::TALL_GRASS,
            (Desert, B::SAND) if chance < 0.025 => B::CACTUS,
            (Desert, B::SAND) if variant < 0.10 && chance < 0.12 => B::DEAD_BUSH,
            (Beach, B::SAND) if chance < 0.02 => B::DEAD_BUSH,
            (Mountains, B::GRASS) if chance < 0.1 => B::TALL_GRASS,
            _ => return None,
        };
        let height = match block {
            B::CACTUS => 2 + (self.unit(5113) * 3.) as usize,
            B::BAMBOO => 2 + (self.unit(5119) * 5.) as usize,
            _ => 1,
        };
        Some((block, height))
    }

    fn aquatic(&self, biome: Biome, surface: B, depth: usize) -> Option<(B, usize)> {
        use Biome::*;
        if !matches!(
            biome,
            Ocean | DeepOcean | WarmOcean | ColdOcean | FrozenOcean | Tropical
        ) || !matches!(surface, B::SAND | B::GRAVEL | B::CLAY | B::CORAL_BLOCK)
            || depth < 2
        {
            return None;
        }
        let variant = self.unit(5201);
        let chance = self.unit(5207);
        if matches!(biome, WarmOcean | Tropical) && chance < 0.04 && depth <= 10 {
            // Coral blocks cannot replace the solid floor.
            return (variant >= 0.35).then_some((B::CORAL_FAN, 1));
        }
        if depth >= 6 && chance < 0.025 {
            Some((B::KELP, (depth - 1).min(2 + (variant * 7.) as usize)))
        } else if depth >= 4 && chance < 0.065 {
            Some((B::TALL_SEAGRASS, 1))
        } else if chance < 0.14 {
            Some((
                if variant < 0.75 {
                    B::SEAGRASS
                } else {
                    B::SEAWEED
                },
                1,
            ))
        } else {
            None
        }
    }
}

enum Tree {
    Oak,
    Birch,
    Spruce,
    Jungle,
    Acacia,
}

impl Tree {
    fn place(&self, chunk: &mut Chunk, x: usize, y: usize, z: usize) {
        let (trunk, leaves, height) = match self {
            Self::Oak => (B::WOOD, B::LEAVES, 6),
            Self::Birch => (B::BIRCH_LOG, B::BIRCH_LEAVES, 6),
            Self::Spruce => (B::SPRUCE_LOG, B::SPRUCE_LEAVES, 7),
            Self::Jungle => (B::JUNGLE_LOG, B::JUNGLE_LEAVES, 8),
            Self::Acacia => (B::ACACIA_LOG, B::ACACIA_LEAVES, 5),
        };
        if y + height + 1 >= CHUNK_SIZE_Y {
            return;
        }
        let mut place = |dx: i32, dy: usize, dz: i32, id: B| {
            let x = (x as i32 + dx) as usize;
            let z = (z as i32 + dz) as usize;
            if x >= CHUNK_SIZE_X || z >= CHUNK_SIZE_Z {
                return;
            }
            let current = chunk.block(x, y + dy, z);
            if matches!(
                current,
                B::AIR
                    | B::LEAVES
                    | B::BIRCH_LEAVES
                    | B::SPRUCE_LEAVES
                    | B::JUNGLE_LEAVES
                    | B::ACACIA_LEAVES
            ) {
                chunk.set_block(x, y + dy, z, id);
            }
        };
        for dy in 0..height {
            place(0, dy, 0, trunk);
        }
        let mut layer = |dy, radius: i32, round: bool| {
            for dz in -radius..=radius {
                for dx in -radius..=radius {
                    if round && radius > 0 && dx.abs() == radius && dz.abs() == radius {
                        continue;
                    }
                    place(dx, dy, dz, leaves);
                }
            }
        };
        match self {
            Self::Spruce => {
                for level in 0..height {
                    let radius = match height - level {
                        1 => 0,
                        2..=4 => 1,
                        _ => 2,
                    };
                    layer(2 + level, radius, radius == 2);
                }
            }
            Self::Acacia => {
                layer(height - 1, 2, true);
                layer(height, 0, false);
            }
            _ => {
                for dy in height - 3..=height {
                    layer(dy, if dy == height { 1 } else { 2 }, dy >= height - 1);
                }
            }
        }
    }
}

pub fn place(chunk: &mut Chunk, seed: u32) {
    let (ox, oz) = chunk.pos.origin();
    // Trunks and canopies take priority over all lower ground cover.
    for trees in [true, false] {
        for z in 0..CHUNK_SIZE_Z {
            for x in 0..CHUNK_SIZE_X {
                let surface_y = chunk.heightmap[x + z * CHUNK_SIZE_X] as usize;
                if surface_y == 0 || surface_y >= CHUNK_SIZE_Y - 2 {
                    continue;
                }
                let surface = chunk.block(x, surface_y, z);
                let biome = chunk.biome(x, z);
                let scatter = Scatter {
                    x: ox.saturating_add(x as i32),
                    z: oz.saturating_add(z as i32),
                    seed,
                };
                let y = surface_y + 1;
                if trees {
                    if surface_y > SEA as usize
                        && surface_y < CHUNK_SIZE_Y - 8
                        && matches!(surface, B::GRASS | B::DIRT | B::SNOW_BLOCK | B::SAND)
                        && let Some(tree) = scatter.tree(biome)
                    {
                        tree.place(chunk, x, y, z);
                    }
                    continue;
                }
                let existing = chunk.block(x, y, z);
                let decoration = match existing {
                    B::WATER if surface_y < SEA as usize => {
                        let depth = (y..CHUNK_SIZE_Y)
                            .take(30)
                            .take_while(|&yy| chunk.block(x, yy, z) == B::WATER)
                            .count();
                        scatter.aquatic(biome, surface, depth)
                    }
                    B::AIR => scatter.ground(biome, surface),
                    _ => None,
                };
                if let Some((block, height)) = decoration {
                    for yy in y..(y + height).min(CHUNK_SIZE_Y) {
                        if chunk.block(x, yy, z) != existing {
                            break;
                        }
                        chunk.set_block(x, yy, z, block);
                    }
                }
            }
        }
    }
}

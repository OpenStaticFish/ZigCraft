//! Biome rules for Craftination's original overworld generator.
//! Preserve declaration order since climate scores can tie.
use super::{B, Biome, BiomeColors, BiomeDefinition, Decoration, Surface, TerrainModifier, Tree};

pub const BIOMES: [BiomeDefinition; Biome::ALL.len()] = [
    BiomeDefinition {
        id: Biome::DeepOcean,
        name: "Deep Ocean",
        elevation: [0.0, 0.25],
        continentalness: [0.0, 0.2],
        priority: 2,
        surface: Surface {
            top: B::GRAVEL,
            filler: B::GRAVEL,
            depth: 4,
        },
        colors: BiomeColors {
            water: [0.1, 0.2, 0.5],
            ..BiomeColors::DEFAULT
        },
        ..BiomeDefinition::DEFAULT
    },
    BiomeDefinition {
        id: Biome::Ocean,
        name: "Ocean",
        elevation: [0.0, 0.3],
        continentalness: [0.0, 0.37],
        priority: 1,
        surface: Surface {
            top: B::GRASS,
            filler: B::DIRT,
            depth: 3,
        },
        ..BiomeDefinition::DEFAULT
    },
    BiomeDefinition {
        id: Biome::FrozenOcean,
        name: "Frozen Ocean",
        temperature: [0.0, 0.15],
        elevation: [0.0, 0.32],
        continentalness: [0.0, 0.37],
        priority: 4,
        surface: Surface {
            top: B::PACKED_ICE,
            filler: B::GRAVEL,
            depth: 4,
        },
        colors: BiomeColors {
            grass: [0.78, 0.88, 0.92],
            foliage: [0.66, 0.78, 0.82],
            water: [0.32, 0.54, 0.74],
        },
        ..BiomeDefinition::DEFAULT
    },
    BiomeDefinition {
        id: Biome::ColdOcean,
        name: "Cold Ocean",
        temperature: [0.15, 0.3],
        elevation: [0.0, 0.32],
        continentalness: [0.0, 0.37],
        priority: 3,
        surface: Surface {
            top: B::GRAVEL,
            filler: B::GRAVEL,
            depth: 4,
        },
        colors: BiomeColors {
            water: [0.10, 0.32, 0.62],
            ..BiomeColors::DEFAULT
        },
        decorations: &[Decoration {
            water: [6, 30],
            ..Decoration::new(B::KELP, &[B::GRAVEL, B::CLAY], 0.04)
        }],
        ..BiomeDefinition::DEFAULT
    },
    BiomeDefinition {
        id: Biome::WarmOcean,
        name: "Warm Ocean",
        temperature: [0.7, 1.0],
        humidity: [0.5, 1.0],
        elevation: [0.0, 0.32],
        continentalness: [0.2, 0.37],
        priority: 3,
        surface: Surface {
            top: B::SAND,
            filler: B::SAND,
            depth: 3,
        },
        colors: BiomeColors {
            water: [0.08, 0.50, 0.82],
            ..BiomeColors::DEFAULT
        },
        decorations: &[
            Decoration {
                water: [3, 16],
                ..Decoration::new(B::SEAWEED, &[B::SAND, B::GRAVEL, B::CLAY], 0.08)
            },
            Decoration {
                water: [2, 10],
                ..Decoration::new(B::CORAL_BLOCK, &[B::SAND, B::GRAVEL], 0.025)
            },
        ],
        ..BiomeDefinition::DEFAULT
    },
    BiomeDefinition {
        id: Biome::Tropical,
        name: "Tropical",
        temperature: [0.85, 1.0],
        humidity: [0.75, 1.0],
        elevation: [0.25, 0.38],
        continentalness: [0.32, 0.41],
        max_slope: 3,
        priority: 8,
        surface: Surface {
            top: B::GRASS,
            filler: B::DIRT,
            depth: 3,
        },
        colors: BiomeColors {
            grass: [0.18, 0.74, 0.18],
            foliage: [0.10, 0.62, 0.10],
            water: [0.05, 0.55, 0.85],
        },
        trees: &[Tree::Jungle],
        decorations: &[
            Decoration {
                water: [2, 8],
                ..Decoration::new(B::CORAL_BLOCK, &[B::SAND, B::GRAVEL], 0.04)
            },
            Decoration {
                water: [2, 12],
                ..Decoration::new(B::SEAWEED, &[B::SAND, B::GRAVEL], 0.06)
            },
        ],
        ..BiomeDefinition::DEFAULT
    },
    BiomeDefinition {
        id: Biome::Beach,
        name: "Beach",
        temperature: [0.2, 1.0],
        elevation: [0.28, 0.38],
        continentalness: [0.37, 0.41],
        max_height: 68,
        max_slope: 2,
        priority: 10,
        surface: Surface {
            top: B::SAND,
            filler: B::SAND,
            depth: 2,
        },
        ..BiomeDefinition::DEFAULT
    },
    BiomeDefinition {
        id: Biome::StonyShore,
        name: "Stony Shore",
        temperature: [0.2, 0.45],
        elevation: [0.28, 0.45],
        continentalness: [-1.0, -0.5],
        max_height: 78,
        max_slope: 4,
        priority: 0,
        surface: Surface {
            top: B::STONE,
            filler: B::GRAVEL,
            depth: 2,
        },
        terrain: TerrainModifier {
            amplitude: 0.8,
            smoothing: 0.1,
            ..TerrainModifier::DEFAULT
        },
        colors: BiomeColors {
            grass: [0.48, 0.52, 0.50],
            foliage: [0.34, 0.42, 0.36],
            water: [0.10, 0.34, 0.62],
        },
        ..BiomeDefinition::DEFAULT
    },
    BiomeDefinition {
        id: Biome::SnowyBeach,
        name: "Snowy Beach",
        temperature: [0.0, 0.18],
        elevation: [0.28, 0.38],
        continentalness: [0.37, 0.41],
        max_height: 68,
        max_slope: 2,
        priority: 12,
        surface: Surface {
            top: B::SNOW_BLOCK,
            filler: B::SAND,
            depth: 2,
        },
        colors: BiomeColors {
            grass: [0.82, 0.90, 0.94],
            foliage: [0.68, 0.78, 0.82],
            water: [0.22, 0.46, 0.70],
        },
        ..BiomeDefinition::DEFAULT
    },
    BiomeDefinition {
        id: Biome::Plains,
        name: "Plains",
        elevation: [0.25, 0.7],
        continentalness: [0.45, 1.0],
        priority: 0,
        surface: Surface {
            top: B::GRASS,
            filler: B::DIRT,
            depth: 3,
        },
        terrain: TerrainModifier {
            amplitude: 0.7,
            smoothing: 0.2,
            ..TerrainModifier::DEFAULT
        },
        trees: &[Tree::SparseOak],
        decorations: &[Decoration::new(B::TALL_GRASS, &[B::GRASS], 0.3)],
        ..BiomeDefinition::DEFAULT
    },
    BiomeDefinition {
        id: Biome::Forest,
        name: "Forest",
        temperature: [0.35, 0.75],
        humidity: [0.4, 1.0],
        elevation: [0.25, 0.7],
        continentalness: [0.45, 1.0],
        ruggedness: [0.0, 0.6],
        priority: 5,
        surface: Surface {
            top: B::GRASS,
            filler: B::DIRT,
            depth: 3,
        },
        colors: BiomeColors {
            grass: [0.18, 0.64, 0.16],
            foliage: [0.12, 0.52, 0.12],
            ..BiomeColors::DEFAULT
        },
        trees: &[Tree::Oak, Tree::Birch, Tree::DenseOak],
        decorations: &[Decoration::new(B::TALL_GRASS, &[B::GRASS], 0.4)],
        ..BiomeDefinition::DEFAULT
    },
    BiomeDefinition {
        id: Biome::Taiga,
        name: "Taiga",
        temperature: [0.15, 0.45],
        humidity: [0.3, 0.9],
        elevation: [0.25, 0.75],
        continentalness: [0.45, 1.0],
        priority: 6,
        surface: Surface {
            top: B::GRASS,
            filler: B::DIRT,
            depth: 3,
        },
        colors: BiomeColors {
            grass: [0.24, 0.56, 0.24],
            foliage: [0.18, 0.46, 0.18],
            ..BiomeColors::DEFAULT
        },
        trees: &[Tree::Spruce],
        decorations: &[Decoration::new(B::TALL_GRASS, &[B::GRASS], 0.2)],
        ..BiomeDefinition::DEFAULT
    },
    BiomeDefinition {
        id: Biome::BirchForest,
        name: "Birch Forest",
        temperature: [0.4, 0.7],
        humidity: [0.45, 0.85],
        elevation: [0.25, 0.7],
        continentalness: [0.48, 1.0],
        ruggedness: [0.0, 0.55],
        priority: 7,
        surface: Surface {
            top: B::GRASS,
            filler: B::DIRT,
            depth: 3,
        },
        colors: BiomeColors {
            grass: [0.24, 0.68, 0.18],
            foliage: [0.18, 0.58, 0.14],
            ..BiomeColors::DEFAULT
        },
        trees: &[Tree::Birch, Tree::DenseBirch],
        decorations: &[
            Decoration::new(B::TALL_GRASS, &[B::GRASS], 0.35),
            Decoration::new(B::FLOWER_YELLOW, &[B::GRASS], 0.03),
        ],
        ..BiomeDefinition::DEFAULT
    },
    BiomeDefinition {
        id: Biome::DarkForest,
        name: "Dark Forest",
        temperature: [0.35, 0.65],
        humidity: [0.7, 1.0],
        elevation: [0.25, 0.68],
        continentalness: [0.55, 1.0],
        ruggedness: [0.0, 0.5],
        priority: 8,
        surface: Surface {
            top: B::GRASS,
            filler: B::DIRT,
            depth: 3,
        },
        colors: BiomeColors {
            grass: [0.12, 0.46, 0.12],
            foliage: [0.08, 0.36, 0.08],
            ..BiomeColors::DEFAULT
        },
        trees: &[Tree::DenseOak, Tree::Oak],
        decorations: &[
            Decoration::new(B::TALL_GRASS, &[B::GRASS], 0.25),
            Decoration::new(B::RED_MUSHROOM_BLOCK, &[B::GRASS], 0.015),
            Decoration::new(B::BROWN_MUSHROOM_BLOCK, &[B::GRASS], 0.015),
        ],
        ..BiomeDefinition::DEFAULT
    },
    BiomeDefinition {
        id: Biome::FlowerForest,
        name: "Flower Forest",
        temperature: [0.45, 0.75],
        humidity: [0.55, 0.9],
        elevation: [0.25, 0.65],
        continentalness: [0.48, 0.9],
        ruggedness: [0.0, 0.45],
        max_slope: 5,
        priority: 8,
        surface: Surface {
            top: B::GRASS,
            filler: B::DIRT,
            depth: 3,
        },
        terrain: TerrainModifier {
            amplitude: 0.65,
            smoothing: 0.25,
            ..TerrainModifier::DEFAULT
        },
        colors: BiomeColors {
            grass: [0.30, 0.72, 0.18],
            foliage: [0.20, 0.58, 0.12],
            ..BiomeColors::DEFAULT
        },
        trees: &[Tree::SparseOak, Tree::Birch],
        decorations: &[
            Decoration::new(B::FLOWER_RED, &[B::GRASS], 0.14),
            Decoration::new(B::FLOWER_YELLOW, &[B::GRASS], 0.14),
            Decoration::new(B::TALL_GRASS, &[B::GRASS], 0.45),
        ],
        ..BiomeDefinition::DEFAULT
    },
    BiomeDefinition {
        id: Biome::SnowyTaiga,
        name: "Snowy Taiga",
        temperature: [0.0, 0.22],
        humidity: [0.45, 0.95],
        elevation: [0.3, 0.75],
        continentalness: [0.48, 1.0],
        priority: 7,
        surface: Surface {
            top: B::SNOW_BLOCK,
            filler: B::DIRT,
            depth: 3,
        },
        colors: BiomeColors {
            grass: [0.62, 0.74, 0.70],
            foliage: [0.16, 0.40, 0.24],
            ..BiomeColors::DEFAULT
        },
        trees: &[Tree::Spruce],
        decorations: &[Decoration::new(B::TALL_GRASS, &[B::SNOW_BLOCK], 0.08)],
        ..BiomeDefinition::DEFAULT
    },
    BiomeDefinition {
        id: Biome::OldGrowthTaiga,
        name: "Old Growth Taiga",
        temperature: [0.18, 0.4],
        humidity: [0.65, 1.0],
        elevation: [0.32, 0.8],
        continentalness: [0.55, 1.0],
        ruggedness: [0.05, 0.7],
        priority: 8,
        surface: Surface {
            top: B::GRASS,
            filler: B::DIRT,
            depth: 3,
        },
        terrain: TerrainModifier {
            amplitude: 1.05,
            smoothing: 0.05,
            ..TerrainModifier::DEFAULT
        },
        colors: BiomeColors {
            grass: [0.20, 0.48, 0.28],
            foliage: [0.12, 0.34, 0.20],
            ..BiomeColors::DEFAULT
        },
        trees: &[Tree::DenseSpruce, Tree::Spruce],
        decorations: &[
            Decoration::new(B::TALL_GRASS, &[B::GRASS], 0.15),
            Decoration::new(B::COBBLESTONE, &[B::GRASS], 0.04),
        ],
        ..BiomeDefinition::DEFAULT
    },
    BiomeDefinition {
        id: Biome::Desert,
        name: "Desert",
        temperature: [0.8, 1.0],
        humidity: [0.0, 0.2],
        elevation: [0.35, 0.6],
        continentalness: [0.52, 1.0],
        ruggedness: [0.0, 0.35],
        max_height: 90,
        max_slope: 4,
        priority: 6,
        surface: Surface {
            top: B::SAND,
            filler: B::SAND,
            depth: 6,
        },
        terrain: TerrainModifier {
            amplitude: 0.5,
            smoothing: 0.4,
            ..TerrainModifier::DEFAULT
        },
        colors: BiomeColors {
            grass: [0.75, 0.70, 0.35],
            ..BiomeColors::DEFAULT
        },
        decorations: &[
            Decoration::new(B::CACTUS, &[B::SAND], 0.015),
            Decoration::new(B::DEAD_BUSH, &[B::SAND], 0.02),
        ],
        ..BiomeDefinition::DEFAULT
    },
    BiomeDefinition {
        id: Biome::Swamp,
        name: "Swamp",
        temperature: [0.5, 0.8],
        humidity: [0.7, 1.0],
        elevation: [0.28, 0.4],
        continentalness: [0.48, 0.75],
        ruggedness: [0.0, 0.3],
        max_slope: 3,
        priority: 5,
        surface: Surface {
            top: B::GRASS,
            filler: B::DIRT,
            depth: 2,
        },
        terrain: TerrainModifier {
            clamp_to_sea: true,
            ..TerrainModifier::DEFAULT
        },
        colors: BiomeColors {
            grass: [0.24, 0.54, 0.20],
            foliage: [0.18, 0.46, 0.16],
            water: [0.18, 0.38, 0.30],
        },
        trees: &[Tree::SwampOak],
        ..BiomeDefinition::DEFAULT
    },
    BiomeDefinition {
        id: Biome::SnowTundra,
        name: "Snow Tundra",
        temperature: [0.0, 0.25],
        elevation: [0.3, 0.7],
        continentalness: [0.52, 1.0],
        min_height: 70,
        max_slope: 255,
        priority: 4,
        surface: Surface {
            top: B::SNOW_BLOCK,
            filler: B::DIRT,
            depth: 3,
        },
        colors: BiomeColors {
            grass: [0.7, 0.75, 0.8],
            ..BiomeColors::DEFAULT
        },
        trees: &[Tree::Spruce],
        ..BiomeDefinition::DEFAULT
    },
    BiomeDefinition {
        id: Biome::Mountains,
        name: "Mountains",
        temperature: [0.25, 1.0],
        elevation: [0.42, 1.0],
        continentalness: [0.54, 1.0],
        ruggedness: [0.3, 1.0],
        min_height: 82,
        priority: 10,
        ridge: [0.0, 1.],
        surface: Surface {
            top: B::STONE,
            filler: B::STONE,
            depth: 1,
        },
        terrain: TerrainModifier {
            amplitude: 1.35,
            smoothing: 0.04,
            offset: 4.0,
            ..TerrainModifier::DEFAULT
        },
        trees: &[Tree::SparseOak],
        ..BiomeDefinition::DEFAULT
    },
    BiomeDefinition {
        id: Biome::SnowyMountains,
        name: "Snowy Mountains",
        temperature: [0.0, 0.35],
        elevation: [0.42, 1.0],
        continentalness: [0.54, 1.0],
        ruggedness: [0.3, 1.0],
        min_height: 84,
        max_slope: 255,
        priority: 10,
        surface: Surface {
            top: B::SNOW_BLOCK,
            filler: B::STONE,
            depth: 1,
        },
        terrain: TerrainModifier {
            amplitude: 1.35,
            smoothing: 0.05,
            offset: 6.0,
            ..TerrainModifier::DEFAULT
        },
        colors: BiomeColors {
            grass: [0.85, 0.90, 0.95],
            ..BiomeColors::DEFAULT
        },
        ..BiomeDefinition::DEFAULT
    },
    BiomeDefinition {
        id: Biome::Meadow,
        name: "Meadow",
        temperature: [0.25, 0.65],
        humidity: [0.35, 0.85],
        elevation: [0.45, 0.74],
        continentalness: [0.6, 0.95],
        ruggedness: [0.2, 0.68],
        min_height: 78,
        max_height: 122,
        max_slope: 10,
        priority: 7,
        surface: Surface {
            top: B::GRASS,
            filler: B::DIRT,
            depth: 3,
        },
        terrain: TerrainModifier {
            amplitude: 0.82,
            smoothing: 0.35,
            offset: 2.0,
            ..TerrainModifier::DEFAULT
        },
        colors: BiomeColors {
            grass: [0.32, 0.74, 0.24],
            foliage: [0.20, 0.58, 0.18],
            ..BiomeColors::DEFAULT
        },
        trees: &[Tree::SparseOak],
        decorations: &[
            Decoration::new(B::TALL_GRASS, &[B::GRASS], 0.55),
            Decoration::new(B::FLOWER_RED, &[B::GRASS], 0.08),
            Decoration::new(B::FLOWER_YELLOW, &[B::GRASS], 0.10),
        ],
        ..BiomeDefinition::DEFAULT
    },
    BiomeDefinition {
        id: Biome::Grove,
        name: "Grove",
        temperature: [0.05, 0.35],
        humidity: [0.45, 0.95],
        elevation: [0.46, 0.8],
        continentalness: [0.6, 0.98],
        ruggedness: [0.25, 0.78],
        min_height: 82,
        max_height: 132,
        max_slope: 12,
        priority: 10,
        surface: Surface {
            top: B::PODZOL,
            filler: B::DIRT,
            depth: 3,
        },
        terrain: TerrainModifier {
            amplitude: 0.95,
            smoothing: 0.25,
            offset: 4.0,
            ..TerrainModifier::DEFAULT
        },
        colors: BiomeColors {
            grass: [0.20, 0.48, 0.24],
            foliage: [0.16, 0.38, 0.18],
            ..BiomeColors::DEFAULT
        },
        trees: &[Tree::Spruce],
        decorations: &[
            Decoration::new(B::TALL_GRASS, &[B::PODZOL, B::GRASS], 0.12),
            Decoration::new(B::MOSSY_COBBLESTONE, &[B::PODZOL, B::GRASS], 0.025),
            Decoration {
                min_y: 95,
                ..Decoration::new(B::SNOW_LAYER, &[B::PODZOL], 0.10)
            },
        ],
        ..BiomeDefinition::DEFAULT
    },
    BiomeDefinition {
        id: Biome::SnowySlopes,
        name: "Snowy Slopes",
        temperature: [0.0, 0.22],
        humidity: [0.2, 0.85],
        elevation: [0.56, 0.92],
        continentalness: [0.66, 1.0],
        ruggedness: [0.42, 0.9],
        min_height: 98,
        max_height: 165,
        priority: 8,
        surface: Surface {
            top: B::SNOW_BLOCK,
            filler: B::STONE,
            depth: 1,
        },
        terrain: TerrainModifier {
            amplitude: 1.18,
            smoothing: 0.14,
            offset: 6.0,
            ..TerrainModifier::DEFAULT
        },
        colors: BiomeColors {
            grass: [0.82, 0.88, 0.94],
            foliage: [0.64, 0.72, 0.70],
            ..BiomeColors::DEFAULT
        },
        trees: &[Tree::Spruce],
        decorations: &[
            Decoration::new(B::SNOW_LAYER, &[B::SNOW_BLOCK], 0.35),
            Decoration::new(B::PACKED_ICE, &[B::SNOW_BLOCK], 0.015),
        ],
        ..BiomeDefinition::DEFAULT
    },
    BiomeDefinition {
        id: Biome::JaggedPeaks,
        name: "Jagged Peaks",
        temperature: [0.1, 0.5],
        humidity: [0.2, 0.75],
        elevation: [0.7, 1.0],
        continentalness: [0.72, 1.0],
        ruggedness: [0.62, 1.0],
        min_height: 118,
        priority: 9,
        ridge: [0.35, 1.],
        surface: Surface {
            top: B::STONE,
            filler: B::STONE,
            depth: 1,
        },
        terrain: TerrainModifier {
            amplitude: 1.55,
            offset: 14.0,
            ..TerrainModifier::DEFAULT
        },
        colors: BiomeColors {
            grass: [0.56, 0.56, 0.54],
            foliage: [0.44, 0.46, 0.42],
            ..BiomeColors::DEFAULT
        },
        decorations: &[
            Decoration::new(B::COBBLESTONE, &[B::STONE], 0.06),
            Decoration::new(B::GRAVEL, &[B::STONE], 0.03),
        ],
        ..BiomeDefinition::DEFAULT
    },
    BiomeDefinition {
        id: Biome::FrozenPeaks,
        name: "Frozen Peaks",
        temperature: [0.0, 0.18],
        humidity: [0.15, 0.7],
        elevation: [0.7, 1.0],
        continentalness: [0.72, 1.0],
        ruggedness: [0.52, 1.0],
        min_height: 120,
        priority: 9,
        surface: Surface {
            top: B::PACKED_ICE,
            filler: B::STONE,
            depth: 1,
        },
        terrain: TerrainModifier {
            amplitude: 1.45,
            smoothing: 0.04,
            offset: 12.0,
            ..TerrainModifier::DEFAULT
        },
        colors: BiomeColors {
            grass: [0.76, 0.88, 0.96],
            foliage: [0.68, 0.78, 0.82],
            ..BiomeColors::DEFAULT
        },
        decorations: &[
            Decoration::new(B::SNOW_LAYER, &[B::PACKED_ICE, B::ICE, B::BLUE_ICE], 0.25),
            Decoration::new(B::BLUE_ICE, &[B::PACKED_ICE], 0.03),
        ],
        ..BiomeDefinition::DEFAULT
    },
    BiomeDefinition {
        id: Biome::StonyPeaks,
        name: "Stony Peaks",
        temperature: [0.45, 0.85],
        humidity: [0.0, 0.45],
        elevation: [0.66, 1.0],
        continentalness: [0.7, 1.0],
        ruggedness: [0.46, 1.0],
        min_height: 112,
        priority: 8,
        surface: Surface {
            top: B::STONE,
            filler: B::STONE,
            depth: 1,
        },
        terrain: TerrainModifier {
            amplitude: 1.38,
            smoothing: 0.03,
            offset: 10.0,
            ..TerrainModifier::DEFAULT
        },
        colors: BiomeColors {
            grass: [0.62, 0.58, 0.48],
            foliage: [0.46, 0.44, 0.34],
            ..BiomeColors::DEFAULT
        },
        decorations: &[
            Decoration::new(B::GRAVEL, &[B::STONE], 0.08),
            Decoration::new(B::DEAD_BUSH, &[B::COARSE_DIRT, B::GRAVEL], 0.015),
        ],
        ..BiomeDefinition::DEFAULT
    },
    BiomeDefinition {
        id: Biome::MangroveSwamp,
        name: "Mangrove Swamp",
        temperature: [0.7, 0.9],
        humidity: [0.8, 1.0],
        elevation: [0.2, 0.4],
        continentalness: [0.42, 0.6],
        priority: 6,
        surface: Surface {
            top: B::MUD,
            filler: B::MUD,
            depth: 4,
        },
        terrain: TerrainModifier {
            clamp_to_sea: true,
            ..TerrainModifier::DEFAULT
        },
        colors: BiomeColors {
            grass: [0.26, 0.58, 0.18],
            foliage: [0.22, 0.52, 0.16],
            water: [0.16, 0.38, 0.30],
        },
        trees: &[Tree::Mangrove],
        ..BiomeDefinition::DEFAULT
    },
    BiomeDefinition {
        id: Biome::Jungle,
        name: "Jungle",
        temperature: [0.75, 1.0],
        humidity: [0.7, 1.0],
        elevation: [0.3, 0.75],
        continentalness: [0.52, 1.0],
        priority: 5,
        surface: Surface {
            top: B::GRASS,
            filler: B::DIRT,
            depth: 3,
        },
        colors: BiomeColors {
            grass: [0.10, 0.76, 0.08],
            foliage: [0.08, 0.62, 0.08],
            ..BiomeColors::DEFAULT
        },
        trees: &[Tree::Jungle],
        decorations: &[
            Decoration::new(B::BAMBOO, &[B::GRASS], 0.08),
            Decoration::new(B::MELON, &[B::GRASS], 0.04),
        ],
        ..BiomeDefinition::DEFAULT
    },
    BiomeDefinition {
        id: Biome::BambooJungle,
        name: "Bamboo Jungle",
        temperature: [0.8, 1.0],
        humidity: [0.85, 1.0],
        elevation: [0.3, 0.7],
        continentalness: [0.55, 1.0],
        priority: 6,
        surface: Surface {
            top: B::GRASS,
            filler: B::DIRT,
            depth: 3,
        },
        colors: BiomeColors {
            grass: [0.14, 0.78, 0.10],
            foliage: [0.10, 0.64, 0.08],
            ..BiomeColors::DEFAULT
        },
        trees: &[Tree::Jungle],
        decorations: &[
            Decoration::new(B::BAMBOO, &[B::GRASS], 0.35),
            Decoration::new(B::MELON, &[B::GRASS], 0.02),
        ],
        ..BiomeDefinition::DEFAULT
    },
    BiomeDefinition {
        id: Biome::SparseJungle,
        name: "Sparse Jungle",
        temperature: [0.7, 0.9],
        humidity: [0.5, 0.7],
        elevation: [0.3, 0.7],
        continentalness: [0.5, 1.0],
        priority: 4,
        surface: Surface {
            top: B::GRASS,
            filler: B::DIRT,
            depth: 3,
        },
        terrain: TerrainModifier {
            amplitude: 0.8,
            smoothing: 0.15,
            ..TerrainModifier::DEFAULT
        },
        colors: BiomeColors {
            grass: [0.18, 0.72, 0.14],
            foliage: [0.14, 0.58, 0.12],
            ..BiomeColors::DEFAULT
        },
        trees: &[Tree::Jungle],
        decorations: &[
            Decoration::new(B::BAMBOO, &[B::GRASS], 0.03),
            Decoration::new(B::MELON, &[B::GRASS], 0.02),
            Decoration::new(B::TALL_GRASS, &[B::GRASS], 0.4),
        ],
        ..BiomeDefinition::DEFAULT
    },
    BiomeDefinition {
        id: Biome::Savanna,
        name: "Savanna",
        temperature: [0.65, 1.0],
        humidity: [0.2, 0.5],
        elevation: [0.3, 0.65],
        continentalness: [0.55, 1.0],
        priority: 5,
        surface: Surface {
            top: B::GRASS,
            filler: B::DIRT,
            depth: 3,
        },
        terrain: TerrainModifier {
            amplitude: 0.8,
            smoothing: 0.15,
            ..TerrainModifier::DEFAULT
        },
        colors: BiomeColors {
            grass: [0.55, 0.55, 0.30],
            foliage: [0.50, 0.50, 0.28],
            ..BiomeColors::DEFAULT
        },
        trees: &[Tree::Acacia],
        decorations: &[
            Decoration::new(B::TALL_GRASS, &[B::GRASS], 0.5),
            Decoration::new(B::DEAD_BUSH, &[B::GRASS], 0.01),
        ],
        ..BiomeDefinition::DEFAULT
    },
    BiomeDefinition {
        id: Biome::SavannaPlateau,
        name: "Savanna Plateau",
        temperature: [0.65, 0.95],
        humidity: [0.2, 0.45],
        elevation: [0.5, 0.72],
        continentalness: [0.55, 1.0],
        ruggedness: [0.0, 0.4],
        min_height: 80,
        priority: 5,
        surface: Surface {
            top: B::GRASS,
            filler: B::DIRT,
            depth: 3,
        },
        terrain: TerrainModifier {
            amplitude: 0.6,
            smoothing: 0.35,
            offset: 10.0,
            ..TerrainModifier::DEFAULT
        },
        colors: BiomeColors {
            grass: [0.58, 0.56, 0.30],
            foliage: [0.52, 0.50, 0.28],
            ..BiomeColors::DEFAULT
        },
        trees: &[Tree::Acacia],
        decorations: &[
            Decoration::new(B::TALL_GRASS, &[B::GRASS], 0.4),
            Decoration::new(B::DEAD_BUSH, &[B::GRASS], 0.02),
        ],
        ..BiomeDefinition::DEFAULT
    },
    BiomeDefinition {
        id: Biome::WindsweptSavanna,
        name: "Windswept Savanna",
        temperature: [0.7, 1.0],
        humidity: [0.15, 0.4],
        elevation: [0.35, 0.8],
        continentalness: [0.55, 1.0],
        ruggedness: [0.5, 1.0],
        priority: 5,
        surface: Surface {
            top: B::GRASS,
            filler: B::DIRT,
            depth: 3,
        },
        terrain: TerrainModifier {
            amplitude: 1.35,
            smoothing: 0.05,
            ..TerrainModifier::DEFAULT
        },
        colors: BiomeColors {
            grass: [0.48, 0.50, 0.28],
            foliage: [0.44, 0.46, 0.26],
            ..BiomeColors::DEFAULT
        },
        trees: &[Tree::Acacia],
        decorations: &[
            Decoration::new(B::TALL_GRASS, &[B::GRASS], 0.25),
            Decoration::new(B::DEAD_BUSH, &[B::GRASS], 0.04),
            Decoration::new(B::COBBLESTONE, &[B::GRASS], 0.02),
        ],
        ..BiomeDefinition::DEFAULT
    },
    BiomeDefinition {
        id: Biome::Badlands,
        name: "Badlands",
        temperature: [0.7, 1.0],
        humidity: [0.0, 0.3],
        elevation: [0.4, 0.8],
        continentalness: [0.62, 1.0],
        ruggedness: [0.4, 1.0],
        priority: 6,
        surface: Surface {
            top: B::RED_SAND,
            filler: B::TERRACOTTA,
            depth: 5,
        },
        terrain: TerrainModifier {
            amplitude: 1.35,
            smoothing: 0.08,
            offset: 3.0,
            ..TerrainModifier::DEFAULT
        },
        colors: BiomeColors {
            grass: [0.5, 0.4, 0.3],
            ..BiomeColors::DEFAULT
        },
        decorations: &[Decoration::new(B::CACTUS, &[B::RED_SAND], 0.02)],
        ..BiomeDefinition::DEFAULT
    },
    BiomeDefinition {
        id: Biome::WoodedBadlands,
        name: "Wooded Badlands",
        temperature: [0.7, 0.95],
        humidity: [0.15, 0.35],
        elevation: [0.45, 0.8],
        continentalness: [0.6, 1.0],
        ruggedness: [0.3, 0.75],
        max_slope: 8,
        priority: 5,
        surface: Surface {
            top: B::RED_SAND,
            filler: B::TERRACOTTA,
            depth: 4,
        },
        terrain: TerrainModifier {
            amplitude: 1.15,
            smoothing: 0.12,
            offset: 4.0,
            ..TerrainModifier::DEFAULT
        },
        colors: BiomeColors {
            grass: [0.52, 0.42, 0.32],
            foliage: [0.46, 0.38, 0.28],
            ..BiomeColors::DEFAULT
        },
        trees: &[Tree::SparseOak],
        decorations: &[
            Decoration::new(B::CACTUS, &[B::RED_SAND], 0.015),
            Decoration::new(B::DEAD_BUSH, &[B::RED_SAND], 0.03),
            Decoration::new(B::TALL_GRASS, &[B::GRASS], 0.15),
        ],
        ..BiomeDefinition::DEFAULT
    },
    BiomeDefinition {
        id: Biome::ErodedBadlands,
        name: "Eroded Badlands",
        temperature: [0.75, 1.0],
        humidity: [0.0, 0.2],
        elevation: [0.5, 0.95],
        continentalness: [0.6, 1.0],
        ruggedness: [0.7, 1.0],
        priority: 7,
        surface: Surface {
            top: B::RED_SAND,
            filler: B::TERRACOTTA,
            depth: 6,
        },
        terrain: TerrainModifier {
            amplitude: 1.85,
            smoothing: 0.0,
            offset: 6.0,
            ..TerrainModifier::DEFAULT
        },
        colors: BiomeColors {
            grass: [0.48, 0.38, 0.28],
            ..BiomeColors::DEFAULT
        },
        decorations: &[
            Decoration::new(B::CACTUS, &[B::RED_SAND], 0.025),
            Decoration::new(B::DEAD_BUSH, &[B::RED_SAND], 0.02),
        ],
        ..BiomeDefinition::DEFAULT
    },
    BiomeDefinition {
        id: Biome::MushroomFields,
        name: "Mushroom Fields",
        temperature: [0.4, 0.7],
        humidity: [0.7, 1.0],
        continentalness: [0.0, 0.15],
        max_height: 50,
        priority: 20,
        surface: Surface {
            top: B::MYCELIUM,
            filler: B::DIRT,
            depth: 3,
        },
        colors: BiomeColors {
            grass: [0.4, 0.8, 0.4],
            ..BiomeColors::DEFAULT
        },
        trees: &[Tree::HugeRedMushroom, Tree::HugeBrownMushroom],
        decorations: &[
            Decoration::new(B::RED_MUSHROOM_BLOCK, &[B::MYCELIUM], 0.1),
            Decoration::new(B::BROWN_MUSHROOM_BLOCK, &[B::MYCELIUM], 0.1),
        ],
        ..BiomeDefinition::DEFAULT
    },
    BiomeDefinition {
        id: Biome::River,
        name: "River",
        elevation: [0.0, 0.35],
        continentalness: [-1.0, -0.5],
        priority: 15,
        surface: Surface {
            top: B::SAND,
            filler: B::SAND,
            depth: 2,
        },
        ..BiomeDefinition::DEFAULT
    },
    BiomeDefinition {
        id: Biome::FrozenRiver,
        name: "Frozen River",
        temperature: [0.0, 0.2],
        elevation: [0.0, 0.35],
        continentalness: [-1.0, -0.5],
        priority: 16,
        surface: Surface {
            top: B::ICE,
            filler: B::GRAVEL,
            depth: 2,
        },
        colors: BiomeColors {
            grass: [0.78, 0.88, 0.92],
            foliage: [0.66, 0.78, 0.82],
            water: [0.36, 0.58, 0.78],
        },
        ..BiomeDefinition::DEFAULT
    },
    BiomeDefinition {
        id: Biome::Foothills,
        name: "Foothills",
        temperature: [0.2, 0.9],
        elevation: [0.25, 0.65],
        continentalness: [-1.0, -0.5],
        ruggedness: [0.3, 0.8],
        priority: 0,
        surface: Surface {
            top: B::GRASS,
            filler: B::DIRT,
            depth: 3,
        },
        terrain: TerrainModifier {
            amplitude: 1.1,
            smoothing: 0.1,
            ..TerrainModifier::DEFAULT
        },
        colors: BiomeColors {
            grass: [0.24, 0.62, 0.22],
            foliage: [0.18, 0.50, 0.16],
            ..BiomeColors::DEFAULT
        },
        trees: &[Tree::SparseOak, Tree::Spruce],
        decorations: &[Decoration::new(B::TALL_GRASS, &[B::GRASS], 0.4)],
        ..BiomeDefinition::DEFAULT
    },
    BiomeDefinition {
        id: Biome::Marsh,
        name: "Marsh",
        temperature: [0.4, 0.75],
        humidity: [0.55, 0.8],
        elevation: [0.28, 0.42],
        continentalness: [-1.0, -0.5],
        ruggedness: [0.0, 0.3],
        priority: 0,
        surface: Surface {
            top: B::GRASS,
            filler: B::DIRT,
            depth: 2,
        },
        terrain: TerrainModifier {
            amplitude: 0.25,
            smoothing: 0.65,
            ..TerrainModifier::DEFAULT
        },
        colors: BiomeColors {
            grass: [0.20, 0.58, 0.20],
            foliage: [0.16, 0.50, 0.16],
            water: [0.16, 0.40, 0.34],
        },
        trees: &[Tree::SwampOak],
        decorations: &[Decoration::new(B::TALL_GRASS, &[B::GRASS], 0.5)],
        ..BiomeDefinition::DEFAULT
    },
    BiomeDefinition {
        id: Biome::DryPlains,
        name: "Dry Plains",
        temperature: [0.6, 0.85],
        humidity: [0.2, 0.4],
        elevation: [0.32, 0.58],
        continentalness: [-1.0, -0.5],
        ruggedness: [0.0, 0.4],
        priority: 0,
        surface: Surface {
            top: B::GRASS,
            filler: B::DIRT,
            depth: 3,
        },
        terrain: TerrainModifier {
            amplitude: 0.6,
            smoothing: 0.25,
            ..TerrainModifier::DEFAULT
        },
        colors: BiomeColors {
            grass: [0.55, 0.50, 0.28],
            ..BiomeColors::DEFAULT
        },
        trees: &[Tree::Acacia],
        decorations: &[
            Decoration::new(B::TALL_GRASS, &[B::GRASS], 0.3),
            Decoration::new(B::DEAD_BUSH, &[B::GRASS], 0.02),
        ],
        ..BiomeDefinition::DEFAULT
    },
    BiomeDefinition {
        id: Biome::CoastalPlains,
        name: "Coastal Plains",
        temperature: [0.3, 0.8],
        humidity: [0.3, 0.7],
        elevation: [0.28, 0.45],
        continentalness: [-1.0, -0.5],
        ruggedness: [0.0, 0.35],
        priority: 0,
        surface: Surface {
            top: B::GRASS,
            filler: B::DIRT,
            depth: 3,
        },
        terrain: TerrainModifier {
            amplitude: 0.5,
            smoothing: 0.3,
            ..TerrainModifier::DEFAULT
        },
        colors: BiomeColors {
            grass: [0.24, 0.66, 0.24],
            foliage: [0.18, 0.52, 0.16],
            ..BiomeColors::DEFAULT
        },
        trees: &[Tree::SparseOak],
        decorations: &[Decoration::new(B::TALL_GRASS, &[B::GRASS], 0.2)],
        ..BiomeDefinition::DEFAULT
    },
];

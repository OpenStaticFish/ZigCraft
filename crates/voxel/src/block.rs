use crate::Face;
use serde::{Deserialize, Serialize};

/// Every byte is a valid block ID on disk. Unknown IDs round-trip losslessly
/// and render with a fallback material until the content pack defines them.
#[derive(
    Clone,
    Copy,
    Default,
    Debug,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    bytemuck::Pod,
    bytemuck::Zeroable,
)]
#[repr(transparent)]
pub struct BlockId(pub u8);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RenderPass {
    Solid,
    Cutout,
    Fluid,
    Translucent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RenderShape {
    Cube,
    Cross,
    FlatQuad,
    TallCross,
    WallAttached,
    Slab,
    Stairs,
}

#[derive(Clone, Copy, Debug)]
pub struct BlockDef {
    pub id: BlockId,
    pub name: &'static str,
    pub is_solid: bool,
    pub is_transparent: bool,
    pub is_tintable: bool,
    pub is_fluid: bool,
    pub render_pass: RenderPass,
    pub render_shape: RenderShape,
    pub light_emission: [u8; 3],
    pub default_color: [f32; 3],
    pub texture_top: &'static str,
    pub texture_bottom: &'static str,
    pub texture_side: &'static str,
}

impl BlockDef {
    pub fn occludes(&self, other: &Self) -> bool {
        self.id.is_known()
            && self.id != BlockId::AIR
            && (self.is_full_cube_occluder()
                || ((self.is_fluid || self.is_transparent) && self.id == other.id))
    }
    pub fn is_full_cube_occluder(&self) -> bool {
        self.is_solid && !self.is_transparent && self.render_shape == RenderShape::Cube
    }
    pub const fn is_opaque(&self) -> bool {
        !self.is_transparent
    }
    pub fn face_color(&self, face: Face) -> [f32; 3] {
        self.default_color.map(|v| v * face.shade())
    }
    pub fn texture(&self, face: Face) -> &'static str {
        match face {
            Face::Top => self.texture_top,
            Face::Bottom => self.texture_bottom,
            _ => self.texture_side,
        }
    }
    pub fn attaches_to(&self, face: Face) -> bool {
        self.render_shape == RenderShape::WallAttached && !matches!(face, Face::Top | Face::Bottom)
    }

    /// Wall decorations currently lack per-voxel orientation in saves.
    pub fn default_attachment(&self) -> Option<Face> {
        (self.render_shape == RenderShape::WallAttached).then_some(Face::North)
    }

    pub fn light_emission_level(&self) -> u8 {
        let [r, g, b] = self.light_emission;
        r.max(g).max(b)
    }
}

impl BlockId {
    pub const fn from_raw(value: u8) -> Self {
        Self(value)
    }
    pub const fn raw(self) -> u8 {
        self.0
    }
    pub const fn is_known(self) -> bool {
        (self.0 as usize) < Self::ALL.len()
    }
    pub const fn is_aquatic_plant(self) -> bool {
        matches!(
            self,
            Self::SEAGRASS | Self::TALL_SEAGRASS | Self::KELP | Self::SEAWEED | Self::CORAL_FAN
        )
    }
    /// Plant geometry replaces the water block, but only a continuous
    /// stack below actual water remains filled.
    pub fn contains_water(self, wet_above: bool) -> bool {
        self == Self::WATER || (wet_above && self.is_aquatic_plant())
    }
    pub const fn is_leaves(self) -> bool {
        matches!(
            self,
            Self::LEAVES
                | Self::MANGROVE_LEAVES
                | Self::JUNGLE_LEAVES
                | Self::ACACIA_LEAVES
                | Self::BIRCH_LEAVES
                | Self::SPRUCE_LEAVES
        )
    }
    pub fn def(self) -> &'static BlockDef {
        &BLOCK_REGISTRY[self.0 as usize]
    }
    pub const fn light_attenuation(self) -> u8 {
        if self.0 == Self::WATER.0 { 2 } else { 1 }
    }
    pub fn attenuate_vertical_skylight(self, sky: u8) -> u8 {
        if self == Self::WATER {
            sky.saturating_sub(2).max(6)
        } else {
            sky
        }
    }
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|block| block.def().name.eq_ignore_ascii_case(name))
    }
}

pub const MAX_BLOCK_TYPES: usize = 256;

macro_rules! blocks {
    ($($constant:ident = $id:literal, $name:literal, $color:expr;)+) => {
        impl BlockId {
            $(pub const $constant: Self = Self($id);)+
            pub const ALL: [Self; blocks!(@count $($id),+)] = [$(Self::$constant),+];
        }
        pub static BLOCK_REGISTRY: [BlockDef; MAX_BLOCK_TYPES] = {
            let mut out = [definition(BlockId::AIR, "unknown", [1.0,0.0,1.0]); MAX_BLOCK_TYPES];
            let mut i = 0;
            while i < MAX_BLOCK_TYPES {
                out[i].id = BlockId(i as u8);
                i += 1;
            }
            $(out[$id] = definition(BlockId::$constant, $name, $color);)+
            out
        };
    };
    (@count $($id:literal),+) => {[$($id),+].len()};
}

blocks! {
    AIR = 0, "air", [0.0, 0.0, 0.0];
    STONE = 1, "stone", [0.5, 0.5, 0.5];
    DIRT = 2, "dirt", [0.55, 0.35, 0.2];
    GRASS = 3, "grass", [0.22, 0.72, 0.16];
    SAND = 4, "sand", [0.9, 0.85, 0.6];
    WATER = 5, "water", [0.2, 0.4, 0.8];
    WOOD = 6, "wood", [0.55, 0.35, 0.15];
    LEAVES = 7, "leaves", [0.14, 0.58, 0.12];
    COBBLESTONE = 8, "cobblestone", [0.4, 0.4, 0.4];
    BEDROCK = 9, "bedrock", [0.28, 0.28, 0.3];
    GRAVEL = 10, "gravel", [0.45, 0.42, 0.4];
    GLASS = 11, "glass", [0.8, 0.9, 0.95];
    SNOW_BLOCK = 12, "snow_block", [0.95, 0.95, 1.0];
    CACTUS = 13, "cactus", [0.1, 0.6, 0.1];
    COAL_ORE = 14, "coal_ore", [0.28, 0.28, 0.28];
    IRON_ORE = 15, "iron_ore", [0.6, 0.5, 0.4];
    GOLD_ORE = 16, "gold_ore", [0.9, 0.8, 0.2];
    CLAY = 17, "clay", [0.6, 0.6, 0.7];
    GLOWSTONE = 18, "glowstone", [1.0, 0.9, 0.5];
    MUD = 19, "mud", [0.35, 0.3, 0.3];
    MANGROVE_LOG = 20, "mangrove_log", [0.45, 0.25, 0.25];
    MANGROVE_LEAVES = 21, "mangrove_leaves", [0.18, 0.52, 0.14];
    MANGROVE_ROOTS = 22, "mangrove_roots", [0.4, 0.3, 0.2];
    JUNGLE_LOG = 23, "jungle_log", [0.5, 0.3, 0.1];
    JUNGLE_LEAVES = 24, "jungle_leaves", [0.1, 0.62, 0.08];
    MELON = 25, "melon", [0.6, 0.8, 0.2];
    BAMBOO = 26, "bamboo", [0.28, 0.82, 0.16];
    ACACIA_LOG = 27, "acacia_log", [0.6, 0.55, 0.5];
    ACACIA_LEAVES = 28, "acacia_leaves", [0.28, 0.54, 0.18];
    ACACIA_SAPLING = 29, "acacia_sapling", [0.3, 0.6, 0.2];
    TERRACOTTA = 30, "terracotta", [0.7, 0.4, 0.3];
    RED_SAND = 31, "red_sand", [0.8, 0.4, 0.1];
    MYCELIUM = 32, "mycelium", [0.4, 0.3, 0.4];
    MUSHROOM_STEM = 33, "mushroom_stem", [0.9, 0.9, 0.85];
    RED_MUSHROOM_BLOCK = 34, "red_mushroom_block", [0.8, 0.2, 0.2];
    BROWN_MUSHROOM_BLOCK = 35, "brown_mushroom_block", [0.6, 0.4, 0.3];
    TALL_GRASS = 36, "tall_grass", [0.2, 0.7, 0.14];
    FLOWER_RED = 37, "flower_red", [0.9, 0.1, 0.1];
    FLOWER_YELLOW = 38, "flower_yellow", [0.9, 0.9, 0.1];
    DEAD_BUSH = 39, "dead_bush", [0.4, 0.3, 0.1];
    BIRCH_LOG = 40, "birch_log", [0.8, 0.8, 0.75];
    BIRCH_LEAVES = 41, "birch_leaves", [0.24, 0.72, 0.16];
    SPRUCE_LOG = 42, "spruce_log", [0.35, 0.25, 0.15];
    SPRUCE_LEAVES = 43, "spruce_leaves", [0.12, 0.46, 0.14];
    VINE = 44, "vine", [0.12, 0.56, 0.08];
    TORCH = 45, "torch", [1.0, 0.8, 0.4];
    LAVA = 46, "lava", [1.0, 0.4, 0.1];
    SNOW_LAYER = 47, "snow_layer", [0.95, 0.95, 1.0];
    ICE = 48, "ice", [0.65, 0.85, 1.0];
    PACKED_ICE = 49, "packed_ice", [0.45, 0.7, 0.95];
    BLUE_ICE = 50, "blue_ice", [0.25, 0.55, 1.0];
    COARSE_DIRT = 51, "coarse_dirt", [0.48, 0.32, 0.18];
    ROOTED_DIRT = 52, "rooted_dirt", [0.42, 0.3, 0.18];
    PODZOL = 53, "podzol", [0.36, 0.24, 0.14];
    MOSSY_COBBLESTONE = 54, "mossy_cobblestone", [0.32, 0.42, 0.28];
    WHITE_TERRACOTTA = 55, "white_terracotta", [0.82, 0.68, 0.61];
    ORANGE_TERRACOTTA = 56, "orange_terracotta", [0.64, 0.32, 0.16];
    MAGENTA_TERRACOTTA = 57, "magenta_terracotta", [0.58, 0.32, 0.39];
    LIGHT_BLUE_TERRACOTTA = 58, "light_blue_terracotta", [0.45, 0.42, 0.55];
    YELLOW_TERRACOTTA = 59, "yellow_terracotta", [0.73, 0.52, 0.22];
    LIME_TERRACOTTA = 60, "lime_terracotta", [0.4, 0.48, 0.24];
    PINK_TERRACOTTA = 61, "pink_terracotta", [0.63, 0.3, 0.32];
    GRAY_TERRACOTTA = 62, "gray_terracotta", [0.22, 0.18, 0.16];
    LIGHT_GRAY_TERRACOTTA = 63, "light_gray_terracotta", [0.53, 0.42, 0.36];
    CYAN_TERRACOTTA = 64, "cyan_terracotta", [0.34, 0.36, 0.36];
    PURPLE_TERRACOTTA = 65, "purple_terracotta", [0.45, 0.25, 0.36];
    BLUE_TERRACOTTA = 66, "blue_terracotta", [0.3, 0.22, 0.42];
    BROWN_TERRACOTTA = 67, "brown_terracotta", [0.3, 0.18, 0.12];
    GREEN_TERRACOTTA = 68, "green_terracotta", [0.3, 0.35, 0.18];
    RED_TERRACOTTA = 69, "red_terracotta", [0.56, 0.24, 0.18];
    BLACK_TERRACOTTA = 70, "black_terracotta", [0.16, 0.1, 0.08];
    SEAGRASS = 71, "seagrass", [0.12, 0.55, 0.16];
    KELP = 72, "kelp", [0.08, 0.36, 0.12];
    SEAWEED = 73, "seaweed", [0.18, 0.42, 0.16];
    CORAL_BLOCK = 74, "coral_block", [0.95, 0.35, 0.45];
    CORAL_FAN = 75, "coral_fan", [1.0, 0.45, 0.5];
    TALL_SEAGRASS = 76, "tall_seagrass", [0.1, 0.5, 0.14];
    STONE_SLAB = 77, "stone_slab", [0.5, 0.5, 0.5];
    STONE_STAIRS = 78, "stone_stairs", [0.5, 0.5, 0.5];
}

const fn definition(id: BlockId, name: &'static str, default_color: [f32; 3]) -> BlockDef {
    let (texture_top, texture_bottom, texture_side) = match id {
        BlockId::GRASS => ("grass_top", "dirt", "grass_side"),
        BlockId::WOOD => ("wood_top", "wood_top", "wood_side"),
        BlockId::CACTUS => ("cactus_top", "cactus_top", "cactus_side"),
        BlockId::MANGROVE_LOG => ("mangrove_log_top", "mangrove_log_top", "mangrove_log_side"),
        BlockId::JUNGLE_LOG => ("jungle_log_top", "jungle_log_top", "jungle_log_side"),
        BlockId::MELON => ("melon_top", "melon_top", "melon_side"),
        BlockId::ACACIA_LOG => ("acacia_log_top", "acacia_log_top", "acacia_log_side"),
        BlockId::MYCELIUM => ("mycelium_top", "dirt", "mycelium_side"),
        BlockId::RED_MUSHROOM_BLOCK => {
            ("red_mushroom_block", "mushroom_stem", "red_mushroom_block")
        }
        BlockId::BROWN_MUSHROOM_BLOCK => (
            "brown_mushroom_block",
            "mushroom_stem",
            "brown_mushroom_block",
        ),
        BlockId::BIRCH_LOG => ("birch_log_top", "birch_log_top", "birch_log_side"),
        BlockId::SPRUCE_LOG => ("spruce_log_top", "spruce_log_top", "spruce_log_side"),
        BlockId::SNOW_LAYER => ("snow", "snow", "snow"),
        BlockId::PODZOL => ("podzol_top", "dirt", "podzol_side"),
        BlockId::STONE_SLAB | BlockId::STONE_STAIRS => ("stone", "stone", "stone"),
        _ => (name, name, name),
    };
    let is_solid = !matches!(
        id,
        BlockId::AIR
            | BlockId::WATER
            | BlockId::LAVA
            | BlockId::SNOW_LAYER
            | BlockId::TALL_GRASS
            | BlockId::FLOWER_RED
            | BlockId::FLOWER_YELLOW
            | BlockId::DEAD_BUSH
            | BlockId::VINE
            | BlockId::TORCH
            | BlockId::SEAGRASS
            | BlockId::TALL_SEAGRASS
            | BlockId::KELP
            | BlockId::SEAWEED
            | BlockId::CORAL_FAN
    );
    let is_tintable = id.is_leaves()
        || matches!(
            id,
            BlockId::VINE
                | BlockId::TALL_GRASS
                | BlockId::SEAGRASS
                | BlockId::TALL_SEAGRASS
                | BlockId::KELP
                | BlockId::SEAWEED
                | BlockId::WATER
        );
    let render_pass = match id {
        BlockId::WATER | BlockId::LAVA => RenderPass::Fluid,
        BlockId::GLASS | BlockId::ICE | BlockId::PACKED_ICE | BlockId::BLUE_ICE => {
            RenderPass::Translucent
        }
        BlockId::SNOW_LAYER
        | BlockId::LEAVES
        | BlockId::MANGROVE_LEAVES
        | BlockId::JUNGLE_LEAVES
        | BlockId::ACACIA_LEAVES
        | BlockId::BIRCH_LEAVES
        | BlockId::SPRUCE_LEAVES
        | BlockId::MANGROVE_ROOTS
        | BlockId::BAMBOO
        | BlockId::ACACIA_SAPLING
        | BlockId::VINE
        | BlockId::TALL_GRASS
        | BlockId::FLOWER_RED
        | BlockId::FLOWER_YELLOW
        | BlockId::DEAD_BUSH
        | BlockId::CACTUS
        | BlockId::MELON
        | BlockId::TORCH
        | BlockId::SEAGRASS
        | BlockId::TALL_SEAGRASS
        | BlockId::KELP
        | BlockId::SEAWEED
        | BlockId::CORAL_FAN => RenderPass::Cutout,
        _ => RenderPass::Solid,
    };
    let render_shape = match id {
        BlockId::TALL_GRASS | BlockId::TALL_SEAGRASS => RenderShape::TallCross,
        BlockId::FLOWER_RED
        | BlockId::FLOWER_YELLOW
        | BlockId::DEAD_BUSH
        | BlockId::ACACIA_SAPLING
        | BlockId::BAMBOO
        | BlockId::TORCH
        | BlockId::SEAGRASS
        | BlockId::KELP
        | BlockId::SEAWEED => RenderShape::Cross,
        BlockId::CORAL_FAN => RenderShape::FlatQuad,
        BlockId::SNOW_LAYER => RenderShape::FlatQuad,
        BlockId::VINE => RenderShape::WallAttached,
        BlockId::STONE_SLAB => RenderShape::Slab,
        BlockId::STONE_STAIRS => RenderShape::Stairs,
        _ => RenderShape::Cube,
    };
    let light_emission = match id {
        BlockId::GLOWSTONE => [15, 14, 10],
        BlockId::TORCH => [15, 11, 6],
        BlockId::LAVA => [15, 8, 3],
        _ => [0, 0, 0],
    };

    BlockDef {
        id,
        name,
        default_color,
        texture_top,
        texture_bottom,
        texture_side,
        is_solid,
        is_tintable,
        light_emission,
        render_pass,
        render_shape,
        is_fluid: matches!(render_pass, RenderPass::Fluid),
        is_transparent: matches!(id, BlockId::AIR) || !matches!(render_pass, RenderPass::Solid),
    }
}

/// Numeric discriminants are part of the world save format.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[repr(u8)]
#[serde(rename_all = "snake_case")]
pub enum Biome {
    DeepOcean = 0,
    Ocean = 1,
    Beach = 2,
    #[default]
    Plains = 3,
    Forest = 4,
    Taiga = 5,
    Desert = 6,
    SnowTundra = 7,
    Mountains = 8,
    SnowyMountains = 9,
    River = 10,
    Swamp = 11,
    MangroveSwamp = 12,
    Jungle = 13,
    Savanna = 14,
    Badlands = 15,
    MushroomFields = 16,
    Foothills = 17,
    Marsh = 18,
    DryPlains = 19,
    CoastalPlains = 20,
    WarmOcean = 21,
    Tropical = 22,
    BirchForest = 23,
    DarkForest = 24,
    FlowerForest = 25,
    SnowyTaiga = 26,
    OldGrowthTaiga = 27,
    Meadow = 28,
    Grove = 29,
    SnowySlopes = 30,
    JaggedPeaks = 31,
    FrozenPeaks = 32,
    StonyPeaks = 33,
    FrozenOcean = 34,
    ColdOcean = 35,
    StonyShore = 36,
    SnowyBeach = 37,
    FrozenRiver = 38,
    BambooJungle = 39,
    SparseJungle = 40,
    WoodedBadlands = 41,
    ErodedBadlands = 42,
    SavannaPlateau = 43,
    WindsweptSavanna = 44,
}
impl Biome {
    pub const ALL: [Self; 45] = [
        Self::DeepOcean,
        Self::Ocean,
        Self::Beach,
        Self::Plains,
        Self::Forest,
        Self::Taiga,
        Self::Desert,
        Self::SnowTundra,
        Self::Mountains,
        Self::SnowyMountains,
        Self::River,
        Self::Swamp,
        Self::MangroveSwamp,
        Self::Jungle,
        Self::Savanna,
        Self::Badlands,
        Self::MushroomFields,
        Self::Foothills,
        Self::Marsh,
        Self::DryPlains,
        Self::CoastalPlains,
        Self::WarmOcean,
        Self::Tropical,
        Self::BirchForest,
        Self::DarkForest,
        Self::FlowerForest,
        Self::SnowyTaiga,
        Self::OldGrowthTaiga,
        Self::Meadow,
        Self::Grove,
        Self::SnowySlopes,
        Self::JaggedPeaks,
        Self::FrozenPeaks,
        Self::StonyPeaks,
        Self::FrozenOcean,
        Self::ColdOcean,
        Self::StonyShore,
        Self::SnowyBeach,
        Self::FrozenRiver,
        Self::BambooJungle,
        Self::SparseJungle,
        Self::WoodedBadlands,
        Self::ErodedBadlands,
        Self::SavannaPlateau,
        Self::WindsweptSavanna,
    ];
    pub const fn name(self) -> &'static str {
        match self {
            Self::DeepOcean => "deep_ocean",
            Self::Ocean => "ocean",
            Self::Beach => "beach",
            Self::Plains => "plains",
            Self::Forest => "forest",
            Self::Taiga => "taiga",
            Self::Desert => "desert",
            Self::SnowTundra => "snow_tundra",
            Self::Mountains => "mountains",
            Self::SnowyMountains => "snowy_mountains",
            Self::River => "river",
            Self::Swamp => "swamp",
            Self::MangroveSwamp => "mangrove_swamp",
            Self::Jungle => "jungle",
            Self::Savanna => "savanna",
            Self::Badlands => "badlands",
            Self::MushroomFields => "mushroom_fields",
            Self::Foothills => "foothills",
            Self::Marsh => "marsh",
            Self::DryPlains => "dry_plains",
            Self::CoastalPlains => "coastal_plains",
            Self::WarmOcean => "warm_ocean",
            Self::Tropical => "tropical",
            Self::BirchForest => "birch_forest",
            Self::DarkForest => "dark_forest",
            Self::FlowerForest => "flower_forest",
            Self::SnowyTaiga => "snowy_taiga",
            Self::OldGrowthTaiga => "old_growth_taiga",
            Self::Meadow => "meadow",
            Self::Grove => "grove",
            Self::SnowySlopes => "snowy_slopes",
            Self::JaggedPeaks => "jagged_peaks",
            Self::FrozenPeaks => "frozen_peaks",
            Self::StonyPeaks => "stony_peaks",
            Self::FrozenOcean => "frozen_ocean",
            Self::ColdOcean => "cold_ocean",
            Self::StonyShore => "stony_shore",
            Self::SnowyBeach => "snowy_beach",
            Self::FrozenRiver => "frozen_river",
            Self::BambooJungle => "bamboo_jungle",
            Self::SparseJungle => "sparse_jungle",
            Self::WoodedBadlands => "wooded_badlands",
            Self::ErodedBadlands => "eroded_badlands",
            Self::SavannaPlateau => "savanna_plateau",
            Self::WindsweptSavanna => "windswept_savanna",
        }
    }
    pub fn surface_block(self) -> BlockId {
        match self {
            Self::DeepOcean | Self::Ocean | Self::WarmOcean | Self::ColdOcean => BlockId::GRAVEL,
            Self::FrozenOcean => BlockId::PACKED_ICE,
            Self::Tropical => BlockId::SAND,
            Self::Beach => BlockId::SAND,
            Self::SnowyBeach => BlockId::SNOW_BLOCK,
            Self::StonyShore => BlockId::STONE,
            Self::Plains
            | Self::Forest
            | Self::BirchForest
            | Self::DarkForest
            | Self::FlowerForest
            | Self::Swamp
            | Self::Jungle
            | Self::Savanna
            | Self::Foothills
            | Self::Marsh
            | Self::DryPlains
            | Self::CoastalPlains
            | Self::Meadow
            | Self::BambooJungle
            | Self::SparseJungle
            | Self::SavannaPlateau
            | Self::WindsweptSavanna => BlockId::GRASS,
            Self::Taiga | Self::OldGrowthTaiga => BlockId::GRASS,
            Self::Desert => BlockId::SAND,
            Self::SnowTundra | Self::SnowyTaiga | Self::SnowyMountains | Self::SnowySlopes => {
                BlockId::SNOW_BLOCK
            }
            Self::Mountains | Self::JaggedPeaks | Self::StonyPeaks => BlockId::STONE,
            Self::Grove => BlockId::PODZOL,
            Self::FrozenPeaks => BlockId::PACKED_ICE,
            Self::River => BlockId::SAND,
            Self::FrozenRiver => BlockId::GRAVEL,
            Self::MangroveSwamp => BlockId::MUD,
            Self::Badlands | Self::WoodedBadlands | Self::ErodedBadlands => BlockId::RED_SAND,
            Self::MushroomFields => BlockId::MYCELIUM,
        }
    }
    pub fn filler_block(self) -> BlockId {
        match self {
            Self::DeepOcean | Self::FrozenOcean | Self::ColdOcean => BlockId::GRAVEL,
            Self::Ocean | Self::WarmOcean | Self::Tropical => BlockId::SAND,
            Self::Beach | Self::SnowyBeach | Self::Desert | Self::River => BlockId::SAND,
            Self::StonyShore | Self::FrozenRiver => BlockId::GRAVEL,
            Self::Plains
            | Self::Forest
            | Self::BirchForest
            | Self::DarkForest
            | Self::FlowerForest
            | Self::Taiga
            | Self::SnowyTaiga
            | Self::OldGrowthTaiga
            | Self::Swamp
            | Self::Jungle
            | Self::Savanna
            | Self::Foothills
            | Self::Marsh
            | Self::DryPlains
            | Self::CoastalPlains
            | Self::Meadow
            | Self::Grove
            | Self::BambooJungle
            | Self::SparseJungle
            | Self::SavannaPlateau
            | Self::WindsweptSavanna => BlockId::DIRT,
            Self::SnowTundra => BlockId::DIRT,
            Self::Mountains
            | Self::SnowyMountains
            | Self::SnowySlopes
            | Self::JaggedPeaks
            | Self::FrozenPeaks
            | Self::StonyPeaks => BlockId::STONE,
            Self::MangroveSwamp => BlockId::MUD,
            Self::Badlands | Self::WoodedBadlands | Self::ErodedBadlands => BlockId::TERRACOTTA,
            Self::MushroomFields => BlockId::DIRT,
        }
    }
    pub fn ocean_floor_block(self, depth: f32) -> BlockId {
        if depth > 30.0 {
            BlockId::GRAVEL
        } else if depth > 15.0 {
            BlockId::CLAY
        } else {
            BlockId::SAND
        }
    }
}

impl TryFrom<u8> for Biome {
    type Error = u8;
    fn try_from(value: u8) -> Result<Self, Self::Error> {
        Self::ALL.get(value as usize).copied().ok_or(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_numeric_ids_are_stable() {
        for (i, id) in BlockId::ALL.iter().enumerate() {
            assert_eq!(id.0 as usize, i);
            assert_eq!(id.def().id, *id);
            assert_ne!(id.def().name, "unknown");
            assert_eq!(BlockId::parse(id.def().name), Some(*id));
        }
        for (i, id) in Biome::ALL.iter().enumerate() {
            assert_eq!(Biome::try_from(i as u8), Ok(*id));
            assert_eq!(*id as usize, i);
        }
        assert!(Biome::try_from(255).is_err());
        assert_eq!(BlockId(255).def().name, "unknown");
        assert_eq!(BlockId(255).def().id.0, 255);
        assert!(!BlockId(255).def().occludes(BlockId(255).def()));
    }

    #[test]
    fn light_and_geometry_properties() {
        assert_eq!(BlockId::TORCH.def().light_emission, [15, 11, 6]);
        assert_eq!(BlockId::WATER.attenuate_vertical_skylight(7), 6);
        assert_eq!(BlockId::WATER.attenuate_vertical_skylight(15), 13);
        assert!(BlockId::WATER.def().occludes(BlockId::WATER.def()));
        assert!(!BlockId::STONE_SLAB.def().occludes(BlockId::STONE.def()));
        assert!(BlockId::VINE.def().attaches_to(Face::North));
        assert!(!BlockId::VINE.def().attaches_to(Face::Top));
        assert_eq!(BlockId::GRASS.def().texture(Face::Bottom), "dirt");
    }
}

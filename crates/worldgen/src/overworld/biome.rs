//! Climate and structural scoring. Definition order breaks ties, independent
//! of numeric save IDs. Only the six climate dimensions participate in score.
use zc_voxel::{Biome, BlockId as B};

#[derive(Clone, Copy, Debug)]
pub struct BiomeColors {
    pub grass: [f32; 3],
    pub foliage: [f32; 3],
    pub water: [f32; 3],
}

impl BiomeColors {
    pub const DEFAULT: Self = Self {
        grass: [0.22, 0.72, 0.16],
        foliage: [0.14, 0.58, 0.12],
        water: [0.12, 0.38, 0.78],
    };
}

#[derive(Clone, Copy, Debug)]
pub struct TerrainModifier {
    pub amplitude: f32,
    pub smoothing: f32,
    pub clamp_to_sea: bool,
    pub offset: f32,
}

impl TerrainModifier {
    pub const DEFAULT: Self = Self {
        amplitude: 1.,
        smoothing: 0.,
        clamp_to_sea: false,
        offset: 0.,
    };

    pub fn apply(self, base: f32) -> f32 {
        let mut h = 64. + (base - 64.) * self.amplitude;
        h += (64. - h) * self.smoothing;
        if self.clamp_to_sea {
            h = 64.;
        }
        h + self.offset
    }

    pub(super) fn blend(samples: [Self; 9]) -> Self {
        let mut total = 0.;
        let (mut amp, mut smoothing, mut clamp, mut offset) = (0., 0., 0., 0.);
        for (i, s) in samples.into_iter().enumerate() {
            let weight = match i {
                0 => 1.,
                1..=4 => 0.5,
                _ => 1. / 3.,
            };
            total += weight;
            amp += s.amplitude * weight;
            smoothing += s.smoothing * weight;
            if s.clamp_to_sea {
                clamp += weight;
            }
            offset += s.offset * weight;
        }
        Self {
            amplitude: amp / total,
            smoothing: smoothing / total,
            clamp_to_sea: clamp / total >= 0.65,
            offset: offset / total,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Tree {
    Oak,
    Birch,
    Spruce,
    SwampOak,
    Mangrove,
    Jungle,
    Acacia,
    HugeRedMushroom,
    HugeBrownMushroom,
    DenseOak,
    SparseOak,
    DenseBirch,
    DenseSpruce,
}

#[derive(Clone, Copy, Debug)]
pub struct Decoration {
    pub block: B,
    pub place_on: &'static [B],
    pub chance: f32,
    pub min_y: i32,
    pub water: [u8; 2],
}

impl Decoration {
    pub(super) const fn new(block: B, place_on: &'static [B], chance: f32) -> Self {
        Self {
            block,
            place_on,
            chance,
            min_y: 1,
            water: [0, 0],
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Surface {
    pub top: B,
    pub filler: B,
    pub depth: i32,
}

#[derive(Clone, Copy, Debug)]
pub struct BiomeDefinition {
    pub id: Biome,
    pub name: &'static str,
    pub temperature: [f32; 2],
    pub humidity: [f32; 2],
    pub elevation: [f32; 2],
    pub continentalness: [f32; 2],
    pub ruggedness: [f32; 2],
    pub ridge: [f32; 2],
    pub min_height: i32,
    pub max_height: i32,
    pub max_slope: i32,
    pub priority: i32,
    pub surface: Surface,
    pub terrain: TerrainModifier,
    pub colors: BiomeColors,
    pub trees: &'static [Tree],
    pub decorations: &'static [Decoration],
}

impl BiomeDefinition {
    const DEFAULT: Self = Self {
        id: Biome::Plains,
        name: "",
        temperature: [0., 1.],
        humidity: [0., 1.],
        elevation: [0., 1.],
        continentalness: [0., 1.],
        ruggedness: [0., 1.],
        ridge: [0., 1.],
        min_height: 0,
        max_height: 256,
        max_slope: 255,
        priority: 0,
        surface: Surface {
            top: B::GRASS,
            filler: B::DIRT,
            depth: 3,
        },
        terrain: TerrainModifier::DEFAULT,
        colors: BiomeColors::DEFAULT,
        trees: &[],
        decorations: &[],
    };

    fn score(&self, values: [f32; 6]) -> f32 {
        let ranges = [
            self.temperature,
            self.humidity,
            self.elevation,
            self.continentalness,
            self.ruggedness,
            self.ridge,
        ];
        let mut sum = 0.;
        for ([min, max], v) in ranges.into_iter().zip(values) {
            if v < min || v > max {
                return 0.;
            }
            let half = (max - min) * 0.5;
            if half > 0. {
                sum += ((v - (min + max) * 0.5).abs() / half).min(1.);
            }
        }
        (1. - sum / 6.) + self.priority as f32 * 0.01
    }
}

pub(crate) fn elevation(height: i32) -> f32 {
    if height < 64 {
        0.30 * height.max(0) as f32 / 64.
    } else {
        (0.30 + 0.7 * (height - 64) as f32 / 192.).min(1.)
    }
}

pub(super) fn select(height: i32, slope: i32, values: [f32; 6], river: f32) -> Biome {
    if river > 0.5 && height < 120 {
        return if values[0] <= 0.20 {
            Biome::FrozenRiver
        } else {
            Biome::River
        };
    }
    let mut best = 0.;
    let mut result = Biome::Plains;
    let ocean = values[3] < 0.37 && values[2] <= 0.30;
    for def in &BIOMES {
        if height < def.min_height || height > def.max_height || slope > def.max_slope {
            continue;
        }
        if !ocean
            && matches!(
                def.id,
                Biome::DeepOcean
                    | Biome::Ocean
                    | Biome::ColdOcean
                    | Biome::FrozenOcean
                    | Biome::WarmOcean
            )
        {
            continue;
        }
        let score = def.score(values);
        if score > best {
            best = score;
            result = def.id;
        }
    }
    result
}

#[path = "biomes.rs"]
mod data;
pub use data::BIOMES;

const LOOKUP: [usize; Biome::ALL.len()] = {
    let mut index = [usize::MAX; Biome::ALL.len()];
    let mut i = 0;
    while i < BIOMES.len() {
        let id = BIOMES[i].id as usize;
        assert!(index[id] == usize::MAX);
        index[id] = i;
        i += 1;
    }
    index
};

pub fn biome_definition(id: Biome) -> &'static BiomeDefinition {
    &BIOMES[LOOKUP[id as usize]]
}

#[test]
fn legacy_scoring_order_and_saved_ids_are_independent() {
    // At equal scores the first entry in the original BIOME_REGISTRY wins.
    // A saved ID instead indexes the fixed numeric catalog in zc-voxel.
    let order = [
        0, 1, 34, 35, 21, 22, 2, 36, 37, 3, 4, 5, 23, 24, 25, 26, 27, 6, 11, 7, 8, 9, 28, 29, 30,
        31, 32, 33, 12, 13, 39, 40, 14, 43, 44, 15, 41, 42, 16, 10, 38, 17, 18, 19, 20,
    ];
    assert_eq!(BIOMES.map(|b| b.id as u8), order);
    for id in Biome::ALL {
        assert_eq!(biome_definition(id).id, id);
    }
}

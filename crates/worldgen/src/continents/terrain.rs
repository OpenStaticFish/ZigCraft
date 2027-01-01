//! Natural top, before structures and vegetation. The water elevation here is
//! the last wet voxel, one below the corresponding surface plane.
use super::{Atlas, Basin, Key, Region, Relief, Site, TILE, ecology, noise, smooth, underground};
use crate::{GeneratorOptions, MapSample, MapWater};
use std::sync::{Arc, OnceLock};
use zc_voxel::{Biome, BlockId as B, CHUNK_AREA, Chunk, ChunkPos};

/// Temperature and humidity, indexed like the chunk's surface biome.
pub type ClimateColumns = [(f32, f32); CHUNK_AREA];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Feature {
    Basin,
    Trench,
    Shelf,
    Reef,
    Beach,
    Bluff,
    Estuary,
    Valley,
    River,
    Lake,
    Terrace,
    Hills,
    Ridge,
    Mesa,
    Pass,
    CaveMouth,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Surface {
    pub height: i32,
    pub level: i32,
    pub water: MapWater,
    pub feature: Feature,
    pub biome: Biome,
    pub top: B,
    pub relief: Relief,
    pub wetness: f64,
}

impl Surface {
    fn climate(self) -> (f32, f32) {
        (self.relief.temperature as f32, self.wetness as f32)
    }

    pub fn map(self, water: bool) -> MapSample {
        let (temperature, humidity) = self.climate();
        MapSample {
            terrain_height: self.height,
            biome: self.biome,
            water: if water { self.water } else { MapWater::None },
            sea_level: if water { self.level } else { -65 },
            temperature,
            humidity,
            continentalness: (0.5 + self.relief.coast / 3500.).clamp(0., 1.) as f32,
            river_mask: f32::from(self.water == MapWater::Inland),
            ridge_mask: self.relief.ridge as f32,
        }
    }
}

/// One immutable watershed shared only by the current batch of chunk jobs.
/// Map lookups and subsequent batches cannot keep this snapshot alive.
#[derive(Default)]
pub struct GenerationBatch {
    first: OnceLock<(u64, Key, Arc<Basin>)>,
}

pub(crate) struct Sampler<'a> {
    pub(super) atlas: &'a Atlas,
    batch: Option<&'a GenerationBatch>,
    region: Option<(Key, Arc<Region>)>,
    basin: Option<(Key, Arc<Basin>)>,
    caves: bool,
}

impl<'a> Sampler<'a> {
    pub(crate) fn new(atlas: &'a Atlas) -> Self {
        Self {
            atlas,
            batch: None,
            region: None,
            basin: None,
            caves: true,
        }
    }

    pub(crate) fn caves(mut self, enabled: bool) -> Self {
        self.caves = enabled;
        self
    }

    fn watershed(&self, key: Key) -> Arc<Basin> {
        if let Some(batch) = self.batch {
            let (seed, owner, basin) = batch
                .first
                .get_or_init(|| (self.atlas.seed, key, self.atlas.basin(key)));
            if *seed == self.atlas.seed && *owner == key {
                return basin.clone();
            }
        }
        self.atlas.basin(key)
    }

    pub(crate) fn sample(&mut self, x: i64, z: i64, padding: f64) -> Surface {
        let key = (x.div_euclid(TILE), z.div_euclid(TILE));
        if self.region.as_ref().is_none_or(|e| e.0 != key) {
            self.region = Some((key, self.atlas.region(x, z)));
        }
        let r = self.region.as_ref().unwrap().1.relief(x, z);
        let n = |k, scale| noise(self.atlas.seed ^ k, x as f64, z as f64, scale);
        let grain = n(200, 17.) + 0.36 * n(201, 6.);
        let t = r.temperature;
        let mut wetness = r.rainfall;
        let mut level = 64;
        let mut feature;
        let mut water = MapWater::None;
        let mut h;
        if r.coast <= 0. {
            let deep = smooth((-r.coast - 480.) / 600.);
            let mound = smooth((n(202, 440.) - 0.53) * 2.6);
            h = (r.height
                + smooth(-r.coast / 90.) * (grain * 1.7 + n(203, 57.) * 3.4)
                + deep * mound * (29. + 12. * n(204, 110.)))
            .clamp(-46., 63.);
            water = MapWater::Ocean;
            feature = if h < -18. {
                Feature::Trench
            } else if h < 32. {
                Feature::Basin
            } else if (47.0..61.).contains(&h) && t > 0.58 && n(205, 88.) + grain * 0.22 > 0.25 {
                Feature::Reef
            } else {
                Feature::Shelf
            };
        } else {
            if self.basin.as_ref().is_none_or(|e| e.0 != r.owner) {
                self.basin = Some((r.owner, self.watershed(r.owner)));
            }
            let basin = &self.basin.as_ref().unwrap().1;
            // The maritime lowlands regain moisture below the lee foothills.
            wetness += basin.exposure(x, z) * 0.72 * smooth((r.height - 90.) / 32.);
            let flow = basin.flow(x, z, r.height, padding.max(64.));
            let coast = smooth(r.coast / 100.);
            let exposure =
                smooth((n(206, 375.) + (0.45 - t) * 0.6 + 0.14 * n(207, 51.) - 0.1) * 2.5);
            let bluff = exposure * smooth(r.coast / 12.) * (1. - smooth(r.coast / 240.));
            let rough = smooth((r.height - 90.) / 75.);
            let folds = 1. - n(208, 79.).abs();
            let mesa = smooth((0.36 - wetness) * 6.) * smooth((t - 0.48) * 5.) * coast;
            h = r.height
                + (0.34 + coast * 0.66 + rough * 3.) * grain
                + coast * (n(209, 42.) * 2.4 + n(210, 133.) * 5. + rough * (folds * 23. - 10.))
                + bluff * (21. + 8. * n(211, 78.));
            let terrace = h / 8.;
            h += mesa * ((terrace.floor() + smooth((terrace.fract() - 0.35) * 3.3)) * 8. - h);
            if h > 255. {
                h = 255. + 20. * ((h - 255.) / 20.).tanh();
            }
            h = h.max(64.);
            feature = if bluff > 0.32 {
                Feature::Bluff
            } else if r.coast < 27. + n(212, 78.) * 17. && h < 68. {
                Feature::Beach
            } else if mesa > 0.45 {
                Feature::Mesa
            } else if r.ridge > 0.32 && h < 139. {
                Feature::Pass
            } else if h > 139. {
                Feature::Ridge
            } else if h > 98. {
                Feature::Hills
            } else {
                Feature::Terrace
            };
            if let Some(f) = flow {
                let bank = f.distance - f.radius;
                let valley = 1. - smooth(bank / 60.);
                wetness += 0.24 * valley;
                let sill = f.level as f64;
                if bank <= padding {
                    level = f.level;
                    water = MapWater::Inland;
                    let depth = 1.
                        + (1. - (f.distance / f.radius).min(1.).powi(2))
                            * (1. + f.radius * 0.24).min(7.);
                    h = if f.lake {
                        h.min(sill - 1.).max(sill - 20.)
                    } else {
                        sill - depth
                    };
                    feature = if f.lake {
                        Feature::Lake
                    } else if level <= 65 {
                        Feature::Estuary
                    } else {
                        Feature::River
                    };
                } else {
                    // Wide alluvial floor blending back into unmodified hills.
                    let floor = sill + bank * 0.12 + grain * 0.85;
                    h += (floor - h) * valley;
                    if bank < 12. {
                        h = h.max(sill);
                    }
                    if valley > 0.6 {
                        feature = Feature::Valley;
                    }
                }
            }
        }
        let mut height = h.round().clamp(-46., 275.) as i32;
        if self.caves
            && let Some(floor) = underground::mouth(self.atlas.seed, (x, z), feature, height)
        {
            height = floor;
            feature = Feature::CaveMouth;
        }
        wetness = (wetness + 0.095 * n(213, 178.) + 0.04 * n(214, 37.)).clamp(0., 1.);
        use Biome::*;
        let biome = match feature {
            Feature::Basin | Feature::Trench => DeepOcean,
            Feature::Shelf | Feature::Reef if t < 0.14 => FrozenOcean,
            Feature::Shelf | Feature::Reef if t < 0.35 => ColdOcean,
            Feature::Shelf | Feature::Reef if t > 0.58 => WarmOcean,
            Feature::Shelf | Feature::Reef => Ocean,
            Feature::Lake | Feature::River | Feature::Estuary => {
                if t < 0.16 {
                    FrozenRiver
                } else {
                    River
                }
            }
            Feature::Bluff => StonyShore,
            Feature::CaveMouth => Mountains,
            Feature::Beach if t < 0.21 => SnowyBeach,
            Feature::Beach if t > 0.69 && wetness > 0.7 => MangroveSwamp,
            Feature::Beach => Beach,
            Feature::Mesa => Badlands,
            Feature::Ridge if t < 0.23 || height > 217 => SnowyMountains,
            Feature::Ridge if height > 171 => JaggedPeaks,
            _ if t < 0.16 => {
                if wetness > 0.57 {
                    SnowyTaiga
                } else {
                    SnowTundra
                }
            }
            _ if t < 0.34 && wetness > 0.45 => Taiga,
            _ if wetness < 0.29 && t > 0.57 => Desert,
            _ if wetness < 0.44 && t > 0.59 => Savanna,
            _ if wetness < 0.39 => DryPlains,
            _ if t > 0.73 && wetness > 0.68 => Jungle,
            _ if wetness > 0.56
                && n(215, 129.) + 0.35 * n(216, 36.) + (wetness - 0.65) * 1.7 > 0.04 =>
            {
                if n(217, 225.) > 0.32 {
                    BirchForest
                } else {
                    Forest
                }
            }
            Feature::Hills => Foothills,
            _ if wetness > 0.54 => Meadow,
            _ => Plains,
        };
        let top = match water {
            MapWater::Ocean if height < 30 && grain > 0.2 => B::STONE,
            MapWater::Ocean if t < 0.29 => B::GRAVEL,
            MapWater::Ocean => biome.ocean_floor_block((64 - height) as f32 + grain as f32 * 5.),
            MapWater::Inland if grain > 0.15 => B::GRAVEL,
            MapWater::Inland if grain < -0.4 => B::CLAY,
            _ => biome.surface_block(),
        };
        Surface {
            height,
            level,
            water,
            feature,
            biome,
            top,
            relief: r,
            wetness,
        }
    }
}

impl Atlas {
    pub fn surface(&self, x: i32, z: i32) -> Surface {
        Sampler::new(self).sample(x.into(), z.into(), 0.)
    }

    /// Rebuild derived weather data for a disk hit on the loading worker.
    /// Edits and cave openings do not change rainfall or temperature.
    pub fn climate_columns(
        &self,
        pos: ChunkPos,
        batch: Option<&GenerationBatch>,
    ) -> Box<ClimateColumns> {
        let mut sampler = Sampler::new(self).caves(false);
        sampler.batch = batch;
        Box::new(std::array::from_fn(|i| {
            let x = i64::from(pos.x) * 16 + (i % 16) as i64;
            let z = i64::from(pos.z) * 16 + (i / 16) as i64;
            sampler.sample(x, z, 0.).climate()
        }))
    }

    pub(crate) fn generate(
        &self,
        chunk: &mut Chunk,
        options: GeneratorOptions,
        mut climate: Option<&mut ClimateColumns>,
        batch: Option<&GenerationBatch>,
    ) {
        let origin = (i64::from(chunk.pos.x) * 16, i64::from(chunk.pos.z) * 16);
        let mut sampler = Sampler::new(self).caves(options.caves);
        sampler.batch = batch;
        let site = options
            .decorations
            .then(|| Site::plan(&mut sampler, origin))
            .flatten();
        for i in 0..256 {
            let x = origin.0 + (i % 16) as i64;
            let z = origin.1 + (i / 16) as i64;
            let s = sampler.sample(x, z, 0.);
            if let Some(columns) = climate.as_deref_mut() {
                columns[i] = s.climate();
            }
            chunk.biomes[i] = s.biome;
            chunk.heightmap[i] = s.height as i16;
            underground::fill(chunk, self.seed, (x, z), i, s, options);
            if let Some(plan) = site.filter(|plan| plan.reserves((x, z), 0)) {
                plan.stamp(chunk, i, (x, z));
            } else if options.decorations {
                ecology::cover(chunk, self.seed, (x, z), i, s, options.water);
            }
        }
        if options.decorations {
            ecology::stamp(chunk, origin, &mut sampler, site, Site::plan);
        }
    }
}

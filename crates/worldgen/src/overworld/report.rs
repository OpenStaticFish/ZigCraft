//! Numeric reports over the overworld's full-resolution column sampler.
use super::{
    Controls, Overworld, Sample,
    region::{Focus, Role},
    surface::{ModifierGrid, slope},
};
use crate::{GeneratorOptions, OverworldRevision, decimal};
use std::io::{self, Write};
use zc_voxel::Biome;

pub const REPRESENTATIVE_SEEDS: [u64; 5] = [42, 1337, 424242, 8675309, 987654321];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area {
    pub origin_x: i32,
    pub origin_z: i32,
    pub width: u32,
    pub depth: u32,
}

impl Default for Area {
    fn default() -> Self {
        Self {
            origin_x: -256,
            origin_z: -256,
            width: 512,
            depth: 512,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Statistics {
    pub sample_count: u32,
    pub biome_counts: [u32; Biome::ALL.len()],
    pub min_height: i32,
    pub max_height: i32,
    pub mean_height: f64,
    pub mean_slope: f64,
    pub sea_level_coverage: f64,
    pub ocean_ratio: f64,
    pub ocean_water_ratio: f64,
    pub inland_water_ratio: f64,
    pub mountain_coverage: f64,
}

impl Statistics {
    pub fn biome_count(&self, id: Biome) -> u32 {
        self.biome_counts[id as usize]
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct RoleProfile {
    pub name: &'static str,
    pub statistics: Statistics,
    pub vegetation: f32,
    pub drama: f32,
    pub river: f32,
    pub subbiome: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TerrainReport {
    pub seed: u64,
    pub area: Area,
    pub statistics: Statistics,
    pub role_profiles: [RoleProfile; 5],
}

impl TerrainReport {
    pub fn sample(seed: u64, area: Area) -> io::Result<Self> {
        Self::sample_revision(seed, area, OverworldRevision::default())
    }

    pub fn sample_revision(seed: u64, area: Area, revision: OverworldRevision) -> io::Result<Self> {
        if area.width == 0
            || area.depth == 0
            || area.width.checked_mul(area.depth).is_none()
            || area.origin_x.checked_add_unsigned(area.width - 1).is_none()
            || area.origin_z.checked_add_unsigned(area.depth - 1).is_none()
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid terrain report area",
            ));
        }
        let terrain = Overworld::new(seed, GeneratorOptions::default(), revision);
        let statistics = area.measure(&terrain, None);
        let role_profiles = [
            ("transit", Role::Transit, Focus::None),
            ("lake_destination", Role::Destination, Focus::Lake),
            ("forest_destination", Role::Destination, Focus::Forest),
            ("mountain_destination", Role::Destination, Focus::Mountain),
            ("boundary", Role::Boundary, Focus::None),
        ]
        .map(|(name, role, focus)| {
            let controls = Controls::new(role, focus);
            let probe = Area {
                origin_x: 96,
                origin_z: 96,
                width: 64,
                depth: 64,
            };
            RoleProfile {
                name,
                statistics: probe.measure(&terrain, Some(controls)),
                vegetation: controls.vegetation,
                drama: controls.drama,
                river: controls.river,
                subbiome: controls.subbiome,
            }
        });
        Ok(Self {
            seed,
            area,
            statistics,
            role_profiles,
        })
    }

    pub fn write(&self, mut out: impl Write) -> io::Result<()> {
        let a = self.area;
        let s = &self.statistics;
        writeln!(out, "worldgen terrain report\nseed: {}", self.seed)?;
        writeln!(
            out,
            "region: origin=({},{}) size={}x{} samples={}",
            a.origin_x, a.origin_z, a.width, a.depth, s.sample_count
        )?;
        writeln!(
            out,
            "height: min={} max={} avg={:.2}",
            s.min_height,
            s.max_height,
            decimal(s.mean_height, 1e2)
        )?;
        writeln!(
            out,
            "coverage: sea_level_or_below={:.4} ocean={:.4} land={:.4} mountain={:.4}",
            decimal(s.sea_level_coverage, 1e4),
            decimal(s.ocean_ratio, 1e4),
            decimal(1. - s.ocean_ratio, 1e4),
            decimal(s.mountain_coverage, 1e4)
        )?;
        writeln!(out, "biomes:")?;
        for id in Biome::ALL {
            let n = s.biome_count(id);
            if n > 0 {
                let pct = decimal(f64::from(n) * 100. / f64::from(s.sample_count), 1e2);
                writeln!(out, "  {}: {n} ({pct:.2}%)", id.name())?;
            }
        }
        writeln!(out, "region role effects:")?;
        for profile in &self.role_profiles {
            let s = &profile.statistics;
            writeln!(
                out,
                "  {}: height_range={} avg_height={:.2} avg_slope={:.2} mountain={:.4} vegetation_mult={:.2} drama={:.2} river={:.2} subbiome={:.2}",
                profile.name,
                s.max_height - s.min_height,
                decimal(s.mean_height, 1e2),
                decimal(s.mean_slope, 1e2),
                decimal(s.mountain_coverage, 1e4),
                decimal(profile.vegetation, 1e2),
                decimal(profile.drama, 1e2),
                decimal(profile.river, 1e2),
                decimal(profile.subbiome, 1e2)
            )?;
        }
        Ok(())
    }
}

impl Area {
    fn measure(self, terrain: &Overworld, controls: Option<Controls>) -> Statistics {
        // A one-column halo keeps cross-tile slopes correct while bounding
        // scratch storage even when measuring a large area.
        const TILE: usize = 128;
        let mut counts = [0; Biome::ALL.len()];
        let (mut low, mut high) = (i32::MAX, i32::MIN);
        let (mut height_sum, mut slope_sum) = (0i64, 0i64);
        let (mut below, mut ocean, mut mountain) = (0u32, 0u32, 0u32);
        let (mut ocean_water, mut inland_water) = (0u32, 0u32);
        let width = self.width as usize;
        let depth = self.depth as usize;
        for start_z in (0..depth).step_by(TILE) {
            let z0 = start_z.saturating_sub(1);
            let z1 = (start_z + TILE).min(depth);
            let d = (z1 + 1).min(depth) - z0;
            for start_x in (0..width).step_by(TILE) {
                let x0 = start_x.saturating_sub(1);
                let x1 = (start_x + TILE).min(width);
                let w = (x1 + 1).min(width) - x0;
                let ox = self.origin_x.checked_add_unsigned(x0 as u32).unwrap();
                let oz = self.origin_z.checked_add_unsigned(z0 as u32).unwrap();
                let columns = tile(terrain, ox, oz, w, d, controls);
                for z in start_z..z1 {
                    for x in start_x..x1 {
                        let i = (x - x0) + (z - z0) * w;
                        let s = columns[i];
                        let gradient = slope(&columns, w, i);
                        let h = s.height;
                        low = low.min(h);
                        high = high.max(h);
                        height_sum += i64::from(h);
                        slope_sum += i64::from(gradient);
                        below += u32::from(h <= terrain.sea());
                        ocean += u32::from(s.ocean);
                        if s.raw_height < terrain.sea() as f32 {
                            ocean_water += u32::from(s.ocean);
                            inland_water += u32::from(!s.ocean);
                        }
                        mountain += u32::from(h >= terrain.sea() + 48 || s.ridge >= 0.65);
                        counts[s.biome(gradient) as usize] += 1;
                    }
                }
            }
        }
        let sample_count = self.width * self.depth;
        let n = f64::from(sample_count);
        Statistics {
            sample_count,
            biome_counts: counts,
            min_height: low,
            max_height: high,
            mean_height: height_sum as f64 / n,
            mean_slope: slope_sum as f64 / n,
            sea_level_coverage: f64::from(below) / n,
            ocean_ratio: f64::from(ocean) / n,
            ocean_water_ratio: f64::from(ocean_water) / n,
            inland_water_ratio: f64::from(inland_water) / n,
            mountain_coverage: f64::from(mountain) / n,
        }
    }
}

fn tile(
    terrain: &Overworld,
    ox: i32,
    oz: i32,
    width: usize,
    depth: usize,
    controls: Option<Controls>,
) -> Vec<Sample> {
    let modifiers = (terrain.revision == OverworldRevision::V3)
        .then(|| ModifierGrid::new(terrain, ox, oz, width, depth));
    let mut columns = Vec::with_capacity(width * depth);
    for z in 0..depth {
        for x in 0..width {
            let (wx, wz) = (ox + x as i32, oz + z as i32);
            let control =
                controls.unwrap_or_else(|| Controls::blended(terrain.region_seed(), wx, wz));
            columns.push(terrain.terrain(
                wx as f32,
                wz as f32,
                0,
                control,
                modifiers.as_ref().map(|grid| grid.blend(x, z)),
            ));
        }
    }
    columns
}

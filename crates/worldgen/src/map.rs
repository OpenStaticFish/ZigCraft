//! Stateless map rasterization. The runtime owns requests and snapshots. These
//! passes only read the supplied snapshot and an immutable terrain generator.
use crate::{Generator, MapSample, MapWater};
use std::thread;
use zc_voxel::{Biome, BlockId as B};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MapView {
    pub center_x: f32,
    pub center_z: f32,
    /// World blocks per displayed pixel.
    pub scale: f32,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapPass {
    Coarse,
    Full,
}

impl MapView {
    /// Project an X/Z world position into the native map texture. Coordinates
    /// outside the image are deliberately preserved for marker clipping.
    pub fn map_point(self, x: f32, z: f32) -> [f32; 2] {
        [
            (x - self.center_x) / self.scale + self.width as f32 * 0.5,
            (z - self.center_z) / self.scale + self.height as f32 * 0.5,
        ]
    }

    /// Inverse of [Self::map_point]. The top-left sample is at (0, 0) and
    /// increasing image Y points toward positive Z.
    pub fn world_point(self, px: f32, py: f32) -> [f32; 2] {
        [
            self.center_x - self.width as f32 * 0.5 * self.scale + px * self.scale,
            self.center_z - self.height as f32 * 0.5 * self.scale + py * self.scale,
        ]
    }

    pub fn is_valid(self) -> bool {
        (1..=4096).contains(&self.width)
            && (1..=4096).contains(&self.height)
            && self.scale > 0.
            && self.center_x.abs() + self.width as f32 * 0.5 * self.scale <= i32::MAX as f32
            && self.center_z.abs() + self.height as f32 * 0.5 * self.scale <= i32::MAX as f32
    }

    pub fn coarse_step(self) -> u32 {
        self.width.max(self.height).div_ceil(256).max(1)
    }

    pub fn reduction(self) -> u8 {
        match self.scale {
            s if s <= 1. => 0,
            s if s <= 4. => 1,
            s if s <= 16. => 2,
            s if s <= 64. => 3,
            _ => 4,
        }
    }
}

type LiveCell = (i16, B);

fn representative(
    x: f64,
    z: f64,
    footprint: f32,
    live: &impl Fn(i32, i32) -> Option<LiveCell>,
) -> Option<LiveCell> {
    let radius = f64::from((footprint * 0.5).clamp(0.5, 4.));
    let domain = |p: f64| (p - radius).floor() as i32..=((p + radius).ceil() - 1.) as i32;
    let mut best: Option<LiveCell> = None;
    for wz in domain(z) {
        for wx in domain(x) {
            if let Some(cell) = live(wx, wz)
                && best.is_none_or(|b| cell.0 > b.0)
            {
                best = Some(cell);
            }
        }
    }
    best
}

#[derive(Clone, Copy, Default)]
struct Pixel {
    color: [u8; 3],
    height: i32,
    water: bool,
}

fn multiply(color: [u8; 3], factor: f32) -> [u8; 3] {
    color.map(|v| (f32::from(v) * factor) as u8)
}

fn tint(color: [u8; 3], ink: [u8; 3], amount: f32) -> [u8; 3] {
    std::array::from_fn(|i| crate::overworld::lerp(color[i] as f32, ink[i] as f32, amount) as u8)
}

fn style(w: usize, scale: f32, pixels: &[Pixel], i: usize) -> [u8; 3] {
    let p = pixels[i];
    if i < w || i + w >= pixels.len() || i.is_multiple_of(w) || i % w == w - 1 {
        return p.color;
    }
    let [left, right, up, down] = [i - 1, i + 1, i - w, i + w].map(|j| pixels[j]);
    if p.water {
        return if left.water && right.water && up.water && down.water {
            p.color
        } else {
            // A light tidal rim inside the water, not on top of the beach.
            tint(p.color, [150, 230, 219], 0.55)
        };
    }
    // Low northwest light. Blend elevation into a warm stone band, then
    // cool summits; maintain the biome hue even on steep slopes.
    let rise = ((p.height - 76) as f32 / 72.).clamp(0., 1.);
    let summit = ((p.height - 148) as f32 / 54.).clamp(0., 1.);
    let land = tint(p.color, [202, 167, 112], 0.44 * rise);
    let land = tint(land, [236, 242, 244], 0.82 * summit);
    let gradient = 1. / (scale * 1.4).max(1.);
    let dx = (right.height - left.height) as f32 * gradient;
    let dz = (down.height - up.height) as f32 * gradient;
    let light = (dx * 0.557 + 0.743 + dz * 0.371) / (dx * dx + dz * dz + 1.).sqrt();
    let color = multiply(land, (1. + (light - 0.743) * 0.48).clamp(0.62, 1.16));
    if left.water || right.water || up.water || down.water {
        return multiply(color, 0.76);
    }
    let step = match scale {
        v if v <= 0.5 => 4,
        v if v <= 1.5 => 8,
        v if v <= 4. => 16,
        v if v <= 10. => 32,
        _ => return color,
    };
    let contour = p.height.div_euclid(step);
    if left.height.div_euclid(step) != contour || up.height.div_euclid(step) != contour {
        let major = [left, up]
            .iter()
            .any(|other| other.height.div_euclid(step * 4) != contour.div_euclid(4));
        multiply(color, if major { 0.74 } else { 0.87 })
    } else {
        color
    }
}

/// Render tightly packed, top-to-bottom RGBA8. An invalid or superseded
/// request yields no image. The overlay is queried only for integer cells.
pub fn render(
    generator: &Generator,
    view: MapView,
    pass: MapPass,
    overlay: impl Fn(i32, i32) -> Option<LiveCell> + Sync,
    cancelled: impl Fn() -> bool + Sync,
) -> Option<Vec<u8>> {
    if !view.is_valid() || cancelled() {
        return None;
    }
    let (step, reduction) = match pass {
        MapPass::Coarse => (view.coarse_step() as usize, 4),
        MapPass::Full => (1, view.reduction()),
    };
    // Keep pixel offsets and live-cell bounds precise even where adjacent
    // integer block coordinates round to the same generator coordinate.
    let scale = f64::from(view.scale);
    let grid = Raster {
        origin: [
            f64::from(view.center_x) - f64::from(view.width) * 0.5 * scale,
            f64::from(view.center_z) - f64::from(view.height) * 0.5 * scale,
        ],
        size: [view.width, view.height],
        scale,
        step,
        reduction,
    };
    rasterize(generator, grid, overlay, cancelled)
}

/// Full-pass Continents export. Every integer in a valid block grid is
/// exactly representable in f64, including the stride and pixel offsets.
pub fn render_continents_grid(
    generator: &Generator,
    origin: [i32; 2],
    size: [u32; 2],
    stride: i32,
) -> Option<Vec<u8>> {
    generator.continents()?;
    if stride <= 0
        || size.into_iter().zip(origin).any(|(n, start)| {
            !(1..=4096).contains(&n)
                || i64::from(start) + i64::from(n - 1) * i64::from(stride) > i64::from(i32::MAX)
        })
    {
        return None;
    }
    let grid = Raster {
        origin: origin.map(f64::from),
        size,
        scale: f64::from(stride),
        step: 1,
        reduction: 0,
    };
    rasterize(generator, grid, |_, _| None, || false)
}

struct Raster {
    origin: [f64; 2],
    size: [u32; 2],
    scale: f64,
    step: usize,
    reduction: u8,
}

fn rasterize(
    generator: &Generator,
    grid: Raster,
    overlay: impl Fn(i32, i32) -> Option<LiveCell> + Sync,
    cancelled: impl Fn() -> bool + Sync,
) -> Option<Vec<u8>> {
    let [w, h] = grid.size.map(|n| n as usize);
    let [start_x, start_z] = grid.origin;
    let (scale, step) = (grid.scale, grid.step);
    let footprint = scale as f32 * step as f32;
    // Match the generated column at native zoom, even if a taller adjacent
    // surface overlaps this pixel or the resident column was cleared.
    let exact = generator.continents().is_some() && footprint <= 1.;
    let (cols, rows) = (w.div_ceil(step), h.div_ceil(step));
    let mut pixels = vec![Pixel::default(); cols * rows];
    let render_rows = |first: usize, slice: &mut [Pixel]| {
        let mut sampler = generator
            .continents()
            .map(|a| crate::continents::Sampler::new(a).caves(generator.options().caves));
        let mut sample = |x: f64, z: f64| {
            if let Some(sampler) = sampler.as_mut() {
                let padding = ((scale * step as f64 - 1.) * 0.55).clamp(0., 128.);
                sampler
                    .sample(x.floor() as i64, z.floor() as i64, padding)
                    .map(generator.options().water)
            } else {
                generator.map_sample(x as f32, z as f32, grid.reduction)
            }
        };
        for (row, out) in slice.chunks_mut(cols).enumerate() {
            if cancelled() {
                return None;
            }
            let z = start_z + (((first + row) * step + step / 2).min(h - 1) as f64) * scale;
            for (col, p) in out.iter_mut().enumerate() {
                if col % 16 == 0 && cancelled() {
                    return None;
                }
                let x = start_x + ((col * step + step / 2).min(w - 1) as f64) * scale;
                let live = if exact {
                    overlay(x.floor() as i32, z.floor() as i32)
                } else {
                    representative(x, z, footprint, &overlay)
                };
                let (height, water, rgb) = if let Some((height, b)) = live {
                    // A resident surface stores the waterline, not the bed.
                    // Match depth tint across the residency boundary; the
                    // snapshot still decides whether water is present.
                    let water = b == B::WATER;
                    let color = if water {
                        let sample = sample(x, z);
                        if sample.water != MapWater::None && sample.sea_level == i32::from(height) {
                            sample_color(sample)
                        } else {
                            live_color(b)
                        }
                    } else {
                        live_color(b)
                    };
                    (i32::from(height), water, color)
                } else {
                    let s = sample(x, z);
                    (s.terrain_height, s.water != MapWater::None, sample_color(s))
                };
                *p = Pixel {
                    height,
                    water,
                    color: rgb.map(|v| (v * 255.) as u8),
                };
            }
        }
        Some(())
    };
    let workers = if rows < 64 {
        1
    } else {
        thread::available_parallelism().map_or(1, |n| n.get().min(8))
    };
    let band = rows.div_ceil(workers);
    let mut retry = Vec::new();
    thread::scope(|scope| {
        let mut handles = Vec::new();
        for (index, part) in pixels.chunks_mut(cols * band).enumerate() {
            if (index + 1) * band >= rows {
                render_rows(index * band, part)?;
            } else {
                match thread::Builder::new()
                    .spawn_scoped(scope, move || render_rows(index * band, part))
                {
                    Ok(worker) => handles.push(worker),
                    Err(_) => retry.push(index * band),
                }
            }
        }
        for worker in handles {
            worker.join().ok()??;
        }
        Some(())
    })?;
    // Under thread pressure, finish the missing rows on the caller before
    // publishing an image. The final partial band already runs on this thread.
    for row in retry {
        render_rows(row, &mut pixels[row * cols..(row + band) * cols])?;
    }
    let mut rgba = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        if cancelled() {
            return None;
        }
        if !y.is_multiple_of(step) {
            rgba.extend_from_within(rgba.len() - w * 4..);
            continue;
        }
        for x in (0..w).step_by(step) {
            let color = style(cols, footprint, &pixels, x / step + y / step * cols);
            for _ in 0..step.min(w - x) {
                rgba.extend_from_slice(&color);
                rgba.push(255);
            }
        }
    }
    Some(rgba)
}

fn sample_color(s: MapSample) -> [f32; 3] {
    use Biome::*;
    if s.water == MapWater::None {
        return biome_color(s.biome);
    }
    if matches!(s.biome, FrozenOcean | FrozenRiver) {
        return [0.64, 0.82, 0.90];
    }
    let t = ((s.sea_level - s.terrain_height) as f32 / 48.).clamp(0., 1.);
    let shallow = match s.biome {
        WarmOcean | Tropical => [0.22, 0.73, 0.78],
        ColdOcean => [0.23, 0.53, 0.71],
        _ if s.water == MapWater::Inland => [0.18, 0.53, 0.74],
        _ => [0.21, 0.63, 0.76],
    };
    let deep = if matches!(s.biome, WarmOcean | Tropical) {
        [0.07, 0.36, 0.56]
    } else {
        [0.08, 0.24, 0.44]
    };
    std::array::from_fn(|i| crate::overworld::lerp(shallow[i], deep[i], t))
}

fn biome_color(id: Biome) -> [f32; 3] {
    match id {
        Biome::DeepOcean => [0.03, 0.18, 0.48],
        Biome::FrozenOcean => [0.62, 0.80, 0.88],
        Biome::ColdOcean => [0.05, 0.27, 0.55],
        Biome::Ocean => [0.06, 0.34, 0.72],
        Biome::WarmOcean => [0.08, 0.50, 0.82],
        Biome::Tropical => [0.14, 0.72, 0.58],
        Biome::River => [0.12, 0.46, 0.86],
        Biome::FrozenRiver => [0.66, 0.82, 0.91],
        Biome::Beach | Biome::CoastalPlains => [0.90, 0.78, 0.48],
        Biome::StonyShore => [0.48, 0.49, 0.47],
        Biome::SnowyBeach => [0.86, 0.92, 0.94],
        Biome::Desert => [0.86, 0.66, 0.30],
        Biome::Badlands => [0.76, 0.34, 0.16],
        Biome::SnowTundra => [0.78, 0.88, 0.92],
        Biome::SnowyMountains => [0.90, 0.94, 0.98],
        Biome::Mountains => [0.64, 0.58, 0.46],
        Biome::Meadow => [0.66, 0.79, 0.47],
        Biome::Grove => [0.26, 0.46, 0.32],
        Biome::SnowySlopes => [0.84, 0.90, 0.95],
        Biome::JaggedPeaks => [0.55, 0.55, 0.52],
        Biome::FrozenPeaks => [0.72, 0.87, 0.96],
        Biome::StonyPeaks => [0.58, 0.53, 0.42],
        Biome::Foothills => [0.52, 0.64, 0.37],
        Biome::Plains => [0.64, 0.75, 0.41],
        Biome::DryPlains => [0.82, 0.72, 0.39],
        Biome::Forest => [0.21, 0.46, 0.32],
        Biome::BirchForest => [0.36, 0.58, 0.33],
        Biome::DarkForest => [0.14, 0.33, 0.27],
        Biome::FlowerForest => [0.38, 0.62, 0.35],
        Biome::Jungle => [0.12, 0.50, 0.35],
        Biome::BambooJungle => [0.23, 0.56, 0.31],
        Biome::SparseJungle => [0.30, 0.54, 0.28],
        Biome::Taiga => [0.21, 0.42, 0.36],
        Biome::SnowyTaiga => [0.50, 0.64, 0.58],
        Biome::OldGrowthTaiga => [0.12, 0.32, 0.22],
        Biome::Savanna => [0.68, 0.66, 0.28],
        Biome::SavannaPlateau => [0.70, 0.67, 0.30],
        Biome::WindsweptSavanna => [0.58, 0.58, 0.24],
        Biome::WoodedBadlands => [0.64, 0.39, 0.18],
        Biome::ErodedBadlands => [0.82, 0.30, 0.10],
        Biome::Swamp | Biome::Marsh => [0.20, 0.34, 0.18],
        Biome::MangroveSwamp => [0.16, 0.30, 0.22],
        Biome::MushroomFields => [0.56, 0.38, 0.62],
    }
}
fn live_color(id: B) -> [f32; 3] {
    match id {
        B::GRASS | B::TALL_GRASS | B::VINE | B::FLOWER_RED | B::FLOWER_YELLOW => {
            biome_color(Biome::Plains)
        }
        B::LEAVES | B::JUNGLE_LEAVES | B::ACACIA_LEAVES | B::BIRCH_LEAVES => {
            biome_color(Biome::Forest)
        }
        B::SPRUCE_LEAVES => [0.15, 0.34, 0.27],
        B::MANGROVE_LEAVES => [0.13, 0.34, 0.18],
        B::WOOD
        | B::MANGROVE_LOG
        | B::JUNGLE_LOG
        | B::ACACIA_LOG
        | B::BIRCH_LOG
        | B::SPRUCE_LOG
        | B::MUSHROOM_STEM => [0.38, 0.27, 0.15],
        B::WATER | B::SEAGRASS | B::TALL_SEAGRASS | B::KELP | B::SEAWEED => [0.21, 0.60, 0.72],
        B::SAND => [0.90, 0.78, 0.48],
        B::RED_SAND => [0.76, 0.34, 0.16],
        B::STONE | B::COBBLESTONE | B::MOSSY_COBBLESTONE | B::GRAVEL => [0.48, 0.49, 0.47],
        B::DIRT | B::COARSE_DIRT | B::ROOTED_DIRT | B::PODZOL => [0.47, 0.36, 0.22],
        B::MUD | B::MANGROVE_ROOTS => [0.25, 0.29, 0.20],
        B::SNOW_BLOCK | B::SNOW_LAYER => [0.88, 0.93, 0.95],
        B::ICE | B::PACKED_ICE | B::BLUE_ICE => [0.64, 0.82, 0.90],
        _ => id.def().default_color,
    }
}

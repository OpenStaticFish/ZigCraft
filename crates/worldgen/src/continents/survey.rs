//! Unbiased, fixed-origin topology surveys. All distances and areas are
//! sampled estimates. The outside of a window is unknown, never implicit sea.
use super::{Atlas, mix};
use std::collections::VecDeque;
use std::io::{self, Write};

#[derive(clap::ValueEnum, Copy, Clone)]
pub enum Layer {
    Terrain,
    Ownership,
    Depth,
    Climate,
    Ridges,
    Temperature,
    Drainage,
    Spawn,
}

fn blend(a: [u8; 3], b: [u8; 3], t: f64) -> [u8; 3] {
    let t = t.clamp(0., 1.);
    std::array::from_fn(|i| (a[i] as f64 * (1. - t) + b[i] as f64 * t) as u8)
}

impl Layer {
    pub fn color(self, atlas: &Atlas, x: i32, z: i32, step: i32) -> [u8; 3] {
        if matches!(self, Self::Spawn)
            && let Some(s) = atlas.start()
        {
            let d = (x.abs_diff(s.x) as f64).hypot(z.abs_diff(s.z) as f64) / step as f64;
            if (5.0..=7.0).contains(&d) || d < 2. {
                return [255, 44, 20];
            }
        }
        let r = atlas.relief(x, z);
        if r.coast <= 0. {
            return if r.height > 33. {
                blend([20, 88, 129], [111, 210, 205], (r.height - 33.) / 30.)
            } else {
                blend([6, 16, 45], [20, 88, 129], (r.height + 39.) / 72.)
            };
        }
        match self {
            Self::Depth => [211, 208, 182],
            Self::Ownership => {
                let bits = super::id(atlas.seed, r.owner).to_le_bytes();
                std::array::from_fn(|i| 65 + bits[i] % 168)
            }
            Self::Ridges => blend([41, 54, 57], [255, 213, 130], r.ridge.sqrt()),
            Self::Temperature => blend([195, 227, 248], [218, 74, 31], r.temperature),
            Self::Drainage | Self::Spawn | Self::Climate | Self::Terrain => {
                if matches!(self, Self::Drainage | Self::Spawn)
                    && let Some(f) = atlas.flow(x, z)
                    && f.distance <= f.radius + step as f64 * 0.55
                {
                    return if f.lake {
                        [74, 208, 255]
                    } else {
                        [30, 148, 255]
                    };
                }
                let dry = blend([164, 168, 133], [224, 178, 107], r.temperature);
                let forest = blend([70, 111, 99], [24, 101, 55], r.temperature);
                let grass = blend(dry, forest, r.rainfall);
                if matches!(self, Self::Climate) {
                    return grass;
                }
                if matches!(self, Self::Drainage) {
                    return blend([42, 52, 50], [170, 151, 142], (r.height - 70.) / 110.);
                }
                let base = blend([242, 224, 175], grass, r.coast / 84.);
                let stone = blend(base, [146, 127, 114], (r.height - 110.) / 58.);
                let snow = blend(
                    stone,
                    [248, 251, 255],
                    (r.height - 138. - r.temperature * 92.) / 30.,
                );
                let prev = atlas.relief(x.saturating_sub(step), z.saturating_sub(step));
                let light = ((r.height - prev.height) / step as f64 * 0.83).clamp(-0.38, 0.45);
                snow.map(|c| (c as f64 * (1. + light)) as u8)
            }
        }
    }
}

#[derive(Default, Debug)]
struct Metrics {
    marine: usize,
    ocean: usize,
    censored: usize,
    axes: Vec<usize>,
    areas: Vec<usize>,
    short: usize,
    wide: usize,
    longest: usize,
    offshore: usize,
}

fn neighbors(i: usize, n: usize) -> impl Iterator<Item = usize> {
    let x = i % n;
    [
        (x > 0).then(|| i - 1),
        (x + 1 < n).then_some(i + 1),
        i.checked_sub(n),
        (i + n < n * n).then_some(i + n),
    ]
    .into_iter()
    .flatten()
}

fn measure(wet: &[bool], n: usize, step: usize) -> Metrics {
    let mut m = Metrics::default();
    let mut label = vec![0; n * n];
    let mut queue = VecDeque::new();
    let mut shore = VecDeque::new();
    for start in 0..wet.len() {
        if label[start] != 0 {
            continue;
        }
        label[start] = start + 1;
        queue.push_back(start);
        let mut size = 0;
        let (mut xmin, mut xmax, mut zmin, mut zmax) = (n, 0, n, 0);
        while let Some(i) = queue.pop_front() {
            size += 1;
            let (x, z) = (i % n, i / n);
            xmin = xmin.min(x);
            xmax = xmax.max(x);
            zmin = zmin.min(z);
            zmax = zmax.max(z);
            if !wet[i] {
                shore.push_back((i, 0));
            }
            for j in neighbors(i, n) {
                if wet[j] == wet[i] && label[j] == 0 {
                    label[j] = start + 1;
                    queue.push_back(j);
                }
            }
        }
        if wet[start] {
            m.marine += size;
            m.ocean = m.ocean.max(size);
        } else if xmin == 0 || zmin == 0 || xmax == n - 1 || zmax == n - 1 {
            m.censored += 1;
        } else {
            m.axes.push((1 + (xmax - xmin).max(zmax - zmin)) * step);
            m.areas.push(size * step * step);
        }
    }
    // Count only shore-to-shore runs between DISTINCT land components.
    for line in 0..2 * n {
        let mut last = None;
        for k in 0..n {
            let i = if line < n {
                line * n + k
            } else {
                k * n + line - n
            };
            if !wet[i] {
                if let Some((a, l)) = last
                    && label[i] != l
                {
                    let span = (k - a - 1) * step;
                    m.short += usize::from((100..=800).contains(&span));
                    m.wide += usize::from(span >= 2000);
                    m.longest = m.longest.max(span);
                }
                last = Some((k, label[i]));
            }
        }
    }
    let mut seen = wet.to_vec();
    while let Some((i, d)) = shore.pop_front() {
        m.offshore = m.offshore.max(d);
        for j in neighbors(i, n) {
            if std::mem::take(&mut seen[j]) {
                shore.push_back((j, d + step));
            }
        }
    }
    m
}

pub fn report(seeds: &[u64], starts: bool, out: &mut impl Write) -> io::Result<()> {
    let mut default = crate::report::REPRESENTATIVE_SEEDS.to_vec();
    default.push(42 + (1 << 32));
    default.extend((1..=26).map(mix));
    let seeds = if seeds.is_empty() { &default } else { seeds };
    if starts {
        writeln!(
            out,
            "seed,x,z,estimated_area,coast_steps_blocks,cache_bytes"
        )?;
        for &seed in seeds {
            let atlas = Atlas::new(seed);
            let s = atlas
                .start()
                .ok_or_else(|| io::Error::other(format!("no candidate for {seed}")))?;
            writeln!(
                out,
                "{seed},{},{},{},{},{}",
                s.x,
                s.z,
                s.area,
                s.coast_distance,
                atlas.cache_bytes()
            )?;
        }
        return Ok(());
    }
    writeln!(
        out,
        "seed,x,z,width,stride,marine_pct,largest_sea_pct,censored,small,major,continents,max_axis,max_area,short_runs,wide_runs,longest_run,max_shore_l1"
    )?;
    for &seed in seeds {
        let atlas = Atlas::new(seed);
        for (x, z, n) in [(-19456, -11520, 256), (11264, -90112, 512)] {
            const STEP: usize = 128;
            let wet: Vec<_> = (0..n * n)
                .map(|i| {
                    let (x, z) = (x + (i % n * STEP) as i64, z + (i / n * STEP) as i64);
                    atlas.region(x, z).coast(x, z) <= 0.
                })
                .collect();
            let m = measure(&wet, n, STEP);
            let count = |a, b| m.axes.iter().filter(|&&v| v >= a && v <= b).count();
            writeln!(
                out,
                "{seed},{x},{z},{},{STEP},{:.3},{:.3},{},{},{},{},{},{},{},{},{},{}",
                n * STEP,
                100. * m.marine as f64 / (n * n) as f64,
                100. * m.ocean as f64 / m.marine.max(1) as f64,
                m.censored,
                count(400, 2000),
                count(3000, 9000),
                count(12000, usize::MAX),
                m.axes.iter().max().unwrap_or(&0),
                m.areas.iter().max().unwrap_or(&0),
                m.short,
                m.wide,
                m.longest,
                m.offshore
            )?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn excludes_clipped_islands_and_inlets() {
        let mut wet = [true; 49];
        for i in [0, 7, 9, 10, 11, 16, 18] {
            wet[i] = false;
        }
        let m = measure(&wet, 7, 128);
        assert_eq!(m.censored, 1);
        assert_eq!(m.axes, [384]);
        assert_eq!(m.short, 1);
        assert_eq!(m.areas, [5 * 128 * 128]);
        assert_eq!(m.ocean, 42);
    }
}

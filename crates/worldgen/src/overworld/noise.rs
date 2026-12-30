//! The legacy overworld uses normalized gradient noise. Evaluation order,
//! octave counts, and permutation draws are part of the world format.

use super::random::Random;

#[derive(Debug)]
pub(super) struct Noise([u8; 512]);

fn fade(t: f32) -> f32 {
    t * t * t * (t * (t * 6. - 15.) + 10.)
}

// The original gradient interpolator uses distinct multiply and add steps.
fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + t * (b - a)
}

fn grad(hash: u8, x: f32, y: f32) -> f32 {
    (if hash & 1 == 0 { x } else { -x }) + (if hash & 2 == 0 { y } else { -y })
}

fn grad3(hash: u8, x: f32, y: f32, z: f32) -> f32 {
    let h = hash & 15;
    let u = if h < 8 { x } else { y };
    let v = match h {
        0..=3 => y,
        12 | 14 => x,
        _ => z,
    };
    grad(hash, u, v)
}

fn lattice(v: f32) -> (usize, f32) {
    let floor = v.floor();
    ((floor as i64 & 255) as usize, v - floor)
}

impl Noise {
    pub fn new(seed: u64) -> Self {
        let mut rng = Random::new(seed);
        let mut p: [u8; 512] = std::array::from_fn(|i| i as u8);
        for i in 0..256 {
            // The old shuffle chooses a slot over the entire table each time.
            p.swap(i, (rng.next() >> 56) as usize);
        }
        p.copy_within(0..256, 256);
        Self(p)
    }

    #[inline]
    pub fn perlin2(&self, x: f32, y: f32) -> f32 {
        let (i, x) = lattice(x);
        let (j, y) = lattice(y);
        let p = &self.0;
        let (a, b) = (i + p[j] as usize, i + p[j + 1] as usize);
        let u = fade(x);
        let x1 = mix(grad(p[a], x, y), grad(p[a + 1], x - 1., y), u);
        let x2 = mix(grad(p[b], x, y - 1.), grad(p[b + 1], x - 1., y - 1.), u);
        mix(x1, x2, fade(y))
    }

    #[inline]
    pub fn perlin3(&self, x: f32, y: f32, z: f32) -> f32 {
        let (i, x) = lattice(x);
        let (j, y) = lattice(y);
        let (k, z) = lattice(z);
        let p = &self.0;
        let (a, b) = (p[i] as usize + j, p[i + 1] as usize + j);
        let u = fade(x);
        let v = fade(y);
        // In the legacy volume sampler the inner lattice step selects Z
        // while the outer step selects Y. Keep the gradients in that order.
        let plane = |offset: usize, dz: f32| {
            let l = p[a + offset] as usize + k;
            let r = p[b + offset] as usize + k;
            let x1 = mix(grad3(p[l], x, y, dz), grad3(p[r], x - 1., y, dz), u);
            let x2 = mix(
                grad3(p[l + 1], x, y - 1., dz),
                grad3(p[r + 1], x - 1., y - 1., dz),
                u,
            );
            mix(x1, x2, v)
        };
        mix(plane(0, z), plane(1, z - 1.), fade(z))
    }

    #[inline]
    pub fn sample(&self, x: f32, z: f32, spread: f32, octaves: u8) -> f32 {
        self.fractal(x, z, spread, octaves, 0.5, false)
    }

    #[inline]
    pub fn fractal(
        &self,
        x: f32,
        z: f32,
        spread: f32,
        octaves: u8,
        persistence: f32,
        ridged: bool,
    ) -> f32 {
        let mut freq = 1. / spread;
        let mut amp = 1.;
        let mut sum = 0.;
        let mut norm = 0.;
        let mut weight = 1.;
        for _ in 0..octaves {
            let mut v = self.perlin2(x * freq, z * freq);
            if ridged {
                v = 1. - v.abs();
                v = v * v * weight;
                weight = (v * 2.).clamp(0., 1.);
            }
            sum += v * amp;
            norm += amp;
            amp *= persistence;
            freq *= 2.;
        }
        sum / norm
    }

    #[inline]
    pub fn volume(&self, x: f32, y: f32, z: f32, spread: [f32; 3], octaves: u8) -> f32 {
        let [mut fx, mut fy, mut fz] = spread.map(|v| 1. / v);
        let mut amp = 1.;
        let mut sum = 0.;
        let mut norm = 0.;
        for _ in 0..octaves {
            sum += self.perlin3(x * fx, y * fy, z * fz) * amp;
            norm += amp;
            amp *= 0.5;
            fx *= 2.;
            fy *= 2.;
            fz *= 2.;
        }
        sum / norm
    }
}

pub(super) fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0., 1.);
    t * t * (3. - 2. * t)
}

pub(super) fn unit(v: f32) -> f32 {
    ((v + 1.) * 0.5).clamp(0., 1.)
}

#[derive(Debug)]
pub(super) struct Fields {
    pub warp_x: Noise,
    pub warp_z: Noise,
    pub continental: Noise,
    pub erosion: Noise,
    pub peaks: Noise,
    pub temperature: Noise,
    pub humidity: Noise,
    pub temperature_local: Noise,
    pub humidity_local: Noise,
    pub detail: Noise,
    pub coast: Noise,
    pub seabed: Noise,
    pub river: Noise,
    pub lift: Noise,
    pub ridge: Noise,
    pub base: Noise,
    pub alt: Noise,
    pub select: Noise,
    pub persist: Noise,
    pub variant: Noise,
}

impl Fields {
    pub fn new(seed: u64) -> Self {
        let field = |n| Noise::new(seed.wrapping_add(n));
        Self {
            warp_x: field(10),
            warp_z: field(11),
            continental: field(20),
            erosion: field(30),
            peaks: field(40),
            temperature: field(50),
            humidity: field(60),
            temperature_local: field(70),
            humidity_local: field(80),
            detail: field(90),
            coast: field(100),
            seabed: field(110),
            river: field(120),
            lift: field(150),
            ridge: field(160),
            base: field(1001),
            alt: field(1002),
            select: field(1003),
            persist: field(1004),
            variant: field(1008),
        }
    }

    pub fn warp(&self, x: f32, z: f32, r: u8) -> (f32, f32) {
        let n = 3u8.saturating_sub(r).max(1);
        (
            x + self.warp_x.sample(x, z, 200., n) * 30.,
            z + self.warp_z.sample(x, z, 200., n) * 30.,
        )
    }

    pub fn continentalness(&self, x: f32, z: f32, r: u8) -> f32 {
        let c = (self.continental.sample(x, z, 900., 4 - r / 2) + 1.) * 0.5;
        let jitter = self.coast.sample(x, z, 130., 2u8.saturating_sub(r).max(1)) * 0.035;
        (c + jitter).clamp(0., 1.)
    }

    pub fn climate(&self, x: f32, z: f32, r: u8) -> (f32, f32) {
        let sample = |global: &Noise, local: &Noise| {
            let a = unit(global.sample(x, z, 1400., 3 - r / 2));
            let b = unit(local.sample(x, z, 200., 2u8.saturating_sub(r).max(1)));
            let v = 0.65 * a + (1. - 0.65) * b;
            ((v - 0.5) * 2.45 + 0.5).clamp(0., 1.)
        };
        (
            sample(&self.temperature, &self.temperature_local),
            sample(&self.humidity, &self.humidity_local),
        )
    }
}

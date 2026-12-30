//! Luanti value noise (BSD-style helpers), preserving the v7 mapgen's
//! wrapping integer mix and f32 sample order.

#[derive(Clone, Copy)]
pub struct Field {
    pub seed: u32,
    pub offset: f32,
    pub scale: f32,
    pub spread: f32,
    pub octaves: u32,
    pub persist: f32,
}

impl Field {
    pub const fn new(
        seed: u32,
        offset: f32,
        scale: f32,
        spread: f32,
        octaves: u32,
        persist: f32,
    ) -> Self {
        Self {
            seed,
            offset,
            scale,
            spread,
            octaves,
            persist,
        }
    }

    #[inline]
    pub fn sample(self, seed: u32, x: f32, z: f32) -> f32 {
        self.fractal(seed, |s, freq| {
            let (i, u) = coordinate(x / self.spread * freq);
            let (j, v) = coordinate(z / self.spread * freq);
            plane(i, j, ease(u), ease(v), 0, s)
        })
    }

    #[inline]
    pub fn volume(self, seed: u32, x: f32, y: f32, z: f32, vertical_spread: f32) -> f32 {
        self.fractal(seed, |s, freq| {
            let (i, u) = coordinate(x / self.spread * freq);
            let (j, v) = coordinate(y / vertical_spread * freq);
            let (k, w) = coordinate(z / self.spread * freq);
            lerp(
                plane(i, j, u, v, k, s),
                plane(i, j, u, v, k.wrapping_add(1), s),
                w,
            )
        })
    }

    #[inline]
    fn fractal(self, seed: u32, sample: impl Fn(u32, f32) -> f32) -> f32 {
        let mut value = 0.0;
        let mut frequency = 1.0;
        let mut amplitude = 1.0;
        for octave in 0..self.octaves {
            value +=
                amplitude * sample(seed.wrapping_add(self.seed).wrapping_add(octave), frequency);
            amplitude *= self.persist;
            frequency *= 2.0;
        }
        self.offset + value * self.scale
    }
}

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}
#[inline]
fn ease(t: f32) -> f32 {
    t * t * t * (t * (6.0 * t - 15.0) + 10.0)
}

#[inline]
fn coordinate(v: f32) -> (u32, f32) {
    // A negative lattice point belongs to the preceding cell at t=1.
    let i = (v as i32).saturating_sub(i32::from(v < 0.0));
    (i as u32, v - i as f32)
}

#[inline]
fn plane(x: u32, y: u32, u: f32, v: f32, z: u32, seed: u32) -> f32 {
    let a = x
        .wrapping_mul(1619)
        .wrapping_add(y.wrapping_mul(31337))
        .wrapping_add(z.wrapping_mul(52591))
        .wrapping_add(seed.wrapping_mul(1013));
    let b = a.wrapping_add(31337);
    lerp(
        lerp(value(a), value(a.wrapping_add(1619)), u),
        lerp(value(b), value(b.wrapping_add(1619)), u),
        v,
    )
}

#[inline]
fn value(mut n: u32) -> f32 {
    n &= 0x7fff_ffff;
    n ^= n >> 13;
    n = n
        .wrapping_mul(n.wrapping_mul(n).wrapping_mul(60493).wrapping_add(19990303))
        .wrapping_add(1376312589)
        & 0x7fff_ffff;
    1.0 - n as f32 / 1_073_741_824.0
}

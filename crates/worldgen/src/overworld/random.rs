//! Game seed compatibility. Xoshiro256++ seeded with SplitMix64, with the
//! Zig 0.16 sampling rules. A bounded 32-bit draw consumes a whole word.

pub(super) struct Random([u64; 4]);

impl Random {
    pub fn new(mut seed: u64) -> Self {
        Self(std::array::from_fn(|_| {
            seed = seed.wrapping_add(0x9e3779b97f4a7c15);
            let mut x = seed;
            x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
            x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
            x ^ (x >> 31)
        }))
    }

    pub fn next(&mut self) -> u64 {
        let s = &mut self.0;
        let result = s[0].wrapping_add(s[3]).rotate_left(23).wrapping_add(s[0]);
        let t = s[1] << 17;
        s[2] ^= s[0];
        s[3] ^= s[1];
        s[1] ^= s[2];
        s[0] ^= s[3];
        s[2] ^= t;
        s[3] = s[3].rotate_left(45);
        result
    }

    pub fn below(&mut self, max: u32) -> u32 {
        loop {
            let product = (self.next() as u32 as u64) * u64::from(max);
            let low = product as u32;
            if low >= max || low >= max.wrapping_neg() % max {
                return (product >> 32) as u32;
            }
        }
    }

    pub fn unit(&mut self) -> f32 {
        let bits = self.next();
        let mut zeros = bits.leading_zeros();
        if zeros >= 41 {
            zeros = 41 + self.next().leading_zeros();
            if zeros == 105 {
                zeros += (self.next() as u32 | 0x7ff).leading_zeros();
            }
        }
        f32::from_bits(((126 - zeros) << 23) | (bits as u32 & 0x7f_ffff))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stable_seed_zero_stream() {
        let mut rng = Random::new(0);
        assert_eq!(rng.next(), 0x53175d61490b23df);
        assert_eq!(rng.next(), 0x61da6f3dc380d507);
        assert_eq!(rng.next(), 0x5c0fdf91ec9a7bfc);
    }
}

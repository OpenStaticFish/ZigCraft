/// Sky, red, green and blue occupy one nibble each, most significant first.
/// The wire format uses the little-endian bytes of the integer.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(transparent)]
pub struct PackedLight(pub u16);

impl PackedLight {
    pub const DARK: Self = Self(0);
    pub const DAYLIGHT: Self = Self(0xf000);

    pub const fn new(sky: u8, r: u8, g: u8, b: u8) -> Self {
        assert!(sky <= 15 && r <= 15 && g <= 15 && b <= 15);
        Self(((sky as u16) << 12) | ((r as u16) << 8) | ((g as u16) << 4) | b as u16)
    }

    pub const fn sky(self) -> u8 {
        (self.0 >> 12) as u8
    }
    pub const fn rgb(self) -> [u8; 3] {
        [
            (self.0 >> 8) as u8 & 15,
            (self.0 >> 4) as u8 & 15,
            self.0 as u8 & 15,
        ]
    }
    pub fn block(self) -> u8 {
        let [r, g, b] = self.rgb();
        r.max(g).max(b)
    }
    pub fn brightness(self) -> f32 {
        self.sky().max(self.block()) as f32 / 15.0
    }
    pub const fn with_sky(self, sky: u8) -> Self {
        let [r, g, b] = self.rgb();
        Self::new(sky, r, g, b)
    }
    pub const fn with_rgb(self, [r, g, b]: [u8; 3]) -> Self {
        Self::new(self.sky(), r, g, b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_bit_pattern_round_trips() {
        for n in 0..=u16::MAX {
            let light = PackedLight(n);
            let [r, g, b] = light.rgb();
            assert_eq!(PackedLight::new(light.sky(), r, g, b), light);
            assert_eq!(light.with_sky(0).rgb(), light.rgb());
            assert_eq!(light.with_rgb([0; 3]).sky(), light.sky());
        }
        assert_eq!(PackedLight::new(15, 14, 2, 4).0.to_le_bytes(), [0x24, 0xfe]);
    }
}

//! Deterministic local weather. A fixed profile preserves the original world.
//! Dynamic profiles blend adjacent seeded air masses at a continuous rate.
use glam::Vec2;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Climate {
    pub temperature: f32,
    pub humidity: f32,
}
impl Default for Climate {
    fn default() -> Self {
        Self {
            temperature: 0.5,
            humidity: 0.5,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WeatherProfile {
    pub wind: Vec2,
    pub coverage: f32,
    pub dynamic: bool,
}
impl Default for WeatherProfile {
    fn default() -> Self {
        Self {
            wind: Vec2::new(0., -2.),
            coverage: 0.42,
            dynamic: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Weather {
    /// Horizontal velocity in blocks per second.
    pub wind: Vec2,
    pub coverage: f32,
    pub visibility: f32,
    /// Direct sunlight remaining after attenuation by weather.
    pub sunlight: f32,
}

impl WeatherProfile {
    pub fn sample(self, seed: u64, seconds: f64, climate: Climate) -> Weather {
        if !self.dynamic {
            return Weather {
                wind: self.wind,
                coverage: self.coverage.clamp(0., 1.),
                visibility: 1.,
                sunlight: 1.,
            };
        }
        let t = seconds.max(0.) / 90.;
        let period = t.floor() as u64;
        let phase = t.fract() as f32;
        let blend = phase * phase * (3. - 2. * phase);
        let stream = |channel: u64| {
            let noise = |at: u64| {
                let mut n = seed
                    .wrapping_add(at.wrapping_mul(0x9e3779b97f4a7c15))
                    .wrapping_add(channel);
                n = (n ^ (n >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
                n = (n ^ (n >> 27)).wrapping_mul(0x94d049bb133111eb);
                ((n ^ (n >> 31)) >> 40) as f32 / 16_777_215.
            };
            let a = noise(period);
            a + (noise(period.wrapping_add(1)) - a) * blend
        };
        let humidity = climate.humidity.clamp(0., 1.);
        let temperature = climate.temperature.clamp(0., 1.);
        let wet = (0.6 * stream(0) + 0.4 * humidity).clamp(0., 1.);
        let cover = (self.coverage + (wet - 0.5) * 0.95).clamp(0., 1.);
        let haze = wet * (1. - temperature * 0.3);
        Weather {
            wind: self.wind + (Vec2::new(stream(1), stream(2)) - 0.5) * 4.,
            coverage: cover,
            visibility: 1. - 0.65 * haze,
            sunlight: 1. - 0.38 * cover * wet,
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn deterministic_transition_and_climate_response() {
        let profile = WeatherProfile {
            dynamic: true,
            ..Default::default()
        };
        let sample = |sec| profile.sample(7, sec, Climate::default());
        assert_eq!(sample(2.), sample(2.));
        assert_ne!(sample(0.), sample(90.));
        assert!((sample(89.999).wind - sample(90.001).wind).length() < 1e-4);
        assert_ne!(sample(45.), profile.sample(301, 45., Climate::default()));
        let wet = profile.sample(
            7,
            45.,
            Climate {
                humidity: 1.,
                temperature: 0.,
            },
        );
        assert!(wet.coverage > sample(45.).coverage && wet.visibility < sample(45.).visibility);
        for at in 0..500 {
            let w = sample(at as f64);
            assert!((0.0..=1.0).contains(&w.coverage));
            assert!((0.3..=1.0).contains(&w.visibility));
        }
    }
}

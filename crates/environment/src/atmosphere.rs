use super::weather::Weather;
use glam::Vec3;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sky {
    pub time: f32,
    pub sun_dir: Vec3,
    pub moon_dir: Vec3,
    pub sky_color: Vec3,
    pub horizon_color: Vec3,
    pub sun_color: Vec3,
    pub sun_intensity: f32,
    pub moon_intensity: f32,
    pub overcast: f32,
    pub ambient: f32,
    pub fog_density: f32,
}

#[derive(Clone, Copy)]
struct Palette {
    sky: Vec3,
    horizon: Vec3,
    sun: Vec3,
}
impl Palette {
    const DAY: Self = Self {
        sky: Vec3::new(0.21, 0.52, 0.90),
        horizon: Vec3::new(0.71, 0.85, 0.98),
        sun: Vec3::new(1., 0.96, 0.86),
    };
    const NIGHT: Self = Self {
        sky: Vec3::new(0.015, 0.055, 0.12),
        horizon: Vec3::new(0.06, 0.12, 0.24),
        sun: Vec3::new(0.10, 0.13, 0.22),
    };
    const DAWN: Self = Self {
        sky: Vec3::new(0.24, 0.34, 0.61),
        horizon: Vec3::new(0.99, 0.62, 0.46),
        sun: Vec3::new(1., 0.82, 0.56),
    };
    const DUSK: Self = Self {
        sky: Vec3::new(0.21, 0.23, 0.49),
        horizon: Vec3::new(0.95, 0.46, 0.27),
        sun: Vec3::new(1., 0.72, 0.42),
    };

    fn at(t: f32) -> Self {
        // The sky warms at horizon crossing; retain the original timing for
        // direct sunlight on surfaces.
        let (a, b, s) = if t < 0.25 {
            (Self::NIGHT, Self::DAWN, smooth(0.2, 0.25, t))
        } else if t < 0.35 {
            (Self::DAWN, Self::DAY, smooth(0.25, 0.35, t))
        } else if t < 0.75 {
            (Self::DAY, Self::DUSK, smooth(0.65, 0.75, t))
        } else {
            (Self::DUSK, Self::NIGHT, smooth(0.75, 0.80, t))
        };
        // Keep the original palette's 2.2 transfer before interpolating.
        let mix = |x: Vec3, y: Vec3, weight| x.powf(2.2).lerp(y.powf(2.2), weight);
        let sun = if t < 0.30 {
            mix(Self::NIGHT.sun, Self::DAWN.sun, smooth(0.2, 0.3, t))
        } else if t < 0.35 {
            mix(Self::DAWN.sun, Self::DAY.sun, smooth(0.30, 0.35, t))
        } else if t < 0.75 {
            mix(Self::DAY.sun, Self::DUSK.sun, smooth(0.70, 0.75, t))
        } else {
            mix(a.sun, b.sun, s)
        };
        Self {
            sky: mix(a.sky, b.sky, s),
            horizon: mix(a.horizon, b.horizon, s),
            sun,
        }
    }
}
fn smooth(low: f32, high: f32, t: f32) -> f32 {
    let x = ((t - low) / (high - low)).clamp(0., 1.);
    x * x * (3. - 2. * x)
}

impl Sky {
    pub fn at(time: f32, weather: Weather) -> Self {
        let (sin, cos) = (time * std::f32::consts::TAU).sin_cos();
        let (tilt_sin, tilt_cos) = 0.35f32.sin_cos();
        let sun_dir = Vec3::new(sin, -cos * tilt_cos, -cos * tilt_sin).normalize();
        let daylight = smooth(0.2, 0.3, time) * (1. - smooth(0.7, 0.8, time));
        let palette = Palette::at(time);
        let haze = 1. - weather.visibility;
        let overcast = smooth(0.5, 0.8, weather.coverage).max(haze);
        let grey = Vec3::new(0.65, 0.72, 0.82) * palette.horizon.dot(Vec3::new(0.21, 0.72, 0.07));
        let horizon = palette.horizon.lerp(grey, overcast * 0.82) * weather.sunlight;
        let zenith = palette.sky.lerp(grey * 0.66, overcast) * weather.sunlight;
        Self {
            time,
            sun_dir,
            moon_dir: -sun_dir,
            sun_intensity: daylight * weather.sunlight,
            moon_intensity: (1. - daylight) * 0.15 * (1. - overcast),
            overcast,
            ambient: 0.28 + 0.72 * daylight,
            sky_color: zenith.lerp(horizon, haze * 0.45),
            horizon_color: horizon,
            sun_color: palette.sun,
            // Only weather adds atmospheric fog. Streaming has its own edge blend.
            fog_density: (0.00045 - 0.00025 * daylight) * 2. * overcast
                / weather.visibility.max(0.05),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_day_night_and_orbit() {
        let w = crate::weather::WeatherProfile::default().sample(0, 0., Default::default());
        let noon = Sky::at(0.5, w);
        let night = Sky::at(0., w);
        assert!(noon.sun_dir.y > 0.9 && night.sun_dir.y < -0.9);
        assert_eq!(noon.sun_dir, -noon.moon_dir);
        assert_eq!(noon.sun_intensity, 1.);
        assert_eq!(night.moon_intensity, 0.15);
        assert!(
            noon.sky_color
                .abs_diff_eq(Palette::DAY.sky.powf(2.2), 0.00001)
        );
        assert!(
            night
                .sky_color
                .abs_diff_eq(Palette::NIGHT.sky.powf(2.2), 0.00001)
        );
        assert!((Sky::at(0.25, w).sun_intensity - 0.5).abs() < 1e-5);
        for boundary in [0.2, 0.25, 0.35, 0.65, 0.75, 0.8] {
            assert!(
                Sky::at(boundary - 0.00001, w)
                    .sky_color
                    .abs_diff_eq(Sky::at(boundary, w).sky_color, 1e-5)
            );
        }
    }

    #[test]
    fn twilight_warms_the_horizon_and_overcast_softens_contrast() {
        let mut w = crate::weather::WeatherProfile::default().sample(0, 0., Default::default());
        for time in [0.25, 0.75] {
            let sky = Sky::at(time, w);
            assert!(sky.horizon_color.x > sky.horizon_color.z);
            assert!(sky.sky_color.z > sky.sky_color.x);
        }
        let clear = Sky::at(0.5, w);
        assert_eq!(clear.fog_density, 0.);
        assert_eq!(Sky::at(0., w).fog_density, 0.);
        w.coverage = 0.95;
        let grey = Sky::at(0.5, w);
        assert!(grey.fog_density > clear.fog_density);
        assert!(
            grey.sky_color.distance(grey.horizon_color)
                < clear.sky_color.distance(clear.horizon_color)
        );
        assert_eq!(Sky::at(0., w).moon_intensity, 0.);
    }
}

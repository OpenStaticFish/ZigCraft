//! Display-independent sky and weather simulation.
//!
//! The time of day and elapsed weather time are distinct. Setting the clock to
//! noon or freezing the sun leaves the clouds in place and moving as before.
//! A paused game simply stops ticking the environment.
#![forbid(unsafe_code)]

mod atmosphere;
mod clock;
pub mod clouds;
pub mod weather;

pub use atmosphere::Sky;
pub use clock::DayClock;
use glam::DVec2;
use weather::{Climate, Weather, WeatherProfile};

#[derive(Clone, Debug)]
pub struct Environment {
    pub clock: DayClock,
    pub profile: WeatherProfile,
    pub climate: Climate,
    seed: u64,
    elapsed: f64,
    drift: DVec2,
}

#[derive(Clone, Copy, Debug)]
pub struct Snapshot {
    pub sky: Sky,
    pub weather: Weather,
    pub drift: DVec2,
}

impl Environment {
    pub fn new(seed: u64, profile: WeatherProfile) -> Self {
        Self {
            seed,
            profile,
            clock: DayClock::noon(),
            elapsed: 0.0,
            drift: DVec2::ZERO,
            climate: Climate::default(),
        }
    }

    /// Called from the fixed-step simulation, independent of render frequency.
    pub fn advance(&mut self, seconds: f64) {
        if seconds <= 0.0 || !seconds.is_finite() {
            return;
        }
        self.clock.advance(seconds);
        // Midpoint integration keeps the wind continuous across weather changes.
        let sample = self
            .profile
            .sample(self.seed, self.elapsed + seconds * 0.5, self.climate);
        self.drift += sample.wind.as_dvec2() * seconds;
        self.elapsed += seconds;
    }

    pub fn snapshot(&self) -> Snapshot {
        let weather = self.profile.sample(self.seed, self.elapsed, self.climate);
        Snapshot {
            sky: Sky::at(self.clock.fraction(), weather),
            weather,
            drift: self.drift,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn frozen_sun_keeps_wind_and_disabling_drawing_does_not_affect_simulation() {
        let mut e = Environment::new(42, WeatherProfile::default());
        e.clock.frozen = true;
        let first = e.snapshot();
        let mut with_clouds = e.clone();
        let mut clouds = clouds::CloudField::default();
        for _ in 0..60 {
            e.advance(1.0 / 60.0);
            with_clouds.advance(1.0 / 60.0);
            clouds.update(Default::default(), glam::Vec3::ZERO, with_clouds.snapshot());
        }
        assert_eq!(e.snapshot().sky, first.sky);
        assert!((e.snapshot().drift.y + 2.).abs() < 1e-10);
        assert_eq!(e.snapshot().drift, with_clouds.snapshot().drift);
        e.profile.wind.x = 3.;
        e.advance(2.);
        assert_eq!(e.snapshot().drift.x, 6.);
    }
}

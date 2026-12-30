const TICKS_PER_DAY: u64 = 24_000;
const TICKS_PER_SECOND: f64 = 20.;

/// Legacy day length with fractional tick accumulation for fixed-step updates.
#[derive(Clone, Copy, Debug, Default)]
pub struct DayClock {
    ticks: u64,
    remainder: f64,
    pub frozen: bool,
}

impl DayClock {
    pub fn noon() -> Self {
        Self {
            ticks: TICKS_PER_DAY / 2,
            ..Self::default()
        }
    }
    pub fn fraction(self) -> f32 {
        (self.ticks % TICKS_PER_DAY) as f32 / TICKS_PER_DAY as f32
    }
    pub fn hours(self) -> f32 {
        self.fraction() * 24.
    }
    pub fn set(&mut self, fraction: f32) {
        if fraction.is_finite() {
            self.ticks = (fraction.rem_euclid(1.) * TICKS_PER_DAY as f32) as u64;
            self.remainder = 0.;
        }
    }
    pub fn advance(&mut self, seconds: f64) {
        if self.frozen || seconds <= 0.0 || !seconds.is_finite() {
            return;
        }
        self.remainder += seconds * TICKS_PER_SECOND;
        let whole = self.remainder.floor();
        self.ticks = self.ticks.wrapping_add(whole as u64);
        self.remainder -= whole;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn day_wrap_and_fractional_ticks() {
        let mut clock = DayClock::noon();
        clock.advance(600.);
        assert_eq!(clock.fraction(), 0.);
        for _ in 0..60 {
            clock.advance(1. / 60.);
        }
        assert_eq!(clock.ticks, 24_020);
        clock.set(-0.25);
        assert_eq!(clock.hours(), 18.);
        clock.set(0.25);
        assert_eq!(clock.hours(), 6.);
        clock.set(1.0);
        assert_eq!(clock.fraction(), 0.);
    }
}

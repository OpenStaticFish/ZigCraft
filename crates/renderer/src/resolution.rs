//! Adaptive resolution adjusts scene rendering only. Eight completed GPU
//! samples and two different thresholds prevent a scale change every frame.
//! Skipped frames, missing timestamps and failed submissions supply no sample.
use crate::{RenderError, Result, Settings};

#[derive(Default)]
pub(crate) struct Resolution {
    config: Option<(f32, f32, u32)>,
    scale: f32,
    sum: f64,
    count: u8,
}

impl Resolution {
    pub fn scale(&mut self, settings: &Settings) -> Result<f32> {
        if !settings.dynamic_resolution_enabled {
            *self = Self::default();
            return Ok(settings.resolution_scale);
        }
        let min = settings.dynamic_resolution_min_scale;
        let max = settings.dynamic_resolution_max_scale;
        if !min.is_finite() || !max.is_finite() || settings.target_fps == 0 {
            return Err(RenderError::Invalid("invalid adaptive resolution settings"));
        }
        let (min, max) = (min.min(max).clamp(0.1, 1.), min.max(max).clamp(0.1, 1.));
        let config = Some((min, max, settings.target_fps));
        if self.config != config {
            *self = Self {
                config,
                scale: max,
                ..Self::default()
            };
        }
        Ok(self.scale)
    }
    pub fn observe(&mut self, ms: f64) {
        let Some((min, max, fps)) = self.config else {
            return;
        };
        if !ms.is_finite() || ms <= 0. {
            return;
        }
        self.sum += ms;
        self.count += 1;
        if self.count == 8 {
            let ratio = (self.sum * fps as f64 / 8000.) as f32;
            if ratio > 1.1 || ratio < 0.8 {
                // Cost scales approximately with pixel count. Limit a single
                // correction so an upload spike cannot halve the resolution.
                let factor = ratio.sqrt().recip().clamp(0.90, 1.05);
                self.scale = (self.scale * factor).clamp(min, max);
            }
            self.count = 0;
            self.sum = 0.;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clamps_changes_and_ignores_missing_or_invalid_timestamps() {
        let mut res = Resolution::default();
        let mut settings = Settings {
            dynamic_resolution_enabled: true,
            dynamic_resolution_min_scale: 0.9,
            dynamic_resolution_max_scale: 0.6,
            ..Default::default()
        };
        assert_eq!(res.scale(&settings).unwrap(), 0.9);
        for _ in 0..7 {
            res.observe(30.);
        }
        res.observe(f64::NAN);
        res.observe(-1.);
        assert_eq!(res.scale(&settings).unwrap(), 0.9);
        res.observe(30.);
        assert!(res.scale(&settings).unwrap() < 0.9);
        for _ in 0..100 {
            res.observe(30.);
        }
        assert_eq!(res.scale(&settings).unwrap(), 0.6);
        for _ in 0..160 {
            res.observe(3.);
        }
        assert_eq!(res.scale(&settings).unwrap(), 0.9);
        settings.dynamic_resolution_enabled = false;
        assert_eq!(res.scale(&settings).unwrap(), 1.);
    }
}

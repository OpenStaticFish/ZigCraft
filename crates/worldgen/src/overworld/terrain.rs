use super::{Controls, Overworld, Sample, TerrainModifier, lerp, noise::smoothstep, region};

fn continental_height(c: f32) -> f32 {
    if c < 0.44 {
        64. + smoothstep(0.37, 0.44, c) * 2.5
    } else if c < 0.58 {
        66.5
    } else if c < 0.72 {
        66.5 + smoothstep(0.58, 0.72, c) * 27.5
    } else {
        94. + smoothstep(0.72, 1., c) * 30.
    }
}

impl Overworld {
    pub(super) fn terrain(
        &self,
        wx: f32,
        wz: f32,
        r: u8,
        controls: Controls,
        modifier: Option<TerrainModifier>,
    ) -> Sample {
        let f = &self.fields;
        let (x, z) = f.warp(wx, wz, r);
        let c = f.continentalness(x, z, r);
        let erosion = (f.erosion.sample(x, z, 360., 4 - r / 2) + 1.) * 0.5;
        let (temperature, humidity) = f.climate(x, z, r);
        let signal = f.river.fractal(x, z, 800., (4 - r).max(1), 0.5, true);
        let river = smoothstep(0.86, 0.93, 1. - signal);
        let ridge = if c <= 0.48 {
            0.
        } else {
            let v = f.ridge.fractal(x, z, 400., 5 - r, 0.5, true);
            smoothstep(0.48, 0.68, c) * smoothstep(0.46 - 0.15, 0.46 + 0.15, v) * v
        };
        // Removing water for chunk debugging does not change the height field.
        let height = if c < 0.37 {
            lerp(9., 52., c / 0.37) + f.seabed.sample(x, z, 100., 2u8.saturating_sub(r).max(1)) * 2.
        } else {
            let path = region::path(self.region_seed(), wx.floor() as i32, wz.floor() as i32);
            let coast = smoothstep(0.37, 0.44, c);
            let lowland = coast * (1. - smoothstep(0.58, 0.72, c));
            let mood = controls.height;
            let terrain_mood = lerp(mood, mood.max(0.7), lowland);
            let persist = f
                .persist
                .fractal(x, z, 1000., 3u8.saturating_sub(r).max(1), 0.6, false)
                * 0.15
                + 0.6;
            let base = f.base.fractal(x, z, 300., 5 - r, 0.6, false) * 35. + 4.;
            let alt = f.alt.fractal(x, z, 300., 5 - r, 0.6, false) * 20. + 4.;
            let select = f.select.fractal(x, z, 250., 6 - r, 0.6, false) * 16. - 8.;
            let blend = ((select + 8.) / 16.).clamp(0., 1.);
            let terrain = lerp(base * persist, alt * persist, blend) * terrain_mood;
            let mut h = continental_height(c) + terrain * coast - path.depth * coast;
            let short = 3u8.saturating_sub(r).max(1);
            if controls.drama > 0.001 && c > 0.58 {
                let peaks = f.peaks.fractal(x, z, 300., 5 - r, 0.5, true);
                let mask = smoothstep(0.56, 0.76, c)
                    * smoothstep(0.50, 0.82, peaks)
                    * (1. - smoothstep(0.32, 0.72, erosion));
                let lift = mask * ((f.lift.sample(x, z, 340., short) + 1.) * 0.5) * 78.;
                h += lift / (1. + lift / 140.) * mood * controls.drama;
                h += ridge * 34. * mood * controls.drama;
            }
            let land = smoothstep(0.44, 0.58, c);
            let weight = land.max(coast * (1. - land) * 0.45);
            let hills =
                (1. - smoothstep(0.5, 0.75, erosion)) * weight * coast * (1. - path.suppression);
            let atten = 1. - smoothstep(0.3, 0.85, ((h - 64.) / 80.).clamp(0., 1.));
            h += f.detail.sample(x, z, 32., short)
                * 6.
                * (1. - 0.25 * r as f32)
                * atten
                * hills
                * mood;
            if let Some(t) = modifier {
                h = t.apply(h);
            }
            if h > 144. {
                h = 144. + 80. * (1. - (-(h - 144.) / 80.).exp());
            }
            if controls.river > 0.001 && river > 0.001 && c > 0.44 && h > 60. {
                h = lerp(h, 60., smoothstep(0., 1., river) * controls.river);
            }
            h
        };
        let temperature =
            (temperature - ((height - self.sea() as f32).max(0.) / 512.) * 0.25).clamp(0., 1.);
        Sample {
            height: height as i32,
            raw_height: height,
            continentalness: c,
            erosion,
            river,
            temperature,
            humidity,
            ridge,
            ocean: self.options.water && c < 0.37,
        }
    }
}

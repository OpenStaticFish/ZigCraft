//! Original Craftination foley. Synthesize once when opening SDL, then share
//! immutable PCM between voices. No recordings, external assets or tick-time I/O.
use super::{Category, Mixer, Play, Sound, VoiceId};
use glam::{Vec2, Vec3};
use std::f32::consts::TAU;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Material {
    Earth,
    Stone,
    Wood,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cue {
    Step(Material),
    Land(Material),
    Break(Material, Vec3),
    Place(Material, Vec3),
    Pour(Vec3),
    EnterWater,
    ExitWater,
    Confirm,
    Back,
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Ambience {
    pub wind: f32,
    pub shore: f32,
    pub weather: f32,
}

pub(super) struct Bank {
    steps: [Sound; 3],
    breaks: [Sound; 3],
    placements: [Sound; 3],
    splash: Sound,
    click: Sound,
    beds: [Sound; 3],
}

impl Bank {
    pub(super) fn new() -> Self {
        let materials = [Material::Earth, Material::Stone, Material::Wood];
        Self {
            steps: materials.map(|m| contact(m, 0.17, &[(0., 0.8), (0.045, 0.44)])),
            breaks: materials.map(|m| {
                contact(
                    m,
                    0.29,
                    &[(0., 1.), (0.032, 0.7), (0.085, 0.5), (0.14, 0.3)],
                )
            }),
            placements: materials.map(|m| contact(m, 0.15, &[(0., 1.)])),
            splash: splash(),
            click: one_shot(0.056, |t, noise| {
                ((TAU * (740. + 1900. * t) * t).sin() + 0.23 * noise) * (-94. * t).exp()
            }),
            beds: [
                bed(11, 0.034, 0.004, 2.),
                bed(7, 0.28, 0.026, 3.),
                bed(13, 0.7, 0.14, 5.),
            ],
        }
    }

    pub(super) fn trigger(&self, mixer: &mut Mixer, cue: Cue) {
        if mixer.volume[Category::Master as usize] * mixer.volume[Category::Effects as usize] == 0.
        {
            return;
        }
        use Cue::*;
        let (sound, volume, pitch, position) = match cue {
            Step(m) => (&self.steps[m as usize], 0.32, 1., None),
            Land(m) => (&self.steps[m as usize], 0.58, 0.76, None),
            Break(m, p) => (&self.breaks[m as usize], 0.7, 1.09, Some(p)),
            Place(m, p) => (&self.placements[m as usize], 0.62, 0.88, Some(p)),
            Pour(p) => (&self.splash, 0.55, 1.12, Some(p)),
            EnterWater => (&self.splash, 0.64, 0.86, None),
            ExitWater => (&self.splash, 0.38, 1.36, None),
            Confirm => (&self.click, 0.11, 1., None),
            Back => (&self.click, 0.09, 0.68, None),
        };
        let variation = if matches!(cue, Confirm | Back) {
            1.
        } else {
            [1., 0.95, 1.04, 0.98, 1.06, 0.93, 1.02][(mixer.next_id % 7) as usize]
        };
        let pitch = pitch * variation;
        if position.is_some() {
            tracing::debug!(?cue, pitch, "block impact");
        }
        mixer.play(
            sound,
            Play {
                position,
                volume,
                pitch,
                max_distance: 24.,
                ..Default::default()
            },
        );
    }

    pub(super) fn blend(
        &self,
        mixer: &mut Mixer,
        ids: &mut [Option<VoiceId>; 3],
        levels: Ambience,
    ) {
        if mixer.volume[Category::Master as usize] * mixer.volume[Category::Ambient as usize] == 0.
        {
            return;
        }
        let targets = [
            levels.wind * 0.32,
            levels.shore * 0.23,
            levels.weather * 0.16,
        ];
        for ((bed, id), target) in self.beds.iter().zip(ids).zip(targets) {
            mixer.layer(id, bed, target);
        }
    }
}

fn noise(seed: &mut u32) -> f32 {
    *seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
    (*seed as i32) as f32 / i32::MAX as f32
}

fn one_shot(seconds: f32, mut sample: impl FnMut(f32, f32) -> f32) -> Sound {
    const RATE: u32 = 24_000;
    let mut seed = 37;
    let mut peak = 0.001_f32;
    let mut frames: Vec<_> = (0..(seconds * RATE as f32) as usize)
        .map(|i| {
            let t = i as f32 / RATE as f32;
            let s =
                sample(t, noise(&mut seed)) * (t * 1200.).min(1.) * ((seconds - t) * 80.).min(1.);
            peak = peak.max(s.abs());
            Vec2::splat(s)
        })
        .collect();
    for frame in &mut frames {
        *frame /= peak;
    }
    Sound {
        frames: frames.into(),
        rate: RATE,
    }
}

// A heel/toe pair, a scatter of fragments, or a single compact knock.
fn contact(material: Material, seconds: f32, hits: &[(f32, f32)]) -> Sound {
    let mut low = 0.;
    one_shot(seconds, |t, noise| {
        low += (noise - low) * 0.18;
        let mut value = 0.;
        for &(start, weight) in hits {
            let age = t - start;
            if age < 0. {
                break;
            }
            let phase = TAU * age * weight.sqrt();
            let thud = (phase * (115. - age * 320.)).sin() * (-48. * age).exp();
            let texture = match material {
                Material::Earth => (low * 2.6 + noise * 0.21) * (-24. * age).exp(),
                Material::Stone => {
                    (noise * 1.4 + (phase * 1720.).sin() * 0.45) * (-104. * age).exp()
                        + low * (-32. * age).exp()
                }
                Material::Wood => {
                    ((phase * 320.).sin() + 0.5 * (phase * 737.).sin() + low) * (-42. * age).exp()
                }
            };
            value += weight * (thud * 0.6 + texture);
        }
        value
    })
}

fn splash() -> Sound {
    let mut low = 0.;
    one_shot(0.44, |t, noise| {
        low += (noise - low) * (0.07 + t);
        let bubbles = (TAU * (170. + t * 560.) * t).sin() * (TAU * 9. * t).sin();
        (low + 0.17 * bubbles) * (t * 34.).min(1.) * (-8. * t).exp()
    })
}

// Independent stereo bands: low gusts, rolling surf and fine weather hiss.
// Overlap the filter run-in with the final half second for a continuous wrap.
fn bed(seconds: u32, high: f32, low: f32, waves: f32) -> Sound {
    const RATE: u32 = 16_000;
    let len = (RATE * seconds) as usize;
    let overlap = RATE as usize / 2;
    let mut seed = seconds;
    let (mut fast, mut slow) = (Vec2::ZERO, Vec2::ZERO);
    let mut frames = Vec::with_capacity(len);
    for i in 0..len + overlap {
        let white = Vec2::new(noise(&mut seed), noise(&mut seed));
        fast += (white - fast) * high;
        slow += (fast - slow) * low;
        let phase = TAU * i as f32 / len as f32;
        let swell = 0.63 + 0.26 * (phase * waves + phase.sin()).sin() + 0.11 * phase.cos();
        let sample = (fast - slow) * swell;
        if i < len {
            frames.push(sample);
        } else {
            let j = i - len;
            frames[j] = sample.lerp(frames[j], j as f32 / overlap as f32);
        }
    }
    Sound {
        frames: frames.into(),
        rate: RATE,
    }
}

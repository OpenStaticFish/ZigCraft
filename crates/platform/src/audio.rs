//! A small bounded stereo mixer. SDL owns the output queue and copies samples
//! on submission. Voices never borrow device memory or the game session.
use anyhow::{Result, ensure};
use glam::{Vec2, Vec3};
use sdl3::audio::{AudioDevice, AudioFormat, AudioSpec, AudioStreamOwner};
use std::sync::Arc;

const SAMPLE_RATE: u32 = 48_000;
const MAX_VOICES: usize = 64;
const QUEUE_FRAMES: usize = 2400;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    Master,
    Music,
    Effects,
    Ambient,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pcm {
    Unsigned8,
    Signed16,
    Float32,
}

#[derive(Clone)]
pub struct Sound {
    frames: Arc<[Vec2]>,
    rate: u32,
}

impl Sound {
    pub fn decode(bytes: &[u8], format: Pcm, channels: u8, rate: u32) -> Result<Self> {
        ensure!(
            (1..=2).contains(&channels) && (1..=384_000).contains(&rate),
            "invalid audio stream"
        );
        let width = match format {
            Pcm::Unsigned8 => 1,
            Pcm::Signed16 => 2,
            Pcm::Float32 => 4,
        };
        let stride = width * usize::from(channels);
        ensure!(
            !bytes.is_empty() && bytes.len().is_multiple_of(stride),
            "incomplete PCM frame"
        );
        let decode = |sample: &[u8]| match format {
            Pcm::Unsigned8 => (f32::from(sample[0]) - 128.) / 128.,
            Pcm::Signed16 => f32::from(i16::from_le_bytes([sample[0], sample[1]])) / 32768.,
            Pcm::Float32 => f32::from_le_bytes([sample[0], sample[1], sample[2], sample[3]]),
        };
        let mut frames = Vec::with_capacity(bytes.len() / stride);
        for chunk in bytes.chunks_exact(stride) {
            let frame = Vec2::new(decode(chunk), decode(&chunk[stride - width..]));
            ensure!(frame.is_finite(), "nonfinite PCM data");
            frames.push(frame);
        }
        Ok(Self {
            frames: frames.into(),
            rate,
        })
    }

    pub fn test_tone() -> Self {
        const RATE: u32 = 44_100;
        let frames = (0..RATE)
            .map(|i| {
                let phase = i as f32 * 440. * std::f32::consts::TAU / RATE as f32;
                Vec2::splat(phase.sin() * (16000. / 32768.))
            })
            .collect();
        Self { frames, rate: RATE }
    }

    /// A short filtered noise impulse, independent of texture or sound packs.
    pub fn impact() -> Self {
        let mut seed: u32 = 3;
        let mut previous = 0.;
        let frames = (0..4800)
            .map(|i| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let noise = (seed as i32) as f32 / i32::MAX as f32;
                previous = previous * 0.8 + noise * 0.2;
                Vec2::splat(previous * (1. - i as f32 / 4800.).powi(4))
            })
            .collect();
        Self {
            frames,
            rate: SAMPLE_RATE,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Play {
    pub volume: f32,
    pub pitch: f32,
    pub looping: bool,
    pub category: Category,
    pub position: Option<Vec3>,
    pub min_distance: f32,
    pub max_distance: f32,
}
impl Default for Play {
    fn default() -> Self {
        Self {
            volume: 1.,
            pitch: 1.,
            looping: false,
            category: Category::Effects,
            position: None,
            min_distance: 1.,
            max_distance: 50.,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VoiceId(u64);

struct Voice {
    id: VoiceId,
    sound: Sound,
    params: Play,
    cursor: f64,
}

pub struct Mixer {
    voices: Vec<Voice>,
    next_id: u64,
    position: Vec3,
    right: Vec3,
    volume: [f32; 4],
}
impl Default for Mixer {
    fn default() -> Self {
        Self {
            voices: Vec::with_capacity(MAX_VOICES),
            next_id: 0,
            position: Vec3::ZERO,
            right: Vec3::X,
            volume: [1., 0.5, 1., 1.],
        }
    }
}
impl Mixer {
    pub fn set_volume(&mut self, category: Category, level: f32) {
        if level.is_finite() {
            self.volume[category as usize] = level.clamp(0., 1.);
        }
    }
    pub fn listen(&mut self, position: Vec3, forward: Vec3, up: Vec3) {
        if position.is_finite() {
            self.position = position;
        }
        if let Some(right) = forward.cross(up).try_normalize() {
            self.right = right;
        }
    }
    pub fn play(&mut self, sound: &Sound, mut params: Play) -> Option<VoiceId> {
        if self.voices.len() >= MAX_VOICES
            || !params.volume.is_finite()
            || !params.pitch.is_finite()
            || params.pitch <= 0.
            || params.position.is_some_and(|p| !p.is_finite())
            || !params.min_distance.is_finite()
            || !params.max_distance.is_finite()
        {
            return None;
        }
        params.volume = params.volume.clamp(0., 1.);
        self.next_id = self.next_id.wrapping_add(1);
        let id = VoiceId(self.next_id);
        self.voices.push(Voice {
            id,
            sound: sound.clone(),
            params,
            cursor: 0.,
        });
        Some(id)
    }
    pub fn stop(&mut self, id: VoiceId) {
        self.voices.retain(|v| v.id != id);
    }
    pub fn stop_all(&mut self) {
        self.voices.clear();
    }
    pub fn active(&self) -> usize {
        self.voices.len()
    }

    pub fn mix(&mut self, output: &mut [f32]) {
        output.fill(0.);
        for voice in &mut self.voices {
            let p = voice.params;
            let mut gain = Vec2::splat(self.volume[0] * p.volume);
            if p.category != Category::Master {
                gain *= self.volume[p.category as usize];
            }
            if let Some(source) = p.position {
                let delta = source - self.position;
                let distance = delta.length();
                let range = (p.max_distance - p.min_distance).max(0.1);
                let atten = (1. - ((distance - p.min_distance) / range).clamp(0., 1.)).powi(2);
                let pan = delta.normalize_or_zero().dot(self.right).clamp(-1., 1.);
                gain *= Vec2::new(1. - pan.max(0.), 1. + pan.min(0.)) * atten;
            }
            let input = &voice.sound.frames;
            let step = f64::from(p.pitch) * f64::from(voice.sound.rate) / f64::from(SAMPLE_RATE);
            for stereo in output.as_chunks_mut::<2>().0 {
                if voice.cursor >= input.len() as f64 {
                    if !p.looping {
                        break;
                    }
                    voice.cursor %= input.len() as f64;
                }
                let i = voice.cursor as usize;
                let next = if i + 1 < input.len() {
                    i + 1
                } else if p.looping {
                    0
                } else {
                    i
                };
                let frame = input[i].lerp(input[next], voice.cursor.fract() as f32) * gain;
                stereo[0] += frame.x;
                stereo[1] += frame.y;
                voice.cursor += step;
            }
        }
        self.voices
            .retain(|v| v.params.looping || v.cursor < v.sound.frames.len() as f64);
        for sample in output {
            *sample = sample.clamp(-1., 1.);
        }
    }
}

// Field order is deliberate. SDL must unbind and destroy the stream before
// closing the one playback device associated with this mixer.
struct Output {
    stream: AudioStreamOwner,
    _device: AudioDevice,
}

pub struct Audio {
    output: Option<Output>,
    pub mixer: Mixer,
    buffer: Box<[f32]>,
    impact: Sound,
}

impl Audio {
    pub fn new(sdl: &sdl3::Sdl, enabled: bool) -> Self {
        let output = if enabled {
            open(sdl)
                .map_err(|e| tracing::warn!("audio disabled: {e:#}"))
                .ok()
        } else {
            None
        };
        Self {
            output,
            mixer: Mixer::default(),
            buffer: vec![0.; QUEUE_FRAMES * 2].into_boxed_slice(),
            impact: Sound::impact(),
        }
    }
    pub fn enabled(&self) -> bool {
        self.output.is_some()
    }
    pub fn impact(&mut self, position: Vec3, pitch: f32) {
        if self.enabled() {
            self.mixer.play(
                &self.impact,
                Play {
                    position: Some(position),
                    pitch,
                    ..Default::default()
                },
            );
        }
    }
    pub fn stop_all(&mut self) {
        self.mixer.stop_all();
        if let Some(output) = &self.output {
            let _ = output.stream.clear();
        }
    }
    pub fn update(&mut self) {
        if self.mixer.active() == 0 {
            return;
        }
        if let Err(e) = self.refill() {
            tracing::warn!("disabling audio after playback error: {e:#}");
            self.output = None;
            self.mixer.stop_all();
        }
    }
    fn refill(&mut self) -> Result<()> {
        let Some(output) = &self.output else {
            self.mixer.stop_all();
            return Ok(());
        };
        let stream = &output.stream;
        let queued_frames = stream.queued_bytes()?.max(0) as usize / 8;
        let samples = QUEUE_FRAMES.saturating_sub(queued_frames) * 2;
        if samples > 0 {
            let slice = &mut self.buffer[..samples];
            self.mixer.mix(slice);
            stream.put_data_f32(slice)?;
        }
        Ok(())
    }
}
fn open(sdl: &sdl3::Sdl) -> Result<Output> {
    let spec = AudioSpec {
        freq: Some(SAMPLE_RATE as i32),
        channels: Some(2),
        format: Some(AudioFormat::f32_sys()),
    };
    let audio = sdl.audio()?;
    let device = audio.open_playback_device(&spec)?;
    let stream = audio.new_playback_stream(&spec, None)?;
    device.bind_stream(&stream)?;
    stream.resume()?;
    Ok(Output {
        stream,
        _device: device,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> Sound {
        Sound::decode(&[192], Pcm::Unsigned8, 1, SAMPLE_RATE).unwrap()
    }
    #[test]
    fn stereo_balance_distance_and_moving_listener() {
        let mut mixer = Mixer::default();
        let mut samples = [0.; 4];
        mixer.play(
            &sample(),
            Play {
                position: Some(Vec3::X),
                looping: true,
                ..Default::default()
            },
        );
        mixer.mix(&mut samples);
        assert_eq!(samples, [0., 0.5, 0., 0.5]);
        mixer.listen(Vec3::X * 2., -Vec3::Z, Vec3::Y);
        mixer.mix(&mut samples);
        assert_eq!(samples, [0.5, 0., 0.5, 0.]);
        mixer.listen(Vec3::X * 52., -Vec3::Z, Vec3::Y);
        mixer.mix(&mut samples);
        assert_eq!(samples, [0.; 4]);
    }
    #[test]
    fn stale_handle_pcm_formats_and_pitch() {
        let mut mixer = Mixer::default();
        let mut buf = [0.; 4];
        let old = mixer.play(&sample(), Play::default()).unwrap();
        mixer.mix(&mut buf);
        assert_eq!(buf, [0.5, 0.5, 0., 0.]);
        let stereo = Sound::decode(&[0, 64, 0, 192], Pcm::Signed16, 2, 24000).unwrap();
        mixer.play(
            &stereo,
            Play {
                pitch: 2.,
                ..Default::default()
            },
        );
        mixer.stop(old);
        mixer.mix(&mut buf);
        assert_eq!(buf, [0.5, -0.5, 0., 0.]);
        assert_eq!(mixer.active(), 0);
        assert!(Sound::decode(&[0], Pcm::Signed16, 2, 48000).is_err());
        assert!(Sound::decode(&f32::NAN.to_le_bytes(), Pcm::Float32, 1, 48000).is_err());
    }
    #[test]
    fn bounded_voices_and_channel_gain() {
        let mut mixer = Mixer::default();
        let mut out = [0.; 2];
        for _ in 0..MAX_VOICES {
            assert!(mixer.play(&sample(), Play::default()).is_some());
        }
        assert!(mixer.play(&sample(), Play::default()).is_none());
        mixer.set_volume(Category::Effects, 0.5);
        mixer.set_volume(Category::Master, 0.03125);
        mixer.mix(&mut out);
        assert_eq!(out, [0.5; 2]);
        assert_eq!(mixer.active(), 0);
    }
}

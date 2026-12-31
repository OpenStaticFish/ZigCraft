//! A small bounded stereo mixer. SDL owns the output queue and copies samples
//! on submission. Voices never borrow device memory or the game session.
use anyhow::{Context, Result, ensure};
use glam::{Vec2, Vec3};
use sdl3::audio::{AudioDevice, AudioFormat, AudioSpec, AudioStreamOwner};
use std::sync::Arc;

mod effects;
pub use effects::{Ambience, Cue, Material};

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
    level: f32,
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
    pub fn play(&mut self, sound: &Sound, params: Play) -> Option<VoiceId> {
        self.start(sound, params, false)
    }
    fn start(&mut self, sound: &Sound, mut params: Play, fade_in: bool) -> Option<VoiceId> {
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
            level: if fade_in { 0. } else { params.volume },
            cursor: 0.,
        });
        Some(id)
    }
    pub fn stop(&mut self, id: VoiceId) {
        self.voices.retain(|v| v.id != id);
    }
    fn layer(&mut self, id: &mut Option<VoiceId>, bed: &Sound, target: f32) {
        if !target.is_finite() {
            return;
        }
        let volume = target.clamp(0., 1.);
        if let Some(voice) = self.voices.iter_mut().find(|v| Some(v.id) == *id) {
            voice.params.volume = volume;
        } else {
            *id = self.start(
                bed,
                Play {
                    looping: true,
                    category: Category::Ambient,
                    volume,
                    ..Default::default()
                },
                true,
            );
        }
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
            let mut gain = Vec2::splat(self.volume[0]);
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
                // Slew changing layer levels in sample time, independent of display FPS.
                const SLEW: f32 = 0.6 / SAMPLE_RATE as f32;
                voice.level += (p.volume - voice.level).clamp(-SLEW, SLEW);
                let frame =
                    input[i].lerp(input[next], voice.cursor.fract() as f32) * gain * voice.level;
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
    device: AudioDevice,
    driver: &'static str,
    effects: effects::Bank,
    layers: [Option<VoiceId>; 3],
}

pub struct Audio {
    output: Option<Output>,
    pub mixer: Mixer,
    buffer: Box<[f32]>,
}

impl Audio {
    pub fn new(sdl: &sdl3::Sdl, enabled: bool) -> Self {
        let output = if enabled {
            open(sdl)
                .map_err(|e| {
                    tracing::warn!(
                        "audio disabled: {e:#}; check the system default output and restart"
                    )
                })
                .ok()
        } else {
            None
        };
        Self {
            output,
            mixer: Mixer::default(),
            buffer: vec![0.; QUEUE_FRAMES * 2].into_boxed_slice(),
        }
    }
    pub fn enabled(&self) -> bool {
        self.output.is_some()
    }
    pub fn cue(&mut self, cue: Cue) {
        if let Some(output) = &self.output {
            output.effects.trigger(&mut self.mixer, cue);
        }
    }
    pub fn ambience(&mut self, levels: Ambience) {
        if let Some(output) = &mut self.output {
            output
                .effects
                .blend(&mut self.mixer, &mut output.layers, levels);
        }
    }
    pub fn set_volume(&mut self, category: Category, level: f32) {
        let old = self.mixer.volume[category as usize];
        self.mixer.set_volume(category, level);
        if old > 0. && level <= 0. {
            // Queued PCM already includes the old gain. Discard muted tails
            // so even a rapid unmute cannot resurrect them.
            self.mixer
                .voices
                .retain(|v| category != Category::Master && v.params.category != category);
            if matches!(category, Category::Master | Category::Ambient)
                && let Some(output) = &mut self.output
            {
                output.layers.fill(None);
            }
            self.clear_queue();
        }
    }
    pub fn stop_all(&mut self) {
        self.mixer.stop_all();
        if let Some(output) = &mut self.output {
            output.layers.fill(None);
        }
        self.clear_queue();
    }
    fn clear_queue(&mut self) {
        if let Some(output) = &self.output
            && let Err(error) = output.stream.clear()
        {
            self.disable(anyhow::Error::new(error).context("SDL_ClearAudioStream"));
        }
    }
    pub(crate) fn device_removed(&mut self, id: u32) {
        // SDL can migrate the logical default to a different physical device.
        // Only loss of our own logical playback device is terminal.
        if self
            .output
            .as_ref()
            .is_some_and(|o| o.device.id().id().0 == id)
        {
            self.disable(anyhow::anyhow!("SDL playback device {id} removed"));
        }
    }
    fn disable(&mut self, error: anyhow::Error) {
        if let Some(output) = self.output.take() {
            tracing::warn!(
                driver = output.driver,
                "audio disabled: {error:#}; check the system default output and restart"
            );
            self.mixer.stop_all();
        }
    }
    pub fn update(&mut self) {
        if self.mixer.active() == 0 {
            return;
        }
        if let Err(e) = self.refill() {
            self.disable(e);
        }
    }
    fn refill(&mut self) -> Result<()> {
        let Some(output) = &self.output else {
            self.mixer.stop_all();
            return Ok(());
        };
        let stream = &output.stream;
        ensure!(stream.device_id().is_some(), "SDL playback stream detached");
        Self::fill_stream(stream, &mut self.mixer, &mut self.buffer)
    }
    fn fill_stream(stream: &AudioStreamOwner, mixer: &mut Mixer, buffer: &mut [f32]) -> Result<()> {
        let queued_frames = stream.queued_bytes().context("SDL_GetAudioStreamQueued")? as usize
            / size_of::<[f32; 2]>();
        let samples = QUEUE_FRAMES.saturating_sub(queued_frames) * 2;
        if samples > 0 {
            let slice = &mut buffer[..samples];
            mixer.mix(slice);
            stream
                .put_data_f32(slice)
                .context("SDL_PutAudioStreamData")?;
            // Sparse one-shots may have no next refill to release a resampler tail.
            if mixer.active() == 0 {
                stream.flush().context("SDL_FlushAudioStream")?;
            }
            tracing::debug!(
                queued_frames,
                submitted_frames = samples / 2,
                "SDL playback"
            );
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
    let audio = sdl.audio().with_context(|| {
        let driver = sdl3::hint::get("SDL_AUDIO_DRIVER").unwrap_or_else(|| "auto".into());
        format!("initialize SDL audio (driver={driver})")
    })?;
    let driver = audio.current_audio_driver();
    let device = audio
        .open_playback_device(&spec)
        .with_context(|| format!("SDL_OpenAudioDevice (driver={driver})"))?;
    let stream = audio
        .new_playback_stream(&spec, None)
        .with_context(|| format!("SDL_CreateAudioStream (driver={driver})"))?;
    device
        .bind_stream(&stream)
        .with_context(|| format!("SDL_BindAudioStream (driver={driver})"))?;
    stream
        .resume()
        .with_context(|| format!("SDL_ResumeAudioStreamDevice (driver={driver})"))?;
    tracing::info!(driver, device = ?stream.device_name(), "SDL default audio output");
    Ok(Output {
        stream,
        device,
        driver,
        effects: effects::Bank::new(),
        layers: [None; 3],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nearby_edits_respect_levels_and_mute() {
        let bank = effects::Bank::new();
        let eye = Vec3::new(300., 80., -400.);
        let source = eye - Vec3::Z * 4.;
        for cue in [
            Cue::Break(Material::Stone, source),
            Cue::Place(Material::Wood, source),
        ] {
            let peak = |master, effects| {
                let mut mixer = Mixer::default();
                mixer.listen(eye, -Vec3::Z, Vec3::Y);
                mixer.set_volume(Category::Master, master);
                mixer.set_volume(Category::Effects, effects);
                bank.trigger(&mut mixer, cue);
                let mut samples = vec![0.; 32000];
                mixer.mix(&mut samples);
                assert_eq!(mixer.active(), 0);
                samples.iter().map(|s| s.abs()).fold(0., f32::max)
            };
            let default = peak(0.8, 0.8);
            eprintln!("{cue:?} peak {default:.4}");
            assert!(default > 0.1);
            assert_eq!(peak(0.4, 0.8), default / 2.);
            assert_eq!(peak(0.8, 0.), 0.);
            assert_eq!(peak(0., 0.8), 0.);
        }
    }

    #[test]
    fn foley_varies_per_material_and_hit_while_ui_stays_centered() {
        let bank = effects::Bank::new();
        let render = |cue| {
            let mut mixer = Mixer::default();
            let mut samples = vec![0.; 60000];
            bank.trigger(&mut mixer, cue);
            assert_eq!(mixer.active(), 1);
            mixer.mix(&mut samples);
            assert_eq!(mixer.active(), 0);
            assert!(samples.iter().any(|s| s.abs() > 0.05));
            samples
        };
        let mut steps = Vec::new();
        for m in [Material::Earth, Material::Stone, Material::Wood] {
            let step = render(Cue::Step(m));
            assert!(!steps.contains(&step));
            assert_ne!(step, render(Cue::Land(m)));
            steps.push(step);
            let cue = Cue::Break(m, Vec3::X);
            let first = render(cue);
            assert!(first.iter().step_by(2).all(|s| *s == 0.));
            assert_ne!(first, render(Cue::Place(m, Vec3::X)));
            let mut mixer = Mixer::default();
            bank.trigger(&mut mixer, cue);
            mixer.stop_all();
            bank.trigger(&mut mixer, cue);
            let mut second = vec![0.; first.len()];
            mixer.mix(&mut second);
            assert_ne!(first, second);
        }
        assert_ne!(render(Cue::EnterWater), render(Cue::ExitWater));
        let confirm = render(Cue::Confirm);
        assert_ne!(confirm, render(Cue::Back));
        assert!(
            confirm
                .as_chunks::<2>()
                .0
                .iter()
                .all(|s| s[0] == s[1] && s[0].abs() < 0.12)
        );
    }

    #[test]
    fn beds_slew_without_retriggering_or_crowding_out_effects() {
        let bank = effects::Bank::new();
        let mut mixer = Mixer::default();
        let mut ids = [None; 3];
        let dry = Ambience {
            wind: 1.,
            ..Default::default()
        };
        let wet = Ambience {
            wind: 0.,
            shore: 1.,
            weather: 1.,
        };
        let mut samples = [0.; 4800];
        bank.blend(&mut mixer, &mut ids, dry);
        let original = ids;
        for _ in 0..20 {
            mixer.mix(&mut samples);
            bank.blend(&mut mixer, &mut ids, dry);
        }
        let rms = |buf: &[f32]| (buf.iter().map(|v| v * v).sum::<f32>() / buf.len() as f32).sqrt();
        let wind = rms(&samples);
        assert!(wind > 0.001);
        bank.blend(&mut mixer, &mut ids, wet);
        mixer.mix(&mut samples);
        assert!(mixer.voices[0].level > 0. && mixer.voices[1].level > 0.);
        for _ in 0..280 {
            bank.blend(&mut mixer, &mut ids, wet);
            mixer.mix(&mut samples);
            assert!(samples.iter().all(|v| v.is_finite() && v.abs() < 1.));
        }
        assert_eq!(ids, original);
        assert_eq!(mixer.voices[0].level, 0.);
        assert!(mixer.voices[1].cursor > 1000.);
        eprintln!("RMS wind {wind:.4}, shore + weather {:.4}", rms(&samples));
        assert!(rms(&samples) > 0.001);
        mixer.set_volume(Category::Ambient, 0.);
        mixer.mix(&mut samples);
        assert_eq!(samples, [0.; 4800]);
        for _ in 0..MAX_VOICES {
            bank.trigger(&mut mixer, Cue::Confirm);
        }
        assert_eq!(mixer.active(), MAX_VOICES);
        mixer.mix(&mut samples);
        mixer.mix(&mut samples);
        assert_eq!(mixer.active(), 3);
    }

    fn check_resampler_tail(sdl: &sdl3::Sdl) -> Result<()> {
        let input = AudioSpec {
            freq: Some(SAMPLE_RATE as i32),
            channels: Some(2),
            format: Some(AudioFormat::f32_sys()),
        };
        let output = AudioSpec {
            freq: Some(24_000),
            ..input.clone()
        };
        let mut stream = sdl.audio()?.new_playback_stream(&input, Some(&output))?;
        let mut mixer = Mixer::default();
        let sound = Sound::decode(&[192; QUEUE_FRAMES], Pcm::Unsigned8, 1, SAMPLE_RATE)?;
        mixer.play(&sound, Play::default());
        Audio::fill_stream(&stream, &mut mixer, &mut [0.; QUEUE_FRAMES * 2])?;
        // Half as many frames, two channels. Without a flush SDL holds back
        // the final samples for interpolation until more input arrives.
        let mut converted = [0.; QUEUE_FRAMES];
        assert_eq!(stream.read_f32_samples(&mut converted)?, converted.len());
        assert!(converted[QUEUE_FRAMES - 1] > 0.1);
        Ok(())
    }

    #[test]
    fn resampler_tail_queue_reset_and_output_loss() -> Result<()> {
        use sdl3::hint::{Hint, set_with_priority};
        assert!(set_with_priority(
            "SDL_AUDIO_DRIVER",
            "dummy",
            &Hint::Override
        ));
        let sdl = sdl3::init()?;
        check_resampler_tail(&sdl)?;
        let mut audio = Audio::new(&sdl, true);
        let output = audio.output.as_ref().unwrap();
        let id = output.device.id().id().0;
        output.stream.pause()?;
        audio.device_removed(id + 1);
        audio.mixer.set_volume(Category::Effects, 0.4);
        let beds = Ambience {
            wind: 1.,
            ..Default::default()
        };
        for cue in [
            Cue::Break(Material::Stone, Vec3::ZERO),
            Cue::Place(Material::Earth, Vec3::ZERO),
        ] {
            audio.ambience(beds);
            audio.cue(cue);
            assert_eq!(audio.mixer.active(), 4);
            audio.update();
            let stream = &audio.output.as_ref().unwrap().stream;
            assert_eq!(
                stream.queued_bytes()? as usize,
                QUEUE_FRAMES * size_of::<[f32; 2]>()
            );
            audio.stop_all();
            assert_eq!(audio.output.as_ref().unwrap().stream.queued_bytes()?, 0);
            assert_eq!(audio.mixer.volume[Category::Effects as usize], 0.4);
        }
        audio.ambience(beds);
        audio.cue(Cue::EnterWater);
        audio.update();
        audio.set_volume(Category::Ambient, 0.);
        assert_eq!(audio.output.as_ref().unwrap().stream.queued_bytes()?, 0);
        assert_eq!(audio.mixer.active(), 1);
        audio.set_volume(Category::Master, 0.);
        audio.ambience(beds);
        audio.cue(Cue::Confirm);
        audio.set_volume(Category::Master, 1.);
        assert_eq!(audio.mixer.active(), 0);
        audio.set_volume(Category::Ambient, 1.);
        audio.ambience(beds);
        assert_eq!(audio.mixer.active(), 3);
        audio.device_removed(id);
        assert!(!audio.enabled());
        assert_eq!(audio.mixer.active(), 0);

        let mut audio = Audio::new(&sdl, true);
        // An unbound SDL stream still accepts data, but nothing consumes it.
        let output = audio.output.as_mut().unwrap();
        let spec = output.stream.get_format()?.0.unwrap();
        output.stream = sdl.audio()?.new_playback_stream(&spec, None)?;
        audio.ambience(beds);
        audio.update();
        assert!(!audio.enabled());
        assert_eq!(audio.mixer.active(), 0);
        audio.cue(Cue::Confirm);
        audio.ambience(beds);
        audio.update();
        assert_eq!(audio.mixer.active(), 0);
        Ok(())
    }

    #[test]
    #[ignore = "plays block edits on the desktop default device; run alone with --ignored"]
    fn listen_on_default_output() -> Result<()> {
        let sdl = sdl3::init()?;
        let mut audio = Audio::new(&sdl, true);
        let output = audio
            .output
            .as_ref()
            .context("default output unavailable")?;
        eprintln!("{}: {:?}", output.driver, output.stream.device_name());
        assert!(!matches!(output.driver, "dummy" | "disk"));
        audio.mixer.listen(Vec3::ZERO, -Vec3::Z, Vec3::Y);
        audio.mixer.set_volume(Category::Master, 0.8);
        audio.mixer.set_volume(Category::Effects, 0.8);
        for _ in 0..2 {
            let pos = -Vec3::Z * 4.;
            for cue in [
                Cue::Place(Material::Wood, pos),
                Cue::Break(Material::Wood, pos),
            ] {
                audio.cue(cue);
                for _ in 0..30 {
                    audio.update();
                    std::thread::sleep(std::time::Duration::from_millis(16));
                }
                assert_eq!(audio.mixer.active(), 0);
                let stream = &audio.output.as_ref().context("output lost")?.stream;
                assert_eq!(stream.queued_bytes()?, 0);
            }
            audio.stop_all();
        }
        Ok(())
    }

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

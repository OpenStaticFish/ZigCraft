//! This test has its own process, so its SDL driver selection cannot
//! interfere with other tests or open a physical audio output.
use glam::Vec3;
use sdl3::hint::{Hint, set_with_priority};
use zc_platform::audio::{Audio, Cue, Material};

#[test]
fn missing_device_falls_back_and_dummy_output_can_reopen() -> anyhow::Result<()> {
    let sdl = sdl3::init()?;
    for (driver, requested, enabled) in [
        ("craftination-unavailable", true, false),
        ("dummy", false, false),
        ("dummy", true, true),
        ("dummy", true, true),
        ("craftination-unavailable", true, false),
    ] {
        assert!(set_with_priority(
            "SDL_AUDIO_DRIVER",
            driver,
            &Hint::Override
        ));
        let mut audio = Audio::new(&sdl, requested);
        assert_eq!(audio.enabled(), enabled, "driver {driver}");
        audio.cue(Cue::Place(Material::Wood, Vec3::ZERO));
        assert_eq!(audio.mixer.active(), usize::from(enabled));
        audio.update();
        assert_eq!(audio.enabled(), enabled);
        audio.stop_all();
        assert_eq!(audio.mixer.active(), 0);
    }
    Ok(())
}

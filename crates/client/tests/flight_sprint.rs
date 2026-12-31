use glam::Vec3;
use zc_assets::Assets;
use zc_client::{
    Paths, Play, Presets, Settings,
    bindings::{Action, Bindings},
    interface::Interface,
    menu::{Menu, Screen},
};
use zc_game::TICK;
use zc_platform::{ButtonId, InputEvent, PadButton, Platform};
use zc_renderer::{Renderer, recording::Recorder};
use zc_world::WorldConfig;

#[test]
fn flight_sprint_follows_held_bindings_across_interruptions() -> anyhow::Result<()> {
    let config = WorldConfig {
        seed: 12345,
        workers: 1,
        render_distance: 1,
        ..Default::default()
    };
    let mut settings = Settings::default();
    let mut play = Play::open(config, &settings, [[0; 3]; 256], None)?;
    play.game.player.teleport(Vec3::new(8., 200., 8.));
    play.game.player.yaw = 0.;
    let mut bindings = Bindings::default();
    let rebound = ButtonId::Key(b'p'.into());
    bindings.set(Action::Sprint, false, Some(rebound));
    let forward = Action::MoveForward.defaults().primary.unwrap();
    let toggle = Action::ToggleDebugMenu.defaults().primary.unwrap();
    let root = tempfile::tempdir()?;
    let paths = Paths::discover(Some(root.path()));
    let assets = Assets::new(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets"));
    let presets = Presets::load(assets.path())?;
    let menu = Menu::new(&assets, &paths, &presets, &settings, bindings, true);
    let mut ui = Interface::new(menu, &assets, false)?;
    ui.reset(Screen::Playing);
    let mut platform = Platform::new(None, false)?;
    let mut renderer = Renderer::new(Recorder::default());
    let mut tick =
        |play: &mut Play, ui: &mut Interface, platform: &mut Platform| -> anyhow::Result<f32> {
            let input = ui.input(&mut renderer, platform, play, &mut settings, TICK)?;
            assert_eq!(play.advance(TICK, input)?, 1);
            platform.input.begin();
            Ok(play.game.player.velocity.x)
        };
    for button in [rebound, ButtonId::Pad(PadButton::LeftStick)] {
        platform.input.button(forward, true);
        platform.input.button(button, true);
        assert_eq!(tick(&mut play, &mut ui, &mut platform)?, 50.);
        platform.input.push(InputEvent::Focus(false));
        platform.input.push(InputEvent::Focus(true));
        assert_eq!(tick(&mut play, &mut ui, &mut platform)?, 0.);

        platform.input.button(forward, true);
        assert_eq!(tick(&mut play, &mut ui, &mut platform)?, 10.);
        platform.input.button(button, true);
        assert_eq!(tick(&mut play, &mut ui, &mut platform)?, 50.);
        let before = play.game.player.position;
        platform.input.button(toggle, true);
        tick(&mut play, &mut ui, &mut platform)?;
        assert!(ui.inspector_open());
        platform.input.button(toggle, false);
        tick(&mut play, &mut ui, &mut platform)?;
        assert_eq!(play.game.player.position, before);
        platform.input.button(button, false);
        platform.input.button(toggle, true);
        tick(&mut play, &mut ui, &mut platform)?;
        assert!(!ui.inspector_open());
        platform.input.button(toggle, false);
        assert_eq!(tick(&mut play, &mut ui, &mut platform)?, 10.);
    }
    Ok(())
}

use glam::Vec3;
use zc_client::{
    Play, Settings,
    bindings::{Action, Bindings},
};
use zc_game::TICK;
use zc_platform::{ButtonId, InputEvent, InputFrame, PadButton};
use zc_world::WorldConfig;

#[test]
fn flight_sprint_follows_held_bindings_across_interruptions() -> anyhow::Result<()> {
    let config = WorldConfig {
        seed: 12345,
        workers: 1,
        render_distance: 1,
        ..Default::default()
    };
    let mut play = Play::open(config, &Settings::default(), [[0; 3]; 256], None)?;
    play.game.player.teleport(Vec3::new(8., 200., 8.));
    play.game.player.yaw = 0.;
    let mut bindings = Bindings::default();
    let rebound = ButtonId::Key(b'p'.into());
    bindings.set(Action::Sprint, false, Some(rebound));
    let forward = Action::MoveForward.defaults().primary.unwrap();
    let tick = |play: &mut Play, frame: &InputFrame| -> anyhow::Result<f32> {
        let input = bindings.game_input(frame, 50., TICK as f32);
        assert_eq!(play.advance(TICK, input)?, 1);
        Ok(play.game.player.velocity.x)
    };
    for button in [rebound, ButtonId::Pad(PadButton::LeftStick)] {
        let mut frame = InputFrame::default();
        frame.button(forward, true);
        frame.button(button, true);
        assert_eq!(tick(&mut play, &frame)?, 50.);
        frame.begin();
        frame.push(InputEvent::Focus(false));
        frame.push(InputEvent::Focus(true));
        assert_eq!(tick(&mut play, &frame)?, 0.);

        frame.begin();
        frame.button(forward, true);
        assert_eq!(tick(&mut play, &frame)?, 10.);
        frame.button(button, true);
        assert_eq!(tick(&mut play, &frame)?, 50.);
        play.game.release_input();
        play.advance_without_player(TICK)?;
        frame.begin();
        frame.button(button, false);
        assert_eq!(tick(&mut play, &frame)?, 10.);
    }
    Ok(())
}

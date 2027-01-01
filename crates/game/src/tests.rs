use super::*;
use crate::actors::{Appearance, Body, Transform};
use std::collections::HashMap;

#[derive(Default)]
struct Ground(HashMap<BlockPos, BlockId>);
impl Terrain for Ground {
    fn block(&self, p: BlockPos) -> Option<BlockId> {
        Some(self.0.get(&p).copied().unwrap_or(if p.y < 65 {
            BlockId::GRASS
        } else {
            BlockId::AIR
        }))
    }
    fn edit(&mut self, p: BlockPos, block: BlockId) -> anyhow::Result<bool> {
        self.0.insert(p, block);
        Ok(true)
    }
}
fn session() -> Session {
    Session::new(12345, Vec3::new(16.5, 66., 8.5), Default::default())
}

#[test]
fn rescue_flight_ends_on_double_jump_without_unlocking_creative_controls() -> anyhow::Result<()> {
    let mut game = session();
    game.player.set_creative(false);
    game.player.rescue_in_flight(Vec3::new(0.5, 70., 0.5));
    let mut ground = Ground::default();
    for (command, flying) in [
        (Command::ToggleNoclip, true),
        (Command::Jump, true),
        (Command::Jump, false),
        (Command::ToggleFlight, false),
    ] {
        game.advance(
            &mut ground,
            TICK,
            Input {
                commands: vec![command],
                ..Default::default()
            },
        )?;
        assert_eq!(game.player.flying, flying);
        assert!(!game.player.creative && !game.player.noclip);
    }
    Ok(())
}

#[test]
fn tall_ground_support_selection_water_and_placement() {
    struct Floor(i32);
    impl Terrain for Floor {
        fn world_bounds(&self) -> zc_voxel::WorldBounds {
            zc_voxel::WorldBounds::Tall
        }
        fn block(&self, p: BlockPos) -> Option<BlockId> {
            Some(if p.y == self.0 {
                BlockId::STONE
            } else if p.x == 2 && p.y == self.0 + 1 {
                BlockId::WATER
            } else {
                BlockId::AIR
            })
        }
        fn edit(&mut self, _: BlockPos, _: BlockId) -> anyhow::Result<bool> {
            unreachable!()
        }
    }
    for y in [-64, -49, -17, -1, 191, 255, 256, 318, 319] {
        let floor = Floor(y);
        let mut p = Player::new(Vec3::new(-0.5, y as f32 + 1., 16.5));
        p.pitch = -std::f32::consts::FRAC_PI_2;
        assert_eq!(p.target(&floor).unwrap().pos.y, y);
        assert!(zc_voxel::is_on_ground(p.bounds(), |pos| floor
            .block(pos)
            .unwrap()));
        assert_eq!(p.can_place(&floor, BlockPos::new(1, y + 1, 16)), y < 319);
        p.teleport(Vec3::new(2.5, y as f32 + 1., 16.5));
        assert_eq!(p.ankles_in_water(|pos| floor.block(pos)), Some(y < 319));
    }
}

#[test]
fn climate_follows_simulation_columns_even_when_a_frame_catches_up() -> anyhow::Result<()> {
    #[derive(Default)]
    struct Field(std::cell::RefCell<Vec<(i32, i32)>>);
    impl Terrain for Field {
        fn block(&self, _: BlockPos) -> Option<BlockId> {
            Some(BlockId::AIR)
        }
        fn edit(&mut self, _: BlockPos, _: BlockId) -> anyhow::Result<bool> {
            anyhow::bail!("unexpected edit")
        }
        fn climate(&self, x: i32, z: i32) -> Option<Climate> {
            self.0.borrow_mut().push((x, z));
            Some(Climate {
                humidity: if x > 0 { 0.8 } else { 0.1 },
                ..Default::default()
            })
        }
    }
    let walk = |frames: u32| -> anyhow::Result<_> {
        let mut level = Field::default();
        let mut game = session();
        game.player.teleport(Vec3::new(-0.25, 70., -0.1));
        game.player.yaw = 0.;
        game.refresh_climate(&level);
        assert!(
            level.0.borrow().is_empty(),
            "static weather sampled the generator"
        );
        game.environment.profile.dynamic = true;
        let input = Input {
            controls: Controls {
                movement: Vec2::Y,
                ..Default::default()
            },
            ..Default::default()
        };
        for _ in 0..frames {
            game.advance(&mut level, TICK * 8. / f64::from(frames), input.clone())?;
        }
        assert_eq!(game.ticks, 8);
        assert_eq!(*level.0.borrow(), [(-1, -1), (0, -1), (1, -1)]);
        assert_eq!(game.environment.climate.humidity, 0.8);
        let snapshot = game.environment.snapshot();
        game.player.teleport(Vec3::new(-10.1, 100., 0.));
        game.refresh_climate(&level);
        assert_eq!(level.0.borrow().last(), Some(&(-11, 0)));
        assert_eq!(game.environment.climate.humidity, 0.1);
        Ok((snapshot.weather, snapshot.drift))
    };
    assert_eq!(walk(1)?, walk(8)?);
    Ok(())
}

#[test]
fn ground_sprint_respects_crouch_and_direction_limits() {
    let step = |sprint, crouch, movement| {
        let mut game = session();
        game.player.set_flying(false);
        game.player.step(
            &Ground::default(),
            Controls {
                movement,
                sprint,
                crouch,
                jump: !crouch,
                ..Default::default()
            },
        );
        game.player.velocity
    };
    let normal = step(false, false, Vec2::Y);
    let fast = step(true, false, Vec2::ONE);
    let horizontal = |v: Vec3| Vec2::new(v.x, v.z).length();
    assert!((horizontal(normal) - 4.317).abs() < 1e-4);
    assert!((horizontal(fast) - horizontal(normal) * 1.3).abs() < 1e-4);
    assert_eq!(normal.y, fast.y);
    assert_eq!(step(true, true, Vec2::Y), step(false, true, Vec2::Y));
}

#[test]
fn flight_sprint_scales_displacement_until_release() {
    let world = Ground::default();
    let start = Vec3::new(0., 100., 0.);
    for (movement, jump, crouch, vertical) in [
        (Vec2::Y, false, false, 0.),
        (Vec2::X, false, false, 0.),
        (-Vec2::Y, false, false, 0.),
        (Vec2::ZERO, true, false, 10.),
        (Vec2::ZERO, false, true, -10.),
        (Vec2::ONE, false, true, -10.),
        (Vec2::ONE, true, true, 10.),
        (Vec2::X * 0.4, true, false, 10.),
    ] {
        let input = Controls {
            movement,
            jump,
            crouch,
            ..Default::default()
        };
        let sprint = Controls {
            sprint: true,
            ..input
        };
        let mut base = Player::new(start);
        let mut fast = base.clone();
        for _ in 0..12 {
            base.step(&world, input);
            fast.step(&world, sprint);
        }
        let horizontal = Vec2::new(base.velocity.x, base.velocity.z).length();
        assert!((horizontal - 10. * movement.length().min(1.)).abs() < 1e-4);
        assert_eq!(base.velocity.y, vertical);
        assert_eq!(fast.velocity, base.velocity * 5.);
        assert!((fast.position - start).abs_diff_eq((base.position - start) * 5., 0.001));
        let before = fast.position;
        fast.step(&world, input);
        assert_eq!(fast.velocity, base.velocity);
        assert!((fast.position - before).abs_diff_eq(base.velocity * TICK as f32, 1e-5));
    }
}

#[test]
fn flight_sprint_stops_at_walls_and_missing_chunks_unless_noclip() {
    struct Edge {
        missing: bool,
    }
    impl Terrain for Edge {
        fn block(&self, p: BlockPos) -> Option<BlockId> {
            if self.missing && p.x >= 16 {
                None
            } else if p.x == 16 {
                Some(BlockId::STONE)
            } else {
                Some(BlockId::AIR)
            }
        }
        fn edit(&mut self, _: BlockPos, _: BlockId) -> anyhow::Result<bool> {
            anyhow::bail!("unexpected edit")
        }
    }
    let input = Controls {
        movement: Vec2::Y,
        sprint: true,
        ..Default::default()
    };
    for missing in [false, true] {
        let world = Edge { missing };
        let mut player = Player::new(Vec3::new(14., 70., 8.));
        player.yaw = 0.;
        player.step(&world, input);
        assert_eq!(player.velocity.x, 50.);
        for _ in 0..6 {
            player.step(&world, input);
        }
        assert!((15.998..=16.).contains(&player.bounds().max.x));
        assert_eq!(player.velocity.x, 0.);
        player.noclip = true;
        for _ in 0..3 {
            player.step(&world, input);
        }
        assert!(player.bounds().min.x > 17.);
        player.set_flying(false);
        player.step(&Ground::default(), input);
        assert!(!player.noclip);
        assert!((player.velocity.x - 4.317 * 1.3).abs() < 1e-4);
    }
}

#[test]
fn interrupted_frame_discards_unconsumed_edits_and_look() {
    let mut game = session();
    let mut terrain = Ground::default();
    game.player.pitch = -89_f32.to_radians();
    let yaw = game.player.yaw;
    let input = Input {
        controls: Controls {
            look: Vec2::new(0.1, 0.),
            ..Default::default()
        },
        commands: vec![Command::Break, Command::Scroll(1)],
    };
    assert_eq!(game.advance(&mut terrain, TICK * 0.5, input).unwrap(), 0);
    game.release_input();
    game.advance(&mut terrain, TICK * 0.5, Input::default())
        .unwrap();
    assert!(game.target.is_some());
    assert_eq!(game.inventory.selected(), 0);
    assert!(terrain.0.is_empty());
    assert!((game.player.yaw - yaw.rem_euclid(std::f32::consts::TAU)).abs() < 1e-6);
}

#[test]
fn overlays_hold_the_camera_and_block_edits_while_world_ticks_continue() -> anyhow::Result<()> {
    let mut game = session();
    let mut terrain = Ground::default();
    let actor = game
        .actors
        .0
        .spawn((Transform::at(Vec3::new(2., 70., 2.)), Body::new(Vec3::ONE)));
    game.advance(
        &mut terrain,
        TICK,
        Input {
            controls: Controls {
                movement: Vec2::Y,
                ..Default::default()
            },
            ..Default::default()
        },
    )?;
    let eye = game.player.eye();
    let clock = game.environment.clock.fraction();
    let blocked = Input {
        commands: vec![Command::Break, Command::Scroll(1)],
        ..Default::default()
    };
    assert_eq!(game.advance(&mut terrain, TICK * 0.5, blocked)?, 0);
    assert_eq!(game.advance_without_player(&mut terrain, TICK * 3.5)?, 4);
    assert_eq!(game.eye(), eye);
    assert!(game.environment.clock.fraction() > clock);
    assert!(game.actors.0.get::<&Transform>(actor).unwrap().center.y < 70.);
    game.toggle_clock();
    let frozen = game.environment.clock.fraction();
    let drift = game.environment.snapshot().drift;
    let start = game.elapsed_seconds();
    assert_eq!(game.advance_without_player(&mut terrain, TICK * 6.25)?, 6);
    assert!((game.elapsed_seconds() - start - TICK * 6.25).abs() < 1e-9);
    assert_eq!(game.eye(), eye);
    assert_eq!(game.environment.clock.fraction(), frozen);
    assert_ne!(game.environment.snapshot().drift, drift);
    assert_eq!(
        game.advance(&mut terrain, TICK * 0.75, Input::default())?,
        1
    );
    assert!(terrain.0.is_empty());
    assert_eq!(game.inventory.selected(), 0);
    Ok(())
}

#[test]
fn button_and_look_survive_empty_frames_without_repeating_in_catch_up() {
    let mut game = session();
    let mut terrain = Ground::default();
    let angle = game.player.yaw;
    let input = Input {
        controls: Controls {
            look: Vec2::new(0.1, 0.),
            ..Default::default()
        },
        commands: vec![Command::ToggleClock, Command::Scroll(1)],
    };
    assert_eq!(game.advance(&mut terrain, TICK * 0.25, input).unwrap(), 0);
    assert_eq!(
        game.advance(&mut terrain, 1., Input::default()).unwrap(),
        MAX_STEPS
    );
    assert!(game.environment.clock.frozen);
    assert_eq!(game.inventory.selected(), 8);
    assert!((game.player.yaw.sin() - (angle + 0.1).sin()).abs() < 1e-5);
}

#[test]
fn edits_on_chunk_boundary_use_face_and_updated_target() {
    let mut game = session();
    game.player.pitch = -89_f32.to_radians();
    let mut terrain = Ground::default();
    let edit = BlockPos::new(16, 64, 8);
    let input = Input {
        commands: vec![Command::Break, Command::Select(1), Command::Place],
        ..Default::default()
    };
    game.advance(&mut terrain, TICK * 4., input).unwrap();
    assert_eq!(terrain.block(edit), Some(BlockId::DIRT));
    assert_eq!(game.pending_edits(), 2);
    assert_eq!(game.drain_events().count(), 2);
    assert_eq!(game.pending_edits(), 0);
    assert_eq!(game.target.unwrap().pos, edit);
    assert!(!game.player.can_place(&terrain, BlockPos::new(16, 66, 8)));
    game.player.teleport(Vec3::new(16.5, 70., 8.5));
    assert!(game.player.target(&terrain).is_none());
}

#[test]
fn edit_ray_waits_for_the_chunk_between_two_loaded_corners() -> anyhow::Result<()> {
    const TARGET: BlockPos = BlockPos::new(1, 67, 0);
    #[derive(Default)]
    struct Corner {
        loaded: bool,
        edited: bool,
    }
    impl Terrain for Corner {
        fn block(&self, pos: BlockPos) -> Option<BlockId> {
            if pos.chunk() == ChunkPos::new(0, -1) && !self.loaded {
                None
            } else if pos == TARGET && !self.edited {
                Some(BlockId::STONE)
            } else {
                Some(BlockId::AIR)
            }
        }
        fn edit(&mut self, pos: BlockPos, block: BlockId) -> anyhow::Result<bool> {
            assert_eq!((pos, block), (TARGET, BlockId::AIR));
            self.edited = true;
            Ok(true)
        }
    }
    let mut game = session();
    game.player.teleport(Vec3::new(-0.5, 66., -1.5));
    game.player.yaw = std::f32::consts::FRAC_PI_4;
    game.player.pitch = 0.;
    let mut terrain = Corner::default();
    let click = || Input {
        commands: vec![Command::Break],
        ..Default::default()
    };
    game.advance(&mut terrain, TICK, click())?;
    assert!(game.target.is_none());
    assert!(!terrain.edited);
    assert_eq!(game.drain_events().count(), 0);
    assert!(!game.player.can_place(&terrain, BlockPos::new(0, 67, -1)));

    terrain.loaded = true;
    assert_eq!(game.player.target(&terrain).unwrap().pos, TARGET);
    game.advance(&mut terrain, TICK, click())?;
    assert!(terrain.edited);
    assert_eq!(game.drain_events().count(), 1);
    Ok(())
}

#[test]
fn actor_motion_follows_the_clear_side_of_a_solid_corner() {
    let mut terrain = Ground::default();
    terrain.0.insert(BlockPos::new(0, 65, 0), BlockId::STONE);
    let mut actors = Actors::default();
    let start = Vec3::new(1.30, 65.50, -0.55);
    actors.0.spawn((
        Transform::at(start),
        Body {
            velocity: Vec3::new(15., 0., 15.),
            gravity: 0.,
            ..Default::default()
        },
        Appearance::from(BlockId::STONE),
    ));
    actors.step(&terrain);
    let end = actors.visible()[0].0.center;
    let blocked = |center| {
        zc_voxel::collides_with_world(zc_voxel::Aabb::from_center_size(center, Vec3::ONE), |p| {
            terrain.block(p).unwrap()
        })
    };
    assert!(blocked(start.lerp(end, 0.5)));
    for i in 0..=16 {
        let point = actors.sample(i as f32 / 16.)[0].0.center;
        assert!(!blocked(point), "sample {i}: {point:?}");
    }
}

#[test]
fn rapid_edits_reach_contact_during_the_burst() -> anyhow::Result<()> {
    let mut game = session();
    let mut terrain = Ground::default();
    game.player.pitch = -65_f32.to_radians();
    for i in 0..8 {
        let breaking = i % 2 == 1;
        let command = if breaking {
            Command::Break
        } else {
            Command::Place
        };
        let input = Input {
            commands: vec![command],
            ..Default::default()
        };
        game.advance(&mut terrain, TICK, input)?;
        let events: Vec<_> = game.drain_events().collect();
        assert!(
            matches!(events.as_slice(), [Event::Edited { after, .. }] if (*after == BlockId::AIR) == breaking)
        );
        game.advance(&mut terrain, 2. * TICK, Input::default())?;
        // First input winds up normally. Each interruption must reach the
        // correct strike before the next input, not just after the burst.
        if i > 0 {
            let pose = game.hand_pose();
            assert!(pose.y > 0.1 && pose.z > 0.1, "edit {i}: {pose:?}");
            assert_eq!(pose.w > 0., breaking);
        }
    }
    for _ in 0..2 {
        game.advance(&mut terrain, 8. * TICK, Input::default())?;
    }
    assert_eq!(game.hand_pose(), glam::Vec4::ZERO);
    assert_eq!(game.drain_events().count(), 0);
    Ok(())
}

#[test]
fn presentation_replays_at_30_60_and_144_hz() -> anyhow::Result<()> {
    let run = |fps: u32| -> anyhow::Result<_> {
        let mut game = session();
        let mut terrain = Ground::default();
        game.player.pitch = -65_f32.to_radians();
        game.actors.0.spawn((
            Transform::at(Vec3::new(12., 67., 8.)),
            Body {
                velocity: Vec3::X * 3.,
                gravity: 0.,
                ..Default::default()
            },
            Appearance::from(BlockId::STONE),
        ));
        let mut samples = Vec::new();
        let mut edits = Vec::new();
        let mut last_x = 12.;
        for frame in 0..fps {
            let mut input = Input::default();
            if frame % (fps / 6) == 0 {
                match frame / (fps / 6) {
                    0 => input.commands.push(Command::Select(1)),
                    1 | 3 => input.commands.push(Command::Place),
                    2 | 4 => input.commands.push(Command::Break),
                    _ => {}
                }
            }
            game.advance(&mut terrain, 1. / f64::from(fps), input)?;
            edits.extend(game.drain_events());
            let x = game.visible_actors()[0].0.center.x;
            if game.ticks > 1 {
                assert!(x > last_x, "actor stalled at {fps} Hz frame {frame}");
            }
            last_x = x;
            if (frame + 1) % (fps / 6) == 0 {
                samples.push((game.hand_pose(), x));
            }
        }
        assert_eq!(edits.len(), 4);
        assert_eq!(game.hand_pose(), glam::Vec4::ZERO);
        Ok((
            samples,
            edits,
            terrain.0,
            game.actors.snapshot()?,
            game.player.position,
        ))
    };
    let baseline = run(60)?;
    assert_eq!(run(30)?, baseline);
    assert_eq!(run(144)?, baseline);
    Ok(())
}

#[test]
fn backpack_changes_raise_the_new_item_even_before_the_first_resumed_tick() -> anyhow::Result<()> {
    let mut game = session();
    let mut terrain = Ground::default();
    for command in [Command::Select(1), Command::Swap(1, 2)] {
        game.release_input();
        match command {
            Command::Select(i) => game.inventory.select(i),
            Command::Swap(a, b) => game.inventory.swap(a, b),
            _ => unreachable!(),
        }
        game.advance_without_player(&mut terrain, TICK)?;
        game.release_input();
        let start = game.hand_pose().y;
        assert!(start < -0.3);
        game.advance(&mut terrain, TICK * 4., Input::default())?;
        assert!((start..0.).contains(&game.hand_pose().y));
        game.advance(&mut terrain, TICK * 6., Input::default())?;
        assert_eq!(game.hand_pose(), glam::Vec4::ZERO);
    }
    game.inventory.clear();
    assert_eq!(game.hand_pose(), glam::Vec4::ZERO);
    Ok(())
}

#[test]
fn sustained_focus_loss_keeps_interpolating_but_discards_pending_input() -> anyhow::Result<()> {
    let mut game = session();
    let mut terrain = Ground::default();
    game.actors.0.spawn((
        Transform::at(Vec3::new(12., 70., 8.)),
        Body::default(),
        Appearance::from(BlockId::STONE),
    ));
    game.set_input_interrupted(true);
    let click = Input {
        commands: vec![Command::Break],
        ..Default::default()
    };
    game.advance(&mut terrain, TICK, click.clone())?;
    assert!(game.target.is_some());
    assert!(terrain.0.is_empty());
    assert_eq!(game.drain_events().count(), 0);
    let start = game.visible_actors()[0].0.center.y;
    let pending = Input {
        commands: vec![Command::Select(1)],
        ..Default::default()
    };
    game.advance(&mut terrain, TICK * 0.25, pending)?;
    game.set_input_interrupted(true);
    game.advance(&mut terrain, TICK * 0.25, Input::default())?;
    let middle = game.visible_actors()[0].0.center.y;
    assert!(middle < start && middle > game.actors.visible()[0].0.center.y);
    game.set_input_interrupted(false);
    game.advance(&mut terrain, TICK * 0.5, Input::default())?;
    assert_eq!(game.inventory.selected(), 0);
    assert!(terrain.0.is_empty());
    game.advance(&mut terrain, TICK, click)?;
    assert_eq!(terrain.0.len(), 1);
    Ok(())
}

#[test]
fn presentation_snaps_on_interrupt_restore_and_teleport() -> anyhow::Result<()> {
    let mut game = session();
    let mut terrain = Ground::default();
    let actor = game.actors.0.spawn((
        Transform::at(Vec3::new(12., 70., 8.)),
        Body::default(),
        Appearance::from(BlockId::STONE),
    ));
    let click = || Input {
        commands: vec![Command::Break],
        ..Default::default()
    };
    game.advance(&mut terrain, 2.5 * TICK, click())?;
    let current = game.actors.visible();
    assert!(game.visible_actors()[0].0.center.y > current[0].0.center.y);
    assert_ne!(game.hand_pose(), glam::Vec4::ZERO);
    game.release_input();
    assert_eq!(game.hand_pose(), glam::Vec4::ZERO);
    assert_eq!(game.visible_actors(), current);
    game.advance(&mut terrain, TICK, click())?;
    let checkpoint = game.actors.snapshot()?;
    game.actors.restore(&checkpoint)?;
    assert_eq!(game.visible_actors(), game.actors.visible());
    game.advance(&mut terrain, TICK, click())?;
    game.actors.0.get::<&mut Transform>(actor).unwrap().center.x += 30.;
    assert_eq!(game.visible_actors(), game.actors.visible());
    game.inventory = Inventory::empty();
    game.advance(&mut terrain, TICK, click())?;
    assert_eq!(game.hand_pose(), glam::Vec4::ZERO);
    Ok(())
}

#[test]
fn movement_is_independent_of_display_rate() {
    let run = |fps: u32| {
        let mut game = session();
        let mut terrain = Ground::default();
        let input = Input {
            controls: Controls {
                movement: Vec2::ONE,
                ..Default::default()
            },
            ..Default::default()
        };
        for _ in 0..fps {
            game.advance(&mut terrain, 1. / f64::from(fps), input.clone())
                .unwrap();
        }
        assert_eq!(game.ticks, 60);
        assert!((game.player.position.distance(session().player.position) - 10.).abs() < 1e-3);
        game.player.position
    };
    for fps in [30, 60, 75, 144, 240] {
        assert_eq!(run(fps), run(60));
    }
}

#[test]
fn double_jump_flight_gravity_and_landing() {
    let mut game = session();
    let mut terrain = Ground::default();
    let jump = Input {
        commands: vec![Command::Jump],
        ..Default::default()
    };
    game.advance(&mut terrain, TICK, jump.clone()).unwrap();
    assert!(game.player.flying);
    game.advance(&mut terrain, TICK * 4., Input::default())
        .unwrap();
    game.advance(&mut terrain, TICK, jump.clone()).unwrap();
    assert!(!game.player.flying);
    game.player.set_creative(false);
    for _ in 0..60 {
        game.advance(&mut terrain, TICK, Input::default()).unwrap();
    }
    assert!(game.player.grounded);
    assert!((game.player.position.y - 65.).abs() < 0.01);
    game.advance(&mut terrain, TICK, jump).unwrap();
    assert!(game.player.velocity.y > 8.);
    assert_eq!(
        game.drain_events().collect::<Vec<_>>(),
        vec![Event::Landed(BlockId::GRASS)]
    );
}

#[test]
fn footsteps_follow_resolved_distance_and_support_across_catch_up_ticks() -> anyhow::Result<()> {
    let run = |sprint, batch, wall, flying| -> anyhow::Result<Vec<Event>> {
        let mut game = session();
        game.player.teleport(Vec3::new(0.5, 65., 0.5));
        game.player.yaw = 0.;
        game.player.set_flying(flying);
        let mut level = Ground::default();
        level.edit(BlockPos::new(2, 64, 0), BlockId::STONE)?;
        level.edit(BlockPos::new(4, 64, 0), BlockId::WOOD)?;
        if wall {
            level.edit(BlockPos::new(1, 65, 0), BlockId::STONE)?;
        }
        for _ in 0..60 {
            game.advance(&mut level, TICK, Input::default())?;
        }
        if !flying {
            assert_eq!(
                game.drain_events().collect::<Vec<_>>(),
                [Event::Landed(BlockId::GRASS)]
            );
        }
        for _ in 0..120 / batch {
            game.advance(
                &mut level,
                TICK * f64::from(batch),
                Input {
                    controls: Controls {
                        movement: Vec2::Y,
                        sprint,
                        ..Default::default()
                    },
                    ..Default::default()
                },
            )?;
        }
        Ok(game.drain_events().collect())
    };
    let walk = run(false, 1, false, false)?;
    assert_eq!(
        walk,
        [
            BlockId::STONE,
            BlockId::WOOD,
            BlockId::GRASS,
            BlockId::GRASS
        ]
        .map(Event::Footstep)
    );
    assert_eq!(walk, run(false, 8, false, false)?);
    assert_eq!(run(true, 8, false, false)?.len(), 6);
    assert!(run(true, 8, true, false)?.is_empty());
    assert!(run(true, 8, false, true)?.is_empty());
    Ok(())
}

#[test]
fn overhanging_a_lower_slab_keeps_the_actual_support_material() -> anyhow::Result<()> {
    let mut level = Ground::default();
    for z in -1..6 {
        level.edit(BlockPos::new(0, 64, z), BlockId::STONE_SLAB)?;
    }
    for (x, support) in [(0.1, BlockId::GRASS), (0.5, BlockId::STONE_SLAB)] {
        let mut game = session();
        game.player.teleport(Vec3::new(x, 65., 0.5));
        game.player.set_creative(false);
        game.player.yaw = 0.;
        for _ in 0..3 {
            game.advance(&mut level, TICK * 8., Input::default())?;
        }
        let mut input = Input::default();
        input.controls.movement.x = 1.;
        for _ in 0..6 {
            game.advance(&mut level, TICK * 8., input.clone())?;
        }
        assert_eq!(
            game.drain_events().collect::<Vec<_>>(),
            [Event::Landed(support), Event::Footstep(support)]
        );
    }
    Ok(())
}

#[test]
fn submerged_plants_are_continuous_water_but_dry_plants_are_not() -> anyhow::Result<()> {
    let mut game = session();
    game.player.teleport(Vec3::new(-0.5, 65., 0.5));
    game.player.yaw = 0.;
    game.player.set_creative(false);
    let mut level = Ground::default();
    for x in 0..5 {
        for y in 65..68 {
            level.edit(BlockPos::new(x, y, 0), BlockId::WATER)?;
        }
    }
    level.edit(BlockPos::new(1, 65, 0), BlockId::SEAGRASS)?;
    level.edit(BlockPos::new(3, 65, 0), BlockId::KELP)?;
    level.edit(BlockPos::new(3, 66, 0), BlockId::KELP)?;
    level.edit(BlockPos::new(6, 65, 0), BlockId::SEAGRASS)?;
    let mut input = Input::default();
    input.controls.movement.y = 1.;
    for _ in 0..15 {
        game.advance(&mut level, TICK * 8., input.clone())?;
    }
    assert_eq!(
        game.drain_events().collect::<Vec<_>>(),
        [
            Event::Landed(BlockId::GRASS),
            Event::Water { entered: true },
            Event::Water { entered: false },
            Event::Footstep(BlockId::GRASS)
        ]
    );
    Ok(())
}

#[test]
fn crossing_water_once_each_way_and_jumping_do_not_add_steps() -> anyhow::Result<()> {
    let mut game = session();
    game.player.teleport(Vec3::new(-0.5, 65., 0.5));
    game.player.yaw = 0.;
    game.player.set_creative(false);
    let mut level = Ground::default();
    for x in 0..3 {
        level.edit(BlockPos::new(x, 65, 0), BlockId::WATER)?;
    }
    let mut input = Input::default();
    input.controls.movement.y = 1.;
    for _ in 0..8 {
        game.advance(&mut level, TICK * 7., input.clone())?;
    }
    assert_eq!(
        game.drain_events().collect::<Vec<_>>(),
        [
            Event::Landed(BlockId::GRASS),
            Event::Water { entered: true },
            Event::Water { entered: false }
        ]
    );
    input.controls.jump = true;
    for _ in 0..4 {
        game.advance(&mut level, TICK * 7., input.clone())?;
    }
    assert!(!game.player.grounded);
    assert_eq!(game.drain_events().count(), 0);
    Ok(())
}

#[test]
fn actors_with_physics_land_while_static_actors_stay_put() {
    let mut actors = Actors::default();
    let transform = Transform::at(Vec3::new(2., 70., 2.));
    let dynamic = actors.0.spawn((
        transform,
        Body::new(Vec3::ONE),
        Appearance::from(BlockId::DIRT),
    ));
    let fixed = actors
        .0
        .spawn((transform, Appearance::from(BlockId::STONE)));
    for _ in 0..120 {
        actors.step(&Ground::default());
    }
    assert!(actors.0.get::<&Body>(dynamic).unwrap().grounded);
    assert!((actors.0.get::<&Transform>(dynamic).unwrap().center.y - 65.5).abs() < 0.01);
    assert_eq!(actors.0.get::<&Transform>(fixed).unwrap().center.y, 70.);
    assert_eq!(actors.visible().len(), 2);
}

#[test]
fn diagnostic_cameras_faces_and_times() {
    for name in scenes::LIGHTING_SCENES {
        let (camera, phase) = scenes::scene(name).unwrap();
        assert!(camera.forward().is_normalized());
        assert_eq!(phase, if name == "low-sun" { 0.3 } else { 0.5 });
    }
}

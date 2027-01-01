//! Bridge between the display-independent game and a resident streaming world.
use crate::Settings;
use anyhow::{Context, Result};
use glam::Vec3;
use zc_environment::weather::Climate;
use zc_game::{FallRecovery, Input, Session, Terrain, scenes};
use zc_meshing::Tiles;
use zc_voxel::{BlockId, BlockPos, ChunkPos};
use zc_world::{World, WorldConfig};
use zc_world_store::PlayerMode;

pub struct Play {
    pub world: World,
    pub game: Session,
}

struct ResidentTerrain<'a>(&'a mut World);

impl Terrain for ResidentTerrain<'_> {
    fn world_bounds(&self) -> zc_voxel::WorldBounds {
        self.0.bounds()
    }
    fn block(&self, pos: BlockPos) -> Option<BlockId> {
        self.0.resident_block(pos)
    }
    fn edit(&mut self, pos: BlockPos, block: BlockId) -> Result<bool> {
        Ok(self.0.set_block(pos.x, pos.y, pos.z, block)?)
    }
    fn fall_recovery(&self, x: i32, z: i32) -> Option<FallRecovery> {
        self.0.generator().continents()?;
        if let Ok(safe) = find_spawn(self.0, x, z) {
            return Some(FallRecovery::Ground(safe));
        }
        // Home can be distant or blocked. Hover above the local surface,
        // including edits and water, without waiting for a chunk or a save.
        let top = self.0.surface(x, z).map_or_else(
            || self.0.bounds().max_y_exclusive(),
            |(_, y)| i32::from(y).max(64),
        );
        Some(FallRecovery::Hover(Vec3::new(
            x as f32 + 0.5,
            (top + 3) as f32,
            z as f32 + 0.5,
        )))
    }
    fn climate(&self, x: i32, z: i32) -> Option<Climate> {
        let generator = self.0.generator();
        let (temperature, humidity) = if generator.continents().is_some() {
            self.0.resident_climate(x, z)?
        } else {
            // Legacy V3 blends terrain modifiers differently for the atlas.
            let column = generator.column(x as f32, z as f32);
            (column.temperature, column.humidity)
        };
        Some(Climate {
            temperature,
            humidity,
        })
    }
}

impl Play {
    pub fn open(
        config: WorldConfig,
        settings: &Settings,
        tiles: Tiles,
        fixture: Option<&str>,
    ) -> Result<Self> {
        let seed = config.seed;
        let decorations = config.options.decorations;
        let (mut world, new_dir) = World::for_play(config)?;
        world.set_tiles(tiles);
        let mut game = Session::new(seed, Vec3::ZERO, settings.weather());
        if world.generator().continents().is_some() {
            // The legacy camera starts sixteen blocks above ground. Here the
            // player starts on foot, so keep the horizon in view.
            game.player.pitch = -6_f32.to_radians();
        }
        if let Some(name) = fixture {
            let (camera, time) =
                scenes::scene(name).with_context(|| format!("unknown scene '{name}'"))?;
            game.player = camera;
            game.environment.clock.set(time);
            game.environment.clock.frozen = true;
            world.load_square(game.center(), 1)?;
        } else if let Some(level) = world.level()
            && let Some(saved) = level.player_position
        {
            let feet = Vec3::from_array(saved);
            if decorations && let Some(atlas) = world.generator().continents() {
                atlas.prepare_arrival(feet.x.floor() as i32, feet.z.floor() as i32);
            }
            game.player
                .set_creative(level.player_creative.unwrap_or(true));
            let flying = level.player_flying.unwrap_or(true);
            if flying && !game.player.creative {
                game.player.rescue_in_flight(feet);
            } else {
                game.player.teleport(feet);
                game.player.set_flying(flying);
                game.player.noclip = level.player_noclip && game.player.flying;
            }
            world.load_square(game.center(), 1)?;
        } else {
            game.player.teleport(load_start(&mut world)?);
            if world.generator().continents().is_some() {
                game.player.set_flying(false);
                game.player.yaw = walk_direction(&world, game.player.position);
            }
            let feet = game.player.position.to_array();
            if let Some(dir) = new_dir {
                world.publish_start(zc_world::NewSave::Directory(dir), feet)?;
            } else {
                world.record_position(feet, PlayerMode::WALKING_START);
            }
        }
        let terrain = ResidentTerrain(&mut world);
        game.recover_fall(&terrain);
        game.refresh_climate(&terrain);
        Ok(Self { world, game })
    }

    /// Menus and scripted cameras can move or change profiles without
    /// ticking any actors. Refresh the new position before sampling the sky.
    pub fn refresh_climate(&mut self) {
        self.game.refresh_climate(&ResidentTerrain(&mut self.world));
    }

    pub fn advance(&mut self, seconds: f64, input: Input) -> Result<u32> {
        let ticks = self
            .game
            .advance(&mut ResidentTerrain(&mut self.world), seconds, input)?;
        self.world.tick(self.game.center())?;
        Ok(ticks)
    }

    pub fn advance_without_player(&mut self, seconds: f64) -> Result<()> {
        self.game
            .advance_without_player(&mut ResidentTerrain(&mut self.world), seconds)?;
        self.world.tick(self.game.center())?;
        Ok(())
    }

    pub fn settle(&mut self) -> Result<()> {
        self.world.settle(self.game.center())?;
        self.refresh_climate();
        Ok(())
    }

    pub fn prepare_close(&mut self) -> Result<()> {
        self.world.cancel_map();
        let player = &self.game.player;
        self.world.record_position(
            player.position.to_array(),
            PlayerMode {
                flying: player.flying,
                creative: player.creative,
                noclip: player.noclip,
            },
        );
        self.world.prepare_close()?;
        Ok(())
    }
}

fn load_start(world: &mut World) -> Result<Vec3> {
    let recorded = world
        .level()
        .filter(|l| l.spawn_ready)
        .map(|level| (level.spawn_x, level.spawn_z));
    if recorded.is_none()
        && let Some(atlas) = world.generator().continents()
    {
        let candidates = atlas.start_candidates().map(|s| (s.x, s.z));
        return load_candidates(world, candidates);
    }
    let (x, z) = recorded.unwrap_or((8, 8));
    world.load_square(ChunkPos::from_world(x, z), 1)?;
    find_spawn(world, x, z)
}

fn load_candidates(
    world: &mut World,
    candidates: impl Iterator<Item = (i32, i32)>,
) -> Result<Vec3> {
    let mut rejected = None;
    for (x, z) in candidates {
        // Only a rejected patch warrants another attempt. Storage and
        // capacity failures must reach the caller immediately.
        world.load_square(ChunkPos::from_world(x, z), 1)?;
        match find_spawn(world, x, z) {
            Ok(feet) => return Ok(feet),
            Err(error) => rejected = Some(error),
        }
    }
    Err(rejected.unwrap_or_else(|| {
        anyhow::anyhow!("Continents could not find a walkable starting island for this seed")
    }))
}

// A walkable terrace can still have a one-block step directly in front
// of the player. Face a clear approach without changing the saved start.
fn walk_direction(world: &World, feet: Vec3) -> f32 {
    let p = BlockPos::from_point(feet);
    for (dx, dz, angle) in [(0, -1, -90_f32), (1, 0, 0.), (0, 1, 90.), (-1, 0, 180.)] {
        if (1..=5).all(|n| {
            let x = p.x.saturating_add(n * dx);
            let z = p.z.saturating_add(n * dz);
            world.block(x, p.y - 1, z).def().is_solid
                && (0..=1).all(|dy| {
                    let b = world.block(x, p.y + dy, z).def();
                    !b.is_solid && !b.is_fluid
                })
        }) {
            return angle.to_radians();
        }
    }
    -std::f32::consts::FRAC_PI_2
}

fn find_spawn(world: &World, x: i32, z: i32) -> Result<Vec3> {
    // Prefer the recorded point and the nearest gently sloping patch. Use the
    // loaded surface so existing structures and edits cannot bury a player.
    let tall = world.generator().continents().is_some();
    let check_ground = tall
        || world
            .generator()
            .overworld_revision()
            .is_some_and(|revision| revision != zc_voxel::OverworldRevision::V3);
    let surface = |x: i32, z: i32| {
        let (mut block, height) = world.surface(x, z)?;
        let mut y = i32::from(height);
        // Map surfaces include tall grass. Look through short non-colliding
        // cover, but never through water or a player-built solid surface.
        if check_ground {
            for _ in 0..2 {
                if block.def().is_solid || block.def().is_fluid {
                    break;
                }
                y -= 1;
                block = world.resident_block(BlockPos::new(x, y, z))?;
            }
        }
        (block.def().is_solid && !block.def().is_fluid).then_some(y)
    };
    for r in 0i32..=12 {
        for dz in -r..=r {
            for dx in -r..=r {
                if dx.abs().max(dz.abs()) != r {
                    continue;
                }
                let (cx, cz) = (x.saturating_add(dx), z.saturating_add(dz));
                let Some(h) = surface(cx, cz) else {
                    continue;
                };
                let stable = (-4..=4).step_by(2).all(|u| {
                    (-4..=4).step_by(2).all(|v| {
                        surface(cx.saturating_add(u), cz.saturating_add(v))
                            .is_some_and(|y| (h - y).abs() <= 4)
                    })
                });
                if stable {
                    if tall {
                        if h + 2 >= world.bounds().max_y_exclusive()
                            || (1..=2).any(|dy| {
                                let def = world.block(cx, h + dy, cz).def();
                                def.is_solid || def.is_fluid
                            })
                        {
                            continue;
                        }
                        return Ok(Vec3::new(cx as f32 + 0.5, (h + 1) as f32, cz as f32 + 0.5));
                    }
                    return Ok(Vec3::new(cx as f32, (h + 16) as f32, cz as f32));
                }
            }
        }
    }
    anyhow::ensure!(
        !tall,
        "Continents found no dry, walkable spawn with headroom within 12 blocks of ({x}, {z})"
    );
    let height = world.surface(x, z).map_or_else(
        || world.generator().column(x as f32, z as f32).height,
        |(_, y)| i32::from(y),
    );
    Ok(Vec3::new(x as f32, (height.max(64) + 16) as f32, z as f32))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn continents_retries_cold_weather_without_planning_during_ticks() {
        let mut world = World::new(WorldConfig {
            seed: 42,
            generator: zc_voxel::GeneratorId::Continents,
            workers: 1,
            ..Default::default()
        })
        .unwrap();
        let mut game = Session::new(
            42,
            Vec3::new(705.5, 87., -7.5),
            Settings::default().weather(),
        );
        game.environment.profile.dynamic = true;
        let original = game.environment.climate;
        game.refresh_climate(&ResidentTerrain(&mut world));
        assert_eq!(game.environment.climate, original);
        assert_eq!(world.generator().cache_bytes(), 0);

        world.load_square(game.center(), 0).unwrap();
        let sample = world.generator().sample_at(705, -8);
        world.generator().continents().unwrap().clear_plans();
        assert_eq!(
            game.advance(
                &mut ResidentTerrain(&mut world),
                zc_game::TICK,
                Input::default()
            )
            .unwrap(),
            1
        );
        assert_eq!(game.environment.climate.temperature, sample.temperature);
        assert_eq!(game.environment.climate.humidity, sample.humidity);
        assert_eq!(world.generator().cache_bytes(), 0);
    }

    #[test]
    fn legacy_v3_weather_uses_blended_columns() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("level.dat"),
            br#"{"generator_index":0,"seed":42}"#,
        )
        .unwrap();
        let mut world = World::new(WorldConfig {
            seed: 42,
            save_dir: Some(dir.path().to_owned()),
            workers: 1,
            ..Default::default()
        })
        .unwrap();
        assert_eq!(
            world.generator().overworld_revision(),
            Some(zc_voxel::OverworldRevision::V3)
        );
        for x in (-1024..1024).step_by(7) {
            let column = world.generator().column(x as f32, 19.);
            let map = world.generator().sample_at(x, 19);
            if map.temperature != column.temperature {
                let climate = ResidentTerrain(&mut world).climate(x, 19).unwrap();
                assert_eq!(climate.temperature, column.temperature);
                assert_eq!(climate.humidity, column.humidity);
                return;
            }
        }
        panic!("fixture needs a column where V3 atlas temperature differs");
    }

    #[test]
    fn continents_rejects_submerged_spawn_after_bounded_search() {
        let mut world = World::new(WorldConfig {
            seed: 42,
            generator: zc_voxel::GeneratorId::Continents,
            workers: 1,
            ..Default::default()
        })
        .unwrap();
        world.load_square(ChunkPos::from_world(705, -8), 1).unwrap();
        world.set_block(705, 87, -8, BlockId::WATER).unwrap();
        let feet = find_spawn(&world, 705, -8).unwrap();
        let pos = BlockPos::from_point(feet);
        assert_ne!((pos.x, pos.z), (705, -8));
        assert!(world.block(pos.x, pos.y - 1, pos.z).def().is_solid);
        for y in pos.y..=pos.y + 1 {
            let b = world.block(pos.x, y, pos.z).def();
            assert!(!b.is_solid && !b.is_fluid);
        }
        world
            .load_square(ChunkPos::from_world(769, -936), 1)
            .unwrap();
        assert!(find_spawn(&world, 769, -936).is_err());
    }

    #[test]
    fn continents_tries_an_alternate_before_publishing() -> Result<()> {
        let root = tempfile::tempdir()?;
        let dir = root.path().join("alternate");
        let (mut world, destination) = World::for_play(WorldConfig {
            seed: 42,
            generator: zc_voxel::GeneratorId::Continents,
            save_dir: Some(dir.clone()),
            workers: 1,
            ..Default::default()
        })?;
        let alternate = world
            .generator()
            .continents()
            .unwrap()
            .start_candidates()
            .nth(1)
            .unwrap();
        // Substitute the submerged reef for the primary. Use real terrain
        // for both loads, without edits that would prevent publication.
        let candidates = [(769, -936), (alternate.x, alternate.z)];
        let feet = load_candidates(&mut world, candidates.into_iter())?;
        let landing = BlockPos::from_point(feet);
        assert!(landing.x.abs_diff(alternate.x) <= 12 && landing.z.abs_diff(alternate.z) <= 12);
        assert!(!dir.exists());
        world.publish_start(
            zc_world::NewSave::Directory(destination.unwrap()),
            feet.to_array(),
        )?;
        let level = zc_world_store::Level::read(&dir)?;
        assert_eq!((level.spawn_x, level.spawn_z), (landing.x, landing.z));
        assert_eq!(level.player_position, Some(feet.to_array()));
        Ok(())
    }

    #[test]
    fn continents_direct_launch_only_publishes_a_validated_start() -> Result<()> {
        let root = tempfile::tempdir()?;
        let dir = root.path().join("direct");
        let config = WorldConfig {
            seed: 42,
            generator: zc_voxel::GeneratorId::Continents,
            save_dir: Some(dir.clone()),
            workers: 1,
            ..Default::default()
        };
        let open = |config| Play::open(config, &Settings::default(), [[0; 3]; 256], None);
        let limited = WorldConfig {
            memory_budget_bytes: 1 << 20,
            ..config.clone()
        };
        assert!(open(limited.clone()).is_err());
        assert!(!dir.exists());

        std::fs::create_dir(&dir)?;
        assert!(open(limited.clone()).is_err());
        assert!(std::fs::read_dir(&dir)?.next().is_none());
        let mut play = open(config.clone())?;
        let level = zc_world_store::Level::read(&dir)?;
        assert!(level.spawn_ready);
        assert_eq!(level.player_position, Some([705.5, 87., -7.5]));
        assert_eq!(level.player_flying, Some(false));
        assert_eq!(level.player_creative, Some(true));
        play.prepare_close()?;
        drop(play);
        let path = dir.join("level.dat");
        let original = std::fs::read(&path)?;
        assert!(open(limited).is_err());
        assert!(matches!(
            zc_world_store::SaveWorker::create_new(&dir, level),
            Err(zc_world_store::Error::Io(e)) if e.kind() == std::io::ErrorKind::AlreadyExists
        ));
        assert_eq!(std::fs::read(&path)?, original);
        assert_eq!(
            open(config)?.game.player.position,
            Vec3::new(705.5, 87., -7.5)
        );
        Ok(())
    }

    #[test]
    fn continents_noclip_can_resume_and_escape_solid_rock() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let config = WorldConfig {
            seed: 42,
            generator: zc_voxel::GeneratorId::Continents,
            save_dir: Some(dir.path().to_owned()),
            workers: 2,
            render_distance: 2,
            ..Default::default()
        };
        let open = || Play::open(config.clone(), &Settings::default(), [[0; 3]; 256], None);
        let mut play = open()?;
        let feet = Vec3::new(705.5, -20., -7.5);
        for y in -21..=-16 {
            play.world.set_block(705, y, -8, BlockId::STONE)?;
        }
        for y in -15..=-12 {
            play.world.set_block(705, y, -8, BlockId::AIR)?;
        }
        play.game.player.teleport(feet);
        play.game.player.set_flying(true);
        play.game.player.noclip = true;
        play.prepare_close()?;
        drop(play);

        let mut play = open()?;
        assert_eq!(play.game.player.position, feet);
        assert_eq!(play.world.block(705, -20, -8), BlockId::STONE);
        assert_eq!(play.world.block(705, -19, -8), BlockId::STONE);
        let mut input = Input::default();
        input.controls.jump = true;
        for _ in 0..32 {
            play.advance(zc_game::TICK, input.clone())?;
        }
        assert!((-15.0..-14.0).contains(&play.game.player.position.y));
        assert!(play.game.player.noclip);
        play.game.player.set_flying(false);
        play.prepare_close()?;
        drop(play);
        let walker = open()?;
        assert!(!walker.game.player.flying);
        assert!(!walker.game.player.noclip);
        Ok(())
    }

    #[test]
    fn continents_returns_to_saved_feet_in_either_vertical_extension() {
        let dir = tempfile::tempdir().unwrap();
        let config = WorldConfig {
            seed: 42,
            generator: zc_voxel::GeneratorId::Continents,
            save_dir: Some(dir.path().to_owned()),
            workers: 2,
            ..Default::default()
        };
        let open =
            || Play::open(config.clone(), &Settings::default(), [[0; 3]; 256], None).unwrap();
        let mut play = open();
        let start = play.game.player.position;
        assert!(!play.game.player.flying);
        let x = start.x.floor() as i32;
        let z = start.z.floor() as i32;
        assert_eq!((x, z), (705, -8));
        assert!(play.world.block(x, start.y as i32 - 1, z).def().is_solid);
        for (y, flying) in [(-20, false), (300, true)] {
            let feet = Vec3::new(start.x, y as f32, start.z);
            for (dy, b) in [(-1, BlockId::GLASS), (0, BlockId::AIR), (1, BlockId::AIR)] {
                play.world.set_block(x, y + dy, z, b).unwrap();
            }
            play.game.player.teleport(feet);
            play.game.player.set_flying(flying);
            play.prepare_close().unwrap();
            drop(play);
            play = open();
            assert_eq!(play.game.player.position, feet);
            assert_eq!(play.game.player.flying, flying);
            let sample = play.world.generator().sample_at(x, z);
            assert_eq!(
                play.world.resident_climate(x, z),
                Some((sample.temperature, sample.humidity))
            );
            assert_eq!(play.world.block(x, y - 1, z), BlockId::GLASS);
            assert!(
                play.world
                    .set_block(x, y - 1, z, BlockId::GLOWSTONE)
                    .unwrap()
            );
        }
    }

    #[test]
    fn continents_fall_recovery_is_independent_of_frame_grouping() -> Result<()> {
        let fall = |batch: u32| -> Result<_> {
            let mut play = Play::open(
                WorldConfig {
                    seed: 42,
                    generator: zc_voxel::GeneratorId::Continents,
                    workers: 1,
                    render_distance: 2,
                    ..Default::default()
                },
                &Settings::default(),
                [[0; 3]; 256],
                None,
            )?;
            for y in -64..=-61 {
                play.world.set_block(705, y, -8, BlockId::AIR)?;
            }
            let player = &mut play.game.player;
            player.teleport(Vec3::new(705.5, -63.99, -7.5));
            player.velocity.y = -5.;
            let mut input = Input::default();
            input.controls.movement.y = 1.;
            for _ in 0..8 / batch {
                assert_eq!(
                    play.advance(zc_game::TICK * f64::from(batch), input.clone())?,
                    batch
                );
            }
            let player = play.game.player;
            assert!(player.position.y > 0.);
            Ok((player.position, player.velocity, player.flying))
        };
        assert_eq!(fall(1)?, fall(8)?);
        Ok(())
    }

    #[test]
    fn continents_recovers_below_an_edited_foundation_and_on_reopen() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let config = WorldConfig {
            seed: 42,
            generator: zc_voxel::GeneratorId::Continents,
            save_dir: Some(dir.path().to_owned()),
            workers: 1,
            render_distance: 2,
            ..Default::default()
        };
        let open = || Play::open(config.clone(), &Settings::default(), [[0; 3]; 256], None);
        let mut play = open()?;
        let start = play.game.player.position;
        let bottom = play.world.bounds().min_y();
        for y in bottom..=bottom + 3 {
            play.world.set_block(705, y, -8, BlockId::AIR)?;
        }
        play.game
            .player
            .teleport(start.with_y(bottom as f32 + 0.25));
        for _ in 0..60 {
            play.advance(zc_game::TICK, Input::default())?;
            if play.game.player.position.y > 0. {
                break;
            }
        }
        assert_eq!(play.game.player.position, start);
        assert!(!play.game.player.flying);
        assert_eq!(play.game.player.velocity, Vec3::ZERO);
        // Simulate metadata saved by an earlier build during a fall.
        play.game.player.teleport(start.with_y(-500.));
        play.prepare_close()?;
        drop(play);
        let play = open()?;
        assert_eq!(play.game.player.position, start);
        assert!(!play.game.player.flying);
        assert_eq!(play.world.block(705, bottom, -8), BlockId::AIR);
        Ok(())
    }

    #[test]
    fn continents_recovers_in_flight_when_home_is_blocked() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let config = WorldConfig {
            seed: 42,
            generator: zc_voxel::GeneratorId::Continents,
            save_dir: Some(dir.path().to_owned()),
            workers: 1,
            render_distance: 1,
            ..Default::default()
        };
        let open = || Play::open(config.clone(), &Settings::default(), [[0; 3]; 256], None);
        let mut play = open()?;
        for z in -20..=4 {
            for x in 693..=717 {
                play.world.set_block(x, 319, z, BlockId::GLASS)?;
            }
        }
        assert!(find_spawn(&play.world, 705, -8).is_err());
        let reef = ChunkPos::from_world(769, -936);
        play.world.load_square(reef, 1)?;
        assert!(find_spawn(&play.world, 769, -936).is_err());
        let below = Vec3::new(769.5, -100., -935.5);
        play.game.player.teleport(below);
        play.game.player.set_creative(false);
        play.advance(zc_game::TICK, Input::default())?;
        assert_eq!(play.game.center(), reef);
        assert!(play.world.chunk(ChunkPos::from_world(705, -8)).is_none());
        assert!(play.game.player.flying);
        assert!(!play.game.player.creative);
        let hover = play.game.player.position;
        assert!(hover.y > 65.);
        assert_eq!(play.world.get(BlockPos::from_point(hover)), BlockId::AIR);

        // A previous build could save a walk below the same offshore column.
        play.game.player.set_flying(false);
        play.game.player.teleport(below);
        play.prepare_close()?;
        drop(play);
        let mut reopened = open()?;
        assert_eq!(reopened.game.player.position, hover);
        assert!(reopened.game.player.flying);
        assert!(!reopened.game.player.creative);
        reopened.prepare_close()?;
        drop(reopened);
        let resumed = open()?;
        assert_eq!(resumed.game.player.position, hover);
        assert!(resumed.game.player.flying);
        assert!(!resumed.game.player.creative);
        Ok(())
    }

    #[test]
    fn continents_position_without_flight_flag_keeps_previous_default() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut level =
            zc_world_store::Level::new("Earlier", 42, zc_voxel::GeneratorId::Continents);
        level.player_position = Some([705.5, 300., -7.5]);
        let entry = zc_world_store::Catalog::new(dir.path()).create_level(level)?;
        let play = Play::open(
            WorldConfig {
                seed: 42,
                generator: zc_voxel::GeneratorId::Continents,
                save_dir: Some(entry.dir),
                workers: 1,
                ..Default::default()
            },
            &Settings::default(),
            [[0; 3]; 256],
            None,
        )?;
        assert!(play.game.player.flying);
        assert_eq!(play.game.player.position.y, 300.);
        Ok(())
    }

    #[test]
    fn normal_spawn_sees_ground_through_grass_but_avoids_water() {
        let mut world = World::new(WorldConfig {
            seed: 42,
            workers: 1,
            ..Default::default()
        })
        .unwrap();
        world.load_square(ChunkPos::new(0, 0), 1).unwrap();
        world.set_block(8, 69, 8, BlockId::TALL_GRASS).unwrap();
        assert_eq!(find_spawn(&world, 8, 8).unwrap(), Vec3::new(8., 84., 8.));
        world.set_block(8, 69, 8, BlockId::WATER).unwrap();
        let spawn = find_spawn(&world, 8, 8).unwrap();
        assert_ne!((spawn.x, spawn.z), (8., 8.));
    }
}

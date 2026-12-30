//! Bridge between the display-independent game and a resident streaming world.
use crate::Settings;
use anyhow::{Context, Result};
use glam::Vec3;
use zc_environment::weather::Climate;
use zc_game::{Input, Session, Terrain, scenes};
use zc_meshing::Tiles;
use zc_voxel::{BlockId, BlockPos, ChunkPos};
use zc_world::{World, WorldConfig};

pub struct Play {
    pub world: World,
    pub game: Session,
}

struct ResidentTerrain<'a>(&'a mut World);

impl Terrain for ResidentTerrain<'_> {
    fn block(&self, pos: BlockPos) -> Option<BlockId> {
        self.0.resident_block(pos)
    }
    fn edit(&mut self, pos: BlockPos, block: BlockId) -> Result<bool> {
        Ok(self.0.set_block(pos.x, pos.y, pos.z, block)?)
    }
    fn climate(&self, x: i32, z: i32) -> Option<Climate> {
        let column = self.0.generator().column(x as f32, z as f32);
        Some(Climate {
            temperature: column.temperature,
            humidity: column.humidity,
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
        let mut world = World::new(config)?;
        world.set_tiles(tiles);
        let mut game = Session::new(seed, Vec3::ZERO, settings.weather());
        if let Some(name) = fixture {
            let (camera, time) =
                scenes::scene(name).with_context(|| format!("unknown scene '{name}'"))?;
            game.player = camera;
            game.environment.clock.set(time);
            game.environment.clock.frozen = true;
            world.load_square(game.center(), 1)?;
        } else {
            let (x, z) = world
                .level()
                .map_or((8, 8), |level| (level.spawn_x, level.spawn_z));
            world.load_square(ChunkPos::from_world(x, z), 1)?;
            game.player.teleport(find_spawn(&world, x, z));
        }
        let mut play = Self { world, game };
        play.refresh_climate();
        Ok(play)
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
        self.refresh_climate();
        self.world.settle(self.game.center())?;
        Ok(())
    }

    pub fn prepare_close(&mut self) -> Result<()> {
        self.world.cancel_map();
        self.world.prepare_close()?;
        Ok(())
    }
}

fn find_spawn(world: &World, x: i32, z: i32) -> Vec3 {
    // Prefer the recorded point and the nearest gently sloping patch. Use the
    // loaded surface so existing structures and edits cannot bury a player.
    let surface = |x: i32, z: i32| {
        world
            .surface(x, z)
            .filter(|(block, _)| block.def().is_solid && !block.def().is_fluid)
            .map(|(_, h)| i32::from(h))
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
                    return Vec3::new(cx as f32, (h + 16) as f32, cz as f32);
                }
            }
        }
    }
    let height = world.surface(x, z).map_or_else(
        || world.generator().column(x as f32, z as f32).height,
        |(_, y)| i32::from(y),
    );
    Vec3::new(x as f32, (height.max(64) + 16) as f32, z as f32)
}

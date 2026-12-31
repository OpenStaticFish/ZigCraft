use glam::Vec3;
use zc_client::Play;
use zc_game::Event;
use zc_platform::audio::{Ambience, Audio, Cue, Material};
use zc_voxel::{BlockId as B, BlockPos};
use zc_world::World;

#[derive(Default)]
pub(super) struct Soundscape {
    next_probe: Option<u64>,
}

impl Soundscape {
    pub(super) fn update(&mut self, audio: &mut Audio, play: &mut Play, in_world: bool) {
        let game = &mut play.game;
        if in_world && audio.enabled() {
            audio
                .mixer
                .listen(game.eye(), game.player.forward(), Vec3::Y);
            // Probe resident columns at 10 Hz, including while standing still.
            // Start the three beds before accepting a burst of one-shots.
            if self.next_probe.is_none_or(|next| game.ticks >= next) {
                audio.ambience(surroundings(&play.world, game));
                self.next_probe = Some(game.ticks + 6);
            }
            for event in game.drain_events() {
                audio.cue(cue(event));
            }
        } else {
            game.drain_events().for_each(drop);
            if self.next_probe.take().is_some() {
                // Clear already queued world sound once on pause, leaving
                // subsequent settings and menu cues free to finish.
                audio.stop_all();
            }
        }
        audio.update();
    }
}

fn material(block: B) -> Material {
    match block {
        B::WOOD
        | B::BIRCH_LOG
        | B::SPRUCE_LOG
        | B::JUNGLE_LOG
        | B::ACACIA_LOG
        | B::MANGROVE_LOG
        | B::MANGROVE_ROOTS
        | B::BAMBOO => Material::Wood,
        B::GRASS
        | B::DIRT
        | B::SAND
        | B::RED_SAND
        | B::GRAVEL
        | B::CLAY
        | B::MUD
        | B::SNOW_BLOCK
        | B::COARSE_DIRT
        | B::ROOTED_DIRT
        | B::PODZOL
        | B::MYCELIUM
        | B::LEAVES
        | B::BIRCH_LEAVES
        | B::SPRUCE_LEAVES
        | B::JUNGLE_LEAVES
        | B::ACACIA_LEAVES
        | B::MANGROVE_LEAVES => Material::Earth,
        _ if !block.def().is_solid => Material::Earth,
        _ => Material::Stone,
    }
}

fn cue(event: Event) -> Cue {
    match event {
        Event::Edited { pos, before, after } => {
            let center = pos.as_vec3() + Vec3::splat(0.5);
            match after {
                B::AIR => Cue::Break(material(before), center),
                B::WATER => Cue::Pour(center),
                _ => Cue::Place(material(after), center),
            }
        }
        Event::Landed(block) => Cue::Land(material(block)),
        Event::Footstep(block) => Cue::Step(material(block)),
        Event::Water { entered: true } => Cue::EnterWater,
        Event::Water { entered: false } => Cue::ExitWater,
    }
}

fn surroundings(world: &World, game: &zc_game::Session) -> Ambience {
    let eye = game.player.eye();
    let BlockPos { x, y, z } = BlockPos::from_point(eye);
    let exposure = (f32::from(world.light(x, y, z).sky()) / 15.).powi(2);
    let weather = game.environment.snapshot().weather;
    let gust = (weather.wind.length() / 5.).min(1.);
    let overcast =
        ((weather.coverage - 0.45) * 1.8 + (1. - weather.visibility) * 0.6).clamp(0., 1.);
    let mut nearest = 10_f32;
    for dx in -9..=9 {
        for dz in -9..=9 {
            let (cx, cz) = (x.saturating_add(dx), z.saturating_add(dz));
            if let Some((B::WATER, height)) = world.surface(cx, cz) {
                let surface = Vec3::new(cx as f32 + 0.5, f32::from(height) + 1., cz as f32 + 0.5);
                nearest = nearest.min(eye.distance(surface));
            }
        }
    }
    let shore = if game.player.ankles_in_water(|p| world.resident_block(p)) == Some(true) {
        1.
    } else {
        1. - nearest / 10.
    };
    Ambience {
        wind: exposure * gust * (1. - shore * 0.55) * (1. - overcast * 0.4),
        shore,
        weather: exposure * overcast,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_use_the_material_added_or_removed_at_the_block_center() {
        let pos = BlockPos::new(-2, 66, 3);
        let center = Vec3::new(-1.5, 66.5, 3.5);
        assert_eq!(
            cue(Event::Edited {
                pos,
                before: B::BIRCH_LOG,
                after: B::AIR
            }),
            Cue::Break(Material::Wood, center)
        );
        assert_eq!(
            cue(Event::Edited {
                pos,
                before: B::WATER,
                after: B::COBBLESTONE
            }),
            Cue::Place(Material::Stone, center)
        );
        assert_eq!(
            cue(Event::Edited {
                pos,
                before: B::AIR,
                after: B::WATER
            }),
            Cue::Pour(center)
        );
        assert_eq!(cue(Event::Footstep(B::GRASS)), Cue::Step(Material::Earth));
    }

    #[test]
    fn local_edits_distance_and_weather_rebalance_the_beds() -> anyhow::Result<()> {
        let mut play = Play::open(
            zc_world::WorldConfig {
                generator: zc_voxel::GeneratorId::Flat,
                render_distance: 1,
                workers: 1,
                ..Default::default()
            },
            &Default::default(),
            [[0; 3]; 256],
            None,
        )?;
        let game = &mut play.game;
        let world = &mut play.world;
        game.player.teleport(Vec3::new(0.5, 65., 0.5));
        game.environment.profile = Default::default();
        let dry = surroundings(world, game);
        assert!(dry.wind > 0. && dry.shore == 0. && dry.weather == 0.);
        world.set_block(-2, 65, 0, B::WATER)?;
        let near = surroundings(world, game);
        assert!(near.shore > 0.7 && near.wind < dry.wind);
        game.player.teleport(Vec3::new(7.5, 65., 0.5));
        game.environment.profile.coverage = 1.;
        let far = surroundings(world, game);
        assert!(far.shore < near.shore && far.weather > 0.8);
        world.set_block(-2, 65, 0, B::AIR)?;
        assert_eq!(surroundings(world, game).shore, 0.);
        Ok(())
    }
}

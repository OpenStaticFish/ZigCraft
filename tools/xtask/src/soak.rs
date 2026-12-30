//! Exercise the actual streaming and save workers across repeated world opens.
//! Each checkpoint compares the two sides of an edited region boundary with
//! their independent, freshly loaded and fully rebuilt counterparts.
use anyhow::{Context, Result, ensure};
use zc_voxel::{BlockId as B, ChunkPos, GeneratorId};
use zc_world::{MeshChange, World, WorldConfig};
use zc_world_store::Catalog;

#[derive(clap::Args)]
pub struct Args {
    #[arg(long, default_value = "normal")]
    world: String,
    #[arg(long, default_value_t = 12345)]
    seed: u64,
    /// Number of save, eviction and reopen cycles.
    #[arg(long, default_value_t = 8, value_parser = clap::value_parser!(u32).range(1..=10000))]
    rounds: u32,
    /// Distance traveled in chunks between forced teleports.
    #[arg(long, default_value_t = 32, value_parser = clap::value_parser!(i32).range(1..=4096))]
    steps: i32,
    #[arg(long, default_value_t = 3, value_parser = clap::value_parser!(i32).range(1..=16))]
    radius: i32,
    #[arg(long, default_value_t = 4, value_parser = clap::value_parser!(u32).range(1..=32))]
    workers: u32,
}

#[derive(Default)]
struct Peak {
    bytes: usize,
    in_flight: usize,
    saves: usize,
    uploads: usize,
}

impl Peak {
    fn observe(&mut self, world: &World, config: &WorldConfig) -> Result<()> {
        let s = world.stats();
        self.bytes = self.bytes.max(s.bytes);
        self.in_flight = self.in_flight.max(s.in_flight);
        self.saves = self.saves.max(s.save_queue);
        self.uploads = self.uploads.max(s.upload_queue);
        ensure!(
            s.in_flight <= config.workers * 2,
            "worker queue exceeded bound: {s:?}"
        );
        ensure!(
            s.save_queue <= 16 && s.save_failures == 0,
            "save pressure: {s:?}"
        );
        ensure!(
            !s.budget_limited && s.bytes <= config.memory_budget_bytes,
            "residency budget exceeded: {s:?}"
        );
        Ok(())
    }
}

fn finish(world: &mut World) -> Result<()> {
    world.flush()?;
    let s = world.stats();
    ensure!(
        s.in_flight == 0 && s.queued == 0 && s.save_queue == 0 && s.save_failures == 0,
        "unfinished work after flush: {s:?}"
    );
    Ok(())
}

fn check(world: &mut World, center: ChunkPos, block: B, reference: &[MeshChange]) -> Result<()> {
    world.settle(center)?;
    let (x, z) = center.origin();
    ensure!(
        world.block(x + 15, 207, z + 8) == block,
        "lost block at {center:?}"
    );
    let light = world.light(x + 16, 207, z + 8).rgb();
    ensure!(
        light == block.def().light_emission.map(|v| v.saturating_sub(1)),
        "unexpected propagated light {light:?} at {center:?}"
    );
    let changes = world.drain_meshes();
    for prior in reference {
        ensure!(
            !world.mesh_is_current(prior),
            "stale generation still visible"
        );
        let expected = prior.mesh.as_ref().context("no reference mesh")?;
        let actual = changes
            .iter()
            .find(|m| m.pos == prior.pos)
            .and_then(|m| m.mesh.as_ref())
            .context("missing rebuilt mesh")?;
        ensure!(
            actual.solid == expected.solid
                && actual.cutout == expected.cutout
                && actual.fluid == expected.fluid,
            "rebuilt seam mesh differs at {:?}",
            prior.pos
        );
    }
    finish(world)
}

pub fn run(args: Args) -> Result<()> {
    let generator = GeneratorId::parse(&args.world).context("unknown soak generator")?;
    let tmp = tempfile::tempdir()?;
    let entry = Catalog::new(tmp.path()).create("Stream soak", args.seed, generator)?;
    let config = WorldConfig {
        generator,
        seed: args.seed,
        render_distance: args.radius,
        workers: args.workers as usize,
        save_dir: Some(entry.dir),
        name: entry.level.name,
        ..Default::default()
    };
    let mut peak = Peak::default();
    for round in 0..args.rounds {
        // Visit seams at negative, zero and positive region coordinates.
        // On each return replace the emitter and invalidate both sides.
        let seam = match round % 3 {
            0 => -1,
            1 => -33,
            _ => 31,
        };
        let center = ChunkPos::new(seam, -seam - 2);
        let east = ChunkPos::new(seam + 1, center.z);
        let (x, z) = center.origin();
        let block = if round % 2 == 0 {
            B::GLOWSTONE
        } else {
            B::TORCH
        };
        let mut world = World::new(config.clone())?;
        world.settle(center)?;
        world.drain_meshes();
        world.set_block(x + 16, 207, z + 8, B::AIR)?;
        ensure!(
            world.set_block(x + 15, 207, z + 8, block)?,
            "expected a new emitter"
        );
        // An adjacent water edit also exercises translucent uploads and the
        // dirty-section path across the y=208 section boundary.
        world.set_block(
            x + 16,
            208,
            z + 8,
            if round % 2 == 0 { B::WATER } else { B::GLASS },
        )?;
        world.settle_loaded()?;
        let reference: Vec<_> = world
            .drain_meshes()
            .into_iter()
            .filter(|change| [center, east].contains(&change.pos))
            .collect();
        ensure!(reference.len() == 2, "both seam meshes must change");
        for n in 1..=args.steps {
            let travel = ChunkPos::new(seam + n, center.z + n / 4);
            world.tick(travel)?;
            peak.observe(&world, &config)?;
            if n % 8 == 0 {
                world.settle(travel)?;
                world.drain_meshes();
            } else {
                world.drain_meshes_budget(256 * 1024);
            }
        }
        let far = ChunkPos::new(seam - 128, center.z + 96);
        world.tick(far)?;
        world.set_paused(true);
        world.tick(center)?;
        world.set_paused(false);
        world.settle(far)?;
        ensure!(
            world.chunk(center).is_none() && world.chunk(east).is_none(),
            "teleport failed to evict edited chunks"
        );
        world.drain_meshes();
        peak.observe(&world, &config)?;
        check(&mut world, center, block, &reference)?;
        drop(world);
        // An independent worker pool must recover the identical mesh even
        // when all jobs complete serially.
        let mut reopened = World::new(WorldConfig {
            workers: 1,
            ..config.clone()
        })?;
        check(&mut reopened, center, block, &reference)?;
        println!("Cycle {}/{} passed at {:?}", round + 1, args.rounds, center);
    }
    println!(
        "{} chunks traveled, {} verified seam rebuilds, peak resident {} MiB, jobs {}, saves {}, uploads {}",
        u64::from(args.rounds) * args.steps as u64,
        args.rounds * 4,
        peak.bytes.div_ceil(1 << 20),
        peak.in_flight,
        peak.saves,
        peak.uploads
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn evict_and_reload_both_meshes_with_a_fresh_worker_pool() -> Result<()> {
        run(Args {
            world: "flat".into(),
            seed: 7,
            rounds: 4,
            steps: 2,
            radius: 1,
            workers: 2,
        })
    }
}

use std::fs;
use tempfile::tempdir;
use zc_voxel::{BlockId as B, BlockPos, ChunkPos, GeneratorId, PackedLight};
use zc_world::{MapView, World, WorldConfig, lighting};
use zc_world_store::{Catalog, PlayerMode, Reader, region};
use zc_worldgen::{Generator, OverworldRevision};

const CENTER: ChunkPos = ChunkPos::new(0, 0);
const EAST: ChunkPos = ChunkPos::new(1, 0);

#[test]
fn continents_signed_edits_survive_eviction_return_and_reversion() {
    let dir = tempdir().unwrap();
    let config = WorldConfig {
        generator: GeneratorId::Continents,
        seed: 42,
        workers: 2,
        render_distance: 2,
        save_dir: Some(dir.path().to_owned()),
        ..Default::default()
    };
    let home = ChunkPos::new(-1, -1);
    let points = [
        (-1, 191, -1),
        (-16, 192, -16),
        (-1, 319, -1),
        (-16, -1, -16),
        (-1, -64, -1),
        (-16, 256, -16),
    ];
    let original;
    {
        let mut world = World::new(config.clone()).unwrap();
        world.settle(home).unwrap();
        assert_eq!(world.active_render_distance(), 2);
        assert!(world.stats().bytes >= 13 * 288 * 1024);
        original = points.map(|(x, y, z)| world.block(x, y, z));
        for (x, y, z) in points {
            assert!(world.set_block(x, y, z, B::GLOWSTONE).unwrap());
        }
        world.record_position([-1.5, -19., -1.5], PlayerMode::WALKING_START);
        world.load_square(ChunkPos::new(250, -60), 0).unwrap();
        assert!(world.chunk(home).is_none());
        world.load_square(home, 0).unwrap();
        assert_eq!(
            points.map(|(x, y, z)| world.block(x, y, z)),
            [B::GLOWSTONE; 6]
        );
        world.prepare_close().unwrap();
    }
    {
        let mut world = World::new(config.clone()).unwrap();
        assert_eq!(
            world.level().unwrap().player_position,
            Some([-1.5, -19., -1.5])
        );
        world.load_square(home, 1).unwrap();
        for ((x, y, z), b) in points.into_iter().zip(original) {
            assert_eq!(world.block(x, y, z), B::GLOWSTONE);
            assert!(world.set_block(x, y, z, b).unwrap());
        }
        world.record_position(
            [-1.5, 301., -1.5],
            PlayerMode {
                flying: true,
                ..PlayerMode::WALKING_START
            },
        );
        world.prepare_close().unwrap();
    }
    let mut world = World::new(config).unwrap();
    assert_eq!(
        world.level().unwrap().player_position,
        Some([-1.5, 301., -1.5])
    );
    world.load_square(home, 0).unwrap();
    assert_eq!(points.map(|(x, y, z)| world.block(x, y, z)), original);
}

#[test]
fn overworld_reopens_edits_and_extends_the_saved_revision() {
    let west = ChunkPos::new(-1, 0);
    for revision in [
        OverworldRevision::V3,
        OverworldRevision::V4,
        OverworldRevision::V5,
    ] {
        let root = tempdir().unwrap();
        if revision == OverworldRevision::V3 {
            fs::write(
                root.path().join("level.dat"),
                br#"{"generator_index":0,"seed":42}"#,
            )
            .unwrap();
        } else if revision == OverworldRevision::V4 {
            fs::write(
                root.path().join("level.dat"),
                br#"{"craftination_v2":{"generator_index":0,"seed":42,"overworld_revision":4}}"#,
            )
            .unwrap();
        }
        let config = WorldConfig {
            seed: 42,
            save_dir: Some(root.path().to_owned()),
            workers: 1,
            ..Default::default()
        };
        {
            let mut world = World::new(config.clone()).unwrap();
            world.load_square(CENTER, 0).unwrap();
            assert!(world.set_block(0, 200, 0, B::COBBLESTONE).unwrap());
            world.prepare_close().unwrap();
        }
        assert!(Reader::new(root.path()).load(west).unwrap().is_none());
        let mut world = World::new(config).unwrap();
        assert_eq!(world.level().unwrap().overworld_revision, revision);
        world.load_square(CENTER, 1).unwrap();
        assert_eq!(world.block(0, 200, 0), B::COBBLESTONE);
        let expected =
            Generator::with_revision(GeneratorId::Overworld, 42, Default::default(), revision)
                .generate(west);
        let actual = world.chunk(west).unwrap();
        assert_eq!(actual.heightmap, expected.heightmap);
        assert_eq!(actual.blocks, expected.blocks);
        assert_eq!(actual.biomes, expected.biomes);
    }
}

#[test]
fn overworld_workers_agree_across_negative_borders_and_arrival_orders() {
    let generate = |workers, first| {
        let mut world = World::new(WorldConfig {
            workers,
            seed: 1337,
            ..Default::default()
        })
        .unwrap();
        world.load_square(first, 0).unwrap();
        world.load_square(ChunkPos::new(-1, -1), 1).unwrap();
        let mut chunks: Vec<_> = world
            .chunks()
            .map(|c| {
                (
                    (c.pos.x, c.pos.z),
                    *c.heightmap,
                    *c.biomes,
                    c.blocks.clone(),
                )
            })
            .collect();
        chunks.sort_by_key(|c| c.0);
        assert_eq!(chunks.len(), 9);
        chunks
    };
    assert!(generate(1, CENTER) == generate(4, ChunkPos::new(-2, -2)));
}

fn flat() -> WorldConfig {
    WorldConfig {
        generator: GeneratorId::Flat,
        workers: 2,
        render_distance: 1,
        ..Default::default()
    }
}

#[test]
fn resident_query_distinguishes_known_air_from_an_unloaded_column() {
    let mut world = World::new(flat()).unwrap();
    let pos = BlockPos::new(-1, 65, -1);
    assert_eq!(world.resident_block(pos), None);
    world.load_square(pos.chunk(), 0).unwrap();
    assert_eq!(world.resident_block(pos), Some(B::AIR));
    assert_eq!(
        world.resident_block(BlockPos::new(-1, 64, -1)),
        Some(B::GRASS)
    );
    for y in [-1, 0, 65, 256] {
        assert_eq!(world.resident_block(BlockPos::new(0, y, -1)), None);
    }
    assert_eq!(
        world.resident_block(BlockPos::new(-1, 256, -1)),
        Some(B::AIR)
    );
}

#[test]
fn legacy_lighting_hashes_match_zig_016() {
    // The generation crate owns the one shared set of Zig 0.16 fixtures.
    // The final field is CRC32 of the original little-endian packed light.
    let mut failed = Vec::new();
    for row in include_str!("../../worldgen/tests/chunks.txt").lines() {
        let fields: Vec<_> = row.split_ascii_whitespace().collect();
        let id = GeneratorId::from_index(fields[0].parse().unwrap()).unwrap();
        let seed = fields[1].parse().unwrap();
        let pos = ChunkPos::new(fields[2].parse().unwrap(), fields[3].parse().unwrap());
        let mut chunk =
            Generator::with_revision(id, seed, Default::default(), OverworldRevision::V3)
                .generate(pos);
        lighting::seed_generation(&mut chunk, id);
        let mut bytes = vec![0; chunk.light.len() * 2];
        for (pair, value) in bytes
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .zip(chunk.light.iter())
        {
            *pair = value.0.to_le_bytes();
        }
        let actual = crc32fast::hash(&bytes);
        if actual != u32::from_str_radix(fields[7], 16).unwrap() {
            failed.push((row, actual));
        }
    }
    assert!(failed.is_empty(), "{} mismatches: {failed:?}", failed.len());
}

#[test]
fn draining_a_kelp_stack_updates_lower_sections_and_the_neighbor_bank() {
    let mut world = World::new(flat()).unwrap();
    world.load_square(CENTER, 1).unwrap();
    for y in 79..101 {
        world.set_block(15, y, 4, B::KELP).unwrap();
    }
    world.set_block(16, 79, 4, B::WATER).unwrap();
    world.set_block(15, 101, 4, B::WATER).unwrap();
    world.settle_loaded().unwrap();
    let wet = world.drain_meshes();
    let fluid = |changes: &[zc_world::MeshChange], pos| {
        changes
            .iter()
            .find(|m| m.pos == pos)
            .unwrap()
            .mesh
            .as_ref()
            .unwrap()
            .fluid
            .clone()
    };
    assert!(fluid(&wet, CENTER).iter().any(|v| v.pos[1] == 79.));
    assert_eq!(fluid(&wet, EAST).len(), 30);

    // Break the stack without changing the cap or attenuation of the
    // edited cell. Lower sections cannot rely on a lighting invalidation.
    world.set_block(15, 99, 4, B::AIR).unwrap();
    world.settle_loaded().unwrap();
    let dry = world.drain_meshes();
    assert!(fluid(&dry, CENTER).iter().all(|v| v.pos[1] >= 100.));
    assert_eq!(fluid(&dry, EAST).len(), 36);
}

#[test]
fn crossing_a_seam_edits_both_meshes_and_reloads_by_directory() {
    let root = tempdir().unwrap();
    let catalog = Catalog::new(root.path());
    let a = catalog.create("A", 12345, GeneratorId::Flat).unwrap();
    let b = catalog.create("B", 12345, GeneratorId::Flat).unwrap();
    let config = WorldConfig {
        save_dir: Some(a.dir.clone()),
        ..flat()
    };
    {
        let mut world = World::new(config.clone()).unwrap();
        world.load_square(CENTER, 1).unwrap();
        assert_eq!(world.drain_meshes().len(), 9);
        assert_eq!(world.stats().queued, 0);
        assert!(!world.set_block(15, 64, 4, B::GRASS).unwrap());
        assert!(!world.set_block(15, 256, 4, B::STONE).unwrap());
        assert!(!world.set_block(105, 5, 4, B::STONE).unwrap());
        let revision = world.map_revision();
        assert!(world.set_block(15, 64, 4, B::AIR).unwrap());
        assert_eq!(world.surface(15, 4), Some((B::DIRT, 63)));
        assert!(world.map_revision() > revision);
        assert!(world.set_block(16, 65, 4, B::COBBLESTONE).unwrap());
        world.settle_loaded().unwrap();
        assert_eq!(world.light(15, 64, 4), PackedLight::DAYLIGHT);
        let changes = world.drain_meshes();
        assert!(changes.iter().any(|m| m.pos == CENTER && m.mesh.is_some()));
        assert!(changes.iter().any(|m| m.pos == EAST && m.mesh.is_some()));
        world.flush().unwrap();
    }
    catalog.rename(&a.dir, "A renamed").unwrap();
    let mut world = World::new(config).unwrap();
    world.settle(CENTER).unwrap();
    assert_eq!(world.block(15, 64, 4), B::AIR);
    assert_eq!(world.block(16, 65, 4), B::COBBLESTONE);
    assert_eq!(world.level().unwrap().name, "A renamed");
    let mut other = World::new(WorldConfig {
        save_dir: Some(b.dir.clone()),
        ..flat()
    })
    .unwrap();
    other.settle(CENTER).unwrap();
    assert_eq!(other.block(15, 64, 4), B::GRASS);
    assert_eq!(other.block(16, 65, 4), B::AIR);
}

#[test]
fn lights_cross_seams_and_removal_keeps_independent_sources() {
    let mut world = World::new(flat()).unwrap();
    world.settle(CENTER).unwrap();
    world.set_block(15, 67, 8, B::GLOWSTONE).unwrap();
    world.set_block(22, 67, 8, B::TORCH).unwrap();
    world.settle_loaded().unwrap();
    assert_eq!(world.light(16, 67, 8).rgb(), [14, 13, 9]);
    world.set_block(15, 67, 8, B::AIR).unwrap();
    world.settle_loaded().unwrap();
    assert_eq!(world.light(16, 67, 8).rgb(), [9, 5, 0]);
    world.set_block(22, 67, 8, B::AIR).unwrap();
    world.settle_loaded().unwrap();
    assert_eq!(world.light(16, 67, 8).rgb(), [0; 3]);
    assert_eq!(world.light(16, 67, 8).sky(), 15);
}

#[test]
fn opening_and_closing_a_tunnel_relights_through_zero() {
    let mut world = World::new(flat()).unwrap();
    world.settle(CENTER).unwrap();
    for x in -4..4 {
        world.set_block(x, 59, 3, B::AIR).unwrap();
    }
    world.settle_loaded().unwrap();
    assert_eq!(world.light(-1, 59, 3).sky(), 0);
    for y in 60..=64 {
        world.set_block(1, y, 3, B::AIR).unwrap();
    }
    world.settle_loaded().unwrap();
    assert_eq!(world.light(-1, 59, 3).sky(), 13);
    world.set_block(1, 64, 3, B::WATER).unwrap();
    world.settle_loaded().unwrap();
    assert_eq!(world.light(-1, 59, 3).sky(), 11);
    world.set_block(1, 64, 3, B::STONE).unwrap();
    world.settle_loaded().unwrap();
    assert_eq!(world.light(-1, 59, 3).sky(), 0);
}

#[test]
fn swapping_a_roof_and_emitter_at_a_seam_restores_both_meshes() {
    let mut world = World::new(flat()).unwrap();
    world.settle(CENTER).unwrap();
    for x in 12..=19 {
        world.set_block(x, 63, 8, B::AIR).unwrap();
    }
    world.settle_loaded().unwrap();
    let original = world.drain_meshes();
    let probe = |world: &World| world.light(16, 63, 8);
    assert_eq!(probe(&world), PackedLight::DARK);

    // The same opening first carries sky, then a source, then both changes
    // are undone. The mesh on the far side has no block edits of its own.
    for (block, sky, rgb) in [
        (B::AIR, 14, [0; 3]),
        (B::GLOWSTONE, 0, [13, 12, 8]),
        (B::AIR, 14, [0; 3]),
        (B::GRASS, 0, [0; 3]),
    ] {
        assert!(world.set_block(15, 64, 8, block).unwrap());
        world.settle_loaded().unwrap();
        assert_eq!((probe(&world).sky(), probe(&world).rgb()), (sky, rgb));
        let updates = world.drain_meshes();
        for pos in [CENTER, EAST] {
            let update = updates.iter().find(|m| m.pos == pos).unwrap();
            assert!(world.mesh_is_current(update));
            let baseline = original.iter().find(|m| m.pos == pos).unwrap();
            assert_eq!(
                update.mesh.as_ref().unwrap().solid == baseline.mesh.as_ref().unwrap().solid,
                block == B::GRASS,
                "{pos:?} after {block:?}"
            );
        }
    }
}

#[test]
fn source_eviction_removes_border_contributions() {
    let mut world = World::new(flat()).unwrap();
    world.settle(CENTER).unwrap();
    world.set_block(16, 70, 5, B::TORCH).unwrap();
    world.settle_loaded().unwrap();
    assert_eq!(world.light(15, 70, 5).rgb(), [14, 10, 5]);
    world.set_render_distance(0);
    world.settle(CENTER).unwrap();
    assert!(world.chunk(EAST).is_none());
    assert_eq!(world.light(15, 70, 5).rgb(), [0; 3]);
}

#[test]
fn upload_retries_coalesce_and_old_handles_are_rejected() {
    let mut world = World::new(flat()).unwrap();
    world.settle(CENTER).unwrap();
    let first = world.drain_meshes_budget(1).pop().unwrap();
    assert_eq!(first.pos, CENTER);
    assert!(world.mesh_is_current(&first));
    world.retry_upload(&first);
    assert_eq!(world.drain_meshes().len(), 5);
    world.set_tiles([[5, 6, 7]; 256]);
    assert!(!world.mesh_is_current(&first));
    world.settle_loaded().unwrap();
    let rebuilt = world.drain_meshes();
    assert_eq!(rebuilt.len(), 5);
    assert!(rebuilt.iter().all(|c| {
        c.mesh
            .as_ref()
            .unwrap()
            .solid
            .iter()
            .all(|v| (5..=7).contains(&(v.packed_meta & 65535)))
    }));
    world.retry_upload(&first);
    assert!(world.drain_meshes().is_empty());
    world.set_tiles([[5, 6, 7]; 256]);
    assert_eq!(world.stats().queued, 0);
}

#[test]
fn rapid_travel_and_same_coordinate_reentry_discard_old_completions() {
    for workers in [1, 4] {
        let root = tempdir().unwrap();
        let mut world = World::new(WorldConfig {
            save_dir: Some(root.path().to_owned()),
            workers,
            integration_budget: 1,
            ..flat()
        })
        .unwrap();
        world.settle(CENTER).unwrap();
        world.drain_meshes();
        world.set_block(-1, 76, 0, B::GLASS).unwrap();
        for n in 1..=12 {
            world.tick(ChunkPos::new(n * 100, -n * 200)).unwrap();
        }
        world.settle(ChunkPos::new(80, 23)).unwrap();
        assert!(world.chunk(CENTER).is_none());
        let changes = world.drain_meshes();
        assert!(changes.iter().any(|c| c.pos == CENTER && c.mesh.is_none()));
        world.settle(CENTER).unwrap();
        assert_eq!(world.block(-1, 76, 0), B::GLASS);
        assert_eq!(world.stats().resident, 5);
        assert!(world.stats().discarded_jobs > 0);
    }
}

#[test]
fn dirty_data_survives_writer_errors_and_retries() {
    let root = tempdir().unwrap();
    let config = WorldConfig {
        save_dir: Some(root.path().to_owned()),
        render_distance: 0,
        ..flat()
    };
    let mut world = World::new(config.clone()).unwrap();
    world.settle(CENTER).unwrap();
    world.set_block(1, 79, 1, B::GLASS).unwrap();
    let path = root.path().join("regions").join(region::filename(CENTER));
    fs::write(&path, b"corrupt").unwrap();
    assert!(world.flush().is_err());
    assert_eq!(fs::read(&path).unwrap(), b"corrupt");
    let failures = world.stats().save_failures;
    assert!(failures > 0);
    assert_eq!(failures, world.save_failures());
    assert!(!world.saving());
    assert!(world.chunk_state(CENTER).unwrap().unsaved);
    fs::remove_file(&path).unwrap();
    world.flush().unwrap();
    let restored = Reader::new(root.path()).load(CENTER).unwrap().unwrap();
    assert_eq!(restored.chunk.block(1, 79, 1), B::GLASS);
    // Success makes this revision evictable, but the warning stays until
    // the player has seen it, even if that happens in another session.
    assert!(!world.chunk_state(CENTER).unwrap().unsaved);
    drop(world);
    let mut reopened = World::new(config.clone()).unwrap();
    assert_eq!(reopened.stats().save_failures, failures);
    assert_eq!(reopened.acknowledge_save_failures().unwrap(), failures);
    drop(reopened);
    assert_eq!(World::new(config).unwrap().stats().save_failures, 0);
}

#[test]
fn corrupt_region_cannot_fall_back_to_generation() {
    let root = tempdir().unwrap();
    let metadata = root.path().join("level.dat");
    let original = br#"{"name":"legacy","generator_index":1,"seed":12345}"#;
    fs::write(&metadata, original).unwrap();
    let mut world = World::new(WorldConfig {
        save_dir: Some(root.path().to_owned()),
        render_distance: 0,
        ..flat()
    })
    .unwrap();
    let path = root.path().join("regions").join(region::filename(CENTER));
    fs::write(&path, b"damaged").unwrap();
    assert!(world.settle(CENTER).is_err());
    assert!(world.chunk(CENTER).is_none());
    drop(world);
    assert_eq!(fs::read(path).unwrap(), b"damaged");
    assert_eq!(fs::read(metadata).unwrap(), original);
    assert!(!root.path().join("level.dat.legacy").exists());
}

#[test]
fn gigantic_square_is_rejected_and_stream_distance_is_budgeted_before_starting_jobs() {
    let mut world = World::new(WorldConfig {
        memory_budget_bytes: 4 << 20,
        ..flat()
    })
    .unwrap();
    world.set_render_distance(i32::MAX);
    assert!(world.load_square(CENTER, i32::MAX).is_err());
    assert_eq!(world.stats().queued, 0);
    world.tick(CENTER).unwrap();
    let stats = world.stats();
    assert!(stats.budget_limited);
    assert_eq!(stats.requested_distance, i32::MAX);
    assert!((1..=2).contains(&stats.active_distance));
    world.load_arrival(CENTER, glam::Vec2::X).unwrap();
    assert!(world.active_render_distance() <= 2);
}

#[test]
fn session_boundaries_invalidate_both_uploads_and_removals() {
    let config = WorldConfig {
        workers: 1,
        render_distance: 0,
        ..flat()
    };
    let mut first = World::new(config.clone()).unwrap();
    let mut second = World::new(config).unwrap();
    first.settle(CENTER).unwrap();
    second.settle(CENTER).unwrap();
    let old = first.drain_meshes().pop().unwrap();
    let current = second.drain_meshes().pop().unwrap();
    assert_eq!(old.revision, current.revision);
    assert!(!second.mesh_is_current(&old));
    first.settle(EAST).unwrap();
    second.settle(EAST).unwrap();
    let old = first
        .drain_meshes()
        .into_iter()
        .find(|c| c.mesh.is_none())
        .unwrap();
    assert!(first.mesh_is_current(&old));
    assert!(!second.mesh_is_current(&old));
}

#[test]
fn transient_edits_survive_eviction_and_can_be_reverted() {
    let mut world = World::new(WorldConfig {
        render_distance: 0,
        ..flat()
    })
    .unwrap();
    let west = ChunkPos::new(-1, 0);
    world.settle(west).unwrap();
    let bytes = world.stats().bytes;
    world.set_block(-1, 255, 15, B::GLASS).unwrap();
    world.set_block(-1, 255, 15, B::GLOWSTONE).unwrap();
    world.set_block(-16, 64, 0, B::AIR).unwrap();
    world.settle(EAST).unwrap();
    assert!(world.chunk(west).is_none());
    world.settle(west).unwrap();
    assert_eq!(world.light(-2, 255, 15).rgb(), [14, 13, 9]);
    assert_eq!(world.surface(-1, 15), Some((B::GLOWSTONE, 255)));
    assert_eq!(world.chunk(west).unwrap().heightmap[0], 63);
    world.set_block(-1, 255, 15, B::AIR).unwrap();
    world.set_block(-16, 64, 0, B::GRASS).unwrap();
    world.settle(EAST).unwrap();
    world.settle(west).unwrap();
    assert_eq!(world.stats().bytes, bytes);
    assert_eq!(world.surface(-1, 15), Some((B::GRASS, 64)));
    assert_eq!(world.block(-16, 64, 0), B::GRASS);
}

#[test]
fn pause_defers_travel_and_resume_replans() {
    let mut world = World::new(flat()).unwrap();
    world.settle(CENTER).unwrap();
    let far = ChunkPos::new(-500, 128);
    world.set_paused(true);
    world.tick(far).unwrap();
    assert!(world.is_paused());
    assert!(world.chunk(CENTER).is_some());
    assert_eq!(world.stats().gen_queue, 0);
    world.set_paused(false);
    world.tick(far).unwrap();
    world.settle_loaded().unwrap();
    assert!(world.chunk(CENTER).is_none());
    assert!(world.chunk(far).is_some());
}

#[test]
fn section_and_region_seam_edits_match_a_full_reload() {
    let root = tempdir().unwrap();
    let west = ChunkPos::new(-1, 0);
    let config = WorldConfig {
        save_dir: Some(root.path().to_owned()),
        workers: 1,
        integration_budget: 1,
        lighting_budget: 31,
        ..flat()
    };
    let mut world = World::new(config.clone()).unwrap();
    world.settle(CENTER).unwrap();
    world.drain_meshes();
    // Simultaneously cross a 16-block section and a 32-chunk region.
    world.set_block(-1, 79, 4, B::TALL_GRASS).unwrap();
    for key in [west, CENTER] {
        assert_eq!(
            world.chunk_state(key).unwrap().dirty_sections,
            (1 << 4) | (1 << 5)
        );
    }
    assert_eq!(world.chunk_state(EAST).unwrap().dirty_sections, 0);
    world.set_block(-1, 80, 4, B::GLOWSTONE).unwrap();
    world.set_block(0, 80, 5, B::WATER).unwrap();
    world.set_block(1, 79, 4, B::STONE_STAIRS).unwrap();
    world.set_block(2, 80, 4, B::TORCH).unwrap();
    world.tick(CENTER).unwrap();
    assert!(world.stats().light_queue > 0);
    world.set_block(-1, 80, 4, B::AIR).unwrap();
    world.settle_loaded().unwrap();
    assert_eq!(world.light(-1, 80, 4).rgb(), [12, 8, 3]);
    let updates = world.drain_meshes();
    let lights = [west, CENTER].map(|pos| world.chunk(pos).unwrap().light.clone());
    world.flush().unwrap();
    drop(world);

    let mut reopened = World::new(WorldConfig {
        workers: 4,
        ..config
    })
    .unwrap();
    reopened.settle(CENTER).unwrap();
    let fresh = reopened.drain_meshes();
    for (pos, light) in [west, CENTER].into_iter().zip(lights) {
        assert!(light == reopened.chunk(pos).unwrap().light);
        let updated = updates
            .iter()
            .find(|item| item.pos == pos)
            .unwrap()
            .mesh
            .as_ref()
            .unwrap();
        let full = fresh
            .iter()
            .find(|item| item.pos == pos)
            .unwrap()
            .mesh
            .as_ref()
            .unwrap();
        assert!(updated.solid == full.solid);
        assert!(updated.cutout == full.cutout);
        assert!(updated.fluid == full.fluid);
    }
}

#[test]
fn shutdown_with_suspended_jobs_flushes_authoritative_edits() {
    let root = tempdir().unwrap();
    let config = WorldConfig {
        save_dir: Some(root.path().to_owned()),
        workers: 1,
        render_distance: 4,
        lighting_budget: 1,
        ..flat()
    };
    let mut world = World::new(config.clone()).unwrap();
    world.load_square(CENTER, 0).unwrap();
    world.set_block(15, 70, 5, B::TORCH).unwrap();
    world.tick(CENTER).unwrap();
    assert!(world.stats().in_flight > 0);
    world
        .request_map(MapView {
            center_x: 8.,
            center_z: 8.,
            scale: 64.,
            width: 640,
            height: 360,
        })
        .unwrap();
    world.set_paused(true);
    drop(world);

    let mut reopened = World::new(WorldConfig {
        render_distance: 1,
        lighting_budget: 8192,
        ..config
    })
    .unwrap();
    reopened.settle(CENTER).unwrap();
    assert_eq!(reopened.block(15, 70, 5), B::TORCH);
    assert_eq!(reopened.light(16, 70, 5).rgb(), [14, 10, 5]);
    assert_eq!(reopened.stats().save_failures, 0);
}

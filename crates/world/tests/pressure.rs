use std::time::{Duration, Instant};
use zc_voxel::{BlockId as B, BlockPos, ChunkPos, GeneratorId, PackedLight};
use zc_world::{DiagnosticRegion, World, WorldConfig};

const HOME: ChunkPos = ChunkPos::new(0, 0);

fn flat() -> WorldConfig {
    WorldConfig {
        generator: GeneratorId::Flat,
        workers: 2,
        render_distance: 1,
        ..Default::default()
    }
}

#[test]
fn high_distance_and_fast_travel_stay_inside_a_small_budget() {
    let budget = 8 * 1024 * 1024;
    let mut world = World::new(WorldConfig {
        render_distance: 64,
        memory_budget_bytes: budget,
        integration_budget: 2,
        ..flat()
    })
    .unwrap();
    world.settle(HOME).unwrap();
    let base = world.stats();
    assert!(base.budget_limited);
    assert_eq!(base.requested_distance, 64);
    assert!(base.active_distance >= 1 && base.active_distance < 64);
    assert!(base.bytes <= budget);
    world.drain_meshes();
    world.set_block(15, 68, 10, B::GLOWSTONE).unwrap();
    for i in 0..128 {
        world.tick(ChunkPos::new(i * 100, -i * 17)).unwrap();
        let s = world.stats();
        assert!(s.bytes <= budget, "{s:?}");
        assert!(s.in_flight <= 4);
        for change in world.drain_meshes_budget(1024) {
            assert!(world.mesh_is_current(&change));
        }
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        world.tick(HOME).unwrap();
        for change in world.drain_meshes_budget(4096) {
            assert!(world.mesh_is_current(&change));
        }
        let stats = world.stats();
        assert!(stats.bytes <= budget, "{stats:?}");
        if stats.queued == 0 && stats.in_flight == 0 && stats.ready == stats.resident {
            break;
        }
        assert!(Instant::now() < deadline, "stalled: {stats:?}");
        std::thread::yield_now();
    }
    assert_eq!(world.light(16, 68, 10).rgb(), [14, 13, 9]);
    assert_eq!(world.stats().resident, base.resident);
}

#[test]
fn detailed_mesh_pressure_reduces_distance_without_dropping_center_edits() {
    let budget = 2 * 1024 * 1024;
    let mut world = World::new(WorldConfig {
        memory_budget_bytes: budget,
        ..flat()
    })
    .unwrap();
    world.settle(HOME).unwrap();
    assert_eq!(world.stats().active_distance, 1);
    // A checkerboard defeats greedy merging, forcing a large replacement.
    for y in 80..88 {
        for z in 0..16 {
            for x in 0..16 {
                if (x + y + z) % 2 == 0 {
                    world.set_block(x, y, z, B::GLASS).unwrap();
                }
            }
        }
    }
    world.settle_loaded().unwrap();
    assert_eq!(world.render_distance(), 1);
    assert_eq!(world.active_render_distance(), 0);
    assert!(world.stats().budget_limited);
    assert!(world.stats().bytes <= budget);
    assert_eq!(world.block(0, 80, 0), B::GLASS);
    assert_eq!(world.drain_meshes().len(), 1);
}

#[test]
fn diagnostic_rectangles_are_inclusive_read_only_and_bounded_by_residency() {
    let mut world = World::new(flat()).unwrap();
    for invalid in ["1", "1,2,3", "a,,b,c", "1,0,-1,0", "0,0,1,2,3"] {
        assert!(invalid.parse::<DiagnosticRegion>().is_err());
    }
    world.tick(HOME).unwrap();
    let boundary = world.boundary_report();
    assert_eq!(boundary.missing.len(), 5);
    assert_eq!(world.debug_light(BlockPos::new(0, 70, 0)), None);
    world.settle_loaded().unwrap();
    world.drain_meshes();
    let before = world.stats();
    let boundary = world.boundary_report();
    assert_eq!(boundary.ready, 5);
    let reports = world.diagnose_region("-1, 0, 0, 0".parse().unwrap());
    assert_eq!(reports.len(), 2);
    assert_eq!(reports[0].pos, ChunkPos::new(-1, 0));
    assert_eq!(reports[1].pos, HOME);
    assert_eq!(reports[1].block_counts.iter().sum::<u32>(), 65536);
    assert_eq!(reports[1].block_counts[B::GRASS.0 as usize], 256);
    assert!(reports[1].lighting_current);
    assert!(
        reports[1]
            .to_string()
            .starts_with("DIAGNOSE_CHUNK (0,0): block_counts=[")
    );
    assert_eq!(
        world.debug_light(BlockPos::new(0, 70, 0)),
        Some(PackedLight::DAYLIGHT)
    );
    let all = "-2147483648,-2147483648,2147483647,2147483647"
        .parse()
        .unwrap();
    assert_eq!(world.diagnose_region(all).len(), 5);
    assert_eq!(world.stats().bytes, before.bytes);
    assert_eq!(world.stats().queued, 0);
}

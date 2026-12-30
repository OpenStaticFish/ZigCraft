use glam::Vec3;
use zc_voxel::{BlockId as B, ChunkPos, GeneratorId};
use zc_world::{Error, World, WorldConfig};

fn flat() -> World {
    let mut world = World::new(WorldConfig {
        generator: GeneratorId::Flat,
        render_distance: 1,
        workers: 2,
        ..Default::default()
    })
    .unwrap();
    world.settle(ChunkPos::new(0, 0)).unwrap();
    world
}

#[test]
fn extraction_uses_block_centers_and_half_open_bounds() {
    let mut world = flat();
    let revision = world.geometry_revision();
    world.set_block(-1, 72, 1, B::GLOWSTONE).unwrap();
    world.set_block(0, 72, 1, B::GLASS).unwrap();
    world.set_block(1, 72, 1, B::STONE).unwrap();
    world.set_block(2, 72, 1, B::TORCH).unwrap();
    assert!(world.geometry_revision() > revision);
    let origin = Vec3::new(-1.5, 70.5, 0.5);
    let grid = world.lpv_grid(origin, 4, 1., 2048).unwrap();
    assert_eq!(grid.lights.len(), 1);
    assert_eq!(grid.lights[0].pos_radius, [-0.5, 72.5, 1.5, 6.]);
    assert_eq!(grid.lights[0].color, [1., 14. / 15., 10. / 15., 1.]);
    assert_eq!(&grid.occlusion[24..28], &[0, 1, 0, 1]);
    assert_eq!(grid.occlusion.iter().sum::<u32>(), 2);
}

#[test]
fn light_capacity_does_not_truncate_occlusion_and_grid_reuse_clears_cells() {
    let mut world = flat();
    world.set_block(0, 70, 0, B::GLOWSTONE).unwrap();
    world.set_block(1, 70, 0, B::GLOWSTONE).unwrap();
    world.set_block(5, 75, 5, B::STONE).unwrap();
    let origin = Vec3::new(0., 70., 0.);
    let mut grid = world.lpv_grid(origin, 3, 2., 1).unwrap();
    assert_eq!(grid.occlusion.len(), 27);
    assert_eq!(grid.occlusion[0], 1);
    assert_eq!(grid.occlusion[26], 1);
    assert_eq!(grid.occlusion.iter().sum::<u32>(), 2);
    assert_eq!(grid.lights.len(), 1);
    world.set_block(5, 75, 5, B::AIR).unwrap();
    world.write_lpv_grid(origin, 3, 2., 0, &mut grid).unwrap();
    assert_eq!(grid.occlusion.iter().sum::<u32>(), 1);
    assert!(grid.lights.is_empty());
}

#[test]
fn invalid_grids_rejected_before_allocation() {
    let world = flat();
    for (size, cell) in [(0, 1.), (u32::MAX, 1.), (2, f32::NAN), (3, -1.), (4, 0.)] {
        assert!(matches!(
            world.lpv_grid(Vec3::ZERO, size, cell, 0),
            Err(Error::LpvDimensions)
        ));
    }
}

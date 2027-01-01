use std::time::{Duration, Instant};
use zc_voxel::{BlockId, ChunkPos, GeneratorId};
use zc_world::{Error, MapImage, MapPass, MapView, World, WorldConfig};

fn flat() -> World {
    let mut world = World::new(WorldConfig {
        generator: GeneratorId::Flat,
        render_distance: 0,
        workers: 1,
        ..Default::default()
    })
    .unwrap();
    world.settle(ChunkPos::new(-1, 0)).unwrap();
    world
}

const VIEW: MapView = MapView {
    center_x: -8.,
    center_z: 8.,
    scale: 1.,
    width: 12,
    height: 12,
};

fn await_image(world: &mut World, request: u64) -> MapImage {
    let start = Instant::now();
    loop {
        if let Some(image) = world.poll_map().unwrap() {
            assert_eq!(image.request, request);
            if image.pass == MapPass::Full {
                return image;
            }
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "map worker timeout"
        );
        std::thread::yield_now();
    }
}

#[test]
fn legacy_empty_column_keeps_the_y_zero_map_tie() {
    let mut world = flat();
    // This pixel covers x=-9 and x=-8 at z=8. The old map clamps the
    // first column's empty sentinel to zero, so it wins the tie with sand.
    for x in [-9, -8] {
        for y in (0..=64).rev() {
            world.set_block(x, y, 8, BlockId::AIR).unwrap();
        }
    }
    world.set_block(-8, 0, 8, BlockId::SAND).unwrap();
    assert_eq!(world.surface(-9, 8), Some((BlockId::AIR, -1)));
    assert_eq!(world.surface(-8, 8), Some((BlockId::SAND, 0)));
    let request = world
        .request_map(MapView {
            center_x: -7.5,
            center_z: 9.,
            width: 1,
            height: 1,
            scale: 1.,
        })
        .unwrap();
    let image = await_image(&mut world, request);
    let air = BlockId::AIR.def().default_color.map(|v| (v * 255.) as u8);
    assert_eq!(image.rgba[..3], air);
}

#[test]
fn close_map_distinguishes_live_cells_beyond_single_precision() {
    let mut world = flat();
    for origin in [1_073_741_824, -1_073_741_824] {
        world.settle(ChunkPos::from_world(origin, origin)).unwrap();
        world
            .set_block(origin + 2, 70, origin + 2, BlockId::SNOW_BLOCK)
            .unwrap();
        let view = MapView {
            center_x: origin as f32,
            center_z: origin as f32,
            scale: 0.1,
            width: 128,
            height: 128,
        };
        let request = world.request_map(view).unwrap();
        let image = await_image(&mut world, request);
        let pixel = |x: usize, z: usize| &image.rgba[(z * 128 + x) * 4..][..3];
        // Pixel 64 is the origin; 89 and 109 sample +2.5 and +4.5 blocks.
        assert_ne!(pixel(89, 89), pixel(109, 89));
        assert_ne!(pixel(89, 89), pixel(89, 109));
    }
}

#[test]
fn editing_during_render_does_not_change_the_in_flight_map() {
    let mut world = flat();
    let revision = world.map_revision();
    let first = world.request_map(VIEW).unwrap();
    world.set_block(-8, 70, 8, BlockId::SNOW_BLOCK).unwrap();
    assert_eq!(world.request_map(VIEW).unwrap(), first);
    let original = await_image(&mut world, first);
    assert_eq!(original.revision, revision);
    assert_eq!(original.rgba.len(), 12 * 12 * 4);
    let next = world.request_map(VIEW).unwrap();
    assert_ne!(first, next);
    let updated = await_image(&mut world, next);
    assert_eq!(updated.revision, world.map_revision());
    assert_ne!(original.rgba, updated.rgba);
    assert_eq!(world.request_map(VIEW).unwrap(), next);
    assert!(world.poll_map().unwrap().is_none());
}

#[test]
fn superseded_or_closed_map_never_publishes_a_stale_image() {
    let mut world = flat();
    for n in 1..=12 {
        world
            .request_map(MapView {
                width: 512,
                height: 512,
                scale: n as f32,
                ..VIEW
            })
            .unwrap();
    }
    world.cancel_map();
    assert!(world.poll_map().unwrap().is_none());
    let last = world.request_map(VIEW).unwrap();
    assert_eq!(await_image(&mut world, last).view, VIEW);
    assert!(matches!(
        world.request_map(MapView {
            width: u32::MAX,
            ..VIEW
        }),
        Err(Error::MapView)
    ));
}

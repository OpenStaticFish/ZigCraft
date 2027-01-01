use zc_voxel::{BlockId as B, ChunkPos, WorldBounds};
use zc_worldgen::{
    Generator, GeneratorId, GeneratorOptions, MapWater,
    map::{self, MapPass, MapView},
};

#[test]
fn natural_top_and_local_water_match_voxels_on_both_sides_of_seams() {
    for water in [true, false] {
        let generator = Generator::with_options(
            GeneratorId::Continents,
            42,
            GeneratorOptions {
                decorations: false,
                water,
                ..Default::default()
            },
        );
        let mut elevated = false;
        for (x, z) in [
            (705, -8),
            (705, -504),
            (449, -184),
            (769, -936),
            (-1, -1),
            (0, 0),
            (-4097, 4095),
            (-4096, 4096),
        ] {
            let pos = ChunkPos::from_world(x, z);
            let chunk = generator.generate(pos);
            assert_eq!(chunk.bounds(), WorldBounds::Tall);
            for i in 0..256 {
                let (u, v) = (i % 16, i / 16);
                let (x, z) = (pos.x * 16 + u as i32, pos.z * 16 + v as i32);
                let s = generator.sample_at(x, z);
                let h = s.terrain_height;
                assert_eq!(h, chunk.heightmap[i] as i32);
                assert_eq!(s.biome, chunk.biomes[i]);
                assert_eq!(chunk.block(u, 0, v), B::BEDROCK);
                assert!(chunk.block(u, (h + 64) as usize, v).def().is_solid);
                let surface = chunk.map_surface(u, v).unwrap();
                if s.water == MapWater::None {
                    assert_eq!(surface.0 as i32, h);
                } else {
                    elevated |= s.sea_level > 64;
                    assert_eq!(surface, (s.sea_level as i16, B::WATER));
                }
            }
            if !water {
                assert!(!chunk.blocks.contains(&B::WATER));
            }
        }
        assert_eq!(elevated, water);
    }
}

#[test]
fn parallel_and_reverse_orders_match_after_cancelled_map_queries() {
    let make = || Generator::new(GeneratorId::Continents, 42);
    let cold = make();
    let positions = [
        (-1, 0),
        (0, -1),
        (44, -1),
        (43, -1),
        (-257, 256),
        (-256, 256),
        (i32::MIN, i32::MAX),
    ]
    .map(|(x, z)| ChunkPos::new(x, z));
    let expected = positions.map(|p| cold.generate(p));
    let shared = make();
    let view = MapView {
        center_x: 0.,
        center_z: 0.,
        width: 160,
        height: 96,
        scale: 4.,
    };
    let calls = std::sync::atomic::AtomicUsize::new(0);
    assert!(
        map::render(
            &shared,
            view,
            MapPass::Full,
            |_, _| None,
            || calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed) > 5
        )
        .is_none()
    );
    std::thread::scope(|scope| {
        for (&p, reference) in positions.iter().zip(&expected).rev() {
            let shared = &shared;
            scope.spawn(move || assert!(shared.generate(p) == *reference, "{p:?}"));
        }
    });
    assert!(
        Generator::new(GeneratorId::Continents, 42 + (1 << 32)).generate(positions[0])
            != expected[0]
    );
}

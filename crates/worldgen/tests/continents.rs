use std::collections::{HashSet, VecDeque};
use zc_voxel::{BlockId as B, ChunkPos, WorldBounds};
use zc_worldgen::{
    Generator, GeneratorId, GeneratorOptions, MapWater,
    map::{self, MapPass, MapView},
};

#[test]
fn complete_sites_stamp_across_chunk_borders_and_respect_exclusions() {
    use zc_worldgen::continents::Landmark::*;
    let g = Generator::new(GeneratorId::Continents, 42);
    let atlas = g.continents().unwrap();
    let bare = Generator::with_options(
        GeneratorId::Continents,
        42,
        GeneratorOptions {
            decorations: false,
            ..Default::default()
        },
    );
    let mut crossings = 0;
    for (x, z, kind) in [
        (200, 194, Beacon),
        (1571, -816, Courtyard),
        (423, -171, Ferry),
        (1849, -37, Harbor),
        (809, -941, Hull),
        (458, 297, Mine),
    ] {
        let site = atlas.site(x, z).unwrap();
        assert_eq!(site.kind, kind);
        assert_eq!(site.center, (x.into(), z.into()));
        let mut chunks = 0;
        let mut count = 0;
        let mut added = HashSet::new();
        let mut supported = VecDeque::new();
        let center = ChunkPos::from_world(x, z);
        for dz in -1..=1 {
            for dx in -1..=1 {
                let pos = ChunkPos::new(center.x + dx, center.z + dz);
                let stamp = g.generate(pos);
                let terrain = bare.generate(pos);
                assert_eq!(stamp.heightmap, terrain.heightmap);
                let mut pieces = 0;
                for (i, b) in stamp.blocks.iter().enumerate() {
                    if *b != terrain.blocks[i] && b.def().is_solid && !b.is_leaves() {
                        let wx = pos.x * 16 + (i % 16) as i32;
                        let wz = pos.z * 16 + ((i / 16) % 16) as i32;
                        let y = (i / 256) as i32 - 64;
                        let p = (wx, y, wz);
                        added.insert(p);
                        if y <= i32::from(terrain.heightmap[i % 256]) + 1
                            && stamp.blocks[i - 256].def().is_solid
                        {
                            supported.push_back(p);
                        }
                    }
                    if *b != terrain.blocks[i]
                        && matches!(
                            *b,
                            B::MOSSY_COBBLESTONE
                                | B::COBBLESTONE
                                | B::WOOD
                                | B::SPRUCE_LOG
                                | B::GLOWSTONE
                                | B::IRON_ORE
                        )
                    {
                        let wx = pos.x * 16 + (i % 16) as i32;
                        let wz = pos.z * 16 + ((i / 16) % 16) as i32;
                        if wx.abs_diff(x) <= 12 && wz.abs_diff(z) <= 12 {
                            pieces += 1;
                        }
                    }
                }
                chunks += usize::from(pieces > 0);
                count += pieces;
            }
        }
        while let Some(p @ (u, y, v)) = supported.pop_front() {
            if added.remove(&p) {
                supported.extend([
                    (u - 1, y, v),
                    (u + 1, y, v),
                    (u, y - 1, v),
                    (u, y + 1, v),
                    (u, y, v - 1),
                    (u, y, v + 1),
                ]);
            }
        }
        assert!(added.is_empty(), "{kind:?}: disconnected blocks {added:?}");
        assert!(count >= 12, "{kind:?} {count}");
        crossings += usize::from(chunks > 1);
    }
    assert!(crossings >= 3);
}

#[test]
fn a_walk_from_daylight_reaches_covered_ground_inside_the_hill() {
    let g = Generator::new(GeneratorId::Continents, 42);
    let start = (353_i32, 90_i32, 40_i32);
    assert_eq!(g.sample_at(start.0, start.2).terrain_height, start.1 - 1);
    let mut seen = HashSet::new();
    let mut queue = VecDeque::from([start]);
    let mut chunks = std::collections::HashMap::new();
    let mut block = |x: i32, y: i32, z: i32| {
        let pos = ChunkPos::from_world(x, z);
        chunks.entry(pos).or_insert_with(|| g.generate(pos)).block(
            x.rem_euclid(16) as usize,
            (y + 64) as usize,
            z.rem_euclid(16) as usize,
        )
    };
    while let Some(p @ (x, y, z)) = queue.pop_front() {
        if !seen.insert(p)
            || x.abs_diff(start.0) > 32
            || z.abs_diff(start.2) > 32
            || y.abs_diff(start.1) > 10
        {
            continue;
        }
        if !block(x, y - 1, z).def().is_solid || !(y..=y + 1).all(|h| block(x, h, z) == B::AIR) {
            continue;
        }
        if g.sample_at(x, z).terrain_height >= y + 5
            && (y + 2..=y + 12).any(|h| block(x, h, z).def().is_solid)
        {
            return;
        }
        for (u, v) in [(x - 1, z), (x + 1, z), (x, z - 1), (x, z + 1)] {
            queue.extend((y - 1..=y + 1).map(|h| (u, h, v)));
        }
    }
    panic!("no walkable interior behind the seed 42 cave mouth");
}

#[test]
fn independent_debug_switches_preserve_the_other_layers() {
    for water in [false, true] {
        for caves in [false, true] {
            for decorations in [false, true] {
                let g = Generator::with_options(
                    GeneratorId::Continents,
                    42,
                    GeneratorOptions {
                        water,
                        caves,
                        decorations,
                        ..Default::default()
                    },
                );
                let lake = g.generate(ChunkPos::from_world(705, -504));
                assert_eq!(lake.block(1, 69 + 64, 8) == B::WATER, water);
                let mouth = g.generate(ChunkPos::from_world(705, 264));
                assert_eq!(mouth.block(1, 106 + 64, 8) == B::AIR, caves);
                assert_eq!(
                    g.sample_at(705, 264).terrain_height,
                    i32::from(mouth.heightmap[8 * 16 + 1])
                );
                let beacon = g.generate(ChunkPos::from_world(200, 194));
                assert_eq!(
                    beacon
                        .blocks
                        .iter()
                        .skip((166 + 65) * 256)
                        .any(|&b| b == B::GLOWSTONE),
                    decorations
                );
                if !water {
                    for c in [&lake, &mouth, &beacon] {
                        assert!(!c.blocks.contains(&B::WATER));
                    }
                }
            }
        }
    }
}

#[test]
fn starts_have_clear_ground_and_open_meadows_have_no_scattered_rock() {
    for seed in [
        42,
        1337,
        424242,
        8675309,
        987654321,
        42 + (1 << 32),
        0,
        u64::MAX,
    ] {
        let g = Generator::new(GeneratorId::Continents, seed);
        let (x, z) = g.spawn().unwrap();
        let chunk = g.generate(ChunkPos::from_world(x, z));
        let (u, v) = (x.rem_euclid(16) as usize, z.rem_euclid(16) as usize);
        let h = (g.sample_at(x, z).terrain_height + 64) as usize;
        assert!(chunk.block(u, h, v).def().is_solid);
        for y in h + 1..=h + 2 {
            let def = chunk.block(u, y, v).def();
            assert!(!def.is_solid && !def.is_fluid);
        }
        for i in 0..256 {
            let above = chunk.blocks[i + 256 * (chunk.heightmap[i] + 65) as usize];
            assert!(!matches!(above, B::STONE_SLAB | B::COBBLESTONE));
        }
    }
}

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

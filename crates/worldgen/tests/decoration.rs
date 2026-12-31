use std::collections::BTreeSet;
use zc_voxel::{BlockId as B, ChunkPos};
use zc_worldgen::{Generator, GeneratorId, GeneratorOptions, OverworldRevision};

#[test]
fn forest_roots_keep_their_spacing_and_crowns_across_negative_seams() {
    let world = Generator::new(GeneratorId::Overworld, 42);
    let mut trunks = Vec::new();
    let mut heights = BTreeSet::new();
    let mut crossings = [0, 0];
    for z in -4..=2 {
        for x in -4..=2 {
            let chunk = world.generate(ChunkPos::new(x, z));
            for (i, &h) in chunk.heightmap.iter().enumerate() {
                let (u, v) = (i % 16, i / 16);
                let bottom = h as usize + 1;
                let log = chunk.block(u, bottom, v);
                if !matches!(log, B::WOOD | B::BIRCH_LOG | B::SPRUCE_LOG) {
                    continue;
                }
                assert!(h >= 64 && chunk.block(u, bottom - 1, v).def().is_solid);
                let (wx, wz) = (16 * x + u as i32, 16 * z + v as i32);
                for &(px, pz) in &trunks {
                    let (dx, dz): (i32, i32) = (wx - px, wz - pz);
                    assert!(dx * dx + dz * dz > 9);
                }
                trunks.push((wx, wz));
                let mut top = bottom;
                while chunk.block(u, top + 1, v) == log {
                    top += 1;
                }
                heights.insert(top - bottom + 1);
                // The top log always has four cardinal leaves. Generate the
                // other side independently, even for a negative corner.
                for (axis, dx, dz) in [(0, -1, 0), (0, 1, 0), (1, 0, -1), (1, 0, 1)] {
                    let (nx, nz) = (wx + dx, wz + dz);
                    let pos = ChunkPos::from_world(nx, nz);
                    if pos == chunk.pos {
                        continue;
                    }
                    let other = world.generate(pos);
                    let leaf =
                        other.block(nx.rem_euclid(16) as usize, top, nz.rem_euclid(16) as usize);
                    assert!(matches!(
                        leaf,
                        B::LEAVES | B::BIRCH_LEAVES | B::SPRUCE_LEAVES
                    ));
                    crossings[axis] += 1;
                }
            }
        }
    }
    assert!(
        crossings.into_iter().all(|count| count > 0),
        "{crossings:?}"
    );
    assert!(heights.len() >= 4, "{heights:?}");
}

#[test]
fn spruce_skirts_replay_two_blocks_out_and_around_a_negative_corner() {
    let world = Generator::new(GeneratorId::Overworld, 42);
    // A spruce two blocks from the next Z chunk and another at a corner.
    for (x, z, dx, dz) in [(-48, -18, 0, 2), (-64, -48, -1, -1)] {
        let other = world.generate(ChunkPos::from_world(x + dx, z + dz));
        let owner = world.generate(ChunkPos::from_world(x, z));
        let (u, v) = (x.rem_euclid(16) as usize, z.rem_euclid(16) as usize);
        let mut top = owner.heightmap[u + v * 16] as usize + 1;
        assert_eq!(owner.block(u, top, v), B::SPRUCE_LOG);
        while owner.block(u, top + 1, v) == B::SPRUCE_LOG {
            top += 1;
        }
        let col = (x + dx).rem_euclid(16) as usize;
        let row = (z + dz).rem_euclid(16) as usize;
        assert_eq!(other.block(col, top - 3, row), B::SPRUCE_LEAVES);
    }
}

#[test]
fn rolling_plains_leave_open_ground_between_tufts() {
    let world = Generator::new(GeneratorId::Overworld, 1337);
    let (mut grass, mut flowers) = (0, 0);
    // A gentle slope across spawn, including steps on chunk boundaries.
    for z in -3..=1 {
        for x in -2..=2 {
            let chunk = world.generate(ChunkPos::new(x, z));
            for (i, &h) in chunk.heightmap.iter().enumerate() {
                match chunk.block(i % 16, h as usize + 1, i / 16) {
                    B::STONE_SLAB | B::COBBLESTONE | B::MOSSY_COBBLESTONE => {
                        panic!("unexpected rock in {:?} column {i}", chunk.pos);
                    }
                    B::TALL_GRASS => grass += 1,
                    B::FLOWER_RED | B::FLOWER_YELLOW => flowers += 1,
                    _ => {}
                }
            }
        }
    }
    assert!(
        grass > 0 && flowers > 0 && grass + flowers < 256,
        "{grass} {flowers}"
    );
}

#[test]
fn banks_are_grounded_and_water_and_spawn_stay_open() {
    let world = Generator::new(GeneratorId::Overworld, 42);
    let terrain = Generator::with_revision(
        GeneratorId::Overworld,
        42,
        GeneratorOptions {
            decorations: false,
            ..Default::default()
        },
        OverworldRevision::V4,
    );
    let drained = Generator::with_options(
        GeneratorId::Overworld,
        42,
        GeneratorOptions {
            water: false,
            ..Default::default()
        },
    );
    let (mut water, mut tufts, mut stones, mut flowers) = (0, 0, 0, 0);
    for z in -3..=2 {
        for x in -3..=2 {
            let pos = ChunkPos::new(x, z);
            let bare = terrain.generate(pos);
            let dry = drained.generate(pos);
            let chunk = world.generate(pos);
            assert_eq!(chunk.heightmap, bare.heightmap);
            assert_eq!(chunk.biomes, bare.biomes);
            for (i, &h) in chunk.heightmap.iter().enumerate() {
                let (u, v) = (i % 16, i / 16);
                if h < 64 {
                    assert_eq!(chunk.block(u, 64, v), bare.block(u, 64, v));
                    water += 1;
                    continue;
                }
                let y = h as usize + 1;
                if pos == ChunkPos::new(0, 0) && (6..=10).contains(&u) && (6..=10).contains(&v) {
                    assert!((y..y + 13).all(|j| chunk.block(u, j, v) == B::AIR));
                }
                match chunk.block(u, y, v) {
                    // Same dry land, but turning off the river removes the
                    // extra bank tufts. Ordinary grass must not pass this test.
                    B::TALL_GRASS if h <= 66 && dry.block(u, y, v) != B::TALL_GRASS => tufts += 1,
                    B::MOSSY_COBBLESTONE | B::COBBLESTONE | B::STONE_SLAB => stones += 1,
                    B::FLOWER_RED | B::FLOWER_YELLOW => flowers += 1,
                    _ => continue,
                }
                assert!(bare.block(u, y - 1, v).def().is_solid);
                assert_eq!(bare.block(u, y, v), B::AIR);
            }
        }
    }
    assert!(
        water > 0 && tufts > 0 && stones == 0 && flowers > 0,
        "{water} {tufts} {stones} {flowers}"
    );
}

#[test]
fn steep_rock_faces_still_have_outcrops() {
    let world = Generator::new(GeneratorId::Overworld, 987654321);
    let chunk = world.generate(ChunkPos::new(1, -7));
    assert!(chunk.heightmap.iter().enumerate().any(|(i, &h)| {
        let (x, z) = (i % 16, i / 16);
        x > 0
            && x < 15
            && z > 0
            && z < 15
            && [i - 1, i + 1, i - 16, i + 16]
                .iter()
                .any(|&j| chunk.heightmap[j].abs_diff(h) > 1)
            && matches!(
                chunk.block(x, h as usize + 1, z),
                B::STONE_SLAB | B::COBBLESTONE | B::MOSSY_COBBLESTONE
            )
    }));
}

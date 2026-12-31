//! Golden payload checksums captured with the Zig 0.16.0 implementation at
//! 6346dc24. Each row is generator index, seed, X, Z and CRC32s of raw blocks,
//! biomes, heights, and light. The light field is produced by the world runtime.
use zc_voxel::{Chunk, ChunkPos};
use zc_worldgen::{Generator, GeneratorId, OverworldRevision::V3};

struct Capture {
    id: GeneratorId,
    seed: u64,
    pos: ChunkPos,
    // CRC32 of blocks, biomes and little-endian terrain heights.
    payload: [u32; 3],
}

fn captures() -> Vec<Capture> {
    include_str!("chunks.txt")
        .lines()
        .map(|row| {
            let mut fields = row.split_ascii_whitespace();
            Capture {
                id: GeneratorId::from_index(fields.next().unwrap().parse().unwrap()).unwrap(),
                seed: fields.next().unwrap().parse().unwrap(),
                pos: ChunkPos::new(
                    fields.next().unwrap().parse().unwrap(),
                    fields.next().unwrap().parse().unwrap(),
                ),
                payload: std::array::from_fn(|_| {
                    u32::from_str_radix(fields.next().unwrap(), 16).unwrap()
                }),
            }
        })
        .collect()
}

fn checksums(chunk: &Chunk) -> [u32; 3] {
    let blocks: Vec<_> = chunk.blocks.iter().map(|id| id.raw()).collect();
    let biomes = chunk.biomes.map(|b| b as u8);
    let heights = chunk.heightmap.map(i16::to_le_bytes);
    [
        crc32fast::hash(&blocks),
        crc32fast::hash(&biomes),
        crc32fast::hash(heights.as_flattened()),
    ]
}

#[test]
fn revision_four_retains_row_major_decorations_at_the_origin_seams() {
    // Block CRCs from dev 21aadc9d, before adding world-space placement.
    let generator = Generator::with_revision(
        GeneratorId::Overworld,
        42,
        Default::default(),
        zc_worldgen::OverworldRevision::V4,
    );
    for (x, z, blocks) in [
        (-1, -1, 0xdc61d6a1),
        (0, -1, 0x916b6ea1),
        (-1, 0, 0x6261b348),
        (0, 0, 0x90de7c3f),
    ] {
        let chunk = generator.generate(ChunkPos::new(x, z));
        assert_eq!(checksums(&chunk)[0], blocks, "{x},{z}");
    }
}

#[test]
fn legacy_chunk_payloads() {
    // Reuse each generator across its entire trace. The original Overworld
    // fixtures used a fresh generator per chunk. Earlier jobs must have no
    // effect on the results returned to normal workers.
    let cases = captures();
    assert_eq!(cases.len(), 378);
    for run in cases.chunk_by(|a, b| a.id == b.id && a.seed == b.seed) {
        let generator = Generator::with_revision(run[0].id, run[0].seed, Default::default(), V3);
        for case in run {
            let chunk = generator.generate(case.pos);
            assert_eq!(
                checksums(&chunk),
                case.payload,
                "{} {} {:?}",
                case.id,
                case.seed,
                case.pos
            );
        }
    }
}

#[test]
fn ordered_legacy_edges() {
    // Zig captured these same requests in order on one generator per seed.
    // Only three payloads changed. All 168 height fields were identical.
    let mut checked = 0;
    for run in captures().chunk_by(|a, b| a.id == b.id && a.seed == b.seed) {
        if run[0].id != GeneratorId::Overworld {
            continue;
        }
        let generator = Generator::with_revision(run[0].id, run[0].seed, Default::default(), V3);
        let mut replay = generator.ordered_replay();
        for case in run {
            let mut expected = case.payload;
            let alternate = match (case.seed, case.pos.x, case.pos.z) {
                (1337, 7, -27) => Some([0x474ee22b, 0xf0d594f3]),
                (12345, 6, 2) => Some([0x02b21f0d, 0x4b016227]),
                (0, 7, -27) => Some([0x94a7bb5d, 0x80a273ff]),
                _ => None,
            };
            if let Some(pair) = alternate {
                expected[..2].copy_from_slice(&pair);
                // A separate call on the shared generator ignores this trace.
                assert_eq!(checksums(&generator.generate(case.pos)), case.payload);
                assert_ne!(expected[1], case.payload[1]);
            }
            let chunk = replay.generate(case.pos);
            assert_eq!(
                checksums(&chunk),
                expected,
                "seed {} {:?}",
                case.seed,
                case.pos
            );
            checked += 1;
        }
    }
    assert_eq!(checked, 168);
}

#[test]
fn decimal_and_text_seeds_match_the_create_world_screen() {
    use zc_worldgen::parse_seed;
    for (s, n) in [
        (" 00012345\t", 12345),
        ("18446744073709551615", u64::MAX),
        ("18446744073709551616", 0xedf2aa6b38fc416d),
        ("-42", 0xde5e4d17de016a82),
        ("🌲", 0xff431138753be052),
        ("ZigCraft", 0x3e66f237e1dc8415),
        ("0xc0de", 0x4a9d786d5a3834a9),
    ] {
        assert_eq!(parse_seed(s), n);
    }
}

#[test]
fn disabled_systems_leave_a_dry_solid_column() {
    use zc_voxel::{BlockId as B, CHUNK_AREA};
    use zc_worldgen::GeneratorOptions;
    let options = GeneratorOptions {
        water: false,
        caves: false,
        decorations: false,
        ..Default::default()
    };
    let generator = Generator::with_options(GeneratorId::Overworld, 42, options);
    let chunk = generator.generate(ChunkPos::new(-4, 0));
    assert!(!chunk.blocks.contains(&B::WATER));
    assert!(!chunk.blocks.contains(&B::COAL_ORE));
    for (i, height) in chunk.heightmap.iter().enumerate() {
        assert_eq!(chunk.blocks[i], B::BEDROCK);
        assert!(
            chunk.blocks[i..]
                .iter()
                .step_by(CHUNK_AREA)
                .take(*height as usize + 1)
                .all(|b| *b != B::AIR)
        );
        assert_eq!(
            chunk.blocks[i + (*height as usize + 1) * CHUNK_AREA],
            B::AIR
        );
    }
}

#[test]
fn every_debug_restore_combination() {
    use zc_voxel::BlockId;
    use zc_worldgen::GeneratorOptions;
    // Index bits select water, caves and decoration. The original surface
    // builder still filled a dry valley with water. Dry runs now leave air,
    // which also changes the plants chosen for the exposed surface.
    for (mask, expected) in [
        0x9206078e, 0x2058b22e, 0x8620acc4, 0x70c21f06, 0x56579050, 0x2dcea94e, 0xb73176fc,
        0x88144980,
    ]
    .into_iter()
    .enumerate()
    {
        let options = GeneratorOptions {
            water: mask & 1 != 0,
            caves: mask & 2 != 0,
            decorations: mask & 4 != 0,
            ..Default::default()
        };
        let source = Generator::with_revision(GeneratorId::Overworld, 42, options, V3);
        let chunk = source.generate(ChunkPos::new(-5, 1));
        let blocks: Vec<_> = chunk.blocks.iter().map(|id| id.raw()).collect();
        assert_eq!(crc32fast::hash(&blocks), expected, "{options:?}");
        assert_eq!(chunk.blocks.contains(&BlockId::WATER), options.water);
    }
}

#[test]
fn dug_cave_scene_across_chunk_seams() {
    use zc_worldgen::{GeneratorOptions, ShadowVariant};
    let source = Generator::with_options(
        GeneratorId::ShadowTest,
        42,
        GeneratorOptions {
            shadow_variant: ShadowVariant::DugCave,
            ..Default::default()
        },
    );
    // CRC of each original chunk's block, biome and height CRCs in little endian.
    let mut aggregate = crc32fast::Hasher::new();
    for z in -2..=2 {
        for x in -4..=1 {
            let chunk = source.generate(ChunkPos::new(x, z));
            let blocks: Vec<_> = chunk.blocks.iter().map(|id| id.raw()).collect();
            let biomes: Vec<_> = chunk.biomes.iter().map(|b| *b as u8).collect();
            let heights: Vec<_> = chunk
                .heightmap
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect();
            for bytes in [blocks, biomes, heights] {
                aggregate.update(&crc32fast::hash(&bytes).to_le_bytes());
            }
        }
    }
    assert_eq!(aggregate.finalize(), 0x80c6d0ac);
}

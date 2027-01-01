//! Deterministic CPU corpus and seeded mutations. Save inputs are generated
//! in memory or inside a new temporary directory, never a real world.
use anyhow::{Context, Result, ensure};
use clap::ValueEnum;
use glam::Vec3;
use std::fs;
use zc_voxel::{
    Aabb, BlockId as B, BlockPos, CHUNK_AREA, CHUNK_VOLUME, Chunk, ChunkPos, GeneratorId,
    PackedLight, raycast,
};
use zc_world_store::{Error as SaveError, Level, codec, region};
use zc_worldgen::Generator;

#[derive(clap::Args)]
pub struct Args {
    /// Select a corpus, or omit for all four.
    #[arg(long, value_enum, default_value = "all")]
    suite: Suite,
    /// Seed for the generated mutations, independent between suites.
    #[arg(long, default_value_t = 12345)]
    seed: u64,
    /// Additional seeded cases after each fixed corpus.
    #[arg(long, default_value_t = 32)]
    iterations: u32,
    /// Sample a smaller cross section of the extreme-coordinate grid.
    #[arg(long)]
    quick: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
enum Suite {
    All,
    Saves,
    Rays,
    Lighting,
    Generation,
}

pub fn run(args: Args) -> Result<()> {
    for suite in [
        Suite::Saves,
        Suite::Rays,
        Suite::Lighting,
        Suite::Generation,
    ] {
        if !matches!(args.suite, Suite::All) && args.suite != suite {
            continue;
        }
        let mut rng = Stream(args.seed);
        let n = args.iterations as usize;
        let count = match suite {
            Suite::Saves => saves(&mut rng, n),
            Suite::Rays => rays(&mut rng, n),
            Suite::Lighting => lighting(&mut rng, n),
            Suite::Generation => generation(&mut rng, n, args.quick),
            Suite::All => unreachable!(),
        }
        .with_context(|| {
            format!(
                "{suite:?} corpus failed with seed {} and {} additional cases",
                args.seed, n
            )
        })?;
        println!("{suite:?} passed {count} cases (seed {})", args.seed);
    }
    Ok(())
}

/// SplitMix64 keeps corpus bytes independent of platform and library versions.
struct Stream(u64);
impl Stream {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut v = self.0;
        v = (v ^ (v >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        v = (v ^ (v >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        v ^ (v >> 31)
    }
    fn index(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

fn saves(rng: &mut Stream, n: usize) -> Result<usize> {
    let mut source = Chunk::new(ChunkPos::new(12, -34));
    source.set_block(1, 2, 3, B::STONE);
    source.light[Chunk::index(1, 2, 3)] = PackedLight::DAYLIGHT;
    let mut bytes = codec::encode(&source, true);
    let len = bytes.len();
    let header = codec::HEADER_SIZE;
    let lengths = [0, 1, 4, header - 1, header, header + 1, len - 1];
    for length in lengths {
        ensure!(
            matches!(
                codec::decode(&bytes[..length], None),
                Err(SaveError::Length)
            ),
            "wrong result for truncated chunk length {length}"
        );
    }
    let offsets = [0, 4, header, len / 2, len - 1];
    for i in offsets {
        let old = bytes[i];
        // Incrementing v3 now selects a real codec. Exercise both a
        // mislabeled payload and a genuinely unsupported version.
        if i == 4 {
            bytes[i] = codec::TALL_VERSION;
            ensure!(
                matches!(codec::decode(&bytes, None), Err(SaveError::Checksum)),
                "legacy data accepted as a tall column"
            );
            bytes[i] = u8::MAX;
        } else {
            bytes[i] = old.wrapping_add(1);
        }
        let result = codec::decode(&bytes, None);
        let expected = match i {
            0 => matches!(result, Err(SaveError::Magic)),
            4 => matches!(result, Err(SaveError::Version(_))),
            _ => matches!(result, Err(SaveError::Checksum)),
        };
        ensure!(expected, "wrong result for corruption at byte {i}");
        bytes[i] = old;
    }
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("invalid.mca");
    let mut dangling = vec![0; 4096];
    dangling[..4].copy_from_slice(&0x201u32.to_be_bytes());
    let mut oversized = vec![0; 4096 + 5];
    oversized[..4].copy_from_slice(&0x101u32.to_be_bytes());
    oversized[4096..4100].copy_from_slice(&4096u32.to_be_bytes());
    oversized[4100] = 2;
    for bad in [vec![], b"short header".to_vec(), dangling, oversized] {
        fs::write(&file, bad)?;
        ensure!(
            matches!(
                region::read(&file, ChunkPos::default()),
                Err(SaveError::Region(_))
            ),
            "wrong result for malformed region"
        );
    }
    fs::write(
        dir.path().join("level.dat"),
        include_bytes!("../../../crates/world-store/tests/fixtures/level-v0.1.dat"),
    )?;
    let level = Level::read(dir.path())?;
    ensure!(
        level.seed == 881882
            && level.generator == GeneratorId::Overworld
            && level.created_timestamp == 1_700_000_000_000
            && level.last_played == 1_700_000_000_000
            && (level.spawn_x, level.spawn_z) == (8, 8),
        "legacy level metadata changed"
    );
    for case in 0..n {
        let index = rng.index(CHUNK_VOLUME);
        source.blocks[index] = B::from_raw(rng.next() as u8);
        source.light[index] = PackedLight(rng.next() as u16);
        let current = case % 2 == 0;
        let mut data = codec::encode(&source, current);
        let saved = codec::decode(&data, Some(source.pos))?;
        ensure!(
            saved.chunk == source && saved.lighting_current == current,
            "round-trip mismatch in case {case}"
        );
        let i = header + rng.index(data.len() - header);
        data[i] ^= 1 << rng.index(8);
        ensure!(
            matches!(
                codec::decode(&data, Some(source.pos)),
                Err(SaveError::Checksum)
            ),
            "wrong result for one-bit corruption at {i} in case {case}"
        );
    }
    Ok(lengths.len() + offsets.len() + 6 + n)
}

fn rays(rng: &mut Stream, n: usize) -> Result<usize> {
    let slabs = [
        (Vec3::new(-1., 0.5, 0.5), Vec3::X, true),
        (Vec3::new(0., 0.5, 0.5), Vec3::X, true),
        (Vec3::new(1., 0.5, 0.5), Vec3::X, true),
        (Vec3::new(0.5, 2., 0.5), Vec3::X, false),
        (Vec3::new(0.5, 0.5, -4.), Vec3::Z, true),
        (Vec3::new(0.5, 0.5, 4.), Vec3::NEG_Z, true),
        (Vec3::splat(2.), Vec3::Y, false),
        (Vec3::NAN, Vec3::X, false),
        (Vec3::ZERO, Vec3::ZERO, false),
    ];
    for (origin, dir, hit) in slabs {
        let contact = Aabb::UNIT.intersect_ray(origin, dir);
        ensure!(
            contact.is_some() == hit && contact.is_none_or(|(d, _)| d.is_finite() && d >= 0.),
            "AABB failure at {origin} along {dir}"
        );
    }
    let grid = [
        (0., Vec3::X, 4., true),
        (0.9999, Vec3::X, 4., true),
        (0., Vec3::Y, 4., false),
        (-2., Vec3::X, 3.9, false),
        (-2., Vec3::X, 1.9, false),
        (0., Vec3::X, f32::INFINITY, false),
    ];
    let solid = BlockPos::new(2, 0, 0);
    let lookup = |p| if p == solid { B::STONE } else { B::AIR };
    for (x, dir, reach, hit) in grid {
        let contact = raycast(Vec3::X * x, dir, reach, lookup);
        ensure!(
            contact.is_some() == hit && contact.is_none_or(|h| h.distance <= reach),
            "grid failure at {x} along {dir}"
        );
    }
    // Compare DDA against a direct ray-box intersection at negative and
    // positive coordinates. Aiming at interior points avoids ambiguous ties.
    for case in 0..n {
        let p = BlockPos::new(
            rng.index(1024) as i32 - 512,
            rng.index(256) as i32,
            rng.index(1024) as i32 - 512,
        );
        let bounds = Aabb::UNIT.translated(p.as_vec3());
        let offset = Vec3::from_array(std::array::from_fn(|_| rng.index(32) as f32 - 15.25));
        let origin = bounds.center() + offset;
        let reach = 1. + rng.index(32) as f32;
        let expected = bounds
            .intersect_ray(origin, -offset)
            .filter(|(d, _)| *d < reach);
        let hit = raycast(origin, -offset, reach, |b| {
            if b == p { B::STONE } else { B::AIR }
        });
        ensure!(
            hit.is_some() == expected.is_some(),
            "ray reach mismatch in case {case} at {p:?}"
        );
        if let (Some(hit), Some((distance, _))) = (hit, expected) {
            ensure!(
                hit.pos == p && (hit.distance - distance).abs() < 0.0001,
                "ray distance mismatch in case {case} at {p:?}"
            );
        }
    }
    Ok(slabs.len() + grid.len() + n)
}

fn lighting(rng: &mut Stream, n: usize) -> Result<usize> {
    for bits in 0..=u16::MAX {
        let light = PackedLight(bits);
        let [r, g, b] = light.rgb();
        ensure!(
            PackedLight::new(light.sky(), r, g, b) == light
                && light.block() == r.max(g).max(b)
                && light.brightness() == f32::from(light.sky().max(light.block())) / 15.,
            "light packing failed for {bits:#x}"
        );
    }
    for case in 0..n {
        let mut chunk = Chunk::new(ChunkPos::default());
        let i = rng.index(CHUNK_VOLUME);
        chunk.blocks[i] = B::GLOWSTONE;
        for _ in 0..24 {
            let j = rng.index(CHUNK_VOLUME);
            if i != j {
                chunk.blocks[j] = [B::WATER, B::STONE, B::GLASS][rng.index(3)];
            }
        }
        zc_world::lighting::seed_generation(&mut chunk, GeneratorId::Overworld);
        ensure!(
            chunk.light[i].rgb() == B::GLOWSTONE.def().light_emission,
            "lost emitter in case {case}"
        );
        let reference = chunk.light.clone();
        chunk.light.fill(PackedLight(u16::MAX));
        zc_world::lighting::seed_generation(&mut chunk, GeneratorId::Overworld);
        ensure!(
            chunk.light == reference,
            "stale light leaked in case {case}"
        );
    }
    Ok(65_536 + n)
}

fn check_chunk(chunk: &Chunk, pos: ChunkPos) -> Result<()> {
    ensure!(
        chunk.pos == pos && chunk.blocks[..CHUNK_AREA].iter().all(|b| *b == B::BEDROCK),
        "missing bedrock or wrong position {pos:?}"
    );
    ensure!(
        chunk
            .heightmap
            .iter()
            .all(|&h| chunk.bounds().contains(h.into())),
        "invalid height at {pos:?}"
    );
    Ok(())
}

fn generation(rng: &mut Stream, n: usize, quick: bool) -> Result<usize> {
    let positions = [
        i32::MIN,
        i32::MIN + 1,
        -1_048_576,
        -1,
        0,
        1,
        1_048_576,
        i32::MAX - 1,
        i32::MAX,
    ];
    let mut count = 0;
    for id in GeneratorId::ALL {
        for seed in [0, 1, u64::MAX, 0x9e37_79b9_7f4a_7c15] {
            let source = Generator::new(id, seed);
            for (i, x) in positions.into_iter().enumerate() {
                for (j, z) in positions.into_iter().enumerate() {
                    if quick && (i + j != positions.len() - 1 || i % 4 != 0) {
                        continue;
                    }
                    let pos = ChunkPos::new(x, z);
                    check_chunk(&source.generate(pos), pos)
                        .with_context(|| format!("{id} at seed {seed}"))?;
                    count += 1;
                }
            }
        }
    }
    for case in 0..n {
        let id = GeneratorId::ALL[rng.index(GeneratorId::ALL.len())];
        let seed = rng.next();
        let pos = ChunkPos::new(rng.next() as i32, rng.next() as i32);
        let generator = Generator::new(id, seed);
        let chunk = generator.generate(pos);
        check_chunk(&chunk, pos)?;
        ensure!(
            chunk == generator.generate(pos),
            "non-deterministic {id} seed {seed} position {pos:?} case {case}"
        );
    }
    Ok(count + n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smoke_all_corpora() {
        run(Args {
            suite: Suite::All,
            seed: 12345,
            iterations: 2,
            quick: true,
        })
        .unwrap();
    }

    #[test]
    fn replay_random_rays() {
        assert_eq!(rays(&mut Stream(12345), 2048).unwrap(), 2063);
    }
}

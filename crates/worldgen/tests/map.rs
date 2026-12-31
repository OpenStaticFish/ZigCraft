//! Reference map and column data captured with ZigCraft 6346dc24, Zig 0.16.0.
use std::fmt::Write;
use zc_voxel::BlockId;
use zc_worldgen::map::{MapPass, MapView, render};
use zc_worldgen::{Generator, GeneratorId, MapWater, OverworldRevision::V3};

#[test]
fn inland_channel_crosses_the_negative_region_boundary() {
    use zc_voxel::ChunkPos;
    let generator = Generator::new(GeneratorId::Overworld, 42);
    let z = -924;
    // A contiguous row of water across x=-1024, eight blocks on each side.
    for start in [-1032, -1024] {
        let pos = ChunkPos::from_world(start, z);
        let chunk = generator.generate(pos);
        for x in start..start + 8 {
            let sample = generator.map_sample(x as f32, z as f32, 0);
            assert_eq!(sample.water, MapWater::Inland);
            assert!(sample.river_mask > 0.9);
            let local_x = x.rem_euclid(16) as usize;
            let local_z = z.rem_euclid(16) as usize;
            assert_eq!(chunk.block(local_x, 64, local_z), BlockId::WATER, "{x}");
            assert_eq!(
                i32::from(chunk.heightmap[local_z * 16 + local_x]),
                sample.terrain_height
            );
        }
    }
}

#[test]
fn normal_map_tracks_both_sides_of_the_shore_and_negative_seams() {
    use zc_voxel::{CHUNK_AREA, ChunkPos};
    let mut wet = 0;
    let mut count = 0;
    let mut coarse_error = 0;
    let mut coarse_water_errors = 0;
    for seed in zc_worldgen::report::REPRESENTATIVE_SEEDS {
        let generator = Generator::with_options(
            GeneratorId::Overworld,
            seed,
            zc_worldgen::GeneratorOptions {
                caves: false,
                decorations: false,
                ..Default::default()
            },
        );
        for (cx, cz) in [
            (-1, -1),
            (0, -1),
            (-1, 0),
            (0, 0),
            (-12, 7),
            (8, -13),
            (15, 15),
            (-65, -1),
            (-64, -1),
        ] {
            let pos = ChunkPos::new(cx, cz);
            let chunk = generator.generate(pos);
            let (ox, oz) = pos.origin();
            for (i, &height) in chunk.heightmap.iter().enumerate() {
                let x = (ox + (i % 16) as i32) as f32;
                let z = (oz + (i / 16) as i32) as f32;
                let water = height < 64;
                if water {
                    assert!(matches!(
                        chunk.blocks[64 * CHUNK_AREA + i],
                        BlockId::WATER | BlockId::ICE
                    ));
                    wet += 1;
                }
                let sample = generator.map_sample(x, z, 0);
                assert_eq!(sample.terrain_height, i32::from(height), "{seed} {x} {z}");
                assert_eq!(sample.water != MapWater::None, water);
                let coarse = generator.map_sample(x, z, 4);
                coarse_error += (coarse.terrain_height - i32::from(height)).abs();
                coarse_water_errors += i32::from((coarse.water != MapWater::None) != water);
                count += 1;
            }
        }
    }
    assert!(wet > 0 && wet < count);
    // Preview drops high octaves; bound aggregate drift, not individual banks.
    assert!(coarse_error <= count * 5, "{coarse_error} over {count}");
    assert!(
        coarse_water_errors * 10 <= count,
        "{coarse_water_errors} over {count}"
    );
}

#[test]
fn reduced_map_and_column_fields() {
    let mut result = String::new();
    let mut repaired = 0;
    for (i, id) in GeneratorId::ALL.into_iter().enumerate() {
        for seed in [42, 1337, 12345, 0, u64::MAX] {
            let generator = Generator::with_revision(id, seed, Default::default(), V3);
            for (x, z) in [
                (0., 0.),
                (-1.25, -1.5),
                (1012., 137.),
                (282.1, -369.9),
                (-1025., -9211.),
                (16000000., -16384000.),
                (-502.125, 802.75),
                (31., 32.),
                (512., -256.),
                (-754.6, 84.582),
            ] {
                for r in 0..=4 {
                    let c = generator.column_reduced(x, z, r);
                    let m = generator.map_sample(x, z, r);
                    let a = generator.region(x.floor() as i32, z.floor() as i32);
                    assert!((0..=255).contains(&c.height));
                    assert!((0..=255).contains(&m.terrain_height));
                    // In the original implementation 3-4 octaves of reduction
                    // yielded NaN over land and produced invalid i32::MIN heights.
                    if id == GeneratorId::Overworld && r >= 3 && !c.is_ocean {
                        repaired += 1;
                        continue;
                    }
                    let water = match m.water {
                        MapWater::None => 0,
                        MapWater::Ocean => 1,
                        MapWater::Inland => 2,
                    };
                    writeln!(result,"{i} {seed} {r} {:x} {:x} {} {} {} {:x} {:x} {:x} {} {} {} {} {:x} {:x} {:x} {:x} {:x} {} {} {} {} {}",
                         x.to_bits(),z.to_bits(),c.height,c.biome as u8, u8::from(c.is_ocean),c.temperature.to_bits(),c.humidity.to_bits(),c.continentalness.to_bits(),
                         m.terrain_height,m.biome as u8,water,m.sea_level,m.temperature.to_bits(),m.humidity.to_bits(),m.continentalness.to_bits(),m.river_mask.to_bits(),m.ridge_mask.to_bits(),
                         a.role as u8,a.mood as u8,a.focus as u8,a.center_x,a.center_z).unwrap();
                }
            }
        }
    }
    assert_eq!(repaired, 95);
    assert_eq!(crc32fast::hash(result.as_bytes()), 0xe609f734);
}

fn view() -> MapView {
    MapView {
        center_x: 0.,
        center_z: 0.,
        scale: 1.,
        width: 16,
        height: 16,
    }
}

#[test]
fn map_passes_preserve_live_edits_and_alpha() {
    let generator = Generator::new(GeneratorId::Flat, 42);
    let overlay = |x, z| match (x, z) {
        (-9, -9) => Some((19, BlockId::WATER)),
        (-8, -8) => Some((42, BlockId::SAND)),
        _ => None,
    };
    let v = view();
    for pass in [MapPass::Coarse, MapPass::Full] {
        let pixels = render(&generator, v, pass, overlay, || false).unwrap();
        assert_eq!(pixels.len(), 16 * 16 * 4);
        assert_eq!(&pixels[..4], &[229, 198, 122, 255]);
        assert!(pixels.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
    }
}

#[test]
fn scale_selects_noise_detail_and_stale_images_are_discarded() {
    let generator = Generator::new(GeneratorId::Flat, 42);
    for (scale, expected) in [(0.05, 0), (1., 0), (4., 1), (8., 2), (32., 3), (128., 4)] {
        assert_eq!(MapView { scale, ..view() }.reduction(), expected);
    }
    let v = MapView {
        width: 1025,
        height: 67,
        ..view()
    };
    assert_eq!(v.coarse_step(), 5);
    let pixels = render(&generator, v, MapPass::Coarse, |_, _| None, || false).unwrap();
    assert_eq!(pixels.len(), 1025 * 67 * 4);
    assert!(pixels.as_chunks::<4>().0.iter().all(|p| p == &pixels[..4]));
    assert!(render(&generator, v, MapPass::Full, |_, _| None, || true).is_none());
    for bad in [
        MapView { width: 0, ..v },
        MapView { height: 4097, ..v },
        MapView {
            scale: f32::NAN,
            ..v
        },
        MapView {
            center_x: f32::INFINITY,
            ..v
        },
    ] {
        assert!(!bad.is_valid());
    }
}

#[test]
fn map_projection_preserves_marker_positions_and_sampling_scale() {
    for width in [256, 512, 1024] {
        let view = MapView {
            center_x: 100.,
            center_z: -50.,
            scale: 4. * 256. / width as f32,
            width,
            height: width,
        };
        let [x, z] = view.map_point(100., -50.);
        assert_eq!(
            [10. + x / width as f32 * 200., 20. + z / width as f32 * 200.],
            [110., 120.]
        );
        assert_eq!(view.world_point(0., 0.), [-412., -562.]);
        assert_eq!(view.world_point(width as f32, width as f32), [612., 462.]);
        assert!(view.map_point(-413., 0.)[0] < 0.);
    }
    let view = MapView {
        width: 541,
        height: 175,
        scale: 0.125,
        center_x: -123.5,
        center_z: 987.25,
    };
    for (px, py) in [(0., 0.), (64.5, 235.5), (542., 176.), (-52., -170.)] {
        let [x, z] = view.world_point(px, py);
        assert_eq!(view.map_point(x, z), [px, py]);
    }
}

#[test]
fn map_pixels_match_original_live_terrain_shading_and_water() {
    fn overlay(x: i32, z: i32) -> Option<(u8, BlockId)> {
        if (0..16).contains(&x) && (0..16).contains(&z) {
            let i = (x + z * 16) as u8;
            Some((64 + i % 19, BlockId(i % 79)))
        } else {
            None
        }
    }
    let first = MapView {
        center_x: 8.,
        center_z: 8.,
        scale: 0.5,
        width: 31,
        height: 27,
    };
    let second = MapView {
        center_x: -33.75,
        center_z: 57.5,
        scale: 2.25,
        width: 64,
        height: 66,
    };
    let third = MapView {
        center_x: -722.,
        center_z: 1988.,
        scale: 8.,
        width: 257,
        height: 58,
    };
    for (id, seed, hashes) in [
        (GeneratorId::Overworld, 42, [0xb8446732, 0x7abc54cb, 0]),
        (
            GeneratorId::Overworld,
            u64::MAX,
            [0x80aca7c2, 0xf0ca99e2, 0],
        ),
        (GeneratorId::Flat, 42, [0xc1957161, 0xd479160e, 0xb1048349]),
        (
            GeneratorId::ShadowTest,
            42,
            [0xc8b44fde, 0x4214f850, 0x4214f850],
        ),
        (
            GeneratorId::OverworldV2,
            42,
            [0xbaa04a12, 0x2392b26c, 0x89c05ff1],
        ),
        (
            GeneratorId::OverworldV2,
            u64::MAX,
            [0x4f0a3935, 0xabacca5f, 0xfa35ff28],
        ),
    ] {
        let g = Generator::with_revision(id, seed, Default::default(), V3);
        let pixels = |v, p| crc32fast::hash(&render(&g, v, p, overlay, || false).unwrap());
        assert_eq!(pixels(first, MapPass::Full), 0xcd770bb5);
        assert_eq!(
            pixels(second, MapPass::Full),
            hashes[0],
            "{id} {seed} full 2.25"
        );
        assert_eq!(
            pixels(third, MapPass::Full),
            hashes[1],
            "{id} {seed} full 8"
        );
        // Coarse Overworld used the invalid zero-octave field.
        if id != GeneratorId::Overworld {
            assert_eq!(
                pixels(third, MapPass::Coarse),
                hashes[2],
                "{id} {seed} preview"
            );
        }
    }
}

#[test]
fn disabled_water_also_drains_nonresident_ocean_samples() {
    use zc_worldgen::GeneratorOptions;
    for id in [GeneratorId::Overworld, GeneratorId::OverworldV2] {
        let wet = Generator::new(id, 42);
        let dry = Generator::with_options(
            id,
            42,
            GeneratorOptions {
                water: false,
                ..Default::default()
            },
        );
        let x = (-32..32)
            .map(|x| x as f32 * 200.)
            .find(|&x| wet.map_sample(x, 0., 0).water == MapWater::Ocean)
            .unwrap();
        assert!(!dry.column(x, 0.).is_ocean);
        assert_eq!(dry.map_sample(x, 0., 0).water, MapWater::None);
    }
}

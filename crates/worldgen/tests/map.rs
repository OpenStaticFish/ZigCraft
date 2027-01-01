//! Reference columns from ZigCraft 6346dc24 (Zig 0.16.0) and atlas raster fixtures.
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
    // This hash is the original four generators' pre-Continents fixture.
    for (i, id) in GeneratorId::ALL.into_iter().take(4).enumerate() {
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
fn continents_live_pixels_preserve_cuts_and_empty_columns_beside_higher_ground() {
    let generator = Generator::new(GeneratorId::Continents, 42);
    let pixel = |scale, cell| {
        let view = MapView {
            center_x: -16. + scale * 0.5,
            center_z: -32. + scale * 0.5,
            scale,
            width: 1,
            height: 1,
        };
        render(
            &generator,
            view,
            MapPass::Full,
            |x, z| match (x, z) {
                (-16, -32) => cell,
                (-17, -32) | (-16, -33) => Some((120, BlockId::STONE)),
                _ => None,
            },
            || false,
        )
        .unwrap()
    };
    let cut = Some((-2, BlockId::SAND));
    for scale in [1., 0.5] {
        assert_eq!(pixel(scale, cut), [229, 198, 122, 255]);
        let air = BlockId::AIR.def().default_color.map(|v| (v * 255.) as u8);
        assert_eq!(pixel(scale, Some((-65, BlockId::AIR)))[..3], air);
        assert_ne!(pixel(scale, None)[..3], air);
    }
    assert_eq!(pixel(2., cut), [122, 124, 119, 255]);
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
fn inland_water_keeps_its_tint_across_the_residency_boundary() {
    let generator = Generator::new(GeneratorId::Overworld, 42);
    let river = MapView {
        center_x: -1024.,
        center_z: -924.,
        ..view()
    };
    let water = render(&generator, river, MapPass::Full, |_, _| None, || false).unwrap();
    let resident = render(
        &generator,
        river,
        MapPass::Full,
        |x, _| (x < -1024).then_some((64, BlockId::WATER)),
        || false,
    )
    .unwrap();
    let row = 8 * 16 * 4;
    assert_eq!(&water[row..row + 32], &resident[row..row + 32]);
}

#[test]
fn atlas_separates_shore_elevation_and_zoom_dependent_contours() {
    let generator = Generator::new(GeneratorId::Flat, 42);
    let raster = |scale, surface: fn(i32) -> (i16, BlockId)| {
        render(
            &generator,
            MapView { scale, ..view() },
            MapPass::Full,
            |x, _| Some(surface(x)),
            || false,
        )
        .unwrap()
    };
    let pixel = |image: &[u8], x: usize| image.as_chunks::<4>().0[8 * 16 + x];
    let shore = raster(1., |x| {
        if x < 0 {
            (64, BlockId::WATER)
        } else {
            (65, BlockId::SAND)
        }
    });
    let water = pixel(&shore, 4);
    let rim = pixel(&shore, 7);
    let beach = pixel(&shore, 12);
    assert!(water[2] > water[0] && beach[0] > beach[2]);
    assert!(rim[1] > water[1] && rim[2] > rim[0]);
    let low = pixel(&raster(1., |_| (68, BlockId::GRASS)), 8);
    let high = pixel(&raster(1., |_| (210, BlockId::GRASS)), 8);
    assert!(low[1] > low[0] && high[2] > low[2] + 80);
    for scale in [1., 16.] {
        let step = raster(scale, |x| (if x < 0 { 71 } else { 72 }, BlockId::GRASS));
        let flat = raster(scale, |x| (if x < 0 { 70 } else { 71 }, BlockId::GRASS));
        assert_eq!(pixel(&step, 8)[0] < pixel(&flat, 8)[0], scale == 1.);
    }
}

#[test]
fn atlas_pixels_cover_live_terrain_shading_and_water() {
    fn overlay(x: i32, z: i32) -> Option<(i16, BlockId)> {
        if (0..16).contains(&x) && (0..16).contains(&z) {
            let i = (x + z * 16) as u8;
            Some((64 + i16::from(i % 19), BlockId(i % 79)))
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
        (
            GeneratorId::Overworld,
            42,
            [0x20c7c12a, 0x9f519afc, 0x58b2aef7],
        ),
        (
            GeneratorId::Overworld,
            u64::MAX,
            [0xd5d1f02b, 0xd815a2b9, 0xfb4e9b3e],
        ),
        (GeneratorId::Flat, 42, [0x39ce5d62, 0x7600494f, 0x7600494f]),
        (
            GeneratorId::ShadowTest,
            42,
            [0x38405ab4, 0xa1a55731, 0xa1a55731],
        ),
        (
            GeneratorId::OverworldV2,
            42,
            [0x25bca9d6, 0x6ef7bcfb, 0xf40d3434],
        ),
        (
            GeneratorId::OverworldV2,
            u64::MAX,
            [0x2693586c, 0x46fd58d3, 0x7ed6bdc4],
        ),
    ] {
        let g = Generator::with_revision(id, seed, Default::default(), V3);
        let pixels = |v, p| crc32fast::hash(&render(&g, v, p, overlay, || false).unwrap());
        assert_eq!(pixels(first, MapPass::Full), 0x4f7974e4, "{id} {seed} live");
        assert_eq!(
            [
                pixels(second, MapPass::Full),
                pixels(third, MapPass::Full),
                pixels(third, MapPass::Coarse),
            ],
            hashes,
            "{id} {seed}: full 2.25, full 8, preview 8"
        );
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

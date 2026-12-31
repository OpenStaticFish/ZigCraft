//! Small synthetic captures isolate shader outputs from game content. Tests
//! compare pixels in the final sRGB image after all enabled effects.
use super::*;
use glam::{Mat4, Quat};

fn fixture() -> Result<(Renderer<Vulkan>, Frame)> {
    let renderer = Renderer::new(Vulkan::new(None, options())?);
    let frame = Frame {
        capture: true,
        settings: Settings {
            sky: false,
            shadows: false,
            shadow_resolution: 256,
            fog: false,
            shadow_pcf_samples: 1,
            ..Default::default()
        },
        sky: Sky {
            sun_dir: Vec3::Z,
            ..Default::default()
        },
        ..Default::default()
    };
    Ok((renderer, frame))
}

fn capture(renderer: &mut Renderer<Vulkan>, frame: &Frame) -> Result<Capture> {
    let output = renderer.render(frame)?;
    assert_eq!(renderer.backend().validation_errors(), 0);
    Ok(output.capture.unwrap())
}

fn center(renderer: &mut Renderer<Vulkan>, frame: &Frame) -> Result<[u8; 3]> {
    let [r, g, b, _] = pixel(&capture(renderer, frame)?, 160, 90);
    Ok([r, g, b])
}

fn changed_pixels(a: &Capture, b: &Capture) -> usize {
    assert_eq!([a.width, a.height], [b.width, b.height]);
    a.rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(b.rgba.as_chunks::<4>().0.iter())
        .filter(|(x, y)| x[..3] != y[..3])
        .count()
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn atlas_repeats_filter_inside_one_tile_and_keep_cutout_coverage() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    f.settings.debug_channel = 6;
    f.settings.anisotropic_filtering = 16;
    // A green checkerboard surrounded by red on every side. Even the
    // coarsest mip must average only the 16x16 texels of tile 17.
    let mut atlas = [255, 0, 0, 255].repeat(256 * 256);
    for y in 16..32 {
        for x in 16..32 {
            let i = (y * 256 + x) * 4;
            let green = if (x + y) % 2 == 0 { 255 } else { 0 };
            atlas[i..i + 4].copy_from_slice(&[0, green, 0, 255]);
        }
    }
    // Compare identical draws with different neighbours. Tone mapping
    // mixes RGB channels, so even a pure green input can read back red.
    let mut control = atlas.clone();
    for texel in control.as_chunks_mut::<4>().0 {
        if texel[0] == 255 {
            texel.copy_from_slice(&[0, 0, 255, 255]);
        }
    }
    for repeats in [0x3c00, 0x5000, 0x5c00] {
        // 1, 32, 256 in binary16
        let mut vertices = quad();
        for v in &mut vertices {
            v.packed_meta |= 17;
            v.uv = v.uv.map(|u| if u == 0 { 0 } else { repeats });
        }
        let mesh = r.upload_mesh(&vertices)?;
        f.draws = vec![Draw::new(mesh, Vec3::NEG_Z * 3., Layer::Opaque)];
        r.set_texture(TextureId::ATLAS, 256, 256, &atlas)?;
        f.settings.atlas_mipmaps = false;
        let point = capture(&mut r, &f)?;
        f.settings.atlas_mipmaps = true;
        let filtered = capture(&mut r, &f)?;
        r.set_texture(TextureId::ATLAS, 256, 256, &control)?;
        let blue_neighbours = capture(&mut r, &f)?;
        assert_eq!(changed_pixels(&filtered, &blue_neighbours), 0, "tile bleed");
        if repeats == 0x3c00 {
            assert_eq!(changed_pixels(&point, &filtered), 0, "magnification");
        } else {
            for y in 65..115 {
                for x in 135..185 {
                    let [red, green, blue, _] = pixel(&filtered, x, y);
                    assert!(green > 80 && green > red.max(blue), "alias at {x},{y}");
                }
            }
            assert!(changed_pixels(&point, &filtered) > 2000);
        }
    }
    for texel in atlas.as_chunks_mut::<4>().0 {
        texel[3] = texel[1];
    }
    r.set_texture(TextureId::ATLAS, 256, 256, &atlas)?;
    let filtered = capture(&mut r, &f)?;
    f.settings.atlas_mipmaps = false;
    let point = capture(&mut r, &f)?;
    assert_eq!(changed_pixels(&point, &filtered), 0, "cutout mask");
    f.draws.clear();
    let background = capture(&mut r, &f)?;
    let visible = changed_pixels(&background, &point);
    assert!(visible > 500);
    let solid = r.upload_mesh(&quad())?;
    f.draws
        .push(Draw::new(solid, Vec3::NEG_Z * 3., Layer::Opaque));
    r.set_texture(TextureId::ATLAS, 16, 16, &[255; 16 * 16 * 4])?;
    assert!(changed_pixels(&background, &capture(&mut r, &f)?) > visible + 500);
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn minified_leaf_mask_ignores_subpixel_pinholes_but_keeps_canopy_gaps() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    f.settings.debug_channel = 6;
    f.settings.ssao = true;
    let mut vertices = quad();
    for v in &mut vertices {
        v.packed_meta |= 0x100 | 17;
        v.uv = v.uv.map(|u| if u == 0 { 0 } else { 0x4c00 }); // 16 repeats.
    }
    let mesh = r.upload_mesh(&vertices)?;
    let background = capture(&mut r, &f)?;
    f.draws
        .push(Draw::new(mesh, Vec3::NEG_Z * 3., Layer::Opaque));
    // The right quarter is air. Within the rest alternate isolated holes
    // every fourth texel; the minified silhouette should stay unchanged.
    for filtered in [false, true] {
        f.settings.atlas_mipmaps = filtered;
        let mut reference = None;
        for pinholes in [false, true] {
            let mut atlas = [255, 0, 0, 255].repeat(1024 * 1024);
            for y in 64..128 {
                for x in 64..128 {
                    let offset = (y * 1024 + x) * 4;
                    let gap = x >= 112 || (pinholes && (x + y) % 4 == 0);
                    atlas[offset..offset + 4].copy_from_slice(if gap {
                        &[255, 0, 0, 0]
                    } else {
                        &[0, 255, 0, 255]
                    });
                }
            }
            r.set_texture(TextureId::ATLAS, 1024, 1024, &atlas)?;
            let image = capture(&mut r, &f)?;
            let mut mask = Vec::new();
            for y in 62..118 {
                for x in 132..188 {
                    let pixel_value = pixel(&image, x, y);
                    let visible = pixel_value != pixel(&background, x, y);
                    if visible {
                        assert!(pixel_value[1] > pixel_value[0], "tile bleed at {x},{y}");
                    }
                    mask.push(visible);
                }
            }
            let count = mask.iter().filter(|&&value| value).count();
            assert!(
                (1900..2700).contains(&count),
                "unexpected coverage: {count}"
            );
            if let Some(expected) = reference {
                assert_eq!(mask, expected);
            }
            reference = Some(mask);
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn leaf_normal_maps_follow_the_fold_on_top_and_mirrored_side_faces() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    f.settings.debug_channel = 7; // Direct sunlight only.
    f.settings.pbr = true;
    f.settings.pbr_quality = 2;
    f.sky.sun_intensity = 4.;
    for (normal, packed, up) in [
        (Vec3::Y, 0x7fff_0000, Vec3::NEG_Z),
        (Vec3::NEG_Z, 0x7fff_7fff, Vec3::Y),
    ] {
        let mut vertices = quad();
        for v in &mut vertices {
            let [x, y, _] = v.pos;
            v.pos = (x * up.cross(normal) + y * up).to_array();
            v.normal = packed;
            v.packed_meta |= 0x100 | 17;
        }
        let mesh = r.upload_mesh(&vertices)?;
        f.camera.forward = -normal;
        f.camera.up = up;
        f.draws = vec![Draw::new(mesh, -normal * 3., Layer::Opaque)];
        // U slopes toward -Z on top and +Y on the side. Texture up
        // slopes toward -X on both, even though handedness reverses.
        for (map, light) in [
            ([218, 128, 218, 255], up),
            ([128, 218, 218, 255], Vec3::NEG_X),
        ] {
            r.set_texture(TextureId::NORMAL, 16, 16, &map.repeat(256))?;
            f.sky.sun_dir = light;
            let lit = center(&mut r, &f)?;
            f.sky.sun_dir = -light;
            let dark = center(&mut r, &f)?;
            assert!(
                lit[0].saturating_sub(dark[0]) > 40,
                "{normal:?} {map:?}: {lit:?} vs {dark:?}"
            );
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn tagged_leaf_gap_passes_sunlight_and_leaves_camera_depth_open() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    let mut atlas = vec![255; 256 * 256 * 4];
    for y in 16..24 {
        for x in 16..32 {
            atlas[(y * 256 + x) * 4 + 3] = 0;
        }
    }
    r.set_texture(TextureId::ATLAS, 256, 256, &atlas)?;
    let mut vertices = quad();
    for v in &mut vertices {
        v.packed_meta |= 0x100 | 17;
    }
    let receiver = r.upload_mesh(&quad())?;
    let leaf = r.upload_mesh(&vertices)?;
    f.draws = vec![
        Draw::new(receiver, Vec3::NEG_Z * 4., Layer::Opaque),
        Draw::new(leaf, Vec3::new(3., 0., -1.), Layer::Opaque),
    ];
    f.settings.debug_channel = 1;
    f.settings.shadows = true;
    f.settings.shadow_strength = 1.;
    f.settings.shadow_resolution = 512;
    f.sky.sun_dir = Vec3::new(1., 0., 1.).normalize();
    let shadow = capture(&mut r, &f)?;
    assert!(pixel(&shadow, 160, 80)[0] > 140);
    assert!(pixel(&shadow, 160, 100)[0] < 16);

    // Move the leaf into view on the right. Measure occlusion on the
    // receiver just left of its edge, away from the horizontal cutout.
    f.settings.shadows = false;
    f.settings.debug_channel = 0;
    f.sky.sun_intensity = 0.;
    f.draws[0].model = Mat4::from_translation(Vec3::NEG_Z * 3.);
    f.draws[1].model = Mat4::from_translation(Vec3::new(1., 0., -2.5));
    let clear = capture(&mut r, &f)?;
    f.settings.ssao = true;
    f.settings.ssao_radius = 1.2;
    f.settings.ssao_samples = 64;
    let depth = capture(&mut r, &f)?;
    let darkening = |row| {
        (row..row + 8)
            .flat_map(|y| (154..160).map(move |x| (x, y)))
            .map(|(x, y)| pixel(&clear, x, y)[0].saturating_sub(pixel(&depth, x, y)[0]) as u32)
            .sum::<u32>()
    };
    let (solid, gap) = (darkening(68), darkening(104));
    assert!(solid > gap * 2 + 20, "{solid} vs {gap}");
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn sparse_leaf_fade_keeps_the_visible_color_when_all_probes_miss() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    let mut vertices = quad();
    for v in &mut vertices {
        v.packed_meta |= 0x100 | 17; // Leaf material, tile (1, 1).
        v.uv = [0x3000; 2]; // 1/8, away from the center and quarter probes.
    }
    let mesh = r.upload_mesh(&vertices)?;
    let mut draw = Draw::new(mesh, Vec3::NEG_Z * 140., Layer::Opaque);
    draw.model *= Mat4::from_scale(Vec3::splat(50.));
    f.draws.push(draw);
    f.camera.far = 256.;
    f.sky.sun_intensity = 0.;
    f.sky.ambient = 1.;
    for side in [256, 1024] {
        let mut atlas = [255, 0, 0, 0].repeat(side * side);
        let xy = side / 16 + side / 128;
        let offset = (xy * side + xy) * 4;
        atlas[offset..offset + 4].copy_from_slice(&[0, 255, 0, 255]);
        r.set_texture(TextureId::ATLAS, side as u32, side as u32, &atlas)?;
        for filtered in [false, true] {
            f.settings.atlas_mipmaps = filtered;
            let [red, green, blue] = center(&mut r, &f)?;
            assert!(
                green > 80 && green > red.max(blue),
                "{side} {red},{green},{blue}"
            );
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn oblique_repeats_keep_transverse_stripes_at_every_tile_phase() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    f.settings.debug_channel = 6;
    f.settings.atlas_mipmaps = true;
    f.settings.anisotropic_filtering = 16;
    let mut vertices = quad();
    for v in &mut vertices {
        v.packed_meta |= 17;
        if v.uv[0] != 0 {
            v.uv[0] = 0x4800; // Eight repeats across, one vertically.
        }
    }
    let mesh = r.upload_mesh(&vertices)?;
    f.draws
        .push(Draw::new(mesh, Vec3::NEG_Z * 3., Layer::Opaque));
    let mut atlas = [255, 0, 0, 255].repeat(1024 * 1024);
    for y in 64..128 {
        for x in 64..128 {
            let i = (y * 1024 + x) * 4;
            let green = if y % 4 < 2 { 255 } else { 0 };
            atlas[i..i + 4].copy_from_slice(&[0, green, 0, 255]);
        }
    }
    r.set_texture(TextureId::ATLAS, 1024, 1024, &atlas)?;
    let stripes = capture(&mut r, &f)?;
    let mut values = Vec::new();
    for y in 65..115 {
        let value = pixel(&stripes, 160, y)[1];
        values.push(value);
        for x in 135..185 {
            assert!(
                pixel(&stripes, x, y)[1].abs_diff(value) <= 2,
                "phase {x},{y}"
            );
        }
    }
    assert!(values.iter().max().unwrap() - values.iter().min().unwrap() > 100);

    // A whole-image 48 -> 24 blit would mix 3x3 tiles. Force substantial
    // minification and verify that the public upload API stays at LOD 0.
    for v in &mut vertices {
        v.uv = v.uv.map(|u| if u == 0 { 0 } else { 0x5c00 });
    }
    f.draws[0] = Draw::new(r.upload_mesh(&vertices)?, Vec3::NEG_Z * 3., Layer::Opaque);
    let mut odd = [255, 0, 0, 255].repeat(48 * 48);
    for y in 3..6 {
        for x in 3..6 {
            let i = (y * 48 + x) * 4;
            odd[i..i + 4].copy_from_slice(&[0, 255, 0, 255]);
        }
    }
    r.set_texture(TextureId::ATLAS, 48, 48, &odd)?;
    let filtered = capture(&mut r, &f)?;
    f.settings.atlas_mipmaps = false;
    assert_eq!(changed_pixels(&filtered, &capture(&mut r, &f)?), 0);
    let [red, green, _, _] = pixel(&filtered, 160, 90);
    assert!(green > red);
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn atlas_point_addresses_the_full_width_even_with_texturing_disabled_in_debug() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    f.settings.debug_channel = 6;
    let mut vertices = quad();
    for v in &mut vertices {
        v.packed_meta |= 15;
        v.uv = [0x3800; 2]; // Center of the last tile in row zero.
    }
    let mesh = r.upload_mesh(&vertices)?;
    f.draws
        .push(Draw::new(mesh, Vec3::NEG_Z * 3., Layer::Opaque));
    let mut atlas = [255, 0, 0, 255].repeat(47 * 47);
    let i = (47 + 45) * 4;
    atlas[i..i + 4].copy_from_slice(&[0, 255, 0, 255]);
    r.set_texture(TextureId::ATLAS, 47, 47, &atlas)?;
    for mipmaps in [false, true] {
        f.settings.atlas_mipmaps = mipmaps;
        for textures in [false, true] {
            f.settings.textures = textures;
            let [red, green, blue] = center(&mut r, &f)?;
            assert!(
                green > red.max(blue),
                "{mipmaps} {textures}: {red},{green},{blue}"
            );
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn atlas_edge_dolly_is_continuous_across_mip_one() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    f.camera.fov_y = std::f32::consts::FRAC_PI_2;
    f.settings.debug_channel = 6;
    f.settings.atlas_mipmaps = true;
    f.settings.anisotropic_filtering = 1;
    let mut vertices = quad();
    for v in &mut vertices {
        v.packed_meta |= 17;
        v.uv[0] = if v.uv[0] == 0 { 0xb800 } else { 0x3800 }; // -0.5..0.5
    }
    let mesh = r.upload_mesh(&vertices)?;
    let mut atlas = [255, 0, 0, 255].repeat(1024 * 1024);
    for y in 64..128 {
        for x in 64..66 {
            let i = (y * 1024 + x) * 4;
            atlas[i..i + 4].copy_from_slice(&[0, 255, 0, 255]);
        }
    }
    r.set_texture(TextureId::ATLAS, 1024, 1024, &atlas)?;
    // At depth 180/32 the quad covers 32 pixels, i.e. two texels per
    // pixel. Its center repeat starts half a pixel before the probe.
    let mut samples = Vec::new();
    for depth in [5.60, 5.62, 5.63, 5.65] {
        f.draws = vec![Draw::new(mesh, Vec3::NEG_Z * depth, Layer::Opaque)];
        let rgb = center(&mut r, &f)?;
        assert!(rgb[1] > rgb[0], "{rgb:?}");
        samples.push(rgb);
    }
    for pair in samples.windows(2) {
        assert!(
            (0..3).all(|i| pair[0][i].abs_diff(pair[1][i]) < 12),
            "{samples:?}"
        );
    }
    // Pan the same edge over the center probe at a fixed 2 texels/pixel.
    // The first column is green and the last red. Clamping a wrapped
    // center instead of wrapping the bilinear footprint pops between them.
    f.draws[0].model = Mat4::from_translation(Vec3::NEG_Z * 5.625);
    f.camera.position.x = -0.0315;
    let left = center(&mut r, &f)?;
    f.camera.position.x = -0.0310;
    let right = center(&mut r, &f)?;
    assert!(left[0] > 80 && left[1] > 80, "{left:?}");
    assert!(
        (0..3).all(|i| left[i].abs_diff(right[i]) < 8),
        "{left:?} {right:?}"
    );
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn oblique_cutout_dolly_blends_point_and_fractional_taps_without_hidden_rgb() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    f.camera.fov_y = std::f32::consts::FRAC_PI_2;
    f.settings.debug_channel = 6;
    f.settings.atlas_mipmaps = true;
    f.settings.anisotropic_filtering = 8;
    let mut vertices = quad();
    for v in &mut vertices {
        v.packed_meta |= 17;
        // Shift U by -1/256 so the probe stays over texel 32 throughout
        // both transitions. V covers only a quarter of the tile.
        v.uv[0] = if v.uv[0] == 0 { 0x9c00 } else { 0x3bf8 };
        v.uv[1] = if v.uv[1] == 0 { 0 } else { 0x3400 };
    }
    let mesh = r.upload_mesh(&vertices)?;
    let mut atlas = vec![0; 1024 * 1024 * 4];
    let mut reference = Vec::new();
    for hidden in [0, 255] {
        for y in 64..128 {
            for x in 64..128 {
                let i = (y * 1024 + x) * 4;
                let rgba = match x {
                    96 => [0, 0, 255, 255],
                    97 => [hidden, 0, 0, 0],
                    _ => [0, 255, 0, 255],
                };
                atlas[i..i + 4].copy_from_slice(&rgba);
            }
        }
        r.set_texture(TextureId::ATLAS, 1024, 1024, &atlas)?;
        let mut samples = Vec::new();
        for span in [0.999, 1.001, 1.999, 2.001] {
            let depth = 180. * span / 64.;
            f.draws = vec![Draw::new(mesh, Vec3::NEG_Z * depth, Layer::Opaque)];
            samples.push(center(&mut r, &f)?);
        }
        for pair in samples.as_chunks::<2>().0 {
            assert!(
                (0..3).all(|i| pair[0][i].abs_diff(pair[1][i]) < 8),
                "{samples:?}"
            );
        }
        assert!(
            samples[0][2] > samples[0][1] && samples[2][1] > samples[0][1],
            "{samples:?}"
        );
        if hidden == 0 {
            reference = samples;
        } else {
            assert_eq!(samples, reference);
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn translucent_atlas_icons_match_straight_ui_textures() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    let rgba = [40, 190, 240, 128];
    r.set_texture(TextureId::ATLAS, 16, 16, &rgba.repeat(256))?;
    r.set_texture(TextureId::MAP, 1, 1, &rgba)?;
    for (x, texture) in [
        (10., TextureId::MAP),
        (40., TextureId::ATLAS),
        (70., TextureId::MAP),
    ] {
        f.ui.rect([x, 10., 20., 20.], [1.; 4]);
        f.ui.batches.last_mut().unwrap().texture = texture;
    }
    let image = capture(&mut r, &f)?;
    let expected = pixel(&image, 15, 15);
    assert!(expected[2] > 100);
    for x in [45, 75] {
        let actual = pixel(&image, x, 15);
        assert!(
            (0..4).all(|i| expected[i].abs_diff(actual[i]) <= 2),
            "{expected:?} {actual:?}"
        );
    }
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn scaled_scene_keeps_single_pixel_ui_at_display_resolution() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    f.ui.rect([159., 89., 1., 1.], [1., 0., 0., 1.]);
    f.settings.resolution_scale = 0.5;
    for (adaptive, expected) in [(false, 0.5), (true, 0.75), (false, 0.5)] {
        f.settings.dynamic_resolution_enabled = adaptive;
        f.settings.dynamic_resolution_max_scale = 0.75;
        let output = r.render(&f)?;
        assert_eq!(output.stats.resolution_scale, expected);
        let image = output.capture.unwrap();
        assert_eq!([image.width, image.height], [320, 180]);
        assert_eq!(pixel(&image, 159, 89), [255, 0, 0, 255]);
        assert_ne!(pixel(&image, 160, 89), [255, 0, 0, 255]);
    }
    assert_eq!(r.backend().validation_errors(), 0);
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn debug_views_read_the_packed_channels_and_all_four_cascades() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    r.set_texture(TextureId::ATLAS, 16, 16, &[15, 255, 20, 255].repeat(256))?;
    let mut verts = quad();
    for v in &mut verts {
        v.packed_meta = 0x40ff0000;
        v.blocklight = 0x000010ff;
    }
    let mesh = r.upload_mesh(&verts)?;
    f.draws
        .push(Draw::new(mesh, Vec3::NEG_Z * 3., Layer::Opaque));
    let mut result = [[0; 3]; 17];
    for channel in [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 12, 13, 14, 15, 16] {
        f.settings.debug_channel = channel;
        result[channel as usize] = center(&mut r, &f)?;
    }
    let grey = |[r, g, b]: [u8; 3]| r.abs_diff(g).max(g.abs_diff(b)) <= 2;
    assert!(grey(result[1]) && result[1][0] < 10, "{result:?}");
    assert!(result[2][0] > result[2][1]);
    assert!(result[3][0] > 40);
    assert!(result[4][1] > result[4][0]);
    assert!(grey(result[5]) && result[5][0] > 160);
    assert!(result[6][1] > result[6][0]);
    // Both contributions retain the green atlas color, unlike a heat map.
    for channel in [7, 8] {
        let [r, g, b] = result[channel];
        assert!(g > r && g > b, "{channel}: {result:?}");
    }
    assert!(result[9][0] > result[9][1] && result[9][0] > result[9][2]);
    assert!(grey(result[10]) && result[10][0] > 160);
    assert!(grey(result[12]) && result[12][0] > 160);
    assert!(grey(result[13]) && result[13][0] < result[12][0]);
    assert_eq!(result[14], [0; 3]); // LPV off
    assert_eq!(result[15], result[12]); // SSAO off: full visibility
    assert!(result[16][1] > result[16][0]); // Red source on green material

    f.settings.debug_channel = 2;
    for (depth, dominant) in [(4., 0), (12., 1), (27., 2), (85., 2)] {
        f.draws[0].model = Mat4::from_scale_rotation_translation(
            Vec3::splat(depth * 0.25),
            Quat::IDENTITY,
            Vec3::NEG_Z * depth,
        );
        let rgb = center(&mut r, &f)?;
        assert_eq!(rgb[dominant], *rgb.iter().max().unwrap(), "{depth} {rgb:?}");
        if depth > 20. {
            assert_eq!(rgb[0] > rgb[1], depth > 40.);
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn terrain_keeps_cool_shade_material_detail_and_dark_interiors() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    let mesh = r.upload_mesh(&quad())?;
    f.draws
        .push(Draw::new(mesh, Vec3::NEG_Z * 3., Layer::Opaque));
    f.sky.ambient = 1.;
    f.sky.sun_color = Vec3::new(1., 0.92, 0.72);
    r.set_texture(TextureId::ATLAS, 16, 16, &[160, 160, 160, 255].repeat(256))?;
    let sun = center(&mut r, &f)?;
    r.set_texture(TextureId::ATLAS, 16, 16, &[230, 230, 230, 255].repeat(256))?;
    let bright = center(&mut r, &f)?;
    assert!(
        bright[0].saturating_sub(sun[0]) > 15 && bright[0] < 250,
        "{sun:?} {bright:?}"
    );
    r.set_texture(TextureId::ATLAS, 16, 16, &[160, 160, 160, 255].repeat(256))?;
    f.sky.overcast = 1.;
    let cloudy = center(&mut r, &f)?;
    f.sky.overcast = 0.;
    f.sky.sun_intensity = 0.;
    let shade = center(&mut r, &f)?;
    assert!(
        sun[0] > cloudy[0] && cloudy[0] > shade[0] && shade[2].saturating_sub(shade[0]) > 5,
        "{sun:?} {cloudy:?} {shade:?}"
    );
    f.sky.ambient = 0.28;
    f.sky.sky_color = Vec3::new(0., 0.002, 0.01);
    f.sky.horizon_color = Vec3::new(0.002, 0.01, 0.04);
    let night = center(&mut r, &f)?;
    // Preserve mid-grey texture detail above the display toe while clearly
    // separating night from daytime shade. Check the actual sRGB readback.
    assert!(
        (40..80).contains(&night[2]) && shade[2].saturating_sub(night[2]) > 35,
        "{night:?} {shade:?}"
    );

    let mut wall = quad();
    for v in &mut wall {
        v.packed_meta = 0xff000000;
    }
    f.draws[0] = Draw::new(r.upload_mesh(&wall)?, Vec3::NEG_Z * 3., Layer::Opaque);
    assert_eq!(center(&mut r, &f)?, [0; 3]);
    for v in &mut wall {
        v.blocklight = 0x0066bbff;
    }
    f.draws[0] = Draw::new(r.upload_mesh(&wall)?, Vec3::NEG_Z * 3., Layer::Opaque);
    let lamp = center(&mut r, &f)?;
    f.sky.ambient = 1.;
    f.sky.sun_intensity = 1.;
    assert_eq!(center(&mut r, &f)?, lamp);
    assert!(
        lamp[0] > lamp[1] && lamp[1] > lamp[2] && lamp[0] < sun[0],
        "{lamp:?}"
    );
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn indirect_streams_keep_shadow_terrain_and_water_inputs_distinct() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    let mut verts = quad();
    for v in &mut verts {
        v.blocklight = 0x0000ff00;
    }
    let green = r.upload_mesh(&verts)?;
    for v in &mut verts {
        v.blocklight = 0x00ff0000;
    }
    let blue = r.upload_mesh(&verts)?;
    f.settings.debug_channel = 9;
    f.settings.shadows = true;
    f.settings.shadow_indirect = false;
    f.settings.water_level = 0.;
    for (mesh, x, z, layer) in [
        (green, -1.2, -4., Layer::Opaque),
        (blue, 1.2, -4., Layer::Opaque),
        (green, 400., -4., Layer::Opaque),
        (blue, 0., 4., Layer::Opaque),
        (green, 0., -6., Layer::Water),
    ] {
        f.draws.push(Draw::new(mesh, Vec3::new(x, 0., z), layer));
    }
    let direct = capture(&mut r, &f)?;
    assert!(pixel(&direct, 120, 90)[1] > pixel(&direct, 120, 90)[2]);
    assert!(pixel(&direct, 200, 90)[2] > pixel(&direct, 200, 90)[1]);
    for cull in [false, true] {
        f.settings.indirect = true;
        f.settings.shadow_indirect = true;
        f.settings.gpu_culling = cull;
        let indirect = capture(&mut r, &f)?;
        assert_eq!(changed_pixels(&direct, &indirect), 0);
    }
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn fluid_color_ignores_source_alpha_at_both_sampling_settings() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    let mut water = quad();
    for v in &mut water {
        v.normal = 0x7fff0000;
        v.uv = v.uv.map(|u| if u == 0 { 0 } else { 0x4c00 });
    }
    f.settings.water_level = 0.;
    f.settings.reflections = false;
    f.draws.push(Draw::new(
        r.upload_mesh(&water)?,
        Vec3::NEG_Z * 5.,
        Layer::Water,
    ));
    for mips in [false, true] {
        f.settings.atlas_mipmaps = mips;
        let mut atlas = [20, 255, 200, 255].repeat(256 * 256);
        r.set_texture(TextureId::ATLAS, 256, 256, &atlas)?;
        let opaque = capture(&mut r, &f)?;
        for (i, p) in atlas.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            p[3] = if i % 2 == 0 { 0 } else { 128 };
        }
        r.set_texture(TextureId::ATLAS, 256, 256, &atlas)?;
        assert_eq!(changed_pixels(&opaque, &capture(&mut r, &f)?), 0);
        r.set_texture(TextureId::ATLAS, 256, 256, &[0; 4].repeat(256 * 256))?;
        assert!(changed_pixels(&opaque, &capture(&mut r, &f)?) > 100);
    }
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn fxaa_smooths_a_dark_diagonal_and_preserves_flat_interiors() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    f.settings.debug_channel = 6;
    let mut wall = Draw::new(r.upload_mesh(&quad())?, Vec3::ZERO, Layer::Opaque);
    wall.model = Mat4::from_rotation_translation(Quat::from_rotation_z(0.31), Vec3::NEG_Z * 3.);
    f.draws.push(wall);
    // AgX maps this to roughly 29 sRGB codes before FXAA.
    r.set_texture(TextureId::ATLAS, 16, 16, &[40, 40, 40, 255].repeat(256))?;
    let raw = capture(&mut r, &f)?;
    let flat = pixel(&raw, 160, 90);
    assert!((10..50).contains(&flat[0]), "{flat:?}");
    f.settings.fxaa = true;
    let smooth = capture(&mut r, &f)?;
    assert!(changed_pixels(&raw, &smooth) > 50);
    for y in 75..105 {
        for x in 145..175 {
            assert_eq!(pixel(&smooth, x, y), flat);
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn water_uses_true_scene_depth() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    let mut water = quad();
    for v in &mut water {
        v.normal = 0x7fff0000;
    }
    let surface = r.upload_mesh(&water)?;
    let wall = r.upload_mesh(&quad())?;
    f.settings.water_level = 0.;
    f.settings.reflections = false;
    f.draws
        .push(Draw::new(wall, Vec3::NEG_Z * 5.5, Layer::Opaque));
    f.draws
        .push(Draw::new(surface, Vec3::NEG_Z * 5., Layer::Water));
    let shallow = center(&mut r, &f)?;
    f.draws[0].model = Mat4::from_translation(Vec3::NEG_Z * 40.);
    let deep = center(&mut r, &f)?;
    assert!(
        shallow[1] > deep[1] + 10,
        "shallow {shallow:?} deep {deep:?}"
    );
    f.camera.near = 0.5;
    assert_eq!(center(&mut r, &f)?, deep);
    f.draws[0].model = Mat4::from_translation(Vec3::NEG_Z * 5.5);
    assert_eq!(center(&mut r, &f)?, shallow);
    Ok(())
}

fn water_mirror() -> Result<(Renderer<Vulkan>, Frame)> {
    let (mut r, mut f) = fixture()?;
    f.settings.sky = true;
    f.settings.water_level = 0.;
    f.camera.position.y = 1.;
    let mut water = quad();
    for v in &mut water {
        v.normal = 0x7fff0000;
        v.pos = [3. * v.pos[0], 0., 3. * v.pos[1] - 5.];
    }
    f.draws
        .push(Draw::new(r.upload_mesh(&water)?, Vec3::ZERO, Layer::Water));
    Ok((r, f))
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn water_mirror_rejects_submerged_hits_and_clears_previous_coverage() -> Result<()> {
    let (mut r, mut f) = water_mirror()?;
    let wall = r.upload_mesh(&quad())?;
    let mut bank = Draw::new(wall, Vec3::new(0., 1., -10.), Layer::Opaque);
    bank.tint = Vec3::new(6., 0., 0.);
    f.draws.push(bank);
    f.settings.resolution_scale = 0.75;
    f.settings.reflections = false;
    let off = capture(&mut r, &f)?;
    f.settings.reflections = true;
    let scissored = capture(&mut r, &f)?;
    assert!(changed_pixels(&off, &scissored) > 50);
    f.settings.reflection_scissor = false;
    let full = capture(&mut r, &f)?;
    assert_eq!(changed_pixels(&full, &scissored), 0);
    // This submerged wall would occlude the sky in the mirrored view.
    // Its real, transmitted color should match with and without the pass.
    f.draws[1].model = Mat4::from_translation(Vec3::new(0., -1., -2.5));
    let cleared = capture(&mut r, &f)?;
    f.settings.reflections = false;
    assert_eq!(changed_pixels(&cleared, &capture(&mut r, &f)?), 0);
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn water_mirror_follows_sun_direction_and_clear_sky_transmission_without_a_pass() -> Result<()> {
    let (mut r, mut f) = water_mirror()?;
    f.settings.reflections = false;
    f.sky.sun_dir = Vec3::new(0., 1., -5.).normalize();
    let clear = capture(&mut r, &f)?;
    f.sky.overcast = 1.;
    let cloudy = capture(&mut r, &f)?;
    f.sky.overcast = 0.;
    f.sky.sun_dir.z *= -1.;
    let away = capture(&mut r, &f)?;
    // Restrict to water around the mirror direction, excluding the sky.
    let peak = |image| {
        (148..172)
            .flat_map(|x| (108..130).map(move |y| pixel(image, x, y)[0]))
            .max()
            .unwrap()
    };
    assert!(peak(&clear) > peak(&away).saturating_add(15));
    assert!(peak(&clear) > peak(&cloudy).saturating_add(15));
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn water_depth_tracks_the_scaled_pixel_and_stops_at_the_exit_surface() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    f.settings.reflections = false;
    f.settings.resolution_scale = 0.75;
    f.camera.near = 0.4;
    f.camera.far = 48.;
    f.camera.forward = Vec3::NEG_Y;
    f.camera.up = Vec3::NEG_Z;
    // A black bed matches the clear color. Moving it can change the result
    // only through depth; its top edge crosses the middle of the image.
    let mut plane = quad();
    for v in &mut plane {
        let [x, y, _] = v.pos;
        v.pos = [x * 10., 0., -y * 10.];
        v.normal = 0x7fff0000;
    }
    let mesh = r.upload_mesh(&plane)?;
    let mut bed = Draw::new(mesh, Vec3::new(0., -3., 10.), Layer::Opaque);
    bed.tint = Vec3::ZERO;
    f.draws = vec![Draw::new(mesh, Vec3::NEG_Y * 2., Layer::Water), bed];
    let partial = capture(&mut r, &f)?;
    f.draws[1].model = Mat4::from_translation(Vec3::NEG_Y * 3.);
    let full = capture(&mut r, &f)?;
    f.draws.pop();
    let clear = capture(&mut r, &f)?;
    for x in [5, 160, 314] {
        assert_eq!(pixel(&partial, x, 40), pixel(&clear, x, 40));
        assert_eq!(pixel(&partial, x, 140), pixel(&full, x, 140));
        assert_ne!(pixel(&partial, x, 140), pixel(&clear, x, 140));
    }

    // No prepass and the reference projection both bind a dummy image.
    f.settings.geometry_prepass = false;
    let fallback = center(&mut r, &f)?;
    assert_ne!(fallback, pixel(&full, 160, 90)[..3]);
    f.settings.geometry_prepass = true;
    f.settings.projection_mode = ProjectionMode::Reference;
    assert_eq!(fallback, center(&mut r, &f)?);

    // Look up from below. A bank beyond the exit is air distance; moving
    // the eye farther below the surface, however, must increase absorption.
    f.settings.projection_mode = ProjectionMode::Standard;
    f.camera.forward = Vec3::Y;
    f.camera.position.y = -3.;
    f.camera_water = [[-14., -2.]; 4];
    let sky = center(&mut r, &f)?;
    bed.model = Mat4::from_translation(Vec3::NEG_Y);
    f.draws.push(bed);
    assert_eq!(center(&mut r, &f)?, sky);
    f.camera.position.y = -12.;
    assert_ne!(center(&mut r, &f)?, sky);

    // Looking down across the waterline, the near plane clips the surface
    // before the eye enters water. The bed must not flash back to dry black.
    f.camera.forward = Vec3::NEG_Y;
    f.camera.near = 0.03;
    f.camera_water = [[-7., -2.]; 4];
    f.draws[1].model = Mat4::from_translation(Vec3::NEG_Y * 7.);
    f.camera.position.y = -1.99;
    let clipped = center(&mut r, &f)?;
    f.camera.position.y = -2.01;
    let submerged = center(&mut r, &f)?;
    f.settings.water = false;
    let dry = center(&mut r, &f)?;
    assert!(submerged[2] > dry[2] + 20);
    assert!(clipped[2].abs_diff(submerged[2]) < 3);
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn water_oblique_entry_stops_at_the_side_without_foaming_on_air() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    f.settings.reflections = false;
    f.sky.sun_dir = Vec3::Y; // no highlight on the black vertical wall
    f.camera.position.y = 1.;
    f.camera.forward = Vec3::new(0., -0.5, -1.);
    // The central ray enters Y=0 near Z=-2 and leaves through Z=-2.1.
    let mut top = quad();
    let mut side = quad();
    let mut wall = quad();
    for v in &mut top {
        v.pos = [v.pos[0], 0., v.pos[1] - 1.1];
        v.normal = 0x7fff0000;
    }
    for v in &mut side {
        v.pos = [v.pos[0], (v.pos[1] - 1.) * 0.5, -2.1];
        v.normal = 0x7fff7fff;
    }
    for v in &mut wall {
        v.pos[0] *= 10.;
        v.pos[1] *= 10.;
    }
    let mut backdrop = Draw::new(r.upload_mesh(&wall)?, Vec3::NEG_Z * 8., Layer::Opaque);
    backdrop.tint = Vec3::ZERO;
    f.draws = vec![
        Draw::new(r.upload_mesh(&top)?, Vec3::ZERO, Layer::Water),
        Draw::new(r.upload_mesh(&side)?, Vec3::ZERO, Layer::Water),
        backdrop,
    ];
    let far = capture(&mut r, &f)?;
    // The air in front of the entry cannot be absorbed a second time by
    // the back face. Changing only that face's tint must be invisible.
    f.draws[1].tint = Vec3::ZERO;
    assert_eq!(center(&mut r, &f)?, pixel(&far, 160, 90)[..3]);
    f.draws[1].tint = Vec3::ONE;
    f.draws[2].model = Mat4::from_translation(Vec3::NEG_Z * 2.18);
    let close = capture(&mut r, &f)?;
    f.draws.pop();
    let clear = capture(&mut r, &f)?;
    for x in 135..185 {
        assert_eq!(pixel(&far, x, 90), pixel(&close, x, 90), "air gap at {x}");
        assert_eq!(pixel(&clear, x, 90), pixel(&close, x, 90), "sky at {x}");
    }
    // A real bank before the exit must still change absorption and foam.
    backdrop.model = Mat4::from_translation(Vec3::NEG_Z * 2.04);
    f.draws.push(backdrop);
    let bank = capture(&mut r, &f)?;
    assert!((135..185).any(|x| pixel(&bank, x, 90)[1] > pixel(&far, x, 90)[1] + 10));
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn water_hands_a_lit_bed_to_terrain_at_the_near_plane() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    f.settings.reflections = false;
    f.camera.forward = Vec3::NEG_Y;
    f.camera.up = Vec3::NEG_Z;
    f.camera.near = 0.03;
    f.camera_water = [[-1., 0.]; 4];
    let mut plane = quad();
    for v in &mut plane {
        let [x, y, _] = v.pos;
        v.pos = [x * 4., 0., -y * 4.];
        v.normal = 0x7fff0000;
    }
    let mesh = r.upload_mesh(&plane)?;
    let mut bed = Draw::new(mesh, Vec3::NEG_Y, Layer::Opaque);
    bed.tint = Vec3::new(1., 0.6, 0.25);
    f.draws = vec![Draw::new(mesh, Vec3::ZERO, Layer::Water), bed];
    for prepass in [true, false] {
        f.settings.geometry_prepass = prepass;
        f.camera.position.y = 0.031;
        let visible = center(&mut r, &f)?;
        f.camera.position.y = 0.029;
        let clipped = center(&mut r, &f)?;
        assert!(clipped[0] > 80, "unlit bed: {clipped:?}");
        for i in 0..3 {
            assert!(
                visible[i].abs_diff(clipped[i]) <= 3,
                "{visible:?} -> {clipped:?}"
            );
        }
    }
    // Dry eye on either side of a pool edge. Only rays whose near point
    // crosses into water should be immersed when the water quad is clipped.
    for (x, wet_column, wet_pixel, dry_pixel) in [(-0.005, 1, 240, 80), (0.005, 0, 80, 240)] {
        f.camera.position = Vec3::new(x, 0.01, 0.5);
        f.camera_water = [[0.; 2]; 4];
        let dry = capture(&mut r, &f)?;
        f.camera_water[wet_column] = [-1., 0.];
        let edge = capture(&mut r, &f)?;
        assert_eq!(pixel(&edge, dry_pixel, 90), pixel(&dry, dry_pixel, 90));
        assert_ne!(pixel(&edge, wet_pixel, 90), pixel(&dry, wet_pixel, 90));
    }
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn water_side_entry_converges_on_the_lit_wall_before_clipping() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    f.settings.reflections = false;
    f.camera.near = 0.03;
    // Looking down -Z from dry air at a vertical face on the Z=0 boundary.
    // The pool occupies the two negative-Z columns around the eye.
    let pool = [[-1., 1.], [-1., 1.], [0.; 2], [0.; 2]];
    let mesh = r.upload_mesh(&quad())?;
    let mut exit = quad();
    for v in &mut exit {
        v.normal = 0x7fff7fff; // octahedral -Z
    }
    let exit = r.upload_mesh(&exit)?;
    let mut wall = Draw::new(mesh, Vec3::NEG_Z, Layer::Opaque);
    wall.tint = Vec3::new(1., 0.6, 0.25);
    for prepass in [true, false] {
        f.camera_water = pool;
        f.draws = vec![Draw::new(mesh, Vec3::ZERO, Layer::Water), wall];
        f.settings.geometry_prepass = prepass;
        f.camera.position.z = 0.031;
        let visible = center(&mut r, &f)?;
        f.camera.position.z = 0.029;
        let clipped = center(&mut r, &f)?;
        f.settings.water = false;
        let dry = center(&mut r, &f)?;
        f.settings.water = true;
        assert!(dry[0] > 80 && dry != clipped, "{dry:?} vs {clipped:?}");
        for i in 0..3 {
            assert!(
                visible[i].abs_diff(clipped[i]) <= 3,
                "{visible:?} -> {clipped:?}"
            );
        }
        // Reverse the interface. The same wall is now outside the pool:
        // its distance beyond the exit must not be treated as submerged.
        f.camera_water.rotate_left(2);
        f.draws[0] = Draw::new(exit, Vec3::ZERO, Layer::Water);
        f.camera.position.z = 0.031;
        let exiting = center(&mut r, &f)?;
        for i in 0..3 {
            assert!(exiting[i].abs_diff(dry[i]) <= 3, "{exiting:?} vs {dry:?}");
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn water_exit_budget_preserves_local_shading_and_recovers_after_resize() -> Result<()> {
    // 320x180 D32 exceeds the budget. At quarter scale the image fits.
    let mut r = Renderer::new(Vulkan::new(
        None,
        VulkanOptions {
            water_exit_budget: 160 * 1024,
            ..options()
        },
    )?);
    let mut f = Frame {
        capture: true,
        ..Default::default()
    };
    f.settings.shadows = false;
    f.settings.reflections = false;
    f.settings.geometry_prepass = false;
    f.settings.fog = false;
    f.settings.sky = false;
    f.camera.near = 0.03;
    f.sky.sun_dir = Vec3::Z;
    let mut wall = Draw::new(r.upload_mesh(&quad())?, Vec3::NEG_Z * 3., Layer::Opaque);
    wall.tint = Vec3::new(1., 0.6, 0.25);
    f.draws.push(wall);
    let dry = r.render(&f)?;
    let mut side = quad();
    for v in &mut side {
        v.normal = 0x7fff7fff;
    }
    f.draws.push(Draw::new(
        r.upload_mesh(&side)?,
        Vec3::NEG_Z * 0.031,
        Layer::Water,
    ));
    f.camera_water = [[-1., 1.]; 4];
    let fallback = r.render(&f)?;
    assert!(fallback.rendered);
    assert_eq!(fallback.stats.texture_count, dry.stats.texture_count);
    let wet = fallback.capture.unwrap();
    assert_ne!(pixel(&wet, 160, 90), pixel(&dry.capture.unwrap(), 160, 90));
    assert_eq!(changed_pixels(&wet, &capture(&mut r, &f)?), 0);

    // After resizing, the exit just past the near plane should keep the
    // distant wall dry. Wait for the previous generation before counting.
    f.settings.resolution_scale = 0.25;
    capture(&mut r, &f)?;
    let recovered = r.render(&f)?;
    assert_eq!(recovered.stats.texture_count, dry.stats.texture_count + 1);
    let exit = pixel(&recovered.capture.unwrap(), 160, 90);
    f.settings.water = false;
    let wall = center(&mut r, &f)?;
    for i in 0..3 {
        assert!(exit[i].abs_diff(wall[i]) <= 3, "{exit:?} vs {wall:?}");
    }
    // A missing resolve target must not reduce the scene sample count.
    if r.capabilities().msaa_samples & 4 != 0 {
        f.settings.clouds = false;
        f.settings.msaa_samples = 4;
        f.settings.resolution_scale = 1.;
        f.settings.water = true;
        let wet = center(&mut r, &f)?;
        assert!(r.backend().water_exit_fallback());
        assert_eq!(r.backend().effective_samples(), Some(4));
        f.camera_water = [[0.; 2]; 4];
        assert_ne!(wet, center(&mut r, &f)?);
    }
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn water_sampled_depth_failure_keeps_msaa_before_and_after_water_appears() -> Result<()> {
    let mut r = Renderer::new(Vulkan::new(
        None,
        VulkanOptions {
            water_sampled_depth_budget: 0,
            ..options()
        },
    )?);
    if r.capabilities().msaa_samples & 4 == 0 {
        return Ok(());
    }
    let mut f = Frame {
        capture: true,
        ..Default::default()
    };
    f.settings.clouds = false;
    f.settings.water = true;
    f.settings.msaa_samples = 4;
    f.settings.geometry_prepass = false;
    f.settings.reflections = false;
    f.settings.shadows = false;
    f.settings.fog = false;
    f.sky.sun_dir = Vec3::Z;
    let id = r.upload_mesh(&quad())?;
    f.draws.push(Draw::new(id, Vec3::NEG_Z * 6., Layer::Opaque));
    let dry = center(&mut r, &f)?;
    assert_eq!(r.backend().effective_samples(), Some(4));
    assert!(r.backend().water_exit_fallback());
    let mut side = quad();
    for v in &mut side {
        v.normal = 0x7fff7fff;
    }
    f.draws.push(Draw::new(
        r.upload_mesh(&side)?,
        Vec3::NEG_Z * 0.04,
        Layer::Water,
    ));
    assert_eq!(center(&mut r, &f)?, dry);
    f.camera_water = [[-1., 1.]; 4];
    let wet = center(&mut r, &f)?;
    assert_ne!(wet, dry);
    assert_eq!(wet, center(&mut r, &f)?);
    assert!(r.backend().water_exit_fallback());
    assert_eq!(r.backend().effective_samples(), Some(4));
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn water_planted_edge_and_lava_use_distinct_mesh_boundaries() -> Result<()> {
    use zc_meshing::{Mesh, Neighbors};
    use zc_voxel::{BlockId, Chunk, ChunkPos};
    let (mut r, mut f) = fixture()?;
    f.settings.reflections = false;
    f.camera.near = 0.03;
    let mut chunk = Chunk::new(ChunkPos::default());
    chunk.set_block(2, 15, 2, BlockId::KELP);
    chunk.set_block(2, 16, 2, BlockId::WATER);
    chunk.set_block(4, 15, 2, BlockId::WATER);
    chunk.set_block(4, 15, 1, BlockId::TORCH);
    chunk.set_block(6, 15, 2, BlockId::LAVA);
    let mesh = Mesh::build(&chunk, Neighbors::default(), &[[0; 3]; 256]);
    let fluids = r.upload_mesh(bytemuck::cast_slice(&mesh.fluid))?;
    f.draws.push(Draw::new(fluids, Vec3::ZERO, Layer::Water));
    let mut wall = Draw::new(r.upload_mesh(&quad())?, Vec3::ZERO, Layer::Opaque);
    wall.tint = Vec3::new(1., 0.3, 0.1);
    // Isolate the fluid stream, as seen through a gap in the cutout.
    for (x, top) in [(2.5, 17.), (4.5, 16.)] {
        f.camera.position = Vec3::new(x, 15.5, 2.04);
        wall.model = Mat4::from_translation(Vec3::new(x, 15.5, -4.));
        f.draws.push(wall);
        f.camera_water = [[0.; 2]; 4];
        let dry = center(&mut r, &f)?;
        f.camera_water = [[15., top]; 4];
        let exit = center(&mut r, &f)?;
        for i in 0..3 {
            assert!(dry[i].abs_diff(exit[i]) <= 3, "{x}: {dry:?} vs {exit:?}");
        }
        f.draws.pop();
    }

    // The same draw contains lava. Its back face must stay visible from
    // inside, and changing the water entry mask must not change its alpha.
    f.camera.position = Vec3::new(6.5, 15.5, 2.5);
    f.camera.forward = Vec3::Y;
    f.camera.up = Vec3::Z;
    f.camera_water = [[0.; 2]; 4];
    let lava = center(&mut r, &f)?;
    f.settings.water = false;
    assert_ne!(lava, center(&mut r, &f)?);
    f.settings.water = true;
    f.camera_water = [[15., 17.]; 4];
    assert_eq!(lava, center(&mut r, &f)?);
    // If the lava face wrote water exit depth, the wall would stay dry
    // and both captures would match even with submerged terrain enabled.
    f.camera.forward = Vec3::NEG_Z;
    f.camera.up = Vec3::Y;
    wall.model = Mat4::from_translation(Vec3::new(6.5, 15.5, -4.));
    f.draws.push(wall);
    let wet_backdrop = center(&mut r, &f)?;
    f.camera_water = [[0.; 2]; 4];
    assert_ne!(wet_backdrop, center(&mut r, &f)?);
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn water_exits_through_leaf_holes_on_both_sides() -> Result<()> {
    use zc_meshing::{Mesh, Neighbors};
    use zc_voxel::{BlockId, Chunk, ChunkPos};
    let (mut r, mut f) = fixture()?;
    f.settings.reflections = false;
    f.settings.textures = true;
    let mut chunk = Chunk::new(ChunkPos::default());
    chunk.set_block(2, 4, 5, BlockId::WATER);
    chunk.set_block(2, 4, 4, BlockId::LEAVES);
    chunk.set_block(2, 4, 6, BlockId::LEAVES);
    let mut tiles = [[0; 3]; 256];
    tiles[BlockId::LEAVES.0 as usize] = [17; 3];
    let mesh = Mesh::build(
        &chunk,
        Neighbors::default(),
        &zc_meshing::terrain_tiles(tiles),
    );
    let leaves = r.upload_mesh(bytemuck::cast_slice(&mesh.cutout))?;
    let fluid = r.upload_mesh(bytemuck::cast_slice(&mesh.fluid))?;
    let mut atlas = [255; 16 * 16 * 4];
    atlas[17 * 4 + 3] = 0;
    r.set_texture(TextureId::ATLAS, 16, 16, &atlas)?;
    let mut wall = Draw::new(r.upload_mesh(&quad())?, Vec3::ZERO, Layer::Opaque);
    wall.tint = Vec3::new(1., 0.3, 0.1);
    for direction in [Vec3::NEG_Z, Vec3::Z] {
        f.camera.forward = direction;
        f.camera.position = Vec3::new(2.5, 4.5, 5.5) + direction * 0.46;
        wall.model = Mat4::from_translation(f.camera.position + direction * 6.);
        f.draws = vec![wall];
        f.camera_water = [[0.; 2]; 4];
        let dry = center(&mut r, &f)?;
        f.camera_water = [[4., 5.]; 4];
        assert_ne!(dry, center(&mut r, &f)?);
        f.draws.push(Draw::new(leaves, Vec3::ZERO, Layer::Opaque));
        f.draws.push(Draw::new(fluid, Vec3::ZERO, Layer::Water));
        let hole = center(&mut r, &f)?;
        for i in 0..3 {
            assert!(
                dry[i].abs_diff(hole[i]) <= 3,
                "{direction}: {dry:?} vs {hole:?}"
            );
        }
    }
    // Fill that same hole. The water color pass must yield to the leaf
    // even far enough from the near plane for the exit to be visible.
    atlas[17 * 4 + 3] = 255;
    r.set_texture(TextureId::ATLAS, 16, 16, &atlas)?;
    f.camera.position = Vec3::new(2.5, 4.5, 5.5);
    for samples in [1, 4] {
        f.settings.msaa_samples = samples;
        for direction in [Vec3::NEG_Z, Vec3::Z, Vec3::new(0.5, 0.1, -1.).normalize()] {
            f.camera.forward = direction;
            f.draws = vec![Draw::new(leaves, Vec3::ZERO, Layer::Opaque)];
            let leaf = center(&mut r, &f)?;
            f.draws.push(Draw::new(fluid, Vec3::ZERO, Layer::Water));
            let boundary = center(&mut r, &f)?;
            assert_eq!(leaf, boundary, "{samples}x opaque leaf at {direction}");
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn water_msaa_sloped_receiver_matches_a_geometrically_clipped_exit() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    let supported = r.backend().sampled_depth_counts() & (2 | 4 | 8 | 16);
    if !r.backend().standard_sample_locations() || supported == 0 {
        eprintln!("Skipping sloped receiver: no standard sampled MSAA depth layout");
        return Ok(());
    }
    f.settings.reflections = false;
    f.settings.clouds = false;
    f.settings.geometry_prepass = false;
    let mut slope = quad();
    let mut side = quad();
    for v in &mut slope {
        v.pos[2] = -0.75 * v.pos[0];
    }
    for v in &mut side {
        v.normal = 0x7fff7fff;
    }
    let slope = r.upload_mesh(&slope)?;
    let side = r.upload_mesh(&side)?;
    let pitch = 4. * (f.camera.fov_y * 0.5).tan() / 90.;
    // At the crossing the receiver and exit are both four blocks away.
    // To the right the wall is behind the exit; for an entering water
    // surface the valid spans are instead to the left.
    for layer in [Layer::Opaque, Layer::Water] {
        let terrain = layer == Layer::Opaque;
        f.camera_water = if terrain {
            [[-1., 1.]; 4]
        } else {
            [[0.; 2]; 4]
        };
        for samples in [2, 4, 8, 16] {
            if supported & samples == 0 {
                continue;
            }
            f.settings.msaa_samples = samples;
            // Keep the clipping edge between sample columns, never on a tie.
            let offsets = match samples {
                2 => [0.125, 0.5, 0.875],
                16 => [0.28125, 0.53125, 0.78125],
                _ => [0.25, 0.5, 0.75],
            };
            let mut colors = Vec::new();
            for offset in offsets {
                let origin = Vec3::new(offset * pitch, 0., -4.);
                let mut receiver = Draw::new(slope, origin, layer);
                receiver.tint = Vec3::new(1., 0.1, 0.05);
                f.draws = vec![receiver, Draw::new(side, Vec3::NEG_Z * 4., Layer::Water)];
                let full = center(&mut r, &f)?;
                assert_eq!(r.backend().effective_samples(), Some(samples.into()));
                assert!(
                    !r.backend().water_exit_fallback(),
                    "{samples}x exit unavailable"
                );
                let shift = if terrain { Vec3::X } else { Vec3::NEG_X };
                f.draws[1] = Draw::new(side, origin + shift, Layer::Water);
                let clipped = center(&mut r, &f)?;
                assert_eq!(full, clipped, "{samples}x {layer:?} at {offset}");
                colors.push(full);
            }
            assert_eq!(colors.len(), offsets.len());
            assert!(
                colors.windows(2).all(|w| w[0] != w[1]),
                "{samples}x {layer:?}: {colors:?}"
            );
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn water_msaa_hidden_exits_do_not_tint_visible_samples() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    if !r.backend().standard_sample_locations() || r.backend().sampled_depth_counts() & 4 == 0 {
        eprintln!("Skipping hidden exits: no standard 4x sampled depth");
        return Ok(());
    }
    f.settings.msaa_samples = 4;
    f.settings.reflections = false;
    f.settings.clouds = false;
    f.settings.geometry_prepass = false;
    let id = r.upload_mesh(&quad())?;
    let mut side = quad();
    for v in &mut side {
        v.normal = 0x7fff7fff;
    }
    let pitch = (f.camera.fov_y * 0.5).tan() / 90.;
    // The bank and the more distant exit cover exactly the left samples.
    // The wall spans the full pixel. Only its right samples survive.
    let left = |z: f32| Vec3::new(-1. + pitch * z * 0.5, 0., -z);
    let exit = Draw::new(r.upload_mesh(&side)?, left(4.), Layer::Water);
    let mut wall = Draw::new(id, Vec3::NEG_Z * 8., Layer::Opaque);
    wall.tint = Vec3::new(1., 0.1, 0.05);
    let mut bank = Draw::new(id, left(2.), Layer::Opaque);
    bank.tint = Vec3::new(0.1, 1., 0.3);
    for receiver in [Layer::Opaque, Layer::Water] {
        f.camera_water = if receiver == Layer::Opaque {
            [[-1., 1.]; 4]
        } else {
            [[0.; 2]; 4]
        };
        for mut draws in [vec![wall, bank], vec![bank, wall]] {
            if receiver == Layer::Water {
                draws.push(Draw::new(id, Vec3::NEG_Z * 3., Layer::Water));
            }
            f.draws = draws;
            let reference = center(&mut r, &f)?;
            f.draws.push(exit);
            let hidden = center(&mut r, &f)?;
            assert_eq!(r.backend().effective_samples(), Some(4));
            assert!(!r.backend().water_exit_fallback());
            assert_eq!(hidden, reference, "{receiver:?} with hidden exit");
            f.draws.last_mut().unwrap().model.w_axis.x += 2.;
            assert_ne!(
                center(&mut r, &f)?,
                reference,
                "{receiver:?} with exposed exit"
            );
        }
    }
    // The same occlusion applies to the submerged sky behind the bank.
    f.settings.sky = true;
    f.settings.fog = true;
    f.sky.fog_end = 32.;
    f.sky.fog_density = 0.;
    f.sky.horizon_color = Vec3::new(0.9, 0.3, 0.05);
    f.camera_water = [[-1., 1.]; 4];
    f.draws = vec![bank];
    let reference = center(&mut r, &f)?;
    f.draws.push(exit);
    assert_eq!(center(&mut r, &f)?, reference, "sky with hidden exit");
    f.draws[1].model.w_axis.x += 2.;
    assert_ne!(center(&mut r, &f)?, reference, "sky with exposed exit");

    // Both exits precede the fading wall, but only the farther exit is
    // inside the horizon transition. Offset the wall so its diagonal
    // doesn't split the pixel into two separately shaded triangles.
    wall.model = Mat4::from_translation(Vec3::new(0.4, 0., -31.));
    let distant = Draw::new(exit.mesh, Vec3::NEG_Z * 29., Layer::Water);
    for indirect in [false, true] {
        f.settings.indirect = indirect;
        wall.tint = Vec3::ONE;
        for draws in [[wall, bank], [bank, wall]] {
            f.draws = vec![draws[0], draws[1], distant];
            let reference = center(&mut r, &f)?;
            f.draws.push(exit);
            assert_eq!(center(&mut r, &f)?, reference, "hidden fading exit");
            f.draws[3].model.w_axis.x += 2.;
            assert_ne!(center(&mut r, &f)?, reference, "exposed fading exit");
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn water_msaa_clipped_side_hands_each_ray_to_the_bed() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    if !r.backend().standard_sample_locations() || r.backend().sampled_depth_counts() & 4 == 0 {
        eprintln!("Skipping clipped side: no standard 4x sampled depth");
        return Ok(());
    }
    f.settings.msaa_samples = 4;
    f.settings.clouds = false;
    f.settings.reflections = false;
    f.camera.forward = Vec3::NEG_Y;
    f.camera.up = Vec3::NEG_Z;
    f.camera_water[1] = [-4., 0.];
    let mut plane = quad();
    for v in &mut plane {
        let [x, y, _] = v.pos;
        v.pos = [x * 4., 0., -y * 4.];
        v.normal = 0x7fff0000;
    }
    let mesh = r.upload_mesh(&plane)?;
    let mut bed = Draw::new(mesh, Vec3::NEG_Y * 4., Layer::Opaque);
    bed.tint = Vec3::new(1., 0.1, 0.05);
    f.draws = vec![Draw::new(mesh, Vec3::ZERO, Layer::Water), bed];
    // Top is clipped. Sweep the X=0 side across the near plane. The four
    // standard sample X positions are 1/8, 3/8, 5/8 and 7/8 of a pixel.
    let pitch = f.camera.near * (0.5 * f.camera.fov_y).tan() / 90.;
    let mut red = Vec::new();
    for offset in [0.05, 0.30, 0.55, 0.85, 1.25, 1.9] {
        f.camera.position = Vec3::new(-pitch * offset, 0.01, 0.5);
        let clipped = center(&mut r, &f)?;
        red.push(clipped[0]);
        // An unrelated water face behind the bed turns the exit pass on.
        // Near-plane coverage must be identical with or without that pass.
        f.draws
            .push(Draw::new(mesh, Vec3::NEG_Y * 5., Layer::Water));
        assert_eq!(center(&mut r, &f)?, clipped);
        f.draws.pop();
        assert_eq!(r.backend().effective_samples(), Some(4));
        assert!(!r.backend().water_exit_fallback());
    }
    assert!(red.windows(2).all(|pair| pair[0] < pair[1]), "{red:?}");
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn water_contact_stops_at_submerged_entity_before_fixed_bed() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    if !r.backend().supports_read_only_contacts() {
        eprintln!("Skipping final scene contact: no STORE_OP_NONE");
        return Ok(());
    }
    f.settings.reflections = false;
    f.settings.clouds = false;
    f.settings.geometry_prepass = true;
    let mesh = r.upload_mesh(&quad())?;
    let mut bed = Draw::new(mesh, Vec3::NEG_Z * 12., Layer::Opaque);
    bed.tint = Vec3::ZERO;
    let mut near = Draw::new(mesh, Vec3::NEG_Z * 3., Layer::Opaque);
    near.tint = Vec3::ZERO;
    f.draws = vec![Draw::new(mesh, Vec3::NEG_Z * 2., Layer::Water), bed];
    let deep = center(&mut r, &f)?;
    f.draws.push(near);
    let shallow = center(&mut r, &f)?;
    assert_ne!(deep, shallow);
    f.draws[2].layer = Layer::Entity;
    assert_eq!(center(&mut r, &f)?, shallow);
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn water_msaa_bank_contact_tracks_samples_instead_of_pixel_center() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    if !r.backend().supports_read_only_contacts()
        || !r.backend().standard_sample_locations()
        || r.backend().sampled_depth_counts() & 4 == 0
    {
        eprintln!("Skipping bank contact: no STORE_OP_NONE or standard 4x sampled depth");
        return Ok(());
    }
    f.settings.msaa_samples = 4;
    f.settings.geometry_prepass = true;
    f.settings.reflections = false;
    f.settings.clouds = false;
    f.camera.forward = Vec3::NEG_Y;
    f.camera.up = Vec3::NEG_Z;
    let mut plane = quad();
    for v in &mut plane {
        let [x, y, _] = v.pos;
        v.pos = [x, 0., -y];
        v.normal = 0x7fff0000;
    }
    let mesh = r.upload_mesh(&plane)?;
    let pitch = (f.camera.fov_y * 0.5).tan() / 90.;
    let bank = |edge: f32| {
        let mut draw = Draw::new(
            mesh,
            Vec3::new(-1. + edge * pitch * 2.04, -2.04, 0.),
            Layer::Opaque,
        );
        draw.tint = Vec3::ZERO;
        draw
    };
    // A black bed matches the clear color. Moving its edge across the
    // pixel center changes prepass depth but touches no 4x sample.
    f.draws = vec![Draw::new(mesh, Vec3::NEG_Y * 2., Layer::Water)];
    let open = center(&mut r, &f)?;
    f.draws.push(bank(1.));
    let full = center(&mut r, &f)?;
    f.draws[1] = bank(0.55);
    let partial = center(&mut r, &f)?;
    f.draws[1] = bank(0.45);
    assert_eq!(center(&mut r, &f)?, partial);
    assert_eq!(r.backend().effective_samples(), Some(4));
    assert!(!r.backend().water_exit_fallback());
    assert_ne!(partial, open);
    assert_ne!(partial, full);

    // Only the right two samples contain water. A center-covering bank on
    // the left must contribute neither foam nor absorption to either ray.
    f.draws[0].model.w_axis.x = 1. + pitch;
    f.draws.pop();
    let exposed = center(&mut r, &f)?;
    f.draws.push(bank(0.55));
    assert_eq!(center(&mut r, &f)?, exposed);
    f.draws[1] = bank(1.);
    let contact = center(&mut r, &f)?;
    assert_ne!(contact, exposed);

    // Restore writable depth for the hand without losing scene color.
    let hand = r.upload_mesh(&quad())?;
    f.draws
        .push(Draw::new(hand, Vec3::new(1.5, 0., -2.), Layer::Hand));
    assert_eq!(center(&mut r, &f)?, contact);
    f.draws[2].model.w_axis.x = 0.;
    assert_ne!(center(&mut r, &f)?, contact);
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn water_msaa_exit_matches_only_overlapping_terrain_samples() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    f.settings.reflections = false;
    f.settings.clouds = false;
    f.settings.geometry_prepass = false;
    let pitch = (f.camera.fov_y * 0.5).tan() / 90.;
    // Both edges bisect pixel (160, 90). Put the wall on either the
    // same samples as the exit or precisely the complementary samples.
    let mut side = quad();
    for v in &mut side {
        v.normal = 0x7fff7fff;
    }
    let side = r.upload_mesh(&side)?;
    let exit = Draw::new(
        side,
        Vec3::new(-1. + 0.5 * pitch * 0.04, 0., -0.04),
        Layer::Water,
    );
    let id = r.upload_mesh(&quad())?;
    for samples in [2, 4, 8] {
        if r.capabilities().msaa_samples & samples == 0 {
            continue;
        }
        f.settings.msaa_samples = samples;
        for direction in [-1., 1.] {
            let mut wall = Draw::new(
                id,
                Vec3::new(direction + 0.5 * pitch * 8., 0., -8.),
                Layer::Opaque,
            );
            wall.tint = Vec3::new(1., 0.1, 0.05);
            f.draws = vec![wall];
            f.camera_water = [[0.; 2]; 4];
            let dry = center(&mut r, &f)?[0];
            f.camera_water = [[-1., 1.]; 4];
            let wet = center(&mut r, &f)?[0];
            assert!(dry.saturating_sub(wet) > 30, "{dry} vs {wet}");
            f.draws.push(exit);
            let actual = center(&mut r, &f)?[0];
            assert_eq!(r.backend().effective_samples(), Some(samples.into()));
            let expected = if direction < 0. && !r.backend().water_exit_fallback() {
                dry
            } else {
                wet
            };
            assert!(
                actual.abs_diff(expected) <= 3,
                "direction={direction}, {actual} vs {expected} (wet={wet}, dry={dry})"
            );
            if direction > 0. {
                // The right samples now also have an exit, but behind the
                // wall. Only the left samples see the near exit.
                f.draws.push(Draw::new(
                    side,
                    Vec3::new(1. + 0.5 * pitch * 12., 0., -12.),
                    Layer::Water,
                ));
                let mixed = center(&mut r, &f)?[0];
                assert!(
                    mixed.abs_diff(wet) <= 3,
                    "{samples}x mixed={mixed}, wet={wet}, dry={dry}"
                );
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn water_msaa_oblique_exit_tracks_subpixel_coverage_over_a_dry_wall() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    if r.capabilities().msaa_samples & 4 == 0 {
        return Ok(());
    }
    f.camera.near = 0.03;
    f.settings.msaa_samples = 4;
    f.settings.reflections = false;
    f.settings.clouds = false;
    let mut backdrop = quad();
    for v in &mut backdrop {
        v.pos[0] *= 8.;
        v.pos[1] *= 8.;
    }
    let mut wall = Draw::new(r.upload_mesh(&backdrop)?, Vec3::NEG_Z * 6., Layer::Opaque);
    wall.tint = Vec3::new(1., 0.1, 0.05);
    let mut edge = quad();
    for v in &mut edge {
        v.pos[0] += 0.2 * v.pos[1] - 1.;
        v.normal = 0x7fff7fff;
    }
    let edge = r.upload_mesh(&edge)?;
    let z = 0.04;
    let pitch = z * (f.camera.fov_y * 0.5).tan() / 90.;
    // At this distance the interface itself is nearly transparent. The
    // wall should become dry by quarters, not all at once at pixel center.
    for distance in [6., 100.] {
        wall.model = Mat4::from_translation(Vec3::NEG_Z * distance);
        f.draws = vec![wall];
        f.camera_water = [[0.; 2]; 4];
        let dry = center(&mut r, &f)?[0];
        f.camera_water = [[-1., 1.]; 4];
        let wet = center(&mut r, &f)?[0];
        assert!(dry.saturating_sub(wet) > 30, "{wet} vs {dry}");
        let mut red = Vec::new();
        for step in -2..=10 {
            let pos = Vec3::new(step as f32 * pitch / 8., 0., -z);
            f.draws = vec![wall, Draw::new(edge, pos, Layer::Water)];
            red.push(center(&mut r, &f)?[0]);
        }
        assert_eq!(r.backend().effective_samples(), Some(4));
        if r.backend().water_exit_fallback() {
            assert!(red.iter().all(|v| v.abs_diff(wet) <= 3), "{red:?}");
            return Ok(());
        }
        assert!(
            red[0].abs_diff(wet) <= 3 && red[12].abs_diff(dry) <= 3,
            "{red:?}"
        );
        assert!(
            red.windows(2).all(|w| w[0].saturating_sub(w[1]) <= 2),
            "{red:?}"
        );
        // Even against a fully saturated wet reference, an exit covering
        // most of the pixel should look closer to dry than wet. Compare a
        // range because tone mapping follows the linear-light blend.
        assert!(
            red.iter()
                .any(|&v| v > wet.midpoint(dry) && dry.saturating_sub(v) > 3),
            "distance={distance}, wet={wet}, dry={dry}, {red:?}"
        );
        let mut levels = vec![red[0]];
        for value in &red {
            if value.abs_diff(*levels.last().unwrap()) > 3 {
                levels.push(*value);
            }
        }
        assert!(levels.len() >= 4, "{red:?}");
    }
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn water_channel_exit_keeps_the_sky_and_wall_dry_across_a_footprint_shift() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    f.camera.forward = Vec3::X;
    f.camera.near = 0.03;
    f.settings.reflections = false;
    f.settings.sky = true;
    f.settings.fog = true;
    f.sky.fog_end = 32.;
    f.sky.fog_density = 0.;
    f.sky.sun_dir = Vec3::NEG_X;
    f.sky.horizon_color = Vec3::new(0.9, 0.3, 0.05);
    let mut face = quad();
    for v in &mut face {
        v.pos.swap(0, 2);
        v.normal = 0x7fff; // +X, exiting
    }
    let exit = Draw::new(r.upload_mesh(&face)?, Vec3::X, Layer::Water);
    for v in &mut face {
        v.normal = 0x8001; // -X, facing the eye
    }
    let mut wall = Draw::new(r.upload_mesh(&face)?, Vec3::X * 4., Layer::Opaque);
    wall.tint = Vec3::new(1., 0.6, 0.25);
    for behind in [None, Some(wall)] {
        f.settings.msaa_samples = if behind.is_some() { 4 } else { 1 };
        f.settings.geometry_prepass = behind.is_some();
        f.draws = vec![exit];
        f.draws.extend(behind);
        let mut samples = Vec::new();
        for (x, column) in [(0.49, 1), (0.51, 0)] {
            f.camera.position.x = x;
            f.camera_water = [[0.; 2]; 4];
            let dry = center(&mut r, &f)?;
            // One channel at 0 <= X < 1. Only its local index changes.
            f.camera_water[column] = [-1., 1.];
            f.camera_water[column + 2] = [-1., 1.];
            let wet = center(&mut r, &f)?;
            assert_ne!(wet, dry, "exit face invisible at {x}");
            if r.backend().water_exit_fallback() {
                break;
            }
            samples.push(wet);
            // Keep the same exit shading but remove the horizon fill or
            // move the wall through dry air. Neither may change the pixel.
            if behind.is_some() {
                f.draws[1].model = Mat4::from_translation(Vec3::X * 8.);
                assert_eq!(wet, center(&mut r, &f)?);
                f.draws[1] = wall;
            } else {
                f.settings.fog = false;
                assert_eq!(wet, center(&mut r, &f)?);
                f.settings.fog = true;
            }
        }
        if r.backend().water_exit_fallback() {
            continue;
        }
        for i in 0..3 {
            assert!(samples[0][i].abs_diff(samples[1][i]) <= 3, "{samples:?}");
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn water_stepped_pool_absorbs_until_the_actual_exit() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    f.camera.near = 0.03;
    f.camera.position = Vec3::new(0., -0.2, 0.25);
    f.camera.forward = Vec3::new(0., 0.4, -1.);
    let mut wall = Draw::new(r.upload_mesh(&quad())?, Vec3::NEG_Z, Layer::Opaque);
    wall.tint = Vec3::new(1., 0.6, 0.25);
    // A far exit behind the wall must not suppress the nearer wet hit.
    let mut exit = quad();
    for v in &mut exit {
        v.normal = 0x7fff7fff;
    }
    let exit = r.upload_mesh(&exit)?;
    f.draws = vec![wall, Draw::new(exit, Vec3::NEG_Z * 2., Layer::Water)];
    let dry = center(&mut r, &f)?;
    f.camera_water = [[-1., 1.]; 4];
    let wet = center(&mut r, &f)?;
    assert!(dry[0] > 80 && dry != wet, "{dry:?} vs {wet:?}");
    // Cross Z=0 below Y=0, then hit the wall above Y=0 in deeper water.
    f.camera_water[2..].fill([-1., 0.]);
    assert_eq!(center(&mut r, &f)?, wet);
    // Open a dry gap at Z=0. Now there is a real outward face between
    // the camera and wall, and the backdrop beyond it should stay dry.
    f.camera_water[..2].fill([0.; 2]);
    f.draws.push(Draw::new(exit, Vec3::ZERO, Layer::Water));
    let separated = center(&mut r, &f)?;
    f.draws[0].model = Mat4::from_translation(Vec3::NEG_Z * 1.5);
    assert_eq!(separated, center(&mut r, &f)?);
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn water_horizon_matches_the_submerged_stream_edge() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    f.settings.sky = true;
    f.settings.fog = true;
    f.sky.fog_end = 29.5;
    f.sky.fog_density = 0.;
    f.sky.horizon_color = Vec3::new(0.9, 0.3, 0.05);
    let dry = capture(&mut r, &f)?;
    f.camera_water = [[-8., 1.]; 4];
    let open = capture(&mut r, &f)?;
    let horizon = pixel(&open, 160, 90);
    assert!(horizon[2] > horizon[0], "{horizon:?}");
    assert_ne!(horizon, pixel(&dry, 160, 90));
    let mut surface = quad();
    for v in &mut surface {
        v.pos = [v.pos[0] * 32., 1., v.pos[1] * 32.];
        v.normal = 0x7fff0000;
    }
    f.draws.push(Draw::new(
        r.upload_mesh(&surface)?,
        Vec3::ZERO,
        Layer::Water,
    ));
    let immersed = capture(&mut r, &f)?;
    f.settings.fog = false;
    let unfaded = capture(&mut r, &f)?;
    f.settings.fog = true;
    // A steep upward ray exits before the streaming fade. The visible
    // interface alone will attenuate it, so leave its background intact.
    assert_eq!(pixel(&immersed, 160, 45), pixel(&unfaded, 160, 45));
    // At about 29 blocks the underside has begun to fade. Its backdrop
    // must already be submerged, with no bright sunset leaking through.
    let fading = pixel(&immersed, 160, 85);
    let exposed = pixel(&dry, 160, 85);
    assert!(fading[0] + 15 < exposed[0], "{fading:?} vs {exposed:?}");
    f.draws.clear();
    let mesh = r.upload_mesh(&quad())?;
    f.draws
        .push(Draw::new(mesh, Vec3::NEG_Z * f.sky.fog_end, Layer::Opaque));
    let edge = center(&mut r, &f)?;
    for i in 0..3 {
        assert!(edge[i].abs_diff(horizon[i]) <= 2, "{edge:?} vs {horizon:?}");
    }
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn water_waves_follow_world_positions_and_calm_in_shallows() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    f.settings.reflections = false;
    f.settings.water_level = 0.;
    f.camera.forward = Vec3::NEG_Y;
    f.camera.up = Vec3::NEG_Z;
    f.camera.fov_y = 90_f32.to_radians();
    f.sky.sun_dir = Vec3::new(0.8, 0.6, 0.);
    f.sky.sun_color = Vec3::ZERO; // isolate diffuse response from the moving glint
    let mut plane = quad();
    for v in &mut plane {
        v.normal = 0x7fff0000;
        v.pos = [v.pos[0] * 48., 0., -v.pos[1] * 48.];
    }
    let mesh = r.upload_mesh(&plane)?;
    let origin = Vec3::X * -512.;
    f.draws.push(Draw::new(mesh, origin, Layer::Water));
    // At this height each block spans ten pixels. Cross both a chunk
    // boundary and the surface origin wrap with the sun and waves frozen.
    f.camera.position = origin + Vec3::new(-1., 9., 0.);
    let first = capture(&mut r, &f)?;
    f.camera.position.x += 2.;
    let second = capture(&mut r, &f)?;
    let difference = |a: &Capture, b: &Capture, shift| -> u32 {
        let mut error = 0;
        for y in 50..130 {
            for x in 110..190 {
                let left = pixel(a, x + shift, y);
                let right = pixel(b, x, y);
                error += u32::from(left[1].abs_diff(right[1]));
            }
        }
        error
    };
    let aligned = difference(&first, &second, 20);
    let fixed = difference(&first, &second, 0);
    assert!(aligned * 3 < fixed, "world {aligned}, screen {fixed}");
    f.water_seconds = 1.;
    let deep = difference(&second, &capture(&mut r, &f)?, 0);
    f.draws
        .push(Draw::new(mesh, origin - Vec3::Y, Layer::Opaque));
    let shallow = capture(&mut r, &f)?;
    f.water_seconds = 0.;
    let sheltered = difference(&shallow, &capture(&mut r, &f)?, 0);
    assert!(deep > 3200 && deep > 2 * sheltered, "{deep} vs {sheltered}");
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn water_pack_detail_survives_greedy_uv_changes() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    let mut water = quad();
    for v in &mut water {
        v.normal = 0x7fff0000;
        v.packed_meta |= 17;
        v.pos = [v.pos[0] * 400., 0., -v.pos[1] * 400.];
    }
    f.camera.forward = Vec3::NEG_Y;
    f.camera.up = Vec3::NEG_Z;
    f.settings.reflections = false;
    let mut atlas = [255; 128 * 128 * 4];
    // A non-black checkerboard only on tile 17. Water supplies its own
    // opacity, so the RGB must survive even with fully transparent texels.
    for y in 8..16 {
        for x in 8..16 {
            let i = (128 * y + x) * 4;
            atlas[i..i + 4].copy_from_slice(if (x + y) % 2 == 0 {
                &[20, 32, 170, 255]
            } else {
                &[180, 240, 190, 255]
            });
        }
    }
    let mut transparent = atlas;
    for texel in transparent.as_chunks_mut::<4>().0 {
        texel[3] = 0;
    }
    let original = r.upload_mesh(&water)?;
    for v in &mut water {
        v.uv = [0, 0];
    }
    let repacked = r.upload_mesh(&water)?;
    for height in [3., 260.] {
        f.camera.position.y = height;
        f.settings.atlas_mipmaps = false;
        f.draws = vec![Draw::new(original, Vec3::ZERO, Layer::Water)];
        r.set_texture(TextureId::ATLAS, 128, 128, &[255; 128 * 128 * 4])?;
        let white = capture(&mut r, &f)?;
        r.set_texture(TextureId::ATLAS, 128, 128, &atlas)?;
        let pattern = capture(&mut r, &f)?;
        assert!(changed_pixels(&white, &pattern) > 500);
        f.draws[0].mesh = repacked;
        r.set_texture(TextureId::ATLAS, 128, 128, &transparent)?;
        assert_eq!(changed_pixels(&pattern, &capture(&mut r, &f)?), 0);
        f.settings.atlas_mipmaps = true;
        let filtered = capture(&mut r, &f)?;
        r.set_texture(TextureId::ATLAS, 128, 128, &atlas)?;
        f.draws[0].mesh = original;
        assert_eq!(changed_pixels(&filtered, &capture(&mut r, &f)?), 0);
        if height > 200. {
            assert!(changed_pixels(&pattern, &filtered) > 500, "minified tile");
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn water_reference_ignores_the_unmirrored_pass_when_the_camera_enters_a_pool() -> Result<()> {
    let (mut r, mut f) = water_mirror()?;
    f.settings.projection_mode = ProjectionMode::Reference;
    f.settings.reflection_scissor = false;
    f.settings.reflections = true;
    let mut patch = Draw::new(
        r.upload_mesh(&quad())?,
        Vec3::new(0., 1., -10.),
        Layer::Opaque,
    );
    patch.tint = Vec3::new(12., 0., 0.);
    f.draws.push(patch);
    let dry = capture(&mut r, &f)?;
    f.camera_water = [[-1., 1.1]; 4];
    let immersed = capture(&mut r, &f)?;
    assert!(changed_pixels(&dry, &immersed) > 50);
    // Reference draws an unmirrored pass but water uses sky only. There
    // must be no extra tint from that pass in the final image.
    f.settings.reflections = false;
    let off = capture(&mut r, &f)?;
    assert_eq!(changed_pixels(&off, &immersed), 0);
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn temporal_reprojection_blends_edges_then_rejects_stale_history() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    let mesh = r.upload_mesh(&quad())?;
    f.draws
        .push(Draw::new(mesh, Vec3::NEG_Z * 3., Layer::Opaque));
    // Make residual chroma observable independently of the ambient palette.
    f.draws[0].tint = Vec3::new(1., 0.25, 0.1);
    f.settings.taa = true;
    f.settings.taa_velocity_rejection = 0.25;
    let first = capture(&mut r, &f)?;
    let second = capture(&mut r, &f)?;
    assert!(changed_pixels(&first, &second) > 30);
    f.reset_history = true;
    let reset = capture(&mut r, &f)?;
    assert_eq!(changed_pixels(&first, &reset), 0);
    f.reset_history = false;
    f.draws.clear();
    let cleared = capture(&mut r, &f)?;
    assert!(
        cleared
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| p[..3] == [0, 0, 0])
    );
    f.settings.resolution_scale = 0.5;
    f.draws
        .push(Draw::new(mesh, Vec3::NEG_Z * 3., Layer::Opaque));
    let scaled = capture(&mut r, &f)?;
    f.reset_history = true;
    assert_eq!(changed_pixels(&scaled, &capture(&mut r, &f)?), 0);
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn temporal_clamp_keeps_black_next_to_a_dim_red_edge() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    f.settings.taa = true;
    f.settings.debug_channel = 9;
    let mut wall = quad();
    for vertex in &mut wall {
        vertex.blocklight = 5; // Linear (5/255, 0, 0), with negative Cg.
    }
    // The left edge stays between pixel centers. The second jitter samples
    // history toward the interior, so the first red texel must stay solid.
    f.draws.push(Draw::new(
        r.upload_mesh(&wall)?,
        Vec3::new(1., 0., -3.),
        Layer::Opaque,
    ));
    for _ in 0..2 {
        let image = capture(&mut r, &f)?;
        let [red, green, blue, _] = pixel(&image, 160, 90);
        assert!(red > green && red > blue, "{red} {green} {blue}");
        assert_eq!(pixel(&image, 160, 90), pixel(&image, 161, 90));
        assert_eq!(pixel(&image, 159, 90)[..3], [0; 3]);
    }
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn attachment_lifetimes_survive_temporal_water_and_shadow_transitions() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    let wall = r.upload_mesh(&quad())?;
    let mut water = quad();
    for v in &mut water {
        v.normal = 0x7fff0000;
    }
    let surface = r.upload_mesh(&water)?;
    f.settings.water_level = 0.;
    f.settings.shadows = true;
    f.draws
        .push(Draw::new(wall, Vec3::NEG_Z * 5.5, Layer::Opaque));
    f.draws
        .push(Draw::new(surface, Vec3::NEG_Z * 5., Layer::Water));
    let original = f.settings;
    let depth_only = capture(&mut r, &f)?;
    f.settings.taa = true;
    let first = capture(&mut r, &f)?;
    let second = capture(&mut r, &f)?;

    // Keep two submissions in flight while the same disposable outputs
    // are reused. Change scale with water out of view before restoring it.
    f.capture = false;
    f.settings.taa = false;
    f.settings.ssao = true;
    f.settings.bloom = true;
    f.settings.msaa_samples = 4;
    r.render(&f)?;
    r.render(&f)?;
    let water = f.draws.pop().unwrap();
    f.settings.resolution_scale = 0.5;
    r.render(&f)?;
    f.draws.push(water);
    f.capture = true;
    f.settings.geometry_prepass = false;
    f.settings.taa = true;
    f.settings.shadow_map_preview = Some(3);
    capture(&mut r, &f)?;

    f.settings = original;
    assert_eq!(changed_pixels(&depth_only, &capture(&mut r, &f)?), 0);
    f.settings.taa = true;
    assert_eq!(changed_pixels(&first, &capture(&mut r, &f)?), 0);
    assert_eq!(changed_pixels(&second, &capture(&mut r, &f)?), 0);
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn shadow_preview_is_bounded_and_ui_remains_in_front() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    let mesh = r.upload_mesh(&quad())?;
    let mut wall = Draw::new(mesh, Vec3::ZERO, Layer::Opaque);
    wall.model =
        Mat4::from_scale_rotation_translation(Vec3::splat(4.), Quat::IDENTITY, Vec3::NEG_Z * 3.);
    f.draws.push(wall);
    f.settings.shadow_map_preview = Some(0);
    f.ui.rect([300., 5., 10., 10.], [1., 0., 0., 1.]);
    let first = capture(&mut r, &f)?;
    let gray = pixel(&first, 290, 30);
    assert_eq!(gray[0], gray[1]);
    assert_eq!(gray[0], gray[2]);
    assert!(gray[0] > 0 && gray[0] < 100, "{gray:?}");
    assert_eq!(pixel(&first, 303, 8), [255, 0, 0, 255]);
    for index in 1..4 {
        f.settings.shadow_map_preview = Some(index);
        let next = capture(&mut r, &f)?;
        assert_eq!(pixel(&first, 160, 90), pixel(&next, 160, 90));
        assert!(changed_pixels(&first, &next) > 10);
    }
    f.settings.shadow_map_preview = Some(4);
    assert!(matches!(r.render(&f), Err(RenderError::Invalid(_))));
    f.settings.shadow_map_preview = None;
    assert!(changed_pixels(&first, &capture(&mut r, &f)?) > 0);
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn voxel_lpv_respects_unlit_receivers_and_reinjects_after_same_count_edits() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    f.settings.lpv = true;
    f.settings.lpv_grid_size = 8;
    f.settings.lpv_cell_size = 1.;
    f.settings.lpv_update_interval_frames = 8;
    f.settings.debug_channel = 14;
    f.voxel_light_revision = Some(1);
    f.lights.push(Light {
        position: Vec3::NEG_Z,
        color: Vec3::X,
        radius: 5.,
        intensity: 6.,
    });
    let mut wall = quad();
    for v in &mut wall {
        v.packed_meta = 0xff000000;
    }
    // Inside the light's radius but behind a solid wall in the voxel field.
    let origin = Vec3::NEG_Z * 2.;
    f.draws
        .push(Draw::new(r.upload_mesh(&wall)?, origin, Layer::Opaque));
    assert_eq!(center(&mut r, &f)?, [0; 3]);
    for v in &mut wall {
        v.blocklight = 0x00ffffff;
    }
    f.draws[0] = Draw::new(r.upload_mesh(&wall)?, origin, Layer::Opaque);
    let red = center(&mut r, &f)?;
    assert!(red[0] > red[1] && red[0] > red[2], "{red:?}");
    assert!(!r.render(&f)?.stats.lpv_updated);
    f.lights[0].color = Vec3::Z;
    f.voxel_light_revision = Some(2);
    let blue = center(&mut r, &f)?;
    assert!(blue[2] > blue[0] && blue[2] > blue[1], "{blue:?}");
    f.lpv_occlusion = vec![1; 8 * 8 * 8];
    f.voxel_light_revision = Some(3);
    assert_eq!(center(&mut r, &f)?, [0; 3]);
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn lpv_updates_at_the_configured_interval_and_clears_after_removal() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    let mut verts = quad();
    for v in &mut verts {
        v.packed_meta = 0xff000000;
    }
    let mesh = r.upload_mesh(&verts)?;
    f.draws
        .push(Draw::new(mesh, Vec3::NEG_Z * 2., Layer::Opaque));
    f.settings.lpv = true;
    f.settings.lpv_grid_size = 8;
    f.settings.lpv_cell_size = 1.;
    f.settings.lpv_iterations = 3;
    f.settings.lpv_update_interval_frames = 3;
    let dark = center(&mut r, &f)?;
    f.lights.push(Light {
        // In front of the +Z receiver, so incoming light travels along -Z.
        position: Vec3::NEG_Z * 1.5,
        color: Vec3::X,
        radius: 5.,
        intensity: 6.,
    });
    let lit = r.render(&f)?;
    assert!(lit.stats.lpv_updated);
    let lit = lit.capture.unwrap();
    let [red, green, blue, _] = pixel(&lit, 160, 90);
    assert!(
        red > green && red > blue && red > dark[0],
        "{red} {green} {blue} {dark:?}"
    );
    for expected in [false, false, true] {
        let out = r.render(&f)?;
        assert_eq!(out.stats.lpv_updated, expected);
        assert_eq!(changed_pixels(&lit, &out.capture.unwrap()), 0);
    }
    // The LPV volume is independent of the scaled scene attachments. A
    // resolution transition must neither clear the volume nor recompute it.
    for scale in [0.75, 1.] {
        f.settings.resolution_scale = scale;
        let out = r.render(&f)?;
        assert!(!out.stats.lpv_updated);
        let [r, g, b, _] = pixel(&out.capture.unwrap(), 160, 90);
        assert!(r > g && r > b && r > dark[0]);
    }
    f.camera.position.x += 1.;
    assert!(r.render(&f)?.stats.lpv_updated);
    f.camera.position.x -= 1.;
    f.lpv_occlusion = vec![1; 8 * 8 * 8];
    assert_eq!(center(&mut r, &f)?, dark);
    f.lpv_occlusion.clear();
    f.settings.lpv_iterations = 32;
    assert!(r.render(&f)?.stats.lpv_updated);
    f.lights.clear();
    assert_eq!(center(&mut r, &f)?, dark);
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn postprocessing_and_materials_change_the_requested_pixels() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    let mesh = r.upload_mesh(&quad())?;
    let mut wall = Draw::new(mesh, Vec3::ZERO, Layer::Opaque);
    wall.model = Mat4::from_rotation_translation(Quat::from_rotation_z(0.31), Vec3::NEG_Z * 3.);
    f.draws.push(wall);
    // Keep the white receiver near 4 scene-linear units: above the bloom
    // threshold, below the point where AgX clips both volumetric samples.
    f.sky.sun_intensity = 3.8;
    let base = capture(&mut r, &f)?;
    let settings = f.settings;
    for (label, modified) in [
        (
            "FXAA",
            Settings {
                fxaa: true,
                ..settings
            },
        ),
        (
            "Bloom",
            Settings {
                bloom: true,
                bloom_intensity: 0.8,
                ..settings
            },
        ),
        (
            "Film grain",
            Settings {
                film_grain: 0.7,
                ..settings
            },
        ),
        (
            "Vignette",
            Settings {
                vignette: 1.,
                ..settings
            },
        ),
        (
            "Exposure",
            Settings {
                exposure: 0.1,
                ..settings
            },
        ),
        (
            "Volumetrics",
            Settings {
                volumetric: true,
                volumetric_density: 0.8,
                ..settings
            },
        ),
        (
            "Reduced resolution",
            Settings {
                resolution_scale: 0.625,
                ..settings
            },
        ),
    ] {
        f.settings = modified;
        let changed = changed_pixels(&base, &capture(&mut r, &f)?);
        assert!(changed > 5, "{label} changed {changed} pixels");
    }
    f.settings = settings;
    f.settings.fog = true;
    f.sky.fog_density = 0.8;
    f.sky.fog_color = Vec3::Z;
    let fog = center(&mut r, &f)?;
    assert!(fog[2] > fog[0]);
    f.settings = settings;
    r.set_texture(
        TextureId::COLOR_LUT,
        32,
        1024,
        &[255, 0, 0, 255].repeat(32 * 1024),
    )?;
    f.settings.color_grading = 1.;
    assert_eq!(center(&mut r, &f)?, [255, 0, 0]);
    f.settings = settings;
    // Moderate albedo leaves room for the GGX specular response.
    f.sky.sun_intensity = 1.;
    r.set_texture(TextureId::ATLAS, 16, 16, &[90, 90, 90, 255].repeat(256))?;
    let base = capture(&mut r, &f)?;
    r.set_texture(TextureId::ROUGHNESS, 16, 16, &[40, 40, 40, 255].repeat(256))?;
    r.set_texture(TextureId::NORMAL, 16, 16, &[255, 128, 128, 255].repeat(256))?;
    f.settings.pbr = true;
    let rough = capture(&mut r, &f)?;
    f.settings.pbr_quality = 2;
    let normal = capture(&mut r, &f)?;
    assert!(changed_pixels(&base, &rough) > 100);
    assert!(changed_pixels(&rough, &normal) > 100);
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn ssao_kernel_and_prepass_switch_control_occlusion() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    let mesh = r.upload_mesh(&quad())?;
    f.sky.sun_intensity = 0.;
    f.draws
        .push(Draw::new(mesh, Vec3::NEG_Z * 3., Layer::Opaque));
    f.draws
        .push(Draw::new(mesh, Vec3::new(1., 0., -2.5), Layer::Opaque));
    let baseline = capture(&mut r, &f)?;
    f.settings.ssao = true;
    f.settings.ssao_radius = 1.2;
    f.settings.ssao_samples = 8;
    let low = capture(&mut r, &f)?;
    f.settings.ssao_samples = 64;
    let high = capture(&mut r, &f)?;
    assert!(changed_pixels(&low, &baseline) > 20);
    assert!(changed_pixels(&high, &low) > 20);
    f.settings.geometry_prepass = false;
    f.settings.taa = true;
    assert_eq!(changed_pixels(&baseline, &capture(&mut r, &f)?), 0);
    f.settings.geometry_prepass = true;
    assert!(changed_pixels(&baseline, &capture(&mut r, &f)?) > 20);
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn ssao_tracks_world_normals_while_turning_the_camera() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    f.settings.ssao = true;
    f.settings.ssao_samples = 64;
    f.settings.ssao_radius = 1.2;
    f.sky.sun_intensity = 0.;
    let mesh = r.upload_mesh(&quad())?;
    f.draws
        .push(Draw::new(mesh, Vec3::NEG_Z * 3., Layer::Opaque));
    f.draws
        .push(Draw::new(mesh, Vec3::new(1., 0., -2.5), Layer::Opaque));
    let original = capture(&mut r, &f)?;
    let mut rotated = quad();
    for vertex in &mut rotated {
        let [x, y, z] = vertex.pos;
        vertex.pos = [z, y, -x];
        vertex.normal = 0x0000_7fff; // +X in the same octahedral ABI
    }
    let mesh = r.upload_mesh(&rotated)?;
    f.draws[0] = Draw::new(mesh, Vec3::NEG_X * 3., Layer::Opaque);
    f.draws[1] = Draw::new(mesh, Vec3::new(-2.5, 0., -1.), Layer::Opaque);
    f.camera.forward = Vec3::NEG_X;
    f.sky.sun_dir = Vec3::X;
    let corrected = capture(&mut r, &f)?;
    f.settings.projection_mode = ProjectionMode::Reference;
    let previous = capture(&mut r, &f)?;
    // A 90-degree rotation of both camera and scene preserves view-space
    // occlusion up to 8-bit normal quantization.
    let normal_error = changed_pixels(&original, &corrected);
    let world_space_error = changed_pixels(&original, &previous);
    assert!(world_space_error > 100);
    assert!(
        normal_error * 5 < world_space_error,
        "{normal_error} vs {world_space_error}"
    );
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn sky_sun_subtends_six_degrees_across_the_view() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    f.settings.sky = true;
    f.sky.sky_color = Vec3::ZERO;
    f.sky.horizon_color = Vec3::ZERO;
    f.camera.forward = Vec3::new(0., 0.5, -1.).normalize();
    let up = Vec3::X.cross(f.camera.forward);
    for fov in [30_f32, 70., 110.] {
        f.camera.fov_y = fov.to_radians();
        let slope = (f.camera.fov_y * 0.5).tan() / 90.;
        let ray = |x: f32, y: f32| (f.camera.forward + (Vec3::X * x + up * y) * slope).normalize();
        for offset in [0., 122.] {
            f.sky.sun_dir = ray(offset, 0.);
            let view = capture(&mut r, &f)?;
            // Test angular distance, not a fixed screen radius. Near the
            // edge of a wide lens the projected contour is not a circle.
            for y in 0..180 {
                for x in 0..320 {
                    let dir = ray(x as f32 - 159.5, 89.5 - y as f32);
                    let error = dir.angle_between(f.sky.sun_dir) - 3_f32.to_radians();
                    let fringe = slope * dir.dot(f.camera.forward);
                    if error.abs() > fringe {
                        assert_eq!(
                            pixel(&view, x, y)[0] > 195,
                            error < 0.,
                            "{fov}° offset {offset}, ({x}, {y})"
                        );
                    }
                }
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn sky_sun_keeps_a_hot_core_and_warm_limb_through_bloom_and_flight() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    f.settings.sky = true;
    f.camera.fov_y = 30_f32.to_radians();
    f.camera.forward = Vec3::new(0., 0.9, -0.4).normalize();
    f.sky.sun_dir = f.camera.forward;
    f.sky.sky_color = Vec3::new(0.03, 0.23, 0.79);
    f.settings.bloom_intensity = 0.5;
    for (bloom, exposure) in [(false, 1.), (true, 1.), (true, 1.35)] {
        f.settings.bloom = bloom;
        f.settings.exposure = exposure;
        let view = capture(&mut r, &f)?;
        let core = pixel(&view, 160, 90);
        // At this FOV the projected radius is 17.6 pixels.
        for x in [144, 175] {
            let limb = pixel(&view, x, 90);
            assert!(
                core[1].saturating_sub(limb[1]) > 10,
                "{bloom}: {core:?} vs {limb:?}"
            );
            assert!(limb[0] > limb[2], "{bloom}: {limb:?}");
            assert!(limb[0].saturating_sub(pixel(&view, 181, 90)[0]) > 15);
        }
    }
    f.settings.bloom = false;
    f.settings.exposure = 1.;
    f.camera.position = Vec3::new(-12000., 800., 33000.);
    let flight = capture(&mut r, &f)?;
    f.camera.position += Vec3::new(1200., 5000., -700.);
    assert_eq!(changed_pixels(&flight, &capture(&mut r, &f)?), 0);
    f.sky.overcast = 1.;
    let overcast = capture(&mut r, &f)?;
    f.sky.sun_intensity = 0.;
    assert_eq!(changed_pixels(&overcast, &capture(&mut r, &f)?), 0);
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn sky_low_discs_cross_faded_ridges_but_not_near_terrain() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    f.settings.sky = true;
    f.settings.fog = true;
    f.settings.water = true;
    f.settings.reflections = false;
    f.sky.fog_end = 4.;
    f.sky.horizon_color = Vec3::splat(0.03);
    f.sky.fog_color = f.sky.horizon_color;
    f.sky.sky_color = Vec3::splat(0.02);
    let slope = (f.camera.fov_y * 0.5).tan() / 9.;
    let direction = Vec3::new(0., slope, -1.).normalize();
    let mesh = r.upload_mesh(&quad())?;
    // The disc center and the top of each quad both project to row 80.
    let ridge = |distance: f32, layer| {
        Draw::new(mesh, Vec3::new(0., slope * distance - 1., -distance), layer)
    };
    for moon in [false, true] {
        f.draws.clear();
        f.sky.sun_dir = if moon { -direction } else { direction };
        f.sky.sun_intensity = if moon { 0. } else { 1. };
        f.sky.moon_intensity = if moon { 1. } else { 0. };
        let sky = capture(&mut r, &f)?;
        assert!(pixel(&sky, 160, 81)[0] > pixel(&sky, 175, 81)[0] + 30);
        for layer in [Layer::Opaque, Layer::Water] {
            f.draws = vec![ridge(5., layer)];
            let faded = capture(&mut r, &f)?;
            for y in 76..85 {
                let edge = pixel(&faded, 160, y);
                let reference = pixel(&sky, 160, y);
                for i in 0..3 {
                    assert!(
                        edge[i].abs_diff(reference[i]) <= 2,
                        "moon={moon} {layer:?} y={y}: {edge:?} vs {reference:?}"
                    );
                }
            }
        }
        f.draws = vec![ridge(2., Layer::Opaque)];
        let near = capture(&mut r, &f)?;
        assert_eq!(pixel(&near, 160, 78), pixel(&sky, 160, 78));
        assert_ne!(pixel(&near, 160, 81), pixel(&sky, 160, 81));
    }
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn sky_matches_elevated_terrain_and_water_at_the_stream_edge() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    f.settings.sky = true;
    f.settings.fog = true;
    f.settings.water = true;
    f.settings.reflections = false;
    f.sky.fog_end = 4.;
    f.sky.sun_dir = Vec3::new(0.35, 0.16, -1.).normalize();
    f.sky.sky_color = Vec3::new(0.05, 0.08, 0.35);
    f.sky.horizon_color = Vec3::new(0.8, 0.28, 0.09);
    f.sky.fog_color = Vec3::new(0.02, 0.45, 0.7);
    let mesh = r.upload_mesh(&quad())?;
    for (height, volumetric) in [(340., false), (8., true)] {
        f.camera.position.y = height;
        f.settings.volumetric = false;
        let base = capture(&mut r, &f)?;
        f.settings.volumetric = volumetric;
        f.settings.volumetric_density = 0.3;
        let sky = capture(&mut r, &f)?;
        if volumetric {
            assert_ne!(pixel(&base, 160, 45), pixel(&sky, 160, 45));
        }
        for layer in [Layer::Opaque, Layer::Water] {
            let mut ridge = Draw::new(mesh, Vec3::new(0., height + 1.5, -4.), layer);
            f.draws = vec![ridge];
            let faded = capture(&mut r, &f)?;
            ridge.model = Mat4::from_translation(Vec3::new(0., height + 0.75, -2.));
            f.draws[0] = ridge;
            let visible = capture(&mut r, &f)?;
            for y in [30, 45, 60] {
                let reference = pixel(&sky, 160, y);
                let edge = pixel(&faded, 160, y);
                assert_ne!(pixel(&visible, 160, y), reference);
                for i in 0..3 {
                    assert!(
                        edge[i].abs_diff(reference[i]) <= 2,
                        "{layer:?} y={y}: {edge:?} vs {reference:?}"
                    );
                }
            }
            f.draws.clear();
        }
    }
    // Exercise all four geometry jitters before and after history blending. Sample the
    // steep low-sun scattering gradient and the sphere's silhouette.
    f.settings.geometry_prepass = true;
    f.settings.taa = true;
    f.settings.resolution_scale = 0.5;
    f.settings.volumetric = false;
    f.sky.sun_dir = Vec3::new(0.15, 0.06, -1.).normalize();
    f.sky.sun_intensity = 1.;
    for blend in [0., f.settings.taa_blend_factor] {
        f.settings.taa_blend_factor = blend;
        f.draws.clear();
        let mut sky = Vec::new();
        for phase in 0..4 {
            f.reset_history = phase == 0;
            sky.push(capture(&mut r, &f)?);
        }
        for layer in [Layer::Opaque, Layer::Water] {
            f.draws = vec![Draw::new(mesh, f.camera.position - Vec3::Z * 5., layer)];
            for (phase, background) in sky.iter().enumerate() {
                f.reset_history = phase == 0;
                let faded = capture(&mut r, &f)?;
                for (x, y) in (78..90)
                    .map(|y| (160, y))
                    .chain((170..190).map(|x| (x, 82)))
                {
                    let reference = pixel(background, x, y);
                    let edge = pixel(&faded, x, y);
                    for i in 0..3 {
                        assert!(
                            edge[i].abs_diff(reference[i]) <= 2,
                            "{layer:?} blend={blend} phase={phase} y={y}: {edge:?} vs {reference:?}"
                        );
                    }
                }
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn sky_stars_remain_visible_during_a_quarter_scale_pan() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    f.settings.sky = true;
    f.settings.resolution_scale = 0.25;
    f.sky.sun_dir = Vec3::NEG_Y;
    f.sky.sun_intensity = 0.;
    f.sky.moon_intensity = 0.;
    f.sky.sky_color = Vec3::ZERO;
    f.sky.horizon_color = Vec3::ZERO;
    let mut previous = None::<Capture>;
    for i in 0..17 {
        f.camera.forward = Vec3::new(i as f32 * 0.002, 0.65, -1.).normalize();
        let view = capture(&mut r, &f)?;
        let stars = view.rgba.iter().step_by(4);
        assert!(stars.clone().filter(|&&v| v > 24).count() > 100);
        if let Some(old) = &previous {
            let largest_step = old
                .rgba
                .iter()
                .step_by(4)
                .zip(stars)
                .map(|(&a, &b)| a.abs_diff(b))
                .max()
                .unwrap();
            assert!(largest_step < 25, "star blink at frame {i}: {largest_step}");
        }
        previous = Some(view);
    }
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn sky_msaa_shoreline_tints_only_covered_cloud_samples() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    if r.capabilities().msaa_samples & 4 == 0 || !r.backend().supports_sample_shading() {
        return Ok(());
    }
    f.settings.msaa_samples = 4;
    f.settings.clouds = true;
    f.settings.water = true;
    f.settings.reflections = false;
    let mut water = quad();
    for v in &mut water {
        v.normal = 0x7fff0000;
    }
    let mut cloud = quad();
    for v in &mut cloud {
        v.blocklight = 0xff00_0000;
    }
    f.draws.push(Draw::new(
        r.upload_mesh(&cloud)?,
        Vec3::NEG_Z * 5.,
        Layer::Cloud,
    ));
    let dry = center(&mut r, &f)?;
    f.draws.push(Draw::new(
        r.upload_mesh(&water)?,
        Vec3::NEG_Z * 3.,
        Layer::Water,
    ));
    let wet = center(&mut r, &f)?;
    // The right edge covers the leftmost 4x sample but misses pixel center.
    let dx = 0.25 * 3. * (f.camera.fov_y * 0.5).tan() / 90.;
    f.draws[1].model = Mat4::from_translation(Vec3::new(dx - 1., 0., -3.));
    let shore = center(&mut r, &f)?;
    assert!(
        (0..3).any(|i| shore[i] > dry[i].min(wet[i]) && shore[i] < dry[i].max(wet[i])),
        "expected partial water coverage: {dry:?} {shore:?} {wet:?}"
    );
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn sky_no_sample_shading_uses_one_depth_at_a_sloping_water_crossing() -> Result<()> {
    let mut r = Renderer::new(Vulkan::new(
        None,
        VulkanOptions {
            disable_sample_shading: true,
            force_legacy: true,
            ..options()
        },
    )?);
    assert!(!r.backend().supports_sample_shading());
    if r.capabilities().msaa_samples & 4 == 0 {
        return Ok(());
    }
    let mut f = Frame {
        capture: true,
        ..Default::default()
    };
    f.settings.shadows = false;
    f.settings.clouds = true;
    f.settings.water = true;
    f.settings.reflections = false;
    let mut water = quad();
    for v in &mut water {
        v.normal = 0x7fff0000;
    }
    let mut cloud = quad();
    for v in &mut cloud {
        v.blocklight = 0xff00_0000;
        v.pos[2] = v.pos[0] * 0.5;
    }
    let pixel_width = 4. * (f.camera.fov_y * 0.5).tan() / 90.;
    f.draws.push(Draw::new(
        r.upload_mesh(&water)?,
        Vec3::NEG_Z * 4.,
        Layer::Water,
    ));
    f.draws.push(Draw::new(
        r.upload_mesh(&cloud)?,
        Vec3::NEG_Z * 4.,
        Layer::Cloud,
    ));
    // Slide the intersection across pixel 160. The center changes sides
    // while some of the 4x coverage samples remain on the opposite side.
    let mut colors = Vec::new();
    for offset in [0.25, 0.75] {
        f.draws[1].model = Mat4::from_translation(Vec3::new(pixel_width * offset, 0., -4.));
        f.settings.msaa_samples = 1;
        let expected = capture(&mut r, &f)?;
        f.settings.msaa_samples = 4;
        let actual = capture(&mut r, &f)?;
        assert_eq!(r.backend().effective_samples(), Some(1));
        assert_eq!(changed_pixels(&expected, &actual), 0);
        colors.push(pixel(&actual, 160, 90));
    }
    assert_ne!(colors[0], colors[1]);
    // Only use masked instances for hardware with known sample locations.
    if r.backend().dry_cloud_sample_mask() & 4 == 0 {
        return Ok(());
    }
    // With water disabled the compatibility compositor must retain 4x.
    // Place the right edge at x=160.25: one sample, but not the center.
    f.settings.water = false;
    f.settings.sky = false;
    f.draws.clear();
    let empty = pixel(&capture(&mut r, &f)?, 160, 90);
    f.draws.push(Draw::new(
        r.upload_mesh(&quad())?,
        Vec3::new(-1. + pixel_width * 0.25, 0., -4.),
        Layer::Cloud,
    ));
    let partial = pixel(&capture(&mut r, &f)?, 160, 90);
    assert_eq!(r.backend().effective_samples(), Some(4));
    f.settings.msaa_samples = 1;
    assert_eq!(pixel(&capture(&mut r, &f)?, 160, 90), empty);
    f.draws[0].model = Mat4::from_translation(Vec3::NEG_Z * 4.);
    let full = pixel(&capture(&mut r, &f)?, 160, 90);
    assert!(empty[0] < partial[0] && partial[0] < full[0]);

    // Two opposite slopes intersect inside pixel 160. Compare to a cloud
    // clipped geometrically at the crossing, in front of the same terrain.
    f.settings.msaa_samples = 4;
    f.settings.fog = false;
    let mut terrain = quad();
    for v in &mut terrain {
        v.pos[2] = -0.25 * v.pos[0];
    }
    let terrain = r.upload_mesh(&terrain)?;
    let slope = r.upload_mesh(&cloud)?;
    let clipped = r.upload_mesh(&quad())?;
    let mut crossings = Vec::new();
    for offset in [0.25, 0.5, 0.75] {
        let origin = Vec3::new(pixel_width * offset, 0., -4.);
        f.draws = vec![
            Draw::new(terrain, origin, Layer::Opaque),
            Draw::new(slope, origin, Layer::Cloud),
        ];
        let actual = center(&mut r, &f)?;
        f.draws[1] = Draw::new(
            clipped,
            Vec3::new(1. + origin.x * 0.75, 0., -3.),
            Layer::Cloud,
        );
        let expected = center(&mut r, &f)?;
        assert_eq!(actual, expected, "crossing at {offset}");
        crossings.push(actual);
    }
    assert!(crossings.windows(2).all(|pair| pair[0] != pair[1]));
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn sky_disabling_clouds_reclaims_wet_images_without_resizing() -> Result<()> {
    for (force_legacy, samples) in [(false, 1), (true, 1), (false, 4), (true, 4)] {
        let mut r = Renderer::new(Vulkan::new(
            None,
            VulkanOptions {
                force_legacy,
                ..options()
            },
        )?);
        let mut f = Frame {
            capture: true,
            ..Default::default()
        };
        f.settings.shadows = false;
        if samples == 4
            && (!r.backend().supports_sample_shading()
                || r.backend().dry_cloud_sample_mask() & 4 == 0)
        {
            continue;
        }
        f.settings.msaa_samples = samples;
        f.settings.water = true;
        f.settings.clouds = false;
        let id = r.upload_mesh(&quad())?;
        f.draws.push(Draw::new(id, Vec3::NEG_Z * 6., Layer::Water));
        f.draws.push(Draw::new(id, Vec3::NEG_Z * 4., Layer::Cloud));
        let base = r.render(&f)?;
        f.settings.clouds = true;
        // Submit without readback so disabling must handle in-flight attachments.
        f.capture = false;
        let wet = r.render(&f)?;
        assert_eq!(r.backend().effective_samples(), Some(samples.into()));
        assert_eq!(wet.stats.texture_count, base.stats.texture_count + 3);
        assert!(wet.stats.texture_bytes > base.stats.texture_bytes);
        f.settings.clouds = false;
        f.capture = true;
        let disabled = r.render(&f)?;
        assert_eq!(r.backend().effective_samples(), Some(samples.into()));
        assert_eq!(disabled.stats.texture_bytes, base.stats.texture_bytes);
        assert_eq!(disabled.stats.texture_count, base.stats.texture_count);
        let water = base.capture.unwrap();
        assert_eq!(changed_pixels(&water, &disabled.capture.unwrap()), 0);
        f.settings.clouds = true;
        assert_ne!(changed_pixels(&water, &capture(&mut r, &f)?), 0);
    }
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn sky_dry_clouds_allocate_only_one_accumulator() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    f.settings.msaa_samples = 4;
    f.settings.water = true;
    f.settings.clouds = true;
    let id = r.upload_mesh(&quad())?;
    let base = r.render(&f)?.stats.texture_count;
    f.draws.push(Draw::new(id, Vec3::NEG_Z * 5., Layer::Cloud));
    let dry = r.render(&f)?;
    assert_eq!(dry.stats.texture_count, base + 1);
    f.draws.push(Draw::new(id, Vec3::NEG_Z * 4., Layer::Water));
    r.render(&f)?;
    f.draws.pop();
    let restored = r.render(&f)?;
    assert_eq!(
        changed_pixels(&dry.capture.unwrap(), &restored.capture.unwrap()),
        0
    );
    assert_eq!(r.backend().validation_errors(), 0);
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn sky_cloud_budget_keeps_water_and_recovers_on_resize() -> Result<()> {
    // 320x180 at 1x needs over 1 MiB for a split layer. At quarter
    // scale all three images fit, including driver padding.
    let mut r = Renderer::new(Vulkan::new(
        None,
        VulkanOptions {
            cloud_budget: 900 * 1024,
            ..options()
        },
    )?);
    let mut f = Frame {
        capture: true,
        ..Default::default()
    };
    f.settings.shadows = false;
    f.settings.reflections = false;
    f.settings.water = true;
    f.settings.clouds = true;
    f.settings.msaa_samples = 1;
    let id = r.upload_mesh(&quad())?;
    f.draws.push(Draw::new(id, Vec3::NEG_Z * 6., Layer::Water));
    let baseline = r.render(&f)?;
    f.draws.push(Draw::new(id, Vec3::NEG_Z * 4., Layer::Cloud));
    let failed = r.render(&f)?;
    assert_eq!(failed.stats.texture_count, baseline.stats.texture_count);
    let water = baseline.capture.unwrap();
    assert_eq!(changed_pixels(&water, &failed.capture.unwrap()), 0);
    assert_eq!(changed_pixels(&water, &capture(&mut r, &f)?), 0);
    // Even a failed first (wet) request must permit a cheaper dry allocation.
    f.draws.remove(0);
    let dry = capture(&mut r, &f)?;
    let cloud = f.draws.pop().unwrap();
    assert_ne!(changed_pixels(&dry, &capture(&mut r, &f)?), 0);
    f.draws.push(Draw::new(id, Vec3::NEG_Z * 6., Layer::Water));
    f.draws.push(cloud);
    f.settings.resolution_scale = 0.25;
    let recovered = capture(&mut r, &f)?;
    f.draws.pop();
    assert_ne!(changed_pixels(&recovered, &capture(&mut r, &f)?), 0);
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn sky_water_split_budget_keeps_existing_dry_clouds() -> Result<()> {
    let mut r = Renderer::new(Vulkan::new(
        None,
        VulkanOptions {
            cloud_budget: 900 * 1024,
            ..options()
        },
    )?);
    let mut f = Frame {
        capture: true,
        ..Default::default()
    };
    f.settings.shadows = false;
    f.settings.reflections = false;
    f.settings.water = true;
    f.settings.clouds = true;
    f.settings.msaa_samples = 1;
    let id = r.upload_mesh(&quad())?;
    let water = Draw::new(id, Vec3::NEG_Z * 6., Layer::Water);
    let empty = capture(&mut r, &f)?;
    f.draws.push(water);
    let wet = capture(&mut r, &f)?;
    assert_ne!(changed_pixels(&empty, &wet), 0);
    f.draws[0] = Draw::new(id, Vec3::NEG_Z * 4., Layer::Cloud);
    let dry = capture(&mut r, &f)?;
    assert_ne!(changed_pixels(&empty, &dry), 0);
    f.draws.push(water);
    assert_eq!(changed_pixels(&wet, &capture(&mut r, &f)?), 0);
    f.draws.pop();
    assert_eq!(changed_pixels(&dry, &capture(&mut r, &f)?), 0);
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn sky_faded_water_reunites_differently_lit_cloud_layers() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    f.settings.clouds = true;
    f.settings.water = true;
    f.settings.fog = true;
    f.settings.reflections = false;
    f.sky.fog_end = 6.;
    f.sky.fog_color = Vec3::splat(0.3);
    let id = r.upload_mesh(&quad())?;
    let mut thin = quad();
    for v in &mut thin {
        v.blocklight = 0xffff_ff64;
    }
    let mut front = Draw::new(r.upload_mesh(&thin)?, Vec3::NEG_Z * 3., Layer::Cloud);
    front.tint = Vec3::new(107. / 255., 1. / 200., 0.1);
    let mut rear = Draw::new(id, Vec3::NEG_Z * 9., Layer::Cloud);
    rear.tint.z = 3.;
    for samples in [1, 4] {
        f.settings.msaa_samples = samples;
        f.draws = vec![front, rear];
        let dry = center(&mut r, &f)?;
        let mut colors = Vec::new();
        for distance in [3.25, 5.82, 5.99, 7.] {
            f.draws
                .push(Draw::new(id, Vec3::NEG_Z * distance, Layer::Water));
            colors.push(center(&mut r, &f)?);
            f.draws.pop();
        }
        assert!(
            colors[0][0] < colors[1][0] && colors[1][0] < dry[0],
            "{colors:?}"
        );
        assert!(colors[2][0].abs_diff(dry[0]) <= 1);
        assert_eq!(colors[3], dry);
    }
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn sky_surface_fade_reveals_clouds_behind_terrain_and_water() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    f.settings.clouds = true;
    f.settings.sky = true;
    f.settings.fog = true;
    f.settings.water = true;
    f.settings.reflections = false;
    f.sky.fog_end = 5.;
    f.sky.sun_intensity = 0.;
    f.sky.horizon_color = Vec3::splat(0.18);
    f.sky.fog_color = f.sky.horizon_color;
    let mesh = r.upload_mesh(&quad())?;
    let mut cloud = Draw::new(mesh, Vec3::NEG_Z * 8., Layer::Cloud);
    cloud.tint.z = 5.;
    for samples in [1, 4] {
        f.settings.msaa_samples = samples;
        f.draws = vec![cloud];
        let background = center(&mut r, &f)?;
        for layer in [Layer::Opaque, Layer::Water] {
            let mut differences = Vec::new();
            for distance in [4.6, 4.85, 6.] {
                f.draws = vec![Draw::new(mesh, Vec3::NEG_Z * distance, layer)];
                let clear = center(&mut r, &f)?;
                f.draws.push(cloud);
                let cloudy = center(&mut r, &f)?;
                differences.push(clear[0].abs_diff(cloudy[0]));
                if distance == 6. {
                    assert_eq!(cloudy, background, "{layer:?} {samples}x");
                }
            }
            if layer == Layer::Opaque {
                assert_eq!(differences[0], 0);
            }
            assert!(
                differences[0] < differences[1] && differences[1] < differences[2],
                "{layer:?} {samples}x: {differences:?}"
            );
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn sky_cloud_overlap_is_order_independent_and_splits_water_by_depth() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    f.settings.clouds = true;
    f.settings.water = true;
    f.settings.reflections = false;
    let mut cloud = quad();
    for v in &mut cloud {
        v.blocklight = 0xffff_ff64;
    }
    let mut near = Draw::new(r.upload_mesh(&cloud)?, Vec3::NEG_Z * 4., Layer::Cloud);
    near.tint = Vec3::new(107. / 255., 1. / 200., 1.);
    let mut far = near;
    far.model = Mat4::from_translation(Vec3::NEG_Z * 6.);
    far.tint.z = 0.15;
    f.draws.extend([near, far]);
    let forward = capture(&mut r, &f)?;
    f.draws.reverse();
    assert_eq!(changed_pixels(&forward, &capture(&mut r, &f)?), 0);
    // A nearly invisible entrance must not replace the opaque cloud behind
    // it with sky. Check both sides of the occupancy threshold.
    f.draws[0].tint.x = 0.5;
    f.draws[1].tint.x = 99.9 / 255.;
    let rear = center(&mut r, &f)?;
    f.draws[1].tint.x = 100.1 / 255.;
    let entering = center(&mut r, &f)?;
    for (a, b) in rear.into_iter().zip(entering) {
        assert!(a.abs_diff(b) <= 1, "rear {rear:?}, entering {entering:?}");
    }
    f.draws[1] = near;
    f.draws.remove(0);
    let partial = center(&mut r, &f)?;
    let mut water = quad();
    for v in &mut water {
        v.normal = 0x7fff0000;
    }
    f.draws.push(Draw::new(
        r.upload_mesh(&water)?,
        Vec3::NEG_Z * 6.,
        Layer::Water,
    ));
    let through_cloud = center(&mut r, &f)?;
    assert_ne!(through_cloud, partial);
    f.draws[0].tint.x = 0.5;
    let opaque = center(&mut r, &f)?;
    f.settings.water = false;
    assert_eq!(center(&mut r, &f)?, opaque);
    f.settings.water = true;
    f.draws[1].model = Mat4::from_translation(Vec3::NEG_Z * 3.);
    let through_water = center(&mut r, &f)?;
    assert_ne!(through_water, opaque);
    f.settings.clouds = false;
    assert_ne!(through_water, center(&mut r, &f)?);
    f.settings.clouds = true;
    f.draws[1].model = Mat4::from_translation(Vec3::NEG_Z * 5.);
    f.draws.push(far);
    for samples in [1, 4] {
        f.settings.msaa_samples = samples;
        f.draws[0] = near;
        for layer in [Layer::Opaque, Layer::Entity] {
            f.draws[1].layer = layer;
            let both = center(&mut r, &f)?;
            f.draws.pop();
            assert_eq!(both, center(&mut r, &f)?, "hidden cloud behind {layer:?}");
            f.draws[0].tint.x = 0.;
            assert_ne!(both, center(&mut r, &f)?, "lost foreground cloud");
            f.draws[0] = near;
            f.draws.push(far);
        }
        f.draws[1].layer = Layer::Water;
        f.draws[0].tint.x = 100. / 255.;
        let start = center(&mut r, &f)?;
        f.draws.pop();
        assert_ne!(start, center(&mut r, &f)?, "lost rear cloud through water");
        f.draws.push(far);
        let mut previous = start;
        for step in 1..=56 {
            f.draws[0].tint.x = (100. + step as f32 * 0.25) / 255.;
            let current = center(&mut r, &f)?;
            for (a, b) in previous.into_iter().zip(current) {
                assert!(
                    a.abs_diff(b) <= 12,
                    "water discontinuity at {step}: {previous:?} -> {current:?}"
                );
            }
            previous = current;
        }
        assert_ne!(start, previous);
    }
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn sky_cloud_flight_keeps_the_far_boundary_visible_until_exit() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    f.settings.clouds = true;
    let clear = center(&mut r, &f)?;
    let mut face = quad();
    for v in &mut face {
        v.blocklight = 0xffff_ff64;
    }
    let mut entry = Draw::new(r.upload_mesh(&face)?, Vec3::NEG_Z * 4., Layer::Cloud);
    entry.tint = Vec3::new(0.6, 1. / 200., 1.);
    for v in &mut face {
        v.normal = 0x7fff_7fff;
    }
    let mut exit = Draw::new(r.upload_mesh(&face)?, Vec3::NEG_Z * 20., Layer::Cloud);
    exit.tint = entry.tint;
    f.draws.extend([entry, exit]);
    let mut fly = |distance| {
        f.camera.position = Vec3::NEG_Z * distance;
        center(&mut r, &f)
    };
    let outside = fly(3.95)?;
    let inside = fly(4.05)?;
    assert_ne!(inside, clear);
    assert_eq!(outside, inside);
    assert_eq!(inside, fly(12.)?);
    assert_eq!(fly(19.95)?, clear);
    assert_eq!(fly(20.05)?, clear);
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn sky_cloud_coverage_fades_on_a_cached_mesh_and_hides_the_field_edge() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    f.settings.sky = true;
    f.settings.clouds = true;
    let sky = capture(&mut r, &f)?;
    let mut cloud = quad();
    for vertex in &mut cloud {
        // Cell threshold 100/255, no neighbor.
        vertex.blocklight = 0xffff_ff64;
    }
    let mut draw = Draw::new(r.upload_mesh(&cloud)?, Vec3::NEG_Z * 4., Layer::Cloud);
    draw.tint = Vec3::new(0.38, 1. / 200., 1.);
    f.draws.push(draw);
    assert_eq!(changed_pixels(&sky, &capture(&mut r, &f)?), 0);
    f.draws[0].tint.x = 107. / 255.;
    let partial = capture(&mut r, &f)?;
    f.draws[0].tint.x = 0.5;
    let full = capture(&mut r, &f)?;
    let red = |image: &Capture| pixel(image, 160, 90)[0];
    let contrast = red(&sky).abs_diff(red(&full));
    assert!(red(&sky).abs_diff(red(&partial)) < contrast);
    assert!(red(&full).abs_diff(red(&partial)) < contrast);
    f.draws[0].tint.y = 1. / 3.;
    assert_eq!(changed_pixels(&sky, &capture(&mut r, &f)?), 0);
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn sky_and_cloud_layers_follow_light_and_texture_inputs() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    f.settings.sky = true;
    f.sky.sun_dir = Vec3::NEG_Z;
    let day = capture(&mut r, &f)?;
    f.sky.sky_color = Vec3::new(0.003, 0.005, 0.02);
    f.sky.horizon_color = Vec3::new(0.003, 0.005, 0.02);
    f.sky.sun_dir = Vec3::Z;
    f.sky.sun_color = Vec3::ZERO;
    f.sky.sun_intensity = 0.;
    f.sky.time = 0.;
    let night = capture(&mut r, &f)?;
    assert!(pixel(&day, 160, 90)[0] > pixel(&night, 160, 90)[0] + 60);
    assert!(changed_pixels(&day, &night) > 50_000);
    f.sky.moon_intensity = 1.;
    let moon = capture(&mut r, &f)?;
    assert!(pixel(&moon, 160, 90)[2] > pixel(&night, 160, 90)[2] + 60);
    assert_eq!(pixel(&moon, 12, 60), pixel(&night, 12, 60));

    // The high blocklight byte marks a cloud. It must render even when the
    // nominal tile has completely transparent alpha in the terrain atlas.
    r.set_texture(TextureId::ATLAS, 16, 16, &[0; 1024])?;
    let mut cloud = quad();
    for vertex in &mut cloud {
        vertex.blocklight = 0xff00_0000;
    }
    f.draws.push(Draw::new(
        r.upload_mesh(&cloud)?,
        Vec3::NEG_Z * 4.,
        Layer::Cloud,
    ));
    let cloudy = capture(&mut r, &f)?;
    assert!(changed_pixels(&moon, &cloudy) > 500);
    f.settings.clouds = false;
    assert_eq!(changed_pixels(&moon, &capture(&mut r, &f)?), 0);
    f.draws[0] = Draw::new(r.upload_mesh(&quad())?, Vec3::NEG_Z * 4., Layer::Opaque);
    assert_eq!(changed_pixels(&moon, &capture(&mut r, &f)?), 0);
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn entity_outline_and_camera_space_hand_have_distinct_depth_rules() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    let mesh = r.upload_mesh(&quad())?;
    f.camera.position = Vec3::new(400., 110., -410.);
    let camera = f.camera.position;
    let mut entity = Draw::new(mesh, camera + Vec3::NEG_Z * 2., Layer::Entity);
    entity.tint = Vec3::Y;
    f.draws.push(entity);
    let actor = capture(&mut r, &f)?;
    let [red, green, blue, _] = pixel(&actor, 160, 90);
    assert!(green > red && green > blue);

    let mut line = quad();
    line[0].pos = [-0.65, 0., 0.];
    line[1].pos = [0.65, 0., 0.];
    let mut outline = Draw::new(
        r.upload_mesh(&line[..2])?,
        camera + Vec3::NEG_Z * 3.,
        Layer::Outline,
    );
    outline.tint = Vec3::X;
    f.draws.push(outline);
    assert_eq!(changed_pixels(&actor, &capture(&mut r, &f)?), 0);
    f.draws[1].model = Mat4::from_translation(camera + Vec3::NEG_Z * 1.8);
    let outlined = capture(&mut r, &f)?;
    let lines = changed_pixels(&actor, &outlined);
    assert!((50..200).contains(&lines), "{lines}");

    // A further hand still covers both actor and outline after its depth clear.
    let mut hand = Draw::new(mesh, Vec3::NEG_Z * 5., Layer::Hand);
    hand.tint = Vec3::Z;
    f.draws.push(hand);
    let [red, green, blue] = center(&mut r, &f)?;
    assert!(blue > red && blue > green);
    f.camera.position += 10. * Vec3::X;
    assert_eq!(center(&mut r, &f)?, [red, green, blue]);
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn msaa_resolves_diagonal_edges_and_ui_blends_at_display_resolution() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    let mut model = Draw::new(r.upload_mesh(&quad())?, Vec3::NEG_Z * 4., Layer::Opaque);
    model.model *= Mat4::from_rotation_z(0.46);
    f.draws.push(model);
    let single = capture(&mut r, &f)?;
    if r.capabilities().msaa_samples > 1 {
        f.settings.msaa_samples = 64;
        let multi = capture(&mut r, &f)?;
        let changed = changed_pixels(&single, &multi);
        assert!((35..900).contains(&changed), "{changed}");
        assert_eq!(pixel(&single, 160, 90), pixel(&multi, 160, 90));
    }
    f.settings.resolution_scale = 0.5;
    f.ui.rect([0., 0., 24., 24.], [0., 1., 0., 1.]);
    let mut clipped = Ui::default();
    clipped.rect([0., 0., 24., 24.], UiVertex::linear_rgba([255, 0, 0, 128]));
    f.ui.draw(TextureId::WHITE, &clipped.vertices, Some([4, 5, 8, 9]));
    let output = capture(&mut r, &f)?;
    for (x, y) in [(3, 6), (4, 4), (12, 13), (11, 14)] {
        assert_eq!(pixel(&output, x, y), [0, 255, 0, 255]);
    }
    let [red, green, blue, _] = pixel(&output, 11, 13);
    assert!((186..=189).contains(&red) && (186..=189).contains(&green) && blue == 0);
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn grazing_receiver_stays_clear_and_caster_survives_split_crossings() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    f.settings.debug_channel = 1;
    f.settings.shadows = true;
    f.settings.shadow_resolution = 1024;
    f.settings.shadow_pcf_samples = 4;
    // The quad faces +Z. A low light angle makes the depth vary by three
    // texels per step across the map, even on this perfectly flat surface.
    let light = Vec3::new(3., 0., 1.);
    f.sky.sun_dir = light.normalize();
    let mesh = r.upload_mesh(&quad())?;
    let mut receiver = Draw::new(mesh, Vec3::ZERO, Layer::Opaque);
    receiver.model *= Mat4::from_scale(Vec3::splat(12.));
    f.draws.push(receiver);
    let mut caster = Draw::new(mesh, light * 2., Layer::Opaque);
    caster.model *= Mat4::from_scale(Vec3::splat(3.));
    let view = camera::View::new(f.camera, 16. / 9., f.settings.water_level)?;
    let maps = camera::cascades(&view, f.camera, &f.settings, f.sky.sun_dir);
    for indirect in [false, true] {
        f.settings.shadow_indirect = indirect;
        f.settings.indirect = indirect;
        f.settings.gpu_culling = indirect;
        for i in 0..3 {
            let end = maps.splits[i];
            let width = end - maps.overlap[i + 1];
            for offset in [-0.75, -0.25, 0., 0.25] {
                f.camera.position.z = end + offset * width;
                let clear = center(&mut r, &f)?[0];
                f.draws.push(caster);
                let shadow = center(&mut r, &f)?[0];
                f.draws.pop();
                assert!(
                    clear < 10 && shadow > 190,
                    "split={i} offset={offset} indirect={indirect} clear={clear} shadow={shadow}"
                );
            }
        }
    }
    f.draws.push(caster);
    f.settings.shadows = false;
    assert_eq!(center(&mut r, &f)?, [0; 3]);
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn split_blends_only_when_both_filter_footprints_fit() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    f.settings.debug_channel = 1;
    f.settings.shadows = true;
    f.settings.indirect = false;
    f.settings.shadow_indirect = false;
    f.settings.shadow_pcf_samples = 4;
    let mesh = r.upload_mesh(&quad())?;
    for depth in [4., 2.] {
        f.draws
            .push(Draw::new(mesh, Vec3::NEG_Z * depth, Layer::Opaque));
    }
    // Feed the backend a shadowed layer and a clear layer. This isolates
    // interpolation from caster culling and the normal frustum fit.
    let view = camera::View::new(f.camera, 16. / 9., f.settings.water_level)?;
    let mut maps = camera::cascades(&view, f.camera, &f.settings, Vec3::Z);
    maps.splits[0] = 5.;
    maps.overlap[1] = 3.;
    let passes: Vec<_> = graph::schedule(&f, &[0]).collect();
    let mut cmd = Commands {
        frame: &f,
        passes: &passes,
        scene: Globals {
            view_proj: view.view_proj.to_cols_array_2d(),
            water_projection: [0.03, 10000., 1., 0.],
            sun_dir: [0., 0., 1., 0.],
            shadow_params: [4., 0., 1., 1.],
            pbr_params: [0., 1., 1., 0.],
            viewport_size: [320., 180., 1., 1.],
            ..Default::default()
        },
        shadows: maps,
        sky: SkyPush::default(),
        reflection: view.reflection.to_cols_array_2d(),
        projection: view.projection.to_cols_array_2d(),
        render_extent: [320, 180],
        visible: &[0],
        candidates: &[],
        casters: [&[1], &[], &[], &[]],
        reflected: &[],
        reflection_bounds: UvRect::FULL,
        reset_history: true,
    };
    let mut sample = |cmd: &Commands<'_>| -> Result<u8> {
        let out = r.backend_mut().submit(cmd)?;
        Ok(pixel(&out.capture.unwrap(), 160, 90)[0])
    };
    let full = sample(&cmd)?;
    cmd.scene.shadow_params[1] = 1.;
    let blended = sample(&cmd)?;
    // Pixel (160, 90) is half a pixel right of center at depth four.
    // Its tap center fits, but the outer half of the linear filter does not.
    let x = 4. / (320. * view.projection.x_axis.x);
    let resolution = f.settings.shadow_resolution as f32;
    let next = &mut cmd.shadows.matrices[1];
    next[3][0] = 1. - 2. * 1.75 / resolution - next[0][0] * x;
    let ndc = Mat4::from_cols_array_2d(next).project_point3(Vec3::new(x, 0., -4.));
    let margin = (1. - ndc.x) * 0.5 * resolution;
    assert!(margin > 1.5 && margin < 2., "{margin}");
    let edge = sample(&cmd)?;
    assert!(
        full > 190 && (80..full.saturating_sub(10)).contains(&blended),
        "{full} {blended}"
    );
    assert_eq!(edge, full);
    assert_eq!(r.backend().validation_errors(), 0);
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn grazing_diagonal_cutout_uses_the_rendered_plane() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    f.settings.debug_channel = 1;
    f.settings.shadows = true;
    f.settings.shadow_resolution = 2048;
    f.settings.shadow_pcf_samples = 4;
    f.sky.sun_dir = Vec3::new(0.97, 0., 1.).normalize();
    // Same diagonal and rounded octahedral normal as a crossed plant.
    let mut plant = quad();
    for v in &mut plant {
        v.pos[0] *= 3.;
        v.pos[2] = v.pos[0];
        v.normal = 0xc000;
        v.packed_meta |= 1;
    }
    let mut atlas = [255; 64 * 64 * 4];
    atlas[4 * 4 + 3] = 0;
    r.set_texture(TextureId::ATLAS, 64, 64, &atlas)?;
    let receiver = r.upload_mesh(&plant)?;
    let caster = r.upload_mesh(&quad())?;
    let origin = Vec3::NEG_Z * 6.;
    f.draws.push(Draw::new(receiver, origin, Layer::Opaque));
    let clear = capture(&mut r, &f)?;
    f.draws.push(Draw::new(
        caster,
        origin + f.sky.sun_dir * 4.,
        Layer::Opaque,
    ));
    let blocked = capture(&mut r, &f)?;
    for x in 150..170 {
        let a = pixel(&clear, x, 94)[0];
        let b = pixel(&blocked, x, 94)[0];
        assert!(a < 10 && b > 190, "x={x} clear={a} blocked={b}");
    }
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn stepped_caster_contacts_receiver_and_projects_away_from_light() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    f.settings.debug_channel = 1;
    f.settings.shadows = true;
    f.settings.shadow_resolution = 1024;
    f.camera.position.z = 10.;
    f.sky.sun_dir = Vec3::new(2., 0., 1.).normalize();
    let mesh = r.upload_mesh(&quad())?;
    let mut floor = Draw::new(mesh, Vec3::ZERO, Layer::Opaque);
    floor.model *= Mat4::from_scale(Vec3::splat(10.));
    f.draws.push(floor);
    // Look straight down at the XY floor. Each riser casts toward -X by
    // twice its height. Add one at a time to check edits and base contact.
    let pixels = 90. / (10. * (f.camera.fov_y * 0.5).tan());
    for height in [1., 2., 3.] {
        let y = 2. * (height - 2.);
        let mut wall = Draw::new(mesh, Vec3::new(0., y, height * 0.5), Layer::Opaque);
        wall.model *= Mat4::from_rotation_y(std::f32::consts::FRAC_PI_2)
            * Mat4::from_scale(Vec3::new(height * 0.5, 1., 1.));
        f.draws.push(wall);
        for samples in [1, 4, 9, 16] {
            f.settings.shadow_pcf_samples = samples;
            let image = capture(&mut r, &f)?;
            let at = |x: f32| {
                pixel(
                    &image,
                    (160. + x * pixels) as u32,
                    (90. - y * pixels) as u32,
                )[0]
            };
            assert!(at(-0.3) > 180 && at(0.5) < 10, "base {height} {samples}");
            assert!(
                at(-2. * height + 0.5) > 180 && at(-2. * height - 0.5) < 10,
                "tip {height} {samples}"
            );
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn offscreen_casters_cover_each_receiver_in_direct_and_indirect_shadow_draws() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    f.settings.debug_channel = 1;
    f.settings.shadows = true;
    f.settings.shadow_strength = 1.;
    f.settings.shadow_resolution = 512;
    f.sky.sun_dir = Vec3::new(1., 0., 1.).normalize();
    let mesh = r.upload_mesh(&quad())?;
    for depth in [4., 12., 27., 75.] {
        f.draws.clear();
        let mut receiver = Draw::new(mesh, Vec3::NEG_Z * depth, Layer::Opaque);
        receiver.model *= Mat4::from_scale(Vec3::splat(depth * 0.4));
        f.draws.push(receiver);
        let clear = center(&mut r, &f)?;
        let mut caster = Draw::new(mesh, Vec3::new(depth - 1., 0., -1.), Layer::Opaque);
        caster.model *= Mat4::from_scale(Vec3::splat(depth * 0.18));
        f.draws.push(caster);
        for indirect in [false, true] {
            f.settings.shadow_indirect = indirect;
            f.settings.indirect = indirect;
            f.settings.gpu_culling = indirect;
            let out = r.render(&f)?;
            assert_eq!(out.stats.meshes_visible, 1);
            let shadow = pixel(&out.capture.unwrap(), 160, 90);
            assert!(
                clear[0] < 16 && shadow[0] > 140,
                "depth={depth} indirect={indirect}, clear={clear:?} shadow={shadow:?}"
            );
        }
    }
    assert_eq!(r.backend().validation_errors(), 0);
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn rotating_entities_and_hands_transform_normals_and_texture_axes() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    let mesh = r.upload_mesh(&quad())?;
    f.settings.debug_channel = 7; // Direct sunlight only.
    f.sky.sun_intensity = 4.;
    r.set_texture(TextureId::NORMAL, 16, 16, &[218, 128, 218, 255].repeat(256))?;
    for layer in [Layer::Entity, Layer::Hand] {
        let origin = Vec3::NEG_Z * 3.;
        f.draws.clear();
        f.draws.push(Draw::new(mesh, origin, layer));
        f.settings.projection_mode = ProjectionMode::Standard;
        f.settings.pbr = false;
        f.sky.sun_dir = Vec3::X;
        let unlit = center(&mut r, &f)?;
        f.draws[0].model *= Mat4::from_rotation_y(std::f32::consts::FRAC_PI_3);
        let rotated = center(&mut r, &f)?;
        assert!(
            rotated[0].saturating_sub(unlit[0]) > 40,
            "{layer:?} {unlit:?} {rotated:?}"
        );
        f.settings.projection_mode = ProjectionMode::Reference;
        assert_eq!(center(&mut r, &f)?, unlit);

        // Rotating around the face normal leaves it fixed, but a normal map
        // pointing partly along the local tangent must now face the +Y light.
        f.settings.pbr = true;
        f.settings.pbr_quality = 2;
        f.sky.sun_dir = Vec3::Y;
        f.draws[0].model =
            Mat4::from_translation(origin) * Mat4::from_rotation_z(std::f32::consts::FRAC_PI_2);
        let archived = center(&mut r, &f)?;
        f.settings.projection_mode = ProjectionMode::Standard;
        let mapped = center(&mut r, &f)?;
        assert!(
            mapped[0].saturating_sub(archived[0]) > 40,
            "{layer:?} {archived:?} {mapped:?}"
        );
    }
    // The hand remains camera-relative as the player turns. A world light
    // behind the turned camera now points along the hand's local +Z normal.
    f.settings.pbr = false;
    f.camera.forward = Vec3::NEG_X;
    f.sky.sun_dir = Vec3::X;
    f.draws[0].model = Mat4::from_translation(Vec3::NEG_Z * 3.);
    let lit = center(&mut r, &f)?;
    f.settings.projection_mode = ProjectionMode::Reference;
    let unlit = center(&mut r, &f)?;
    assert!(lit[0].saturating_sub(unlit[0]) > 40);
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn textureless_geometry_ignores_atlas_cutouts_in_shadow_and_depth_passes() -> Result<()> {
    let (mut r, mut f) = fixture()?;
    let mut atlas = [255u8; 16 * 16 * 4];
    atlas[7] = 0; // Tile one is transparent. Tile zero stays opaque.
    r.set_texture(TextureId::ATLAS, 16, 16, &atlas)?;
    let solid = r.upload_mesh(&quad())?;
    let mut vertices = quad();
    for vertex in &mut vertices {
        vertex.packed_meta |= 1;
    }
    let cutout = r.upload_mesh(&vertices)?;
    f.settings.debug_channel = 1;
    f.settings.shadows = true;
    f.settings.shadow_strength = 1.;
    f.settings.shadow_resolution = 512;
    f.sky.sun_dir = Vec3::new(1., 0., 1.).normalize();
    f.draws
        .push(Draw::new(solid, Vec3::NEG_Z * 4., Layer::Opaque));
    f.draws
        .push(Draw::new(cutout, Vec3::new(3., 0., -1.), Layer::Opaque));
    for indirect in [false, true] {
        f.settings.projection_mode = ProjectionMode::Standard;
        f.settings.shadow_indirect = indirect;
        f.settings.textures = true;
        let clear = center(&mut r, &f)?;
        f.settings.textures = false;
        let shadow = center(&mut r, &f)?;
        assert!(clear[0] < 16 && shadow[0] > 140, "{clear:?} {shadow:?}");
        f.settings.projection_mode = ProjectionMode::Reference;
        assert_eq!(center(&mut r, &f)?, clear);
    }

    // The same receiver must show both halves of a patterned caster.
    // Compare against fully opaque and transparent controls so an entirely
    // missing shadow cannot satisfy the mip on/off comparison.
    f.settings.projection_mode = ProjectionMode::Standard;
    let clear = capture(&mut r, &f)?;
    f.settings.textures = false;
    let solid_shadow = capture(&mut r, &f)?;
    f.settings.textures = true;
    let mut pattern = vec![255; 256 * 256 * 4];
    for y in 0..8 {
        for x in 16..32 {
            pattern[(y * 256 + x) * 4 + 3] = 0;
        }
    }
    r.set_texture(TextureId::ATLAS, 256, 256, &pattern)?;
    let partial = capture(&mut r, &f)?;
    assert!(changed_pixels(&clear, &partial) > 20);
    assert!(changed_pixels(&solid_shadow, &partial) > 20);
    f.settings.atlas_mipmaps = true;
    assert_eq!(changed_pixels(&partial, &capture(&mut r, &f)?), 0);
    f.settings.atlas_mipmaps = false;
    f.settings.textures = false;
    r.set_texture(TextureId::ATLAS, 16, 16, &atlas)?;

    // A closer, visually solid quad should contribute to occlusion. The old
    // textureless prepass discarded its depth based on the hidden atlas.
    f.settings.projection_mode = ProjectionMode::Standard;
    f.settings.shadows = false;
    f.settings.debug_channel = 0;
    f.sky.sun_intensity = 0.;
    f.draws[0].model = Mat4::from_translation(Vec3::NEG_Z * 3.);
    f.draws[1].model = Mat4::from_translation(Vec3::new(1., 0., -2.5));
    let baseline = capture(&mut r, &f)?;
    f.settings.ssao = true;
    f.settings.ssao_radius = 1.2;
    f.settings.ssao_samples = 64;
    let depth = capture(&mut r, &f)?;
    assert!(changed_pixels(&baseline, &depth) > 20);
    f.settings.projection_mode = ProjectionMode::Reference;
    let archived = capture(&mut r, &f)?;
    assert!(changed_pixels(&depth, &archived) > 20);
    Ok(())
}

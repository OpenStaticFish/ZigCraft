//! Local GPU checks, invoked under a timeout with an explicit ICD. These tests
//! remain separate from CPU-only cargo test because they require a Vulkan driver.
use glam::Vec3;
use zc_renderer::*;
use zc_vulkan::{Vulkan, VulkanOptions};

fn options() -> VulkanOptions {
    let _ = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::INFO)
        .try_init();
    VulkanOptions {
        width: 320,
        height: 180,
        skip_present: true,
        validation: true,
        ..Default::default()
    }
}

fn quad() -> Vec<Vertex> {
    [
        [-1., -1.],
        [1., -1.],
        [1., 1.],
        [-1., -1.],
        [1., 1.],
        [-1., 1.],
    ]
    .map(|[x, y]| Vertex {
        pos: [x, y, 0.],
        color: 0xffff_ffff,
        normal: 0,
        uv: [
            if x > 0. { 0x3c00 } else { 0 },
            if y > 0. { 0x3c00 } else { 0 },
        ],
        packed_meta: 0xffff0000,
        blocklight: 0,
    })
    .to_vec()
}

fn pixel(image: &Capture, x: u32, y: u32) -> [u8; 4] {
    let offset = ((image.width * y + x) * 4) as usize;
    image.rgba[offset..offset + 4].try_into().unwrap()
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn terrain_and_ui_readback() -> Result<()> {
    let device = Vulkan::new(None, options())?;
    let mut renderer = Renderer::new(device);
    let id = renderer.upload_mesh(&quad())?;
    let mut frame = Frame {
        capture: true,
        ..Default::default()
    };
    frame
        .draws
        .push(Draw::new(id, Vec3::NEG_Z * 3., Layer::Opaque));
    frame.ui.rect([10., 10., 60., 20.], [1., 0., 0., 1.]);
    renderer.set_texture(TextureId::ATLAS, 16, 16, &[20, 255, 20, 255].repeat(256))?;
    let first = renderer.render(&frame)?.capture.unwrap();
    let [r, g, b, _] = pixel(&first, 160, 90);
    assert!(g > r && g > b, "expected green terrain, got {r},{g},{b}");
    assert_eq!(pixel(&first, 15, 12), [255, 0, 0, 255]);
    assert_ne!(pixel(&first, 90, 10), [0, 0, 0, 255]);
    // The atlas upload is valid, but the second texture violates the
    // Vulkan color LUT layout. Neither binding may be published.
    let replacement = [255, 20, 20, 255].repeat(256);
    assert!(
        renderer
            .update_textures(&[
                TextureUpdate::Rgba(TextureId::ATLAS, [16, 16], &replacement),
                TextureUpdate::Rgba(TextureId::COLOR_LUT, [1, 1], &[255; 4]),
            ])
            .is_err()
    );
    let unchanged = renderer.render(&frame)?.capture.unwrap();
    assert_eq!(pixel(&first, 160, 90), pixel(&unchanged, 160, 90));
    renderer.set_texture(TextureId::ATLAS, 16, 16, &[255, 20, 20, 255].repeat(256))?;
    let second = renderer.render(&frame)?.capture.unwrap();
    let [r, g, b, _] = pixel(&second, 160, 90);
    assert!(r > g && r > b, "expected red terrain, got {r},{g},{b}");
    frame.draws.clear();
    renderer.remove_mesh(id);
    renderer.resize(640, 360)?;
    let third = renderer.render(&frame)?.capture.unwrap();
    assert_eq!((third.width, third.height), (640, 360));
    assert_eq!(pixel(&third, 15, 12), [255, 0, 0, 255]);
    let times = renderer.collect_pending_timings()?;
    if renderer.capabilities().timestamps {
        assert!(!times.is_empty());
    }
    assert_eq!(renderer.backend().validation_errors(), 0);
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn deferred_readbacks_preserve_each_submission_through_slot_reuse_and_resize() -> Result<()> {
    let mut renderer = Renderer::new(Vulkan::new(None, options())?);
    let mut receipts = Vec::new();
    for channel in [0, 1, 2, 0] {
        let mut frame = Frame {
            capture: true,
            defer_capture: true,
            ..Default::default()
        };
        let mut color = [0., 0., 0., 1.];
        color[channel] = 1.;
        frame.ui.rect([10., 10., 60., 20.], color);
        let output = renderer.render(&frame)?;
        assert!(output.capture.is_none());
        let receipt = output.deferred_capture.unwrap();
        assert!(matches!(
            receipt.try_recv(),
            Err(std::sync::mpsc::TryRecvError::Empty)
        ));
        receipts.push((receipt, color.map(|c| (c * 255.) as u8)));
    }
    renderer.resize(256, 156)?;
    for (receipt, expected) in receipts {
        let image = receipt.try_recv().unwrap();
        assert_eq!((image.width, image.height), (320, 180));
        assert_eq!(pixel(&image, 15, 12), expected);
    }
    assert_eq!(renderer.backend().validation_errors(), 0);
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn graph_variants_and_recovery() -> Result<()> {
    let device = Vulkan::new(None, options())?;
    let mut renderer = Renderer::new(device);
    let id = renderer.upload_mesh(&quad())?;
    let mut frame = Frame {
        capture: true,
        settings: Settings {
            shadows: true,
            shadow_resolution: 256,
            indirect: true,
            gpu_culling: true,
            pbr: true,
            taa: true,
            ssao: true,
            bloom: true,
            volumetric: true,
            lpv: true,
            lpv_grid_size: 8,
            lpv_iterations: 2,
            atlas_mipmaps: true,
            ..Default::default()
        },
        ..Default::default()
    };
    renderer.set_texture(TextureId::ATLAS, 64, 64, &[20, 255, 20, 255].repeat(4096))?;
    renderer.set_environment(4, 4, &[[0.2, 0.3, 0.6, 1.]; 16])?;
    frame.lights.push(Light {
        position: Vec3::ZERO,
        color: Vec3::ONE,
        radius: 6.,
        intensity: 1.,
    });
    for (i, layer) in [
        Layer::Opaque,
        Layer::Entity,
        Layer::Cloud,
        Layer::Outline,
        Layer::Water,
        Layer::Hand,
    ]
    .into_iter()
    .enumerate()
    {
        frame.draws.push(Draw::new(
            id,
            Vec3::new(i as f32 * 0.45 - 1., i as f32 * 0.1, -4. + i as f32 * 0.25),
            layer,
        ));
    }
    for i in 0..6 {
        frame.camera.position.x += 0.05;
        if i == 2 {
            frame.settings.msaa_samples = 4;
            frame.settings.resolution_scale = 0.75;
        }
        if i == 4 {
            frame.settings.fxaa = true;
            frame.settings.taa = false;
            frame.settings.lpv = false;
            frame.settings.wireframe = true;
        }
        let out = renderer.render(&frame)?;
        assert!(out.rendered && out.stats.draw_calls >= 8);
        let capture = out.capture.unwrap();
        assert!(capture.rgba.iter().any(|&v| v > 0 && v < 255));
    }
    frame.ui.rect([1., 1., 2., 2.], [1.; 4]);
    frame.ui.batches[0].count = u32::MAX;
    assert!(matches!(
        renderer.render(&frame),
        Err(RenderError::Invalid(_))
    ));
    frame.ui.clear();
    assert!(renderer.render(&frame)?.rendered);
    renderer.wait_idle()?;
    assert_eq!(renderer.backend().validation_errors(), 0);
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn robust_buffer_access2() -> Result<()> {
    let mut gpu = Vulkan::new(None, options())?;
    if !gpu.supports_robustness2() {
        eprintln!("VK_EXT_robustness2 unavailable, retaining regular rendering checks");
        return Ok(());
    }
    gpu.robustness_test()?;
    assert_eq!(gpu.validation_errors(), 0);
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn experimental_mesh_streams_seams_greedy_and_overflow() -> Result<()> {
    use experimental::*;
    let mut gpu = Vulkan::new(None, options())?;
    let mut table = [Material::default(); 256];
    table[1] = Material {
        solid: true,
        top: 5,
        bottom: 6,
        side: 7,
        color: [1., 0.5, 0.],
        ..Default::default()
    };
    table[2] = Material {
        pass: MeshPass::Cutout,
        transparent: true,
        ..table[1]
    };
    table[3] = Material {
        pass: MeshPass::Fluid,
        transparent: true,
        ..table[1]
    };
    let mesh = |gpu: &mut Vulkan, blocks: &[u8; BLOCKS], north| {
        gpu.experimental_mesh(&MeshRequest {
            blocks,
            north,
            south: None,
            east: None,
            west: None,
            materials: &table,
        })
    };
    let mut blocks = [0; BLOCKS];
    blocks[0] = 1;
    blocks[5] = 2;
    blocks[15] = 3;
    let separate = mesh(&mut gpu, &blocks, None)?;
    assert_eq!(
        [
            separate.solid.len(),
            separate.cutout.len(),
            separate.fluid.len()
        ],
        [36; 3]
    );
    let mut north = [0; BLOCKS];
    north[15 * 16] = 1;
    let joined = mesh(&mut gpu, &blocks, Some(&north))?;
    assert_eq!(joined.solid.len(), 30);
    assert_eq!(joined.cutout.len(), 36);

    blocks.fill(0);
    for z in 2..13 {
        blocks[256 * 255 + 16 * z + 3..256 * 255 + 16 * z + 11].fill(1);
    }
    for _ in 0..3 {
        let rectangle = mesh(&mut gpu, &blocks, None)?;
        assert_eq!(rectangle.solid.len(), (2 + 2 * (8 + 11)) * 6);
        for (tile, y) in [(5, 256.), (6, 255.)] {
            let plane = rectangle
                .solid
                .iter()
                .filter(|v| v.packed_meta & 65535 == tile)
                .collect::<Vec<_>>();
            assert_eq!(plane.len(), 6);
            assert!(plane.iter().all(|v| v.pos[1] == y));
            assert!(plane.iter().any(|v| v.pos == [3., y, 2.]));
            assert!(plane.iter().any(|v| v.pos == [11., y, 13.]));
        }
    }
    // More than 65,536 vertices in one stream must discard the entire result.
    for (i, b) in blocks.iter_mut().enumerate() {
        *b = ((i + i / 16 + i / 256) & 1) as u8;
    }
    assert!(matches!(
        mesh(&mut gpu, &blocks, None),
        Err(RenderError::OutOfMemory)
    ));
    blocks.fill(0);
    assert!(mesh(&mut gpu, &blocks, None)?.solid.is_empty());
    assert_eq!(gpu.validation_errors(), 0);
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn experimental_depth_pyramid_matches_reverse_z_reference() -> Result<()> {
    use experimental::*;
    let mut gpu = Vulkan::new(None, options())?;
    for extent in [[1, 1], [1, 17], [9, 1], [37, 19], [320, 180]] {
        let frame = DepthFrame {
            sequence: 4,
            scene_revision: 12,
            extent,
            origin: [0.; 3],
            view_projection: glam::Mat4::IDENTITY.to_cols_array_2d(),
        };
        let data = (0..extent[0] * extent[1])
            .map(|i| ((i * 4141) % 1000) as f32 / 1000.)
            .collect();
        let base = DepthLevel::new(extent, data)?;
        let cpu = DepthPyramid::reference(frame, base.clone())?;
        let gpu = gpu.experimental_depth_pyramid(frame, base)?;
        assert_eq!(gpu.levels(), cpu.levels());
    }
    assert_eq!(gpu.validation_errors(), 0);
    Ok(())
}

#[path = "render/pixels.rs"]
mod pixels;

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn timing_ids_follow_submissions_through_resize_and_skipped_frames() -> Result<()> {
    let mut renderer = Renderer::new(Vulkan::new(None, options())?);
    let mut frame = Frame {
        settings: Settings {
            shadows: false,
            sky: false,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut completed = Vec::new();
    let mut expected = Vec::new();
    for n in 0..10 {
        if n == 3 {
            renderer.resize(0, 0)?;
            let skipped = renderer.render(&frame)?;
            assert!(!skipped.rendered && skipped.stats.gpu.is_none());
            renderer.resize(256, 156)?;
        }
        frame.capture = n % 3 == 0;
        frame.settings.fxaa = n >= 6;
        frame.settings.resolution_scale = if n < 4 { 1. } else { 0.75 };
        let output = renderer.render(&frame)?;
        assert!(output.rendered);
        assert_eq!(output.frame, n + 1);
        if let Some(timing) = output.stats.gpu {
            completed.push(timing);
        }
        expected.push(graph::build(&frame, &[]));
    }
    completed.extend(renderer.collect_pending_timings()?);
    assert!(renderer.collect_pending_timings()?.is_empty());
    if renderer.capabilities().timestamps {
        assert_eq!(completed.len(), expected.len());
        for (index, timing) in completed.iter().enumerate() {
            assert_eq!(timing.frame, index as u64 + 1);
            assert_eq!(timing.gap_ms.is_some(), index != 0);
            assert!(timing.gap_ms.is_none_or(|gap| gap.is_finite() && gap >= 0.));
            assert_eq!(
                timing.passes.iter().map(|&(p, _)| p).collect::<Vec<_>>(),
                expected[index]
            );
            assert!(timing.total_ms.is_finite() && timing.total_ms >= 0.);
            let total: f64 = timing.passes.iter().map(|(_, t)| *t).sum();
            assert!(total <= timing.total_ms + 1.0e-6, "{timing:?}");
        }
    } else {
        assert!(completed.is_empty());
    }
    assert_eq!(renderer.backend().validation_errors(), 0);
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn mesh_budget_reclaims_canceled_uploads_and_waits_for_in_flight_pages() -> Result<()> {
    let vertices = quad();
    let bytes = std::mem::size_of_val(vertices.as_slice()) as u64;
    let mut renderer = Renderer::new(Vulkan::new(
        None,
        VulkanOptions {
            mesh_budget: bytes * 2,
            ..options()
        },
    )?);
    let mut frame = Frame {
        capture: true,
        settings: Settings {
            sky: false,
            shadows: false,
            textures: false,
            ..Default::default()
        },
        ..Default::default()
    };
    let initial = renderer.render(&frame)?.capture.unwrap();
    let canceled = renderer.upload_mesh(&vertices)?;
    let live = renderer.upload_mesh(&vertices)?;
    renderer.remove_mesh(canceled);
    for _ in 0..50 {
        let unused = renderer.upload_mesh(&vertices)?;
        renderer.remove_mesh(unused);
    }
    frame
        .draws
        .push(Draw::new(live, Vec3::NEG_Z * 3., Layer::Opaque));
    let first = renderer.render(&frame)?;
    assert_eq!(first.stats.uploaded_bytes, bytes);
    assert!(first.stats.buffer_count > 0 && first.stats.texture_count > 0);
    assert!(first.stats.shader_count >= 2);
    assert_ne!(
        pixel(&initial, 160, 90),
        pixel(&first.capture.unwrap(), 160, 90)
    );
    let replacement = renderer.upload_mesh(&vertices)?;
    renderer.remove_mesh(live);
    assert!(matches!(
        renderer.upload_mesh(&vertices),
        Err(RenderError::OutOfMemory)
    ));
    assert!(matches!(
        renderer.render(&frame),
        Err(RenderError::StaleMesh(_))
    ));
    frame.draws[0].mesh = replacement;
    let second = renderer.render(&frame)?;
    assert_eq!(second.stats.uploaded_bytes, bytes);
    assert_eq!(second.stats.shader_count, first.stats.shader_count);
    renderer.wait_idle()?;
    renderer.remove_mesh(replacement);
    // Both slices were last referenced by completed submissions.
    assert!(renderer.upload_mesh(&vertices.repeat(2)).is_ok());
    assert_eq!(renderer.backend().validation_errors(), 0);
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn empty_pages_retire_without_changing_live_page_indices() -> Result<()> {
    let vertices = quad();
    let bytes = std::mem::size_of_val(vertices.as_slice()) as u64;
    let page = 16 << 20;
    let mut renderer = Renderer::new(Vulkan::new(
        None,
        VulkanOptions {
            width: 32,
            height: 32,
            mesh_budget: page + bytes,
            ..options()
        },
    )?);
    // Occupy all but a fraction of a quad on page 0, so page 1 contains
    // exactly the visible quad. Only the small mesh will ever be drawn.
    let full = renderer.upload_mesh(&vertices.repeat((page / bytes) as usize))?;
    let live = renderer.upload_mesh(&vertices)?;
    let mut frame = Frame {
        capture: true,
        settings: Settings {
            sky: false,
            shadows: false,
            textures: false,
            indirect: true,
            ..Default::default()
        },
        draws: vec![Draw::new(live, Vec3::NEG_Z * 3., Layer::Opaque)],
        ..Default::default()
    };
    let initial = renderer.render(&frame)?.capture.unwrap();
    renderer.remove_mesh(full);
    frame.capture = false;
    for _ in 0..60 {
        renderer.render(&frame)?;
    }
    let retained = renderer.render(&frame)?.stats.buffer_bytes;
    assert!(retained >= 2 * page); // Mesh page and large transfer buffer.
    for _ in 0..70 {
        renderer.render(&frame)?;
    }
    frame.capture = true;
    let trimmed = renderer.render(&frame)?;
    assert!(trimmed.stats.buffer_bytes < page);
    assert_eq!(trimmed.capture.unwrap().rgba, initial.rgba);
    let reused = renderer.upload_mesh(&vertices)?;
    let still_visible = renderer.render(&frame)?;
    assert!(still_visible.stats.buffer_bytes >= page);
    assert_eq!(still_visible.capture.unwrap().rgba, initial.rgba);
    renderer.remove_mesh(reused);
    renderer.remove_mesh(live);
    renderer.wait_idle()?;
    // The larger contiguous request must release both empty pages even
    // though they have not yet spent another 120 submissions idle.
    let oversized = renderer.upload_mesh(&vertices.repeat((page / bytes) as usize + 1))?;
    renderer.remove_mesh(oversized);
    assert_eq!(renderer.backend().validation_errors(), 0);
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and validation layers"]
fn ui_rejects_private_and_3d_descriptors_and_retries_pending_uploads() -> Result<()> {
    let mut renderer = Renderer::new(Vulkan::new(None, options())?);
    let mut frame = Frame {
        capture: true,
        ..Default::default()
    };
    frame.ui.rect([1., 1., 50., 50.], [1.; 4]);
    let image = TextureId(16);
    renderer.set_texture(image, 1, 1, &[0, 255, 0, 255])?;
    for id in 8..16 {
        frame.ui.batches[0].texture = TextureId(id);
        assert!(matches!(
            renderer.render(&frame),
            Err(RenderError::Invalid(_))
        ));
    }
    for id in [0, 9, 10, 11, 15] {
        renderer.remove_texture(TextureId(id));
        assert!(renderer.set_texture(TextureId(id), 1, 1, &[0; 4]).is_err());
    }
    frame.ui.batches[0].texture = image;
    frame.ui.batches[0].count = u32::MAX;
    assert!(renderer.render(&frame).is_err());
    frame.ui.batches[0].count = 6;
    let output = renderer.render(&frame)?;
    assert_eq!(output.frame, 1);
    assert_eq!(pixel(&output.capture.unwrap(), 25, 25), [0, 255, 0, 255]);
    assert_eq!(renderer.backend().validation_errors(), 0);
    Ok(())
}

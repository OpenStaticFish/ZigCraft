//! Render extraction without a window, a loader or Vulkan.
use glam::{Mat4, Vec3};
use zc_renderer::{
    camera::{self, Bounds, Frustum, View},
    recording::Recorder,
    *,
};

fn renderer() -> Renderer<Recorder> {
    Renderer::new(Recorder {
        size: [1920, 1080],
        ..Default::default()
    })
}

fn point(position: Vec3) -> Vertex {
    Vertex {
        pos: position.to_array(),
        ..Default::default()
    }
}

#[test]
fn tight_mesh_culling_rejects_only_columns_outside_a_common_clip_plane() -> Result<()> {
    // Sweep a 12-chunk disk for the main and mirrored cameras. Classify all
    // eight corners directly in homogeneous clip space, independently of the
    // plane extraction and the center/extent test used in the renderer.
    let mut visible = 0;
    let mut rejected = 0;
    for azimuth in 0..16 {
        let (sin, cos) = (azimuth as f32 * std::f32::consts::TAU / 16.).sin_cos();
        for slope in [-0.8, 0., 0.35] {
            let camera = Camera {
                position: Vec3::new(-1024.5, 82., 8192.25),
                forward: Vec3::new(cos, slope, sin).normalize(),
                ..Default::default()
            };
            let view = View::new(camera, 16. / 9., 64.)?;
            for projection in [view.view_proj, view.reflection] {
                let frustum = Frustum::new(projection);
                for x in -12..=12 {
                    for z in -12..=12 {
                        if x * x + z * z > 144 {
                            continue;
                        }
                        let base = Vec3::new((-1040 + x * 16) as f32, 0., (8192 + z * 16) as f32);
                        let top = (64 + (x * x + z * z) % 30) as f32;
                        let bounds = Bounds::from_vertices(&[
                            point(Vec3::ZERO),
                            point(Vec3::new(16., top, 16.)),
                        ])?
                        .transform(Mat4::from_translation(base), camera.position);
                        if frustum.intersects(bounds) {
                            visible += 1;
                            continue;
                        }
                        rejected += 1;
                        let mut outside = [true; 6];
                        for corner in 0..8 {
                            let p = base - camera.position
                                + Vec3::new(
                                    if corner & 1 == 0 { 0. } else { 16. },
                                    if corner & 2 == 0 { 0. } else { top },
                                    if corner & 4 == 0 { 0. } else { 16. },
                                );
                            let c = projection * p.extend(1.);
                            for (all, distance) in outside.iter_mut().zip([
                                c.x + c.w,
                                c.w - c.x,
                                c.y + c.w,
                                c.w - c.y,
                                c.z,
                                c.w - c.z,
                            ]) {
                                *all &= distance < 0.;
                            }
                        }
                        assert!(
                            outside.contains(&true),
                            "culled a possible receiver at {base}"
                        );
                    }
                }
            }
        }
    }
    assert!(visible > 0 && rejected > 0);
    Ok(())
}

#[test]
fn reverse_z_reconstructs_view_distance_for_the_water_shader() -> Result<()> {
    for near in [0.03, 0.5] {
        let camera = Camera {
            near,
            ..Default::default()
        };
        let view = View::new(camera, 1.5, 64.)?;
        let project = |distance| view.view_proj.project_point3(Vec3::NEG_Z * distance).z;
        assert!((project(near) - 1.).abs() < 1.0e-6);
        assert!(project(camera.far).abs() < 1.0e-6);
        for distance in [1., 2., 8., 12., 700.] {
            let depth = project(distance);
            let restored = near * camera.far / (near + depth * (camera.far - near));
            assert!((distance - restored).abs() < distance * 2.0e-6);
        }
    }
    Ok(())
}

#[test]
fn mirrored_view_preserves_surface_hits_and_uses_a_single_y_flip() -> Result<()> {
    let camera = Camera {
        position: Vec3::new(-32., 66., 18.),
        ..Default::default()
    };
    let view = View::new(camera, 1.5, 64.)?;
    let surface = Vec3::new(0.5, -2., -6.);
    let above = surface + Vec3::Y;
    let below = surface - Vec3::Y;
    assert!(
        view.reflection
            .project_point3(surface)
            .abs_diff_eq(view.view_proj.project_point3(surface), 1.0e-6)
    );
    assert!(
        view.reflection
            .project_point3(above)
            .abs_diff_eq(view.view_proj.project_point3(below), 1.0e-6)
    );
    let bounds = Bounds {
        center: surface,
        half: Vec3::new(0.6, 0., 1.),
    };
    let rect = camera::project_water(view.view_proj, bounds, ProjectionMode::Standard);
    let old = camera::project_water(view.view_proj, bounds, ProjectionMode::Reference);
    assert!(rect.min[1] > 0.5 && old.max[1] < 0.5);
    assert!((old.min[1] - (1. - rect.max[1])).abs() < 1.0e-6);
    assert_eq!(
        camera::project_water(
            view.view_proj,
            Bounds {
                center: Vec3::ZERO,
                half: Vec3::ONE
            },
            ProjectionMode::Standard
        ),
        UvRect::FULL
    );
    let [x, y, w, h] = rect.scissor([960, 540]);
    assert!(x + w <= 960 && y + h <= 540);
    assert!((x as f32) < (rect.min[0] - 0.004) * 960.);
    assert!(((y + h) as f32) > (rect.max[1] + 0.004) * 540.);
    Ok(())
}

#[test]
fn every_standard_cascade_contains_receivers_in_front_of_the_camera() -> Result<()> {
    let settings = Settings::default();
    assert_eq!(settings.projection_mode, ProjectionMode::Standard);
    for forward in [Vec3::X, Vec3::NEG_X, Vec3::Z, Vec3::new(1., -0.2, 1.)] {
        for position in [
            Vec3::new(10., 66., 32.),
            Vec3::new(-1_000_000., 64., 2_000_000.),
        ] {
            let camera = Camera {
                position,
                forward,
                ..Default::default()
            };
            let view = View::new(camera, 16. / 9., 64.)?;
            let sun = Vec3::Y;
            let shadows = camera::cascades(&view, camera, &settings, sun);
            let casters =
                camera::caster_bounds(&view, &shadows, sun, settings.shadow_caster_distance);
            for (i, bounds) in casters.iter().enumerate() {
                let clip = Mat4::from_cols_array_2d(&shadows.matrices[i]);
                let far = shadows.splits[i];
                let last = if i == 0 { 0.1 } else { shadows.splits[i - 1] };
                assert!(far > last && shadows.overlap[i] <= last);
                assert!(shadows.texel_size[i] > 0. && shadows.depth_span[i] > 0.);
                for d in [shadows.overlap[i], far] {
                    for x in [-1., 1.] {
                        for y in [-1., 1.] {
                            let edge = view.right * x * view.aspect + view.up * y;
                            let receiver = (view.forward + edge * (camera.fov_y * 0.5).tan()) * d;
                            let light = clip.project_point3(receiver);
                            assert!(
                                light.x.abs() <= 1.002
                                    && light.y.abs() <= 1.002
                                    && (0.0..=1.).contains(&light.z),
                                "{light:?}"
                            );
                            let caster = receiver + sun * settings.shadow_caster_distance;
                            assert!(bounds.overlaps(Bounds {
                                center: caster,
                                half: Vec3::splat(0.001)
                            }));
                            assert!(clip.project_point3(caster).z > light.z);
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

#[test]
fn archived_projection_is_opt_in_and_differs_from_the_standard_side_view() -> Result<()> {
    let camera = Camera {
        position: Vec3::new(10., 66., 32.),
        forward: Vec3::X,
        ..Default::default()
    };
    let view = View::new(camera, 16. / 9., 64.)?;
    let mut settings = Settings::default();
    let standard = camera::cascades(&view, camera, &settings, Vec3::Y);
    settings.projection_mode = ProjectionMode::Reference;
    let legacy = camera::cascades(&view, camera, &settings, Vec3::Y);
    assert_eq!(standard.splits, legacy.splits);
    let center = Vec3::X * standard.splits[1];
    let contains = |shadows: Shadows| {
        Frustum::new(Mat4::from_cols_array_2d(&shadows.matrices[1])).intersects(Bounds {
            center,
            half: Vec3::splat(0.05),
        })
    };
    assert!(contains(standard));
    assert!(!contains(legacy));
    Ok(())
}

#[test]
fn changing_cloud_coverage_never_adds_opaque_casters() -> Result<()> {
    let mut r = renderer();
    let mesh = r.upload_mesh(&[point(Vec3::splat(-1.)), point(Vec3::ONE)])?;
    let mut f = Frame::default();
    f.settings.shadows = true;
    f.settings.clouds = true;
    for layer in [Layer::Cloud, Layer::Opaque] {
        f.draws.push(Draw::new(mesh, Vec3::NEG_Z * 10., layer));
    }
    for coverage in [0.01, 0.45, 1.] {
        f.draws[0].tint.x = coverage;
        r.render(&f)?;
        let lists = &r.backend().casters;
        assert!(lists.iter().any(|list| list.contains(&1)));
        assert!(lists.iter().all(|list| !list.contains(&0)));
    }
    Ok(())
}

#[test]
fn frame_counts_unique_visible_chunk_origins_and_rejects_stale_handles() -> Result<()> {
    let mut renderer = renderer();
    let mesh = renderer.upload_mesh(&[point(Vec3::splat(-1.)), point(Vec3::ONE)])?;
    let mut frame = Frame::default();
    for (origin, layer) in [
        (Vec3::NEG_Z * 10., Layer::Opaque),
        (Vec3::NEG_Z * 10., Layer::Water),
        (Vec3::NEG_Z * 30., Layer::Opaque),
        (Vec3::NEG_Z * 20., Layer::Cloud),
        (Vec3::Z * 4., Layer::Opaque),
    ] {
        frame.draws.push(Draw::new(mesh, origin, layer));
    }
    let out = renderer.render(&frame)?;
    assert_eq!(out.stats.chunks_total, 3);
    assert_eq!(out.stats.chunks_visible, 2);
    assert_eq!(out.stats.terrain_vertices, 6);
    assert_eq!(renderer.backend().visible, [0, 1, 2, 3]);
    assert!(renderer.backend().passes.contains(&Pass::Reflection));
    assert_eq!(
        renderer.backend().scene.water_projection,
        [0.03, 10000., 1., 0.]
    );
    frame.settings.water = false;
    frame.settings.clouds = false;
    assert_eq!(renderer.render(&frame)?.stats.terrain_vertices, 4);
    assert_eq!(renderer.backend().visible, [0, 2]);
    assert!(!renderer.backend().passes.contains(&Pass::Reflection));
    renderer.remove_mesh(mesh);
    let replacement = renderer.upload_mesh(&[point(Vec3::ZERO)])?;
    assert_ne!(mesh, replacement);
    assert!(matches!(renderer.render(&frame),Err(RenderError::StaleMesh(id)) if id==mesh));
    Ok(())
}

#[test]
fn water_mirror_requires_a_current_mirrored_draw_above_the_surface() -> Result<()> {
    let mut r = renderer();
    let mesh = r.upload_mesh(&[point(-Vec3::ONE), point(Vec3::ONE)])?;
    let mut f = Frame::default();
    f.camera.position.y = 67.;
    let origin = Vec3::new(0., 65., -10.);
    f.draws.push(Draw::new(mesh, origin, Layer::Water));
    f.draws.push(Draw::new(mesh, origin, Layer::Opaque));
    r.render(&f)?;
    assert_eq!(r.backend().scene.water_projection, [0.03, 10000., 1., 2.]);

    f.settings.reflections = false;
    r.render(&f)?;
    assert!(!r.backend().passes.contains(&Pass::Reflection));
    assert_eq!(r.backend().scene.water_projection, [0.03, 10000., 1., 0.]);

    f.settings.reflections = true;
    f.settings.projection_mode = ProjectionMode::Reference;
    r.render(&f)?;
    assert_eq!(r.backend().scene.water_projection, [0.03, 10000., 0., 0.]);

    f.settings.projection_mode = ProjectionMode::Standard;
    f.camera.position.y = 64.9;
    r.render(&f)?;
    assert_eq!(r.backend().scene.water_projection[3], 0.);
    f.camera.position.y = 67.;
    f.draws.pop();
    r.render(&f)?;
    assert!(r.backend().passes.contains(&Pass::Reflection));
    assert_eq!(r.backend().scene.water_projection[3], 0.);
    Ok(())
}

#[test]
fn temporal_history_survives_skips_and_resets_on_discontinuity() -> Result<()> {
    let mut renderer = renderer();
    let mut frame = Frame::default();
    frame.settings.taa = true;
    frame.settings.fxaa = true;
    renderer.render(&frame)?;
    assert!(renderer.backend().history_reset);
    assert!(!renderer.backend().passes.contains(&Pass::Fxaa));
    let first = renderer.backend().scene.view_proj;
    frame.camera.position.x = 3.;
    renderer.backend_mut().skip_next = true;
    assert!(!renderer.render(&frame)?.rendered);
    frame.camera.position.x = 5.;
    renderer.render(&frame)?;
    assert!(!renderer.backend().history_reset);
    let prev = Mat4::from_cols_array_2d(&first) * Mat4::from_translation(frame.camera.position);
    assert_eq!(
        renderer.backend().scene.view_proj_prev,
        prev.to_cols_array_2d()
    );
    let mut second = View::new(frame.camera, 16. / 9., 64.)?;
    second.jitter(1, renderer.extent());
    assert_eq!(
        renderer.backend().scene.view_proj,
        second.view_proj.to_cols_array_2d()
    );
    frame.settings.resolution_scale = 0.5;
    renderer.render(&frame)?;
    assert!(renderer.backend().history_reset);
    let mut scaled = View::new(frame.camera, 16. / 9., 64.)?;
    scaled.jitter(0, [960, 540]);
    assert_eq!(
        renderer.backend().scene.view_proj,
        scaled.view_proj.to_cols_array_2d()
    );
    frame.camera.forward = Vec3::Z;
    renderer.render(&frame)?;
    assert!(renderer.backend().history_reset);
    renderer.render(&frame)?;
    assert!(!renderer.backend().history_reset);
    frame.camera.fov_y *= 0.75;
    renderer.render(&frame)?;
    assert!(renderer.backend().history_reset);
    frame.settings.projection_mode = ProjectionMode::Reference;
    renderer.render(&frame)?;
    assert!(renderer.backend().history_reset);
    frame.camera.position.x += 80.;
    renderer.render(&frame)?;
    assert!(renderer.backend().history_reset);
    renderer.resize(0, 0)?;
    assert!(!renderer.render(&frame)?.rendered);
    renderer.resize(1920, 1080)?;
    renderer.render(&frame)?;
    assert!(renderer.backend().history_reset);
    Ok(())
}

#[test]
fn invalid_camera_and_mesh_inputs_never_reach_the_backend() {
    let mut r = renderer();
    assert!(r.upload_mesh(&[]).is_err());
    assert!(r.upload_mesh(&[point(Vec3::NAN)]).is_err());
    let mut frame = Frame::default();
    for dir in [Vec3::ZERO, Vec3::Y, Vec3::NAN] {
        frame.camera.forward = dir;
        assert!(r.render(&frame).is_err());
    }
    assert_eq!(r.backend().frames, 0);
    assert_eq!(
        lpv_origin(Vec3::new(-0.1, 0., 0.5), 8, 2.),
        Vec3::new(-10., -8., -8.)
    );
}

#[test]
fn csm_controls_adjust_only_the_requested_fit_and_guard_invalid_inputs() -> Result<()> {
    let camera = Camera::default();
    let view = View::new(camera, 16. / 9., 64.)?;
    let sun = Vec3::new(0.5, 1., 0.).normalize();
    for projection_mode in [ProjectionMode::Standard, ProjectionMode::Reference] {
        let mut settings = Settings {
            projection_mode,
            ..Default::default()
        };
        let default = camera::cascades(&view, camera, &settings, sun);
        settings.csm_split_lambda = f32::NAN;
        settings.csm_overlap = f32::NEG_INFINITY;
        settings.csm_max_caster_reach = f32::INFINITY;
        let fallback = camera::cascades(&view, camera, &settings, sun);
        assert_eq!(fallback.matrices, default.matrices);
        settings.csm_split_lambda = -1.;
        settings.csm_overlap = -1.;
        settings.csm_max_caster_reach = -20.;
        let uniform = camera::cascades(&view, camera, &settings, sun);
        for i in 0..4 {
            let split = 0.1 + (settings.shadow_distance - 0.1) * (i + 1) as f32 / 4.;
            assert!((uniform.splits[i] - split).abs() < 1.0e-5);
            if i > 0 {
                assert_eq!(uniform.overlap[i], uniform.splits[i - 1]);
            }
        }
        settings.csm_max_caster_reach = 1.0e6;
        let extended = camera::cascades(&view, camera, &settings, sun);
        assert_eq!(uniform.splits, extended.splits);
        for i in 0..4 {
            let delta = extended.depth_span[i] - uniform.depth_span[i];
            assert!((delta - 4096.).abs() < 0.001);
        }
        settings.csm_split_lambda = 2.;
        settings.csm_overlap = 1.;
        let logarithmic = camera::cascades(&view, camera, &settings, sun);
        assert!(logarithmic.splits[0] < default.splits[0]);
        // For strictly logarithmic splits a quarter of the last interval
        // reaches behind the near plane. The receiver still starts at 10 cm.
        assert_eq!(logarithmic.overlap[3], 0.1);
        settings.csm_split_lambda = 0.;
        let bounded = camera::cascades(&view, camera, &settings, sun);
        let start = bounded.splits[2];
        let overlap = (bounded.splits[3] - start) * 0.25;
        assert!((bounded.overlap[3] - (start - overlap)).abs() < 1.0e-5);
    }
    Ok(())
}

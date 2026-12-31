//! CPU shadow probe. Project a receiver using the same origin, split
//! selection, filter margin and fallback order as terrain.frag.
use super::{SHADOW_NEAR, View, cascades};
use crate::{Camera, Result, Settings, Shadows};
use glam::{Mat4, Vec2, Vec3};

#[derive(Clone, Copy, Debug)]
pub struct ShadowProbe {
    pub view_depth: f32,
    pub preferred: usize,
    pub cascade: usize,
    pub split_range: [f32; 2],
    pub uvz: Vec3,
    pub in_bounds: bool,
    pub texel: Vec2,
    pub world_per_texel: f32,
    pub translation: Vec3,
}

/// The input is camera-relative to preserve sub-block detail far from spawn.
/// Cascades are fitted to the unjittered frustum, independent of TAA history.
pub fn shadow_probe(
    camera: Camera,
    aspect: f32,
    settings: &Settings,
    sun_dir: Vec3,
    relative: Vec3,
) -> Result<ShadowProbe> {
    let view = View::new(camera, aspect, settings.water_level)?;
    let sun = sun_dir.try_normalize().unwrap_or(Vec3::Y);
    let shadows = cascades(&view, camera, settings, sun);
    let depth = view.forward.dot(relative).max(0.);
    Ok(lookup(
        &shadows,
        settings.shadow_pcf_samples,
        depth,
        relative,
    ))
}

fn lookup(shadows: &Shadows, samples: u8, depth: f32, relative: Vec3) -> ShadowProbe {
    let preferred = shadows.splits[..3].partition_point(|&end| depth >= end);
    let kernel = match samples {
        0..=1 => 0.5,
        2..=4 => 2.,
        5..=9 => 2.5,
        _ => 3.,
    };
    let margin = shadows.params[1] * kernel;
    let project = |index: usize| {
        let matrix = Mat4::from_cols_array_2d(&shadows.matrices[index]);
        let ndc = matrix.project_point3(relative);
        let uv = ndc.truncate() * 0.5 + Vec2::splat(0.5);
        let in_bounds = uv.cmpge(Vec2::splat(margin)).all()
            && uv.cmple(Vec2::splat(1. - margin)).all()
            && (0.0..=1.0).contains(&ndc.z);
        ShadowProbe {
            view_depth: depth,
            preferred,
            cascade: index,
            split_range: [
                if index == 0 {
                    SHADOW_NEAR
                } else {
                    shadows.splits[index - 1]
                },
                shadows.splits[index],
            ],
            uvz: uv.extend(ndc.z),
            in_bounds,
            texel: uv / shadows.params[1],
            world_per_texel: shadows.texel_size[index],
            translation: matrix.w_axis.truncate(),
        }
    };
    (preferred..4)
        .chain((0..preferred).rev())
        .map(project)
        .find(|p| p.in_bounds)
        .unwrap_or_else(|| project(preferred))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_edges_filter_margin_and_cascade_fallback_match_the_shader() {
        let mut shadows = Shadows {
            matrices: [Mat4::IDENTITY.to_cols_array_2d(); 4],
            splits: [5., 10., 15., 20.],
            params: [0., 1. / 1024., 0., 0.],
            texel_size: [0.1, 0.2, 0.3, 0.4],
            ..Shadows::default()
        };
        let point = Vec3::Z * 0.45;
        let split = lookup(&shadows, 1, 5., point);
        assert_eq!((split.preferred, split.cascade), (1, 1));
        assert_eq!(split.split_range, [5., 10.]);
        assert_eq!(split.texel, Vec2::splat(512.));
        assert_eq!(split.uvz, Vec3::new(0.5, 0.5, 0.45));
        let edge = Mat4::from_translation(Vec3::X * (1. - 2. / 1024.)).to_cols_array_2d();
        shadows.matrices[1] = edge;
        assert_eq!(lookup(&shadows, 1, 5., point).cascade, 1);
        assert_eq!(lookup(&shadows, 4, 5., point).cascade, 2);
        // The tap center fits at 1.75 texels, but its linear footprint does not.
        shadows.matrices[1] =
            Mat4::from_translation(Vec3::X * (1. - 3.5 / 1024.)).to_cols_array_2d();
        assert_eq!(lookup(&shadows, 4, 5., point).cascade, 2);
        shadows.matrices[2..].fill(edge);
        assert_eq!(lookup(&shadows, 4, 5., point).cascade, 0);
        let outside = lookup(&shadows, 4, 5., Vec3::Z * 1.05);
        assert_eq!(outside.cascade, 1);
        assert!(!outside.in_bounds);
    }

    #[test]
    fn nearby_receiver_is_covered_far_from_spawn() -> Result<()> {
        let camera = Camera {
            position: Vec3::new(-430_540., 80., 614_110.),
            forward: -Vec3::Z,
            ..Camera::default()
        };
        let sample = shadow_probe(
            camera,
            16. / 9.,
            &Settings::default(),
            Vec3::Y,
            -Vec3::Z * 4.,
        )?;
        assert_eq!(sample.view_depth, 4.);
        assert_eq!(sample.cascade, 0);
        assert!(sample.in_bounds && sample.world_per_texel > 0.);
        Ok(())
    }
}

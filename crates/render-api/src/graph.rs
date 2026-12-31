//! Pass order is stable and intentional. Resources with optional producers use
//! a cleared fallback when the corresponding pass is absent.
use crate::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Resource {
    Indirect,
    Radiance,
    Shadows,
    Geometry,
    Occlusion,
    Reflection,
    WaterExitDepth,
    CloudLayer,
    Scene,
    History,
    Temporal,
    Bloom,
    Display,
    Capture,
}

pub struct Requirements {
    pub reads: &'static [Resource],
    pub writes: &'static [Resource],
}

pub fn requirements(pass: Pass) -> Requirements {
    use Resource::*;
    let (reads, writes): (&[_], &[_]) = match pass {
        Pass::Culling => (&[], &[Indirect]),
        Pass::Lpv => (&[], &[Radiance]),
        Pass::Shadow(_) => (&[], &[Shadows]),
        Pass::Geometry => (&[Indirect], &[Geometry]),
        Pass::Ssao => (&[Geometry], &[Occlusion]),
        Pass::Reflection => (&[Radiance, Shadows, Occlusion], &[Reflection]),
        Pass::WaterExit => (&[], &[WaterExitDepth]),
        Pass::Sky => (&[Shadows, WaterExitDepth], &[Scene]),
        Pass::CloudLayer => (&[Scene], &[CloudLayer]),
        Pass::Cloud | Pass::CloudBehindWater => (&[Scene, CloudLayer], &[Scene]),
        Pass::Opaque | Pass::Entity => (
            &[Indirect, Shadows, Radiance, Occlusion, WaterExitDepth],
            &[Scene],
        ),
        Pass::Water => (
            &[Geometry, Reflection, WaterExitDepth, Scene, Shadows],
            &[Scene],
        ),
        Pass::Outline | Pass::Hand => (&[Scene], &[Scene]),
        Pass::Taa => (&[Scene, Geometry, History], &[Temporal]),
        Pass::Bloom => (&[Scene, Temporal], &[Bloom]),
        Pass::Compose => (&[Scene, Temporal, Bloom], &[Display]),
        Pass::Fxaa | Pass::Ui => (&[Display], &[Display]),
        Pass::Readback => (&[Display], &[Capture]),
    };
    Requirements { reads, writes }
}

pub fn validate(passes: &[Pass]) -> Result<()> {
    use Resource::*;
    let mut available = [false; Capture as usize + 1];
    let mut produced = available;
    for &pass in passes {
        for &resource in requirements(pass).writes {
            produced[resource as usize] = true;
        }
    }
    available[History as usize] = true;
    available[Scene as usize] = true;
    // Water can use neutral depth in comparison and debug modes. Temporal
    // reprojection and ambient occlusion require a real geometry pass.
    available[Geometry as usize] =
        !produced[Geometry as usize] && !passes.iter().any(|p| matches!(p, Pass::Taa | Pass::Ssao));
    for optional in [
        Indirect,
        Radiance,
        Shadows,
        Occlusion,
        Reflection,
        WaterExitDepth,
        Bloom,
        Temporal,
    ] {
        available[optional as usize] = !produced[optional as usize];
    }
    for &pass in passes {
        let r = requirements(pass);
        if r.reads
            .iter()
            .any(|&resource| !available[resource as usize])
        {
            return Err(RenderError::Invalid("render graph read before write"));
        }
        for &resource in r.writes {
            available[resource as usize] = true;
        }
    }
    Ok(())
}

/// Both extraction and the backend consume this schedule. Checking an
/// untrusted stream uses the same rules without building a second vector.
pub fn schedule(frame: &Frame, visible: &[usize]) -> impl Iterator<Item = Pass> + use<> {
    let s = frame.settings;
    let mut layers = [false; Layer::Hand as usize + 1];
    for &index in visible {
        layers[frame.draws[index].layer as usize] = true;
    }
    let has = |layer: Layer| layers[layer as usize];
    let water = s.water && has(Layer::Water);
    let clouds = s.clouds && has(Layer::Cloud);
    let shadows = s.needs_shadow_maps();
    let geometry = s.ssao_active() || s.taa_active() || (water && s.water_uses_depth());
    let ui = s.shadow_map_preview.is_some() || !frame.ui.batches.is_empty();
    [
        (s.gpu_culling && s.indirect && has(Layer::Opaque)).then_some(Pass::Culling),
        s.lpv.then_some(Pass::Lpv),
        shadows.then_some(Pass::Shadow(0)),
        shadows.then_some(Pass::Shadow(1)),
        shadows.then_some(Pass::Shadow(2)),
        shadows.then_some(Pass::Shadow(3)),
        geometry.then_some(Pass::Geometry),
        s.ssao_active().then_some(Pass::Ssao),
        (water && s.reflections).then_some(Pass::Reflection),
        // A dry eye can still see both the top and exposed side of a pool.
        water.then_some(Pass::WaterExit),
        s.sky.then_some(Pass::Sky),
        // Also establishes a clear for a frame with only UI.
        Some(Pass::Opaque),
        has(Layer::Entity).then_some(Pass::Entity),
        clouds.then_some(Pass::CloudLayer),
        (water && clouds).then_some(Pass::CloudBehindWater),
        water.then_some(Pass::Water),
        clouds.then_some(Pass::Cloud),
        has(Layer::Outline).then_some(Pass::Outline),
        has(Layer::Hand).then_some(Pass::Hand),
        s.taa_active().then_some(Pass::Taa),
        s.bloom.then_some(Pass::Bloom),
        Some(Pass::Compose),
        (s.fxaa && !s.taa_active()).then_some(Pass::Fxaa),
        ui.then_some(Pass::Ui),
        frame.capture.then_some(Pass::Readback),
    ]
    .into_iter()
    .flatten()
}

pub fn build(frame: &Frame, visible: &[usize]) -> Vec<Pass> {
    let passes: Vec<_> = schedule(frame, visible).collect();
    debug_assert!(validate(&passes).is_ok());
    passes
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;

    #[test]
    fn disabled_clouds_cannot_be_scheduled_by_visible_indices() {
        let mut frame = Frame::default();
        frame.settings.water = true;
        frame.settings.clouds = false;
        frame.settings.msaa_samples = 4;
        for layer in [Layer::Water, Layer::Cloud] {
            frame.draws.push(Draw::new(MeshId(1), Vec3::NEG_Z, layer));
        }
        let water_only = build(&frame, &[0]);
        assert!(water_only.contains(&Pass::Water));
        assert!(water_only.contains(&Pass::WaterExit));
        assert_eq!(build(&frame, &[0, 1]), water_only);
        frame.settings.clouds = true;
        assert!(build(&frame, &[0, 1]).contains(&Pass::CloudBehindWater));
    }

    #[test]
    fn optional_fallbacks_do_not_hide_out_of_order_producers() {
        assert!(validate(&[Pass::Opaque, Pass::Compose]).is_ok());
        for composite in [Pass::Cloud, Pass::CloudBehindWater] {
            assert!(validate(&[Pass::Opaque, composite]).is_err());
            assert!(validate(&[Pass::Opaque, Pass::CloudLayer, composite]).is_ok());
        }
        for passes in [
            [Pass::Ssao, Pass::Geometry],
            [Pass::Opaque, Pass::Culling],
            [Pass::Opaque, Pass::WaterExit],
            [Pass::Sky, Pass::WaterExit],
            [Pass::Water, Pass::WaterExit],
            [Pass::Compose, Pass::Bloom],
            [Pass::Ui, Pass::Compose],
            [Pass::Taa, Pass::Compose],
            [Pass::Readback, Pass::Compose],
        ] {
            assert!(validate(&passes).is_err(), "{passes:?}");
        }
    }

    #[test]
    fn prepass_dependencies_and_temporal_exclusion_hold_for_every_effect_combination() {
        let mut frame = Frame::default();
        for layer in [
            Layer::Opaque,
            Layer::Water,
            Layer::Cloud,
            Layer::Entity,
            Layer::Outline,
            Layer::Hand,
        ] {
            frame.draws.push(Draw::new(MeshId(1), Vec3::NEG_Z, layer));
        }
        frame.ui.rect([0., 0., 1., 1.], [1.; 4]);
        frame.capture = true;
        frame.camera_water[0] = [-1., 1.];
        for mask in 0..1024 {
            let flag = |bit: usize| mask & (1 << bit) != 0;
            let s = Settings {
                geometry_prepass: flag(0),
                ssao: flag(1),
                taa: flag(2),
                water: flag(3),
                reflections: flag(4),
                shadows: flag(5),
                bloom: flag(6),
                lpv: flag(7),
                indirect: flag(8),
                gpu_culling: flag(9),
                fxaa: true,
                ..Default::default()
            };
            frame.settings = s;
            let passes = build(&frame, &[0, 1, 2, 3, 4, 5]);
            assert!(validate(&passes).is_ok(), "{passes:?}");
            assert_eq!(
                passes.contains(&Pass::Geometry),
                s.geometry_prepass && (s.taa || s.ssao || s.water)
            );
            assert_eq!(passes.contains(&Pass::Culling), s.indirect && s.gpu_culling);
            assert_eq!(passes.contains(&Pass::Reflection), s.water && s.reflections);
            assert_eq!(passes.contains(&Pass::WaterExit), s.water);
            assert!(passes.len() <= 24);
            let cascades = [
                Pass::Shadow(0),
                Pass::Shadow(1),
                Pass::Shadow(2),
                Pass::Shadow(3),
            ];
            // The backend transitions all layers together, before the first
            // cascade and immediately after the last one.
            assert_eq!(
                passes.windows(4).any(|v| v == cascades),
                s.needs_shadow_maps()
            );
            assert_eq!(
                passes
                    .iter()
                    .filter(|p| matches!(p, Pass::Shadow(_)))
                    .count(),
                if s.needs_shadow_maps() { 4 } else { 0 }
            );
            assert_ne!(passes.contains(&Pass::Taa), passes.contains(&Pass::Fxaa));
            assert_eq!(passes.last(), Some(&Pass::Readback));
        }
    }
}

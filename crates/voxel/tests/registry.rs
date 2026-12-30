//! Original registry at 6346dc24. Block rows contain ID, name, solid,
//! transparent, tintable and fluid flags, pass, shape, attachment, RGB light,
//! raw f32 RGB bits and three texture names. Biome rows contain ID, name,
//! surface and filler. Keep expected values independent of the Rust registry.
use zc_voxel::{Biome, BlockId, Face, RenderPass, RenderShape};

#[test]
fn original_block_and_biome_metadata() {
    let mut rows = include_str!("registry.txt").lines();
    for id in BlockId::ALL {
        let def = id.def();
        let pass = match def.render_pass {
            RenderPass::Solid => "solid",
            RenderPass::Cutout => "cutout",
            RenderPass::Fluid => "fluid",
            RenderPass::Translucent => "translucent",
        };
        let shape = match def.render_shape {
            RenderShape::Cube => "cube",
            RenderShape::Cross => "cross",
            RenderShape::FlatQuad => "flat_quad",
            RenderShape::TallCross => "tall_cross",
            RenderShape::WallAttached => "wall_attached",
            RenderShape::Slab => "slab",
            RenderShape::Stairs => "stairs",
        };
        let attachment = match def.default_attachment() {
            Some(Face::North) => "north",
            None => "-",
            other => panic!("unexpected legacy attachment {other:?}"),
        };
        let [r, g, b] = def.default_color.map(f32::to_bits);
        let [lr, lg, lb] = def.light_emission;
        let row = format!(
            "{} {} {}{}{}{} {pass} {shape} {attachment} {lr:x}{lg:x}{lb:x} {r:x} {g:x} {b:x} {} {} {}",
            id.raw(),
            def.name,
            u8::from(def.is_solid),
            u8::from(def.is_transparent),
            u8::from(def.is_tintable),
            u8::from(def.is_fluid),
            def.texture_top,
            def.texture_bottom,
            def.texture_side
        );
        assert_eq!(row, rows.next().unwrap());
        assert_eq!(def.light_emission_level(), lr.max(lg).max(lb));
        for (face, shade) in Face::ALL.into_iter().zip([1., 0.5, 0.8, 0.8, 0.7, 0.7]) {
            assert_eq!(def.face_color(face), def.default_color.map(|f| f * shade));
        }
    }
    for b in Biome::ALL {
        let row = format!(
            "{} {} {} {}",
            b as u8,
            b.name(),
            b.surface_block().raw(),
            b.filler_block().raw()
        );
        assert_eq!(row, rows.next().unwrap());
    }
    assert_eq!(rows.next(), None);
}

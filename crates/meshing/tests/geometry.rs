use zc_meshing::{Mesh, Neighbors, Tiles, Vertex};
use zc_voxel::{Biome, BlockId as B, Chunk, ChunkPos, PackedLight};

const TILES: Tiles = [[5, 6, 7]; 256];

#[test]
fn tall_sections_keep_signed_geometry_and_hide_internal_faces() {
    let mut c = Chunk::with_bounds(ChunkPos::new(-1, 0), zc_voxel::WorldBounds::Tall);
    c.blocks.fill(B::STONE);
    let mesh = Mesh::build(&c, Neighbors::default(), &TILES);
    assert_eq!(mesh.solid.len(), (4 * 24 + 2) * 6);
    for y in [-64., 320.] {
        assert!(mesh.solid.iter().any(|v| v.pos[1] == y));
    }
    c.set_block(1, 383, 1, B::WATER);
    c.set_block(1, 0, 1, B::STONE_STAIRS);
    let partial = Mesh::rebuild(&c, Neighbors::default(), &TILES, Some(&mesh), 1 | (1 << 23));
    let full = Mesh::build(&c, Neighbors::default(), &TILES);
    assert_eq!(partial.solid, full.solid);
    assert_eq!(partial.fluid, full.fluid);
    assert_eq!(partial.fluid_bounds().unwrap().1[1], 320.);
}

fn make(block: B, y: usize) -> Mesh {
    let mut chunk = Chunk::new(ChunkPos::default());
    chunk.set_block(1, y, 1, block);
    Mesh::build(&chunk, Neighbors::default(), &TILES)
}

#[test]
fn full_height_and_subchunk_boundaries() {
    for y in [0, 15, 16, 31, 127, 255] {
        let mesh = make(B::STONE, y);
        assert_eq!(mesh.solid.len(), 36);
        assert!(mesh.cutout.is_empty() && mesh.fluid.is_empty());
        let top: Vec<_> = mesh
            .solid
            .iter()
            .filter(|v| v.packed_meta & 0xffff == 5)
            .collect();
        assert_eq!(top.len(), 6);
        assert!(top.iter().all(|v| v.pos[1] == (y + 1) as f32));
        if y == 255 {
            assert!(top.iter().all(|v| v.packed_meta >> 16 & 255 == 255));
        }
    }
}

#[test]
fn shapes_retain_geometry_and_pass_ownership() {
    assert_eq!(make(B::VINE, 1).cutout.len(), 6);
    assert_eq!(make(B::STONE_SLAB, 1).solid.len(), 36);
    assert_eq!(make(B::STONE_STAIRS, 1).solid.len(), 72);
    let tall = make(B::TALL_GRASS, 15);
    assert_eq!(tall.cutout.len(), 12);
    assert!(tall.cutout.iter().any(|v| v.pos[1] == 15.0));
    assert!(tall.cutout.iter().any(|v| v.pos[1] == 17.0));
    let vine = make(B::VINE, 9);
    assert!(vine.cutout.iter().all(|v| v.pos[2] == 1.03125));
    assert_eq!(make(B::TORCH, 2).cutout.len(), 12);
    assert_eq!(make(B::LEAVES, 3).cutout.len(), 36);
}

#[test]
fn leaf_projection_wraps_across_sections_and_culls_mixed_interiors() {
    let tiles = zc_meshing::terrain_tiles(TILES);
    let mut chunk = Chunk::new(ChunkPos::default());
    chunk.set_block(1, 15, 1, B::LEAVES);
    chunk.set_block(1, 16, 1, B::SPRUCE_LEAVES);
    let mesh = Mesh::build(&chunk, Neighbors::default(), &tiles);
    // Ten external faces, no hidden sheet and no extra crossed geometry.
    assert_eq!(mesh.cutout.len(), 60);
    let mut corners = std::collections::HashMap::new();
    for v in &mesh.cutout {
        assert_ne!(v.packed_meta & u32::from(zc_meshing::LEAF_TILE), 0);
        let p = v.pos.map(|x| x as i32);
        let phase =
            v.uv.map(|h| half::f16::from_bits(h).to_f32().rem_euclid(1.));
        if let Some(prev) = corners.insert(p, phase) {
            assert_eq!(prev, phase, "projection changed at {p:?}");
        }
    }
    for neighbor in [[2, 15, 1], [1, 16, 1], [1, 15, 2]] {
        assert_ne!(corners[&[1, 15, 1]], corners[&neighbor]);
    }
    chunk.set_block(1, 16, 1, B::WOOD);
    let trunk = Mesh::build(&chunk, Neighbors::default(), &tiles);
    assert_eq!(trunk.cutout.len(), 30);
    assert_eq!(trunk.solid.len(), 36, "bark must show behind leaf gaps");
}

#[test]
fn dry_cutouts_leave_the_water_boundary_intact() {
    let mut chunk = Chunk::new(ChunkPos::default());
    chunk.set_block(2, 4, 5, B::WATER);
    let bare = Mesh::build(&chunk, Neighbors::default(), &TILES);
    chunk.set_block(2, 4, 6, B::TORCH);
    chunk.set_block(2, 4, 4, B::FLOWER_RED);
    let decorated = Mesh::build(&chunk, Neighbors::default(), &TILES);
    assert_eq!(decorated.cutout.len(), 24);
    assert_eq!(decorated.fluid, bare.fluid);
    chunk.set_block(2, 4, 5, B::LAVA);
    let lava = Mesh::build(&chunk, Neighbors::default(), &TILES);
    assert_eq!(lava.fluid.len(), 4 * 6);
}

#[test]
fn water_and_foliage_own_both_faces_even_across_a_seam() {
    for (west, east) in [(B::LEAVES, B::WATER), (B::WATER, B::LEAVES)] {
        let mut a = Chunk::new(ChunkPos::default());
        let mut b = Chunk::new(ChunkPos::new(1, 0));
        a.set_block(15, 8, 3, west);
        b.set_block(0, 8, 3, east);
        let left = Mesh::build(
            &a,
            Neighbors {
                east: Some(&b),
                ..Default::default()
            },
            &TILES,
        );
        let right = Mesh::build(
            &b,
            Neighbors {
                west: Some(&a),
                ..Default::default()
            },
            &TILES,
        );
        for (id, mesh) in [(west, left), (east, right)] {
            let counts = (mesh.fluid.len(), mesh.cutout.len());
            assert_eq!(counts, if id == B::WATER { (36, 0) } else { (0, 36) });
            if id == B::WATER {
                let seam = if west == id { 16. } else { 0. };
                for quad in mesh.fluid.as_chunks::<6>().0 {
                    let shared = quad.iter().all(|v| v.pos[0] == seam);
                    for v in quad {
                        assert_eq!(v.blocklight & Vertex::SHARED_CUTOUT_FLAG != 0, shared);
                    }
                }
            }
        }
    }
}

#[test]
fn water_color_bias_stops_at_the_last_leaf() {
    let mut chunk = Chunk::new(ChunkPos::default());
    chunk.set_block(2, 4, 5, B::WATER);
    chunk.set_block(3, 4, 5, B::WATER);
    chunk.set_block(2, 4, 4, B::LEAVES);
    let mesh = Mesh::build(&chunk, Neighbors::default(), &TILES);
    let mut faces = 0;
    for quad in mesh.fluid.as_chunks::<6>().0 {
        if quad.iter().all(|v| v.pos[2] == 5.) {
            faces += 1;
            let shared = quad.iter().all(|v| v.pos[0] <= 3.);
            for v in quad {
                assert_eq!(v.blocklight & Vertex::SHARED_CUTOUT_FLAG != 0, shared);
            }
        }
    }
    assert_eq!(faces, 2);
}

#[test]
fn plants_only_extend_the_fluid_mesh_when_submerged() {
    let mut chunk = Chunk::new(ChunkPos::default());
    chunk.set_block(2, 4, 5, B::WATER);
    chunk.set_block(2, 4, 6, B::SEAGRASS);
    let mesh = Mesh::build(&chunk, Neighbors::default(), &TILES);
    assert_eq!(mesh.fluid.len(), 36);
    assert_eq!(mesh.fluid_bounds(), Some(([2., 4., 5.], [3., 5., 6.])));
    chunk.set_block(2, 5, 6, B::WATER);
    let planted = Mesh::build(&chunk, Neighbors::default(), &TILES);
    assert!(!planted.cutout.is_empty());
    chunk.set_block(2, 4, 6, B::WATER);
    let filled = Mesh::build(&chunk, Neighbors::default(), &TILES);
    assert_eq!(planted.fluid, filled.fluid);
}

#[test]
fn greedy_merge_and_seam_ownership() {
    let mut a = Chunk::new(ChunkPos::default());
    let mut b = Chunk::new(ChunkPos::new(1, 0));
    for x in 0..16 {
        a.set_block(x, 42, 1, B::STONE);
    }
    let west = Mesh::build(
        &a,
        Neighbors {
            east: Some(&b),
            ..Default::default()
        },
        &TILES,
    );
    let east = Mesh::build(
        &b,
        Neighbors {
            west: Some(&a),
            ..Default::default()
        },
        &TILES,
    );
    assert_eq!(west.len(), 36);
    assert!(east.is_empty());
    b.set_block(0, 42, 1, B::STONE);
    let west = Mesh::build(
        &a,
        Neighbors {
            east: Some(&b),
            ..Default::default()
        },
        &TILES,
    );
    let east = Mesh::build(
        &b,
        Neighbors {
            west: Some(&a),
            ..Default::default()
        },
        &TILES,
    );
    assert_eq!(west.len(), 30);
    assert_eq!(east.len(), 30);
}

#[test]
fn biome_tint_colored_light_and_ambient_occlusion() {
    let mut c = Chunk::new(ChunkPos::default());
    c.biomes.fill(Biome::Forest);
    c.set_block(8, 7, 8, B::BIRCH_LEAVES);
    c.light[Chunk::index(8, 8, 8)] = PackedLight::new(14, 15, 11, 2);
    c.set_block(7, 8, 8, B::STONE);
    c.set_block(8, 8, 7, B::STONE);
    let mesh = Mesh::build(&c, Neighbors::default(), &TILES);
    let top = mesh
        .cutout
        .iter()
        .find(|v| v.packed_meta & 0xffff == 5 && v.pos == [8., 8., 8.])
        .unwrap();
    assert_eq!(top.blocklight, 0x0022_bbff);
    assert!((top.color >> 8 & 255) > (top.color & 255));
    assert_eq!(top.packed_meta >> 24, 102);
}

#[test]
fn a_diagonal_occluder_has_the_same_weight_at_every_corner() {
    let mut chunk = Chunk::new(ChunkPos::default());
    chunk.set_block(8, 7, 8, B::STONE);
    for x in [7, 9] {
        for z in [7, 9] {
            chunk.set_block(x, 8, z, B::STONE);
        }
    }
    let mesh = Mesh::build(&chunk, Neighbors::default(), &TILES);
    let ao: Vec<_> = mesh
        .solid
        .iter()
        .filter(|v| v.packed_meta & 0xffff == 5 && v.pos[1] == 8.)
        .map(|v| v.packed_meta >> 24)
        .collect();
    assert_eq!(ao, [204; 6]);
}

#[test]
fn one_side_occluder_counts_once_at_a_chunk_corner() {
    let corner_ao = |i: usize| {
        let mut chunk = Chunk::new(ChunkPos::default());
        let mut east = Chunk::new(ChunkPos::new(1, 0));
        chunk.set_block(i, 7, i, B::STONE);
        if i == 15 {
            east.set_block(0, 8, i, B::STONE);
        } else {
            chunk.set_block(i + 1, 8, i, B::STONE);
        }
        let mesh = Mesh::build(
            &chunk,
            Neighbors {
                east: Some(&east),
                ..Default::default()
            },
            &TILES,
        );
        let high = (i + 1) as f32;
        let vertex = mesh
            .solid
            .iter()
            .find(|v| v.packed_meta & 0xffff == 5 && v.pos == [high, 8., high])
            .unwrap();
        vertex.packed_meta >> 24
    };
    assert_eq!(corner_ao(8), 204);
    assert_eq!(corner_ao(15), corner_ao(8));
}

#[test]
fn rebuilding_a_section_equals_a_full_rebuild() {
    let mut c = Chunk::new(ChunkPos::default());
    c.set_block(4, 40, 0, B::STONE);
    c.set_block(7, 92, 5, B::GLOWSTONE);
    c.set_block(7, 93, 5, B::TALL_GRASS);
    let before = Mesh::build(&c, Neighbors::default(), &TILES);
    c.set_block(4, 40, 1, B::WATER);
    let partial = Mesh::rebuild(&c, Neighbors::default(), &TILES, Some(&before), 1 << 2);
    let full = Mesh::build(&c, Neighbors::default(), &TILES);
    assert_eq!(partial.solid, full.solid);
    assert_eq!(partial.cutout, full.cutout);
    assert_eq!(partial.fluid, full.fluid);
}

#[test]
fn cancelling_during_a_partial_build_leaves_the_previous_snapshot_intact() {
    let mut chunk = Chunk::new(ChunkPos::new(-2, 4));
    chunk.set_block(8, 4, 8, B::STONE_STAIRS);
    chunk.set_block(8, 15, 8, B::TALL_GRASS);
    chunk.set_block(8, 16, 8, B::WATER);
    let before = Mesh::build(&chunk, Neighbors::default(), &TILES);
    let original = before.cutout.clone();
    chunk.set_block(8, 15, 8, B::AIR);
    let mut checks = 0;
    let partial = Mesh::rebuild_cancellable(
        &chunk,
        Neighbors::default(),
        &TILES,
        Some(&before),
        3,
        || {
            checks += 1;
            checks == 2
        },
    );
    assert!(partial.is_none());
    assert_eq!(checks, 2);
    assert_eq!(before.cutout, original);
    let retry = Mesh::rebuild(&chunk, Neighbors::default(), &TILES, Some(&before), 3);
    let full = Mesh::build(&chunk, Neighbors::default(), &TILES);
    assert_eq!(retry.solid, full.solid);
    assert_eq!(retry.fluid, full.fluid);
    assert_eq!(retry.cutout, full.cutout);
    assert!(retry.cutout.is_empty());
}

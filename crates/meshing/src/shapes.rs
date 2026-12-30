//! Non-cube geometry shares light, tint and UV sampling across all cutouts.
use crate::{
    Mesh, Tiles, Vertex,
    greedy::{corners, tile},
    neighborhood::{Samples, channels},
};
use zc_voxel::{BlockId, Face, RenderShape};

const OFFSET: f32 = 1.0 / 32.0;

pub(crate) fn section(mesh: &mut Mesh, samples: &Samples<'_>, tiles: &Tiles, y0: i32) {
    for y in y0..y0 + 16 {
        for z in 0..16 {
            for x in 0..16 {
                let block = samples.center.block(x as usize, y as usize, z as usize);
                let def = block.def();
                let shape = def.render_shape;
                if shape == RenderShape::Cube {
                    continue;
                }
                let custom = matches!(shape, RenderShape::Slab | RenderShape::Stairs);
                let color = if custom {
                    [1.0; 3]
                } else if def.is_tintable {
                    let tint = samples.tint(x, z, BlockId::GRASS, Face::Top);
                    std::array::from_fn(|i| def.default_color[i] * tint[i])
                } else {
                    def.default_color
                };
                let height = i32::from(custom || shape == RenderShape::TallCross);
                let mut light = [0; 4];
                for oy in 0..=height {
                    for ox in -1..=1 {
                        for oz in -1..=1 {
                            let c = channels(samples.light([x + ox, y + oy, z + oz]));
                            for i in 0..4 {
                                light[i] = light[i].max(c[i]);
                            }
                        }
                    }
                }
                let [sky, r, g, b] = light.map(|v| v as f32 / 15.0);
                let mut emit = |p: [[f32; 3]; 4], normal: [f32; 3], id: u16| {
                    let uv = [[0., 1.], [1., 1.], [1., 0.], [0., 0.]];
                    let quad: [Vertex; 4] = std::array::from_fn(|i| {
                        Vertex::new(p[i], color, normal, uv[i], id, sky, [r, g, b], 1.0)
                    });
                    let vertices = if custom {
                        &mut mesh.solid
                    } else {
                        &mut mesh.cutout
                    };
                    vertices.extend([0, 1, 2, 0, 2, 3].map(|i| quad[i]));
                };
                let base = [x as f32, y as f32, z as f32];
                let [x, y, z] = base;
                let texture = tiles[block.0 as usize];
                let side = texture[2];
                match shape {
                    RenderShape::Cross | RenderShape::TallCross => {
                        let top = y + 1.0 + height as f32;
                        for (a, b) in [(x, x + 1.0), (x + 1.0, x)] {
                            let n = std::f32::consts::FRAC_1_SQRT_2;
                            emit(
                                [[a, y, z], [b, y, z + 1.0], [b, top, z + 1.0], [a, top, z]],
                                [-n, 0.0, (b - a) * n],
                                side,
                            );
                        }
                    }
                    RenderShape::FlatQuad => {
                        emit(
                            corners(
                                Face::Bottom,
                                [x, y + OFFSET, z],
                                [x + 1., y + OFFSET, z + 1.],
                            ),
                            [0., 1., 0.],
                            side,
                        );
                    }
                    RenderShape::WallAttached => {
                        // All registry fixtures currently attach to the north face.
                        emit(
                            corners(
                                Face::North,
                                [x, y, z + OFFSET],
                                [x + 1., y + 1., z + OFFSET],
                            ),
                            [0., 0., -1.],
                            side,
                        );
                    }
                    RenderShape::Slab | RenderShape::Stairs => {
                        for bounds in shape.boxes() {
                            let a = std::array::from_fn(|i| base[i] + bounds.min[i]);
                            let b = std::array::from_fn(|i| base[i] + bounds.max[i]);
                            for face in [
                                Face::Top,
                                Face::Bottom,
                                Face::West,
                                Face::East,
                                Face::North,
                                Face::South,
                            ] {
                                emit(
                                    corners(face, a, b),
                                    face.normal().as_vec3().to_array(),
                                    tile(texture, face),
                                );
                            }
                        }
                    }
                    RenderShape::Cube => unreachable!(),
                }
            }
        }
    }
}

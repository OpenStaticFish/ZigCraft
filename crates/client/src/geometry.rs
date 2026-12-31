use glam::Vec3;
use zc_environment::clouds::CloudField;
use zc_meshing::{Tiles, Vertex};
use zc_voxel::{BlockId, Face};

const ORDER: [usize; 6] = [0, 1, 2, 2, 3, 0];
const UV: [[f32; 2]; 4] = [[0., 1.], [1., 1.], [1., 0.], [0., 0.]];

pub fn clouds(field: &CloudField) -> Vec<Vertex> {
    let mut vertices = Vec::with_capacity(field.quads().len() * 6);
    for quad in field.quads() {
        for i in ORDER {
            vertices.push(
                Vertex::new(
                    quad.corners[i].to_array(),
                    // Draw tint supplies coverage and inverse fade distance.
                    [1., 1., quad.light],
                    quad.normal.to_array(),
                    UV[i],
                    Vertex::CLOUD_TILE_ID,
                    1.,
                    [
                        quad.threshold,
                        quad.neighbor,
                        if field.volumetric() { 1. } else { 0.5 },
                    ],
                    1.,
                )
                .as_cloud(),
            );
        }
    }
    vertices
}

pub fn block(block: BlockId, tiles: &Tiles) -> Vec<Vertex> {
    let mut vertices = Vec::with_capacity(36);
    for face in Face::ALL {
        let tile = tiles[block.0 as usize][(face as usize).min(2)];
        let n = face.normal().as_vec3();
        let up = if n.y.abs() > 0. {
            -Vec3::Z * n.y
        } else {
            Vec3::Y
        };
        let right = up.cross(n);
        for i in ORDER {
            let uv = UV[i];
            let position = n * 0.5 + right * (uv[0] - 0.5) + up * (0.5 - uv[1]);
            vertices.push(Vertex::new(
                position.to_array(),
                block.def().face_color(face),
                n.to_array(),
                uv,
                tile,
                1.,
                [0.; 3],
                1.,
            ));
        }
    }
    vertices
}

pub fn outline() -> Vec<Vertex> {
    let mut vertices = Vec::with_capacity(24);
    for dim in 0..3 {
        for a in [0., 1.] {
            for b in [0., 1.] {
                for t in [0., 1.] {
                    let mut p = [t, a, b];
                    p.rotate_right(dim);
                    vertices.push(Vertex::new(
                        p,
                        [0.035; 3],
                        [0., 1., 0.],
                        [0.; 2],
                        0,
                        1.,
                        [0.; 3],
                        1.,
                    ));
                }
            }
        }
    }
    vertices
}

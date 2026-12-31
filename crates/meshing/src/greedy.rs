use crate::{
    Mesh, Tiles, Vertex,
    neighborhood::{Samples, channels},
};
use zc_voxel::{BlockId, Face, RenderPass, RenderShape};

#[derive(Clone, Copy)]
struct FaceKey {
    block: BlockId,
    face: Face,
    shared_cutout: bool,
    light: [u8; 4],
    tint: [f32; 3],
}

impl FaceKey {
    fn merges(self, other: &Self) -> bool {
        self.block == other.block
            && self.face == other.face
            && self.shared_cutout == other.shared_cutout
            && (0..4).all(|i| self.light[i].abs_diff(other.light[i]) <= 1)
            && (0..3).all(|i| (self.tint[i] - other.tint[i]).abs() <= 0.02)
    }
}

#[derive(Clone, Copy)]
struct Slice {
    face: Face,
    origin: [i32; 3],
    axis: usize,
    u: usize,
    v: usize,
}

impl Slice {
    fn new(face: Face, y0: i32) -> Self {
        let (axis, u, v) = match face {
            Face::Top => (1, 0, 2),
            Face::East => (0, 1, 2),
            Face::South => (2, 0, 1),
            _ => unreachable!(),
        };
        Self {
            face,
            origin: [0, y0, 0],
            axis,
            u,
            v,
        }
    }

    fn cell(self, s: i32, u: i32, v: i32) -> [i32; 3] {
        let mut p = self.origin;
        p[self.axis] += s;
        p[self.u] += u;
        p[self.v] += v;
        p
    }

    fn keys(self, samples: &Samples<'_>, s: i32, u: i32, v: i32) -> [Option<FaceKey>; 2] {
        let lo = self.cell(s - 1, u, v);
        let hi = self.cell(s, u, v);
        let a = samples.volume(lo);
        let b = samples.volume(hi);
        if a == b || (a.is_leaves() && b.is_leaves()) {
            return [None; 2];
        }
        let emits = |id: BlockId, other: BlockId| {
            let def = id.def();
            let neighbor = other.def();
            // Rays can leave water through gaps in dry decorations. The
            // volume lookup has already folded submerged plants into water.
            let boundary = if id == BlockId::WATER {
                !neighbor.is_fluid
            } else {
                def.is_solid || (def.is_fluid && (other == BlockId::AIR || neighbor.is_solid))
            };
            def.render_shape == RenderShape::Cube && boundary && !neighbor.occludes(def)
        };
        let key = |block, other: BlockId, face, cell: [i32; 3], exposed| FaceKey {
            block,
            face,
            shared_cutout: block == BlockId::WATER
                && other.def().render_pass == RenderPass::Cutout
                && emits(other, block),
            light: channels(samples.light(exposed)),
            tint: samples.tint(cell[0], cell[2], block, face),
        };
        // A cutout cube and the water visible through its holes both own
        // a face. Test section ownership independently for each emitter.
        let mut keys = [None; 2];
        let low = emits(a, b);
        if low && s > 0 {
            keys[usize::from(a == BlockId::WATER)] = Some(key(a, b, self.face, lo, hi));
        }
        if s < 16 && (!low || a == BlockId::WATER || b == BlockId::WATER) && emits(b, a) {
            keys[usize::from(b == BlockId::WATER)] = Some(key(b, a, self.face.opposite(), hi, lo));
        }
        keys
    }

    fn emit(
        self,
        mesh: &mut Mesh,
        samples: &Samples<'_>,
        tiles: &Tiles,
        key: FaceKey,
        min: [i32; 3],
        max: [i32; 3],
    ) {
        let vertices = match key.block.def().render_pass {
            RenderPass::Fluid => &mut mesh.fluid,
            RenderPass::Cutout => &mut mesh.cutout,
            _ => &mut mesh.solid,
        };
        let face = key.face;
        let a = min.map(|v| v as f32);
        let b = max.map(|v| v as f32);
        let points = corners(face, a, b);
        let normal = face.normal().as_vec3().to_array();
        let center = std::array::from_fn(|i| (a[i] + b[i]) * 0.5);
        let ao = points.map(|p| samples.ao(p, center, face));
        let [width, height] = [b[self.u] - a[self.u], b[self.v] - a[self.v]];
        let tile = tile(tiles[key.block.0 as usize], face);
        let uv = if tile & crate::LEAF_TILE != 0 && key.block.is_leaves() {
            // Fold one continuous pattern around the canopy. Each axis
            // advances a different fraction of a tile, so front and rear
            // holes don't coincide. Sixteenths wrap exactly across chunk
            // and section boundaries, even in the packed half-float UVs.
            // Keep terrain_vertex.glsl's normal-map gradients in sync.
            let y0 = self.origin[1] as f32;
            points.map(|[x, y, z]| {
                let y = y - y0;
                [
                    (13. * x - 3. * y - 11. * z) / 16.,
                    (4. * x - 13. * y + 9. * z) / 16.,
                ]
            })
        } else {
            match self.face {
                Face::Top => [[0., 0.], [width, 0.], [width, height], [0., height]],
                Face::East => [[0., width], [height, width], [height, 0.], [0., 0.]],
                _ => [[0., height], [width, height], [width, 0.], [0., 0.]],
            }
        };
        let color = key.tint.map(|v| v * face.shade());
        let quad: [Vertex; 4] = std::array::from_fn(|i| {
            let [sky, r, g, b] = samples.smooth_light(points[i], face, key.light);
            let mut vertex =
                Vertex::new(points[i], color, normal, uv[i], tile, sky, [r, g, b], ao[i]);
            if key.block == BlockId::LAVA {
                vertex.blocklight |= Vertex::LAVA_FLAG;
            } else if key.shared_cutout {
                vertex.blocklight |= Vertex::SHARED_CUTOUT_FLAG;
            }
            vertex
        });
        let order = if ao[0] + ao[2] < ao[1] + ao[3] {
            [1, 2, 3, 1, 3, 0]
        } else {
            [0, 1, 2, 0, 2, 3]
        };
        vertices.extend(order.map(|i| quad[i]));
    }
}

/// Separate water and terrain masks cover all six faces in three scans. Include the final
/// boundary at 16 so the last row of each section can emit its positive face.
pub(crate) fn section(
    mesh: &mut Mesh,
    samples: &Samples<'_>,
    tiles: &Tiles,
    y0: i32,
    opaque: bool,
) {
    let mut masks = [[None; 256]; 2];
    for axis in [Face::Top, Face::East, Face::South] {
        let slice = Slice::new(axis, y0);
        for s in 0..=16 {
            if opaque && s != 0 && s != 16 {
                continue;
            }
            let [terrain, water] = &mut masks;
            let mut any = [false; 2];
            for (i, (dry, wet)) in terrain.iter_mut().zip(water).enumerate() {
                [*dry, *wet] = slice.keys(samples, s, (i % 16) as i32, (i / 16) as i32);
                any[0] |= dry.is_some();
                any[1] |= wet.is_some();
            }
            for (mask, populated) in masks.iter_mut().zip(any) {
                if !populated {
                    continue;
                }
                for index in 0..256 {
                    let Some(key) = mask[index] else {
                        continue;
                    };
                    let u = index % 16;
                    let v = index / 16;
                    let mut w = 1;
                    while u + w < 16 && mask[index + w].as_ref().is_some_and(|b| key.merges(b)) {
                        w += 1;
                    }
                    let mut h = 1;
                    while v + h < 16
                        && (0..w).all(|dx| {
                            mask[index + h * 16 + dx]
                                .as_ref()
                                .is_some_and(|b| key.merges(b))
                        })
                    {
                        h += 1;
                    }
                    let a = slice.cell(s, u as i32, v as i32);
                    let b = slice.cell(s, (u + w) as i32, (v + h) as i32);
                    slice.emit(mesh, samples, tiles, key, a, b);
                    for dy in 0..h {
                        mask[index + dy * 16..index + dy * 16 + w].fill(None);
                    }
                }
            }
        }
    }
}

pub(crate) fn tile(tiles: [u16; 3], face: Face) -> u16 {
    tiles[match face {
        Face::Top => 0,
        Face::Bottom => 1,
        _ => 2,
    }]
    .min(0xfffe)
}

#[rustfmt::skip]
pub(crate) fn corners(face:Face, [x,y,z]:[f32;3], [a,b,c]:[f32;3]) -> [[f32;3];4] {
    match face {
        Face::Top => [[x,b,c],[a,b,c],[a,b,z],[x,b,z]],
        Face::Bottom => [[x,y,z],[a,y,z],[a,y,c],[x,y,c]],
        Face::East => [[a,y,c],[a,y,z],[a,b,z],[a,b,c]],
        Face::West => [[x,y,z],[x,y,c],[x,b,c],[x,b,z]],
        Face::South => [[x,y,c],[a,y,c],[a,b,c],[x,b,c]],
        Face::North => [[a,y,z],[x,y,z],[x,b,z],[a,b,z]],
    }
}

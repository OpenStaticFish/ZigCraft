use super::TextureId;
use bytemuck::{Pod, Zeroable};

#[derive(Debug, Copy, Clone, Default, Pod, Zeroable)]
#[repr(C)]
pub struct UiVertex {
    pub position: [f32; 2],
    pub color: [f32; 4],
    pub uv: [f32; 2],
}

const _: () = {
    assert!(size_of::<UiVertex>() == 32);
    assert!(std::mem::offset_of!(UiVertex, position) == 0);
    assert!(std::mem::offset_of!(UiVertex, color) == 8);
    assert!(std::mem::offset_of!(UiVertex, uv) == 24);
};

impl UiVertex {
    /// Convert straight-alpha sRGB bytes to the linear color interpolated by
    /// the UI shader. Premultiplied sources must first undo premultiplication.
    pub fn linear_rgba([r, g, b, a]: [u8; 4]) -> [f32; 4] {
        static LINEAR: std::sync::LazyLock<[f32; 256]> = std::sync::LazyLock::new(|| {
            std::array::from_fn(|byte| {
                let v = byte as f32 / 255.;
                if v <= 0.04045 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            })
        });
        let lut = &*LINEAR;
        [
            lut[r as usize],
            lut[g as usize],
            lut[b as usize],
            f32::from(a) / 255.,
        ]
    }
}

#[test]
fn straight_srgb_decoding_preserves_linear_alpha() {
    let [r, g, b, a] = UiVertex::linear_rgba([0, 128, 255, 128]);
    assert_eq!([r, b, a], [0., 1., 128. / 255.]);
    assert!((g - 0.2158605).abs() < 1.0e-6);
    assert_eq!(UiVertex::linear_rgba([1; 4])[0], (1. / 255.) / 12.92);
    assert_eq!(UiVertex::linear_rgba([255, 255, 255, 0]), [1., 1., 1., 0.]);
}

#[derive(Debug, Clone)]
pub struct UiBatch {
    pub first: u32,
    pub count: u32,
    pub texture: TextureId,
    pub scissor: Option<[u32; 4]>,
}

/// Ordered alpha-blended triangles in pixel coordinates. Adjacent compatible
/// commands coalesce without reordering overlapping widgets.
#[derive(Debug, Default, Clone)]
pub struct Ui {
    pub vertices: Vec<UiVertex>,
    pub batches: Vec<UiBatch>,
}

impl Ui {
    pub fn clear(&mut self) {
        self.vertices.clear();
        self.batches.clear();
    }

    pub fn rect(&mut self, rect: [f32; 4], color: [f32; 4]) {
        self.image(TextureId::WHITE, rect, [0., 0., 1., 1.], color);
    }

    /// Rectangle in x, y, width, height order. UV is u, v, du, dv.
    pub fn image(
        &mut self,
        id: TextureId,
        [x, y, w, h]: [f32; 4],
        [u, v, du, dv]: [f32; 4],
        color: [f32; 4],
    ) {
        let quad =
            [[0., 0.], [1., 0.], [1., 1.], [1., 1.], [0., 1.], [0., 0.]].map(|[a, b]| UiVertex {
                position: [x + a * w, y + b * h],
                color,
                uv: [u + a * du, v + b * dv],
            });
        self.draw(id, &quad, None);
    }

    pub fn draw(&mut self, texture: TextureId, vertices: &[UiVertex], scissor: Option<[u32; 4]>) {
        if vertices.is_empty() {
            return;
        }
        let first = self.vertices.len() as u32;
        let count = vertices.len() as u32;
        self.vertices.extend_from_slice(vertices);
        if let Some(batch) = self.batches.last_mut()
            && batch.texture == texture
            && batch.scissor == scissor
        {
            batch.count += count;
        } else {
            self.batches.push(UiBatch {
                first,
                count,
                texture,
                scissor,
            });
        }
    }
}

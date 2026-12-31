use bytemuck::{Pod, Zeroable};
use half::f16;
use std::mem::offset_of;

#[repr(C)]
#[derive(Debug, Default, PartialEq, Copy, Clone, Pod, Zeroable)]
pub struct Vertex {
    pub pos: [f32; 3],
    pub color: u32,
    pub normal: u32,
    pub uv: [u16; 2],
    pub packed_meta: u32,
    pub blocklight: u32,
}

const _: () = {
    assert!(size_of::<Vertex>() == 32);
    assert!(align_of::<Vertex>() == 4);
    assert!(offset_of!(Vertex, pos) == 0);
    assert!(offset_of!(Vertex, color) == 12);
    assert!(offset_of!(Vertex, normal) == 16);
    assert!(offset_of!(Vertex, uv) == 20);
    assert!(offset_of!(Vertex, packed_meta) == 24);
    assert!(offset_of!(Vertex, blocklight) == 28);
};

impl Vertex {
    pub const CLOUD_TILE_ID: u16 = 0xffff;
    /// Fluid vertices only: high byte above RGB, independent of atlas layout.
    pub const LAVA_FLAG: u32 = 1 << 24;
    /// Water color must yield to the opaque texels of a coplanar cutout.
    pub const SHARED_CUTOUT_FLAG: u32 = 1 << 25;

    #[allow(clippy::too_many_arguments)]
    pub fn new(
        pos: [f32; 3],
        color: [f32; 3],
        normal: [f32; 3],
        uv: [f32; 2],
        tile: u16,
        sky: f32,
        rgb: [f32; 3],
        ao: f32,
    ) -> Self {
        Self {
            pos,
            color: pack_rgb(color) | 0xff00_0000,
            normal: pack_normal(normal),
            uv: uv.map(|v| f16::from_f32(v).to_bits()),
            packed_meta: u32::from(tile) | (unorm(sky) << 16) | (unorm(ao) << 24),
            blocklight: pack_rgb(rgb),
        }
    }

    #[must_use]
    pub fn as_cloud(mut self) -> Self {
        self.blocklight |= 0xff00_0000;
        self
    }
}

fn unorm(v: f32) -> u32 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u32
}
fn pack_rgb([r, g, b]: [f32; 3]) -> u32 {
    unorm(r) | unorm(g) << 8 | unorm(b) << 16
}

/// Octahedral encoding. The folded hemisphere uses positive signs at zero
/// including -0.0 to keep the negative Z normal on the expected corner.
fn pack_normal([x, y, z]: [f32; 3]) -> u32 {
    let len = x.abs() + y.abs() + z.abs();
    if len < 0.0001 {
        return 0;
    }
    let [x, y] = [x / len, y / len];
    let signs = |v: f32| if v >= 0.0 { 1.0 } else { -1.0 };
    let [x, y] = if z < 0.0 {
        [(1.0 - y.abs()) * signs(x), (1.0 - x.abs()) * signs(y)]
    } else {
        [x, y]
    };
    let snorm = |v: f32| u32::from((v.clamp(-1.0, 1.0) * 32767.0).round() as i16 as u16);
    snorm(x) | snorm(y) << 16
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn known_layout_and_cloud_bit() {
        let v = Vertex::new(
            [0.0; 3],
            [1.0, 0.5, 0.0],
            [0.0, 0.0, -1.0],
            [-1.0, 1.0],
            100,
            0.0,
            [0.0, 1.0, 0.0],
            1.0,
        );
        assert_eq!(v.color, 0xff00_80ff);
        assert_eq!(v.uv, [0xbc00, 0x3c00]);
        assert_eq!(v.normal, 0x7fff_7fff);
        assert_eq!(v.packed_meta, 0xff00_0064);
        assert_eq!(v.blocklight, 0x0000_ff00);
        assert_eq!(v.as_cloud().blocklight, 0xff00_ff00);
    }
}

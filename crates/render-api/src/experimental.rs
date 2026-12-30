//! Opt-in compute probes. Neither probe participates in normal scene submission.
//! CPU generation supplies the production AO, emissive and biome attributes.
use super::{Matrix, RenderError, Result, Vertex};

pub const BLOCKS: usize = 16 * 256 * 16;
pub const PASS_VERTICES: usize = 65_536;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum MeshPass {
    #[default]
    Solid,
    Cutout,
    Fluid,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Material {
    pub pass: MeshPass,
    pub solid: bool,
    pub transparent: bool,
    pub tintable: bool,
    pub color: [f32; 3],
    pub top: u16,
    pub bottom: u16,
    pub side: u16,
}

pub struct MeshRequest<'a> {
    /// One byte per block. Index = x + 16*z + 256*y. Block zero is air.
    pub blocks: &'a [u8; BLOCKS],
    /// Full neighboring slots. None means an air boundary.
    pub north: Option<&'a [u8; BLOCKS]>,
    pub south: Option<&'a [u8; BLOCKS]>,
    pub east: Option<&'a [u8; BLOCKS]>,
    pub west: Option<&'a [u8; BLOCKS]>,
    pub materials: &'a [Material; 256],
}

#[derive(Debug)]
pub struct MeshResult {
    pub solid: Vec<Vertex>,
    pub cutout: Vec<Vertex>,
    pub fluid: Vec<Vertex>,
}

/// The caller invalidates scene_revision on any changed occluder. The matrix
/// is the exact jittered transform used to render the original depth image.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct DepthFrame {
    pub sequence: u64,
    pub scene_revision: u64,
    pub view_projection: Matrix,
    pub origin: [f32; 3],
    pub extent: [u32; 2],
}

#[derive(Clone, Debug, PartialEq)]
pub struct DepthLevel {
    extent: [u32; 2],
    depths: Vec<f32>,
}

impl DepthLevel {
    pub fn new(extent: [u32; 2], depths: Vec<f32>) -> Result<Self> {
        let [w, h] = extent;
        if extent.contains(&0)
            || (w as usize).checked_mul(h as usize) != Some(depths.len())
            || depths.iter().any(|v| !(0.0..=1.0).contains(v))
        {
            return Err(RenderError::Invalid("invalid reverse-Z level"));
        }
        Ok(Self { extent, depths })
    }

    pub fn extent(&self) -> [u32; 2] {
        self.extent
    }
    pub fn depths(&self) -> &[f32] {
        &self.depths
    }
    fn get(&self, x: u32, y: u32) -> f32 {
        self.depths[y as usize * self.extent[0] as usize + x as usize]
    }
    fn reduce(&self) -> Self {
        let [w, h] = self.extent;
        let extent = self.extent.map(|v| v.div_ceil(2));
        let mut depths = Vec::with_capacity(extent[0] as usize * extent[1] as usize);
        for y in (0..h).step_by(2) {
            let y1 = (y + 1).min(h - 1);
            for x in (0..w).step_by(2) {
                let x1 = (x + 1).min(w - 1);
                depths.push(
                    self.get(x, y)
                        .min(self.get(x1, y))
                        .min(self.get(x, y1))
                        .min(self.get(x1, y1)),
                );
            }
        }
        Self { extent, depths }
    }
}

#[derive(Debug)]
pub struct DepthPyramid {
    frame: DepthFrame,
    levels: Vec<DepthLevel>,
}

impl DepthPyramid {
    /// Reference implementation for comparing every generated GPU level.
    pub fn reference(frame: DepthFrame, base: DepthLevel) -> Result<Self> {
        let mut levels = vec![base];
        while levels.last().unwrap().extent != [1, 1] {
            levels.push(levels.last().unwrap().reduce());
        }
        Self::from_levels(frame, levels)
    }

    pub fn from_levels(frame: DepthFrame, levels: Vec<DepthLevel>) -> Result<Self> {
        if levels
            .first()
            .is_none_or(|base| base.extent != frame.extent)
            || levels.last().is_none_or(|last| last.extent != [1, 1])
            || levels
                .windows(2)
                .any(|w| w[0].extent == [1, 1] || w[1].extent != w[0].extent.map(|v| v.div_ceil(2)))
            || !frame
                .origin
                .iter()
                .chain(frame.view_projection.iter().flatten())
                .all(|v| v.is_finite())
        {
            return Err(RenderError::Invalid("invalid temporal depth pyramid"));
        }
        Ok(Self { frame, levels })
    }

    pub fn levels(&self) -> &[DepthLevel] {
        &self.levels
    }

    /// Test a conservative screen-space box using inclusive low and exclusive
    /// high pixel bounds. Holes, near-plane crossings, stale scene geometry,
    /// camera movement and missed frames retain visibility.
    pub fn occluded(
        &self,
        current: DepthFrame,
        mut low: [u32; 2],
        mut high: [u32; 2],
        nearest_depth: f32,
    ) -> bool {
        if self.frame.sequence.checked_add(1) != Some(current.sequence)
            || (DepthFrame {
                sequence: current.sequence,
                ..self.frame
            }) != current
            || !(0.0..1.0).contains(&nearest_depth)
            || (0..2).any(|i| low[i] >= high[i] || high[i] > current.extent[i])
        {
            return false;
        }
        for level in &self.levels {
            if (0..2).all(|i| high[i] - low[i] <= 2) {
                return (low[1]..high[1])
                    .all(|y| (low[0]..high[0]).all(|x| level.get(x, y) > nearest_depth + 1.0e-5));
            }
            low = low.map(|v| v / 2);
            high = high.map(|v| v.div_ceil(2));
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temporal_probe_keeps_holes_and_stale_data_visible() -> Result<()> {
        let frame = DepthFrame {
            sequence: 7,
            scene_revision: 2,
            view_projection: glam::Mat4::IDENTITY.to_cols_array_2d(),
            origin: [0.; 3],
            extent: [5, 3],
        };
        let mut data = vec![0.8; 15];
        data[14] = 0.;
        let p = DepthPyramid::reference(frame, DepthLevel::new(frame.extent, data)?)?;
        assert_eq!(
            p.levels()
                .iter()
                .map(DepthLevel::extent)
                .collect::<Vec<_>>(),
            [[5, 3], [3, 2], [2, 1], [1, 1]]
        );
        assert_eq!(p.levels().last().unwrap().depths(), [0.]);
        let next = DepthFrame {
            sequence: 8,
            ..frame
        };
        assert!(p.occluded(next, [0, 0], [4, 3], 0.5));
        assert!(!p.occluded(next, [0, 0], [5, 3], 0.5));
        assert!(!p.occluded(next, [0, 0], [4, 3], 0.8));
        assert!(!p.occluded(next, [0, 0], [4, 3], f32::NAN));
        for invalid in [
            frame,
            DepthFrame {
                sequence: 9,
                ..next
            },
            DepthFrame {
                scene_revision: 3,
                ..next
            },
            DepthFrame {
                origin: [1., 0., 0.],
                ..next
            },
            DepthFrame {
                extent: [6, 3],
                ..next
            },
            DepthFrame {
                view_projection: [[0.; 4]; 4],
                ..next
            },
        ] {
            assert!(!p.occluded(invalid, [0, 0], [4, 3], 0.5));
        }
        Ok(())
    }
}

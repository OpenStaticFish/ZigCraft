//! Spatial diagnostics operate on the exact camera and light inputs used by
//! the renderer. Projection is origin-relative, with reverse-Z clip planes.
use crate::Play;
use glam::{Vec2, Vec3, Vec4};
use zc_renderer::{Camera, Frame, camera::View, lpv_origin};

#[derive(Default)]
pub(crate) struct Spatial {
    camera: Camera,
    sun_dir: Vec3,
    settings: zc_renderer::Settings,
    reference: Option<FrozenFrustum>,
    pub slice: Slice,
    pub layer_offset: i32,
}

struct FrozenFrustum {
    origin: Vec3,
    corners: [Vec3; 8],
}

#[derive(Default)]
pub(crate) struct Slice {
    // Row-major XZ occupancy. The slice follows the camera vertically.
    solid: Vec<bool>,
    pub emitters: Vec<(Vec2, [f32; 4])>,
    pub camera: Vec2,
    pub y: f32,
    pub side: usize,
    pub light_count: usize,
}

impl Spatial {
    pub fn observe(&mut self, scene: &Frame) {
        self.camera = scene.camera;
        self.sun_dir = scene.sky.sun_dir;
        self.settings = scene.settings;
        self.slice.update(scene, self.layer_offset);
    }

    /// Emit diagnostic rows with a hint for secondary text.
    pub fn shadow_probe(&self, play: &Play, aspect: f32, mut row: impl FnMut(&str, bool)) {
        row("Shadow probe", false);
        if !self.settings.needs_shadow_maps() {
            row("Shadow pass disabled", true);
            return;
        }
        let Some(hit) = play.game.target else {
            row("Aim at a block within reach", true);
            return;
        };
        // Stay just outside the receiving face, relative to the same
        // interpolated camera that will issue this frame's commands.
        let relative = (play.game.player.eye() - self.camera.position)
            + self.camera.forward * (hit.distance - 0.01).max(0.);
        let Ok(sample) = zc_renderer::camera::shadow_probe(
            self.camera,
            aspect,
            &self.settings,
            self.sun_dir,
            relative,
        ) else {
            row("Invalid view", true);
            return;
        };
        let p = hit.pos;
        row(
            &format!(
                "Block  {}, {}, {}    Depth  {:.2}",
                p.x, p.y, p.z, sample.view_depth
            ),
            false,
        );
        let [lo, hi] = sample.split_range;
        row(
            &format!("Cascade {}    {:.2} to {:.2}", sample.cascade, lo, hi),
            false,
        );
        if sample.preferred != sample.cascade {
            row(
                &format!("Preferred layer {} outside filter bounds", sample.preferred),
                true,
            );
        }
        let [u, v, z] = sample.uvz.to_array();
        row(&format!("UVZ    {u:.3}  {v:.3}  {z:.3}"), false);
        let [x, y] = sample.texel.to_array();
        row(&format!("Texel  {x:.2}  {y:.2}"), false);
        row(
            &format!("Fraction  {:.3}  {:.3}", x - x.floor(), y - y.floor()),
            false,
        );
        let status = if sample.in_bounds {
            "In bounds"
        } else {
            "Out of bounds"
        };
        row(
            &format!("{status}   {:.5} blocks/texel", sample.world_per_texel),
            false,
        );
        let [x, y, z] = (self.camera.position + relative).to_array();
        row(&format!("World  {x:.2}  {y:.2}  {z:.2}"), true);
        let [x, y, z] = sample.translation.to_array();
        row(&format!("Shift  {x:.3}  {y:.3}  {z:.3}"), true);
    }

    pub fn reset_frustum(&mut self) {
        self.reference = None;
    }

    pub fn frustum(&mut self, size: [f32; 2], line: impl FnMut([f32; 2], [f32; 2])) -> bool {
        let Ok(view) = View::new(self.camera, size[0] / size[1], 64.) else {
            return false;
        };
        let reference = self
            .reference
            .get_or_insert_with(|| FrozenFrustum::new(self.camera, &view));
        reference.project(&view, self.camera.position, size, line);
        true
    }
}

impl FrozenFrustum {
    fn new(camera: Camera, view: &View) -> Self {
        let inverse = view.view_proj.inverse();
        let corners = std::array::from_fn(|i| {
            let x = if i & 1 == 0 { -1. } else { 1. };
            let y = if i & 2 == 0 { -1. } else { 1. };
            let z = if i & 4 == 0 { 1. } else { 0. };
            inverse.project_point3(Vec3::new(x, y, z))
        });
        Self {
            origin: camera.position,
            corners,
        }
    }

    fn project(
        &self,
        view: &View,
        eye: Vec3,
        [width, height]: [f32; 2],
        mut line: impl FnMut([f32; 2], [f32; 2]),
    ) {
        let vertices = self
            .corners
            .map(|v| view.view_proj * ((self.origin - eye) + v).extend(1.));
        let project = |v: Vec4| {
            [
                (v.x / v.w + 1.) * 0.5 * width,
                (1. - v.y / v.w) * 0.5 * height,
            ]
        };
        for (i, a) in vertices.iter().enumerate() {
            for axis in [1, 2, 4] {
                if i & axis == 0
                    && let Some([from, to]) = clip(*a, vertices[i | axis])
                {
                    line(project(from), project(to));
                }
            }
        }
    }
}

/// Clip before the perspective divide. Rejecting lines when one endpoint is
/// behind the camera would lose the four long edges during a walk-through.
fn clip(mut a: Vec4, mut b: Vec4) -> Option<[Vec4; 2]> {
    for plane in [
        Vec4::W + Vec4::X,
        Vec4::W - Vec4::X,
        Vec4::W + Vec4::Y,
        Vec4::W - Vec4::Y,
        Vec4::Z,
        Vec4::W - Vec4::Z,
    ] {
        let (da, db) = (plane.dot(a), plane.dot(b));
        if da < 0. && db < 0. {
            return None;
        }
        if da < 0. {
            a = a.lerp(b, da / (da - db));
        } else if db < 0. {
            b = b.lerp(a, db / (db - da));
        }
    }
    (a.is_finite() && b.is_finite() && a.w > 0. && b.w > 0.).then_some([a, b])
}

impl Slice {
    fn update(&mut self, scene: &Frame, offset: i32) {
        let (size, cell) = (scene.settings.lpv_grid_size, scene.settings.lpv_cell_size);
        self.solid.clear();
        self.emitters.clear();
        self.side = 0;
        if !scene.settings.lpv
            || !(1..=256).contains(&size)
            || cell <= 0.
            || !cell.is_finite()
            || scene.lpv_occlusion.len() != (size as usize).pow(3)
        {
            return;
        }
        let pos = scene.camera.position;
        let origin = lpv_origin(pos, size, cell);
        let local = (pos - origin) / cell;
        let y =
            ((local.y.floor() as i32).saturating_add(offset)).clamp(0, size as i32 - 1) as usize;
        self.y = origin.y + cell * (y as f32 + 0.5);
        self.camera = Vec2::new(local.x, local.z);
        self.side = size as usize;
        self.light_count = scene.lights.len();
        let n = self.side;
        for z in 0..n {
            let first = n * (y + n * z);
            self.solid.extend(
                scene.lpv_occlusion[first..first + n]
                    .iter()
                    .map(|v| *v != 0),
            );
        }
        for light in &scene.lights {
            let p = (light.position - origin) / cell;
            if p.y.floor() == y as f32
                && (0.0..size as f32).contains(&p.x)
                && (0.0..size as f32).contains(&p.z)
            {
                let rgb = (light.color * light.intensity).clamp(Vec3::ZERO, Vec3::ONE);
                self.emitters.push((
                    Vec2::new(p.x, p.z),
                    rgb.map(f32::sqrt).extend(1.).to_array(),
                ));
            }
        }
    }

    /// Emit adjacent occupied cells in one row as a single rectangle.
    pub fn occupied(&self, mut rect: impl FnMut(Vec2, Vec2)) {
        if self.side == 0 {
            return;
        }
        for (z, row) in self.solid.chunks_exact(self.side).enumerate() {
            let mut i = 0;
            while i < row.len() {
                if !row[i] {
                    i += 1;
                    continue;
                }
                let start = i;
                while i < row.len() && row[i] {
                    i += 1;
                }
                rect(
                    Vec2::new(start as f32, z as f32),
                    Vec2::new(i as f32, z as f32 + 1.),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zc_renderer::Light;

    #[test]
    fn clipping_retains_crossings_at_all_reverse_depth_boundaries() {
        let mid = Vec4::new(0., 0., 0.5, 1.);
        for d in [Vec4::X, Vec4::Y, Vec4::Z] {
            let [a, b] = clip(mid - 2. * d, mid + 2. * d).unwrap();
            let limit = if d == Vec4::Z { 0.5 } else { 1. };
            assert!(a.abs_diff_eq(mid - limit * d, 1e-6));
            assert!(b.abs_diff_eq(mid + limit * d, 1e-6));
            assert!(clip(mid + 2. * d, mid + 3. * d).is_none());
        }
        assert!(clip(Vec4::ZERO, Vec4::ZERO).is_none());
    }

    #[test]
    fn slice_uses_frame_coordinates_and_drops_stale_cells() {
        let mut scene = Frame::default();
        scene.settings.lpv = true;
        scene.settings.lpv_grid_size = 4;
        scene.settings.lpv_cell_size = 1.;
        scene.lpv_occlusion = vec![0; 64];
        scene.lpv_occlusion[1 + 4 * (2 + 4 * 3)] = 1;
        scene.lights.push(Light {
            position: Vec3::splat(0.5),
            color: Vec3::X,
            intensity: 1.,
            radius: 2.,
        });
        let mut slice = Slice::default();
        slice.update(&scene, 0);
        assert_eq!(slice.emitters, [(Vec2::splat(2.5), [1., 0., 0., 1.])]);
        assert!(slice.solid[13]);
        assert_eq!(slice.y, 0.5);
        slice.update(&scene, -1);
        assert!(slice.emitters.is_empty());
        assert!(!slice.solid.iter().any(|v| *v));
        assert_eq!(slice.y, -0.5);
        scene.settings.lpv = false;
        slice.update(&scene, 0);
        assert!(slice.solid.is_empty());
    }
}

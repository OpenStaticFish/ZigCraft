//! Right-handed, origin-centered camera. Clip Z decreases from 1 to 0.
//! Terrain shaders invert clip Y. Shadow shaders use light-space Y as-is.
use crate::*;
use glam::{Mat3, Vec4};
mod probe;
pub use probe::{ShadowProbe, shadow_probe};

const SHADOW_NEAR: f32 = 0.1;

#[derive(Clone, Copy)]
pub struct View {
    pub projection: Mat4,
    pub view_proj: Mat4,
    pub reflection: Mat4,
    pub right: Vec3,
    pub up: Vec3,
    pub forward: Vec3,
    pub aspect: f32,
}

impl View {
    /// Apply one of the four centered Halton(2,3) samples only to geometry.
    /// Reflections and cascades remain stable. Sequence state belongs to the
    /// successfully submitted frame, including during aborted recordings.
    pub fn jitter(&mut self, index: usize, [width, height]: [u32; 2]) {
        const HALTON: [[f32; 2]; 4] = [
            [0., -1. / 6.],
            [-0.25, 1. / 6.],
            [0.25, -7. / 18.],
            [-0.375, -1. / 18.],
        ];
        let [x, y] = HALTON[index % 4];
        let offset =
            Mat4::from_translation(Vec3::new(2. * x / width as f32, 2. * y / height as f32, 0.));
        self.projection = offset * self.projection;
        self.view_proj = offset * self.view_proj;
    }

    pub fn new(camera: Camera, aspect: f32, water_level: f32) -> Result<Self> {
        let forward = camera.forward.normalize_or_zero();
        let right = forward.cross(camera.up).normalize_or_zero();
        let up = right.cross(forward);
        if !camera.position.is_finite()
            || !camera.up.is_finite()
            || !camera.forward.is_finite()
            || right.length_squared() < 0.99
            || !(0.001..std::f32::consts::PI).contains(&camera.fov_y)
            || !(0. < camera.near && camera.near < camera.far && camera.far.is_finite())
            || !aspect.is_finite()
            || aspect <= 0.
            || !water_level.is_finite()
        {
            return Err(RenderError::Invalid("singular camera"));
        }
        // Use the same evaluation order as the engine projection. A single ULP
        // can change nearest-texel decisions on a cutout or a tile boundary.
        let tan = (camera.fov_y * 0.5).tan();
        let range = camera.far - camera.near;
        let projection = Mat4::from_cols(
            Vec4::X / (aspect * tan),
            Vec4::Y / tan,
            Vec4::new(0., 0., camera.near / range, -1.),
            Vec4::Z * (camera.far * camera.near / range),
        );
        let view_proj = projection
            * Mat4::from_cols(
                right.extend(0.),
                up.extend(0.),
                -forward.extend(0.),
                Vec4::W,
            )
            .transpose();
        let reflection = view_proj
            * Mat4::from_translation(Vec3::Y * (2. * (water_level - camera.position.y)))
            * Mat4::from_scale(Vec3::new(1., -1., 1.));
        Ok(Self {
            projection,
            view_proj,
            reflection,
            right,
            up,
            forward,
            aspect,
        })
    }
}

/// Conservative AABB in the origin-relative coordinate system.
#[derive(Clone, Copy)]
pub struct Bounds {
    pub center: Vec3,
    pub half: Vec3,
}

impl Bounds {
    pub fn overlaps(self, other: Self) -> bool {
        (self.center - other.center)
            .abs()
            .cmple(self.half + other.half)
            .all()
    }

    pub fn from_vertices(vertices: &[Vertex]) -> Result<Self> {
        if vertices.is_empty() {
            return Err(RenderError::Invalid("empty bounds"));
        }
        let mut min = Vec3::splat(f32::MAX);
        let mut max = -min;
        for v in vertices {
            let p = Vec3::from(v.pos);
            if !p.is_finite() {
                return Err(RenderError::Invalid("non-finite mesh position"));
            }
            min = min.min(p);
            max = max.max(p);
        }
        Ok(Self {
            center: (min + max) * 0.5,
            half: (max - min) * 0.5,
        })
    }

    pub fn transform(self, mut model: Mat4, origin: Vec3) -> Self {
        model.w_axis -= origin.extend(0.);
        let m = Mat3::from_mat4(model);
        let center = model.transform_point3(self.center);
        let half = m.x_axis.abs() * self.half.x
            + m.y_axis.abs() * self.half.y
            + m.z_axis.abs() * self.half.z;
        Self { center, half }
    }
}

pub struct Frustum(pub [Vec4; 6]);

impl Frustum {
    pub fn new(m: Mat4) -> Self {
        let (x, y, z, w) = (m.row(0), m.row(1), m.row(2), m.row(3));
        Self([w + x, w - x, w + y, w - y, z, w - z])
    }

    pub fn intersects(&self, bounds: Bounds) -> bool {
        self.0.iter().all(|p| {
            let n = p.truncate();
            n.dot(bounds.center) + p.w + n.abs().dot(bounds.half) >= -0.0001
        })
    }
}

/// Four stable reverse-Z shadow cascades. Snap the receiver sphere in light
/// space before converting to a camera-relative projection. The caster reach
/// is independent of the receiver distance.
pub fn cascades(view: &View, camera: Camera, settings: &Settings, sun: Vec3) -> Shadows {
    // The CSM contract starts at 10 cm independently of the shorter
    // player camera near plane.
    let near = SHADOW_NEAR;
    let far = settings.shadow_distance.max(near + 0.1);
    let resolution = settings.shadow_resolution.max(1) as f32;
    let defaults = Settings::default();
    let limited = |value: f32, fallback: f32, maximum: f32| {
        if value.is_finite() {
            value.clamp(0., maximum)
        } else {
            fallback
        }
    };
    let lambda = limited(settings.csm_split_lambda, defaults.csm_split_lambda, 1.);
    let overlap_ratio = limited(settings.csm_overlap, defaults.csm_overlap, 0.25);
    let reach = limited(
        settings.csm_max_caster_reach,
        defaults.csm_max_caster_reach,
        4096.,
    );
    let mut result = Shadows {
        params: [0., resolution.recip(), 0., 0.],
        fade: [far * 0.9, far, 0., 0.],
        ..Default::default()
    };
    let up = if sun.y.abs() > 0.99 { Vec3::Z } else { Vec3::Y };
    let rot = Mat4::look_to_rh(Vec3::ZERO, -sun, up);
    let tan = (camera.fov_y * 0.5).tan();
    let mut start = near;
    for i in 0..4 {
        let t = (i + 1) as f32 * 0.25;
        let uniform = near + (far - near) * t;
        let logarithmic = near * (far / near).powf(t);
        let split = uniform + (logarithmic - uniform) * lambda;
        let overlap = near.max(start - (split - start) * overlap_ratio);
        let mid = (overlap + split) * 0.5;
        if settings.projection_mode == ProjectionMode::Reference {
            let (matrix, texel, span) = reference_cascade(
                view,
                camera.position,
                rot,
                [overlap, split],
                tan,
                resolution,
                reach,
            );
            result.matrices[i] = matrix.to_cols_array_2d();
            result.splits[i] = split;
            result.overlap[i] = overlap;
            result.texel_size[i] = texel;
            result.depth_span[i] = span;
            start = split;
            continue;
        }
        let radius = Vec3::new(tan * view.aspect * split, tan * split, split - mid).length();
        let step = (radius / resolution).max(1. / 1024.);
        let radius = (radius / step).ceil() * step;
        let texel = 2. * radius / resolution;
        let span = 2. * radius + reach;
        // Use double precision for snapping so crossing a distant chunk does
        // not produce jitter on the nearest cascade.
        let rotation = Mat3::from_mat4(rot).as_dmat3();
        let origin = rotation * camera.position.as_dvec3();
        let center = rotation * (view.forward * mid).as_dvec3();
        let snapped = ((center + origin) / texel as f64).round() * texel as f64 - origin;
        let bias = Vec3::new(
            -snapped.x as f32 / radius,
            -snapped.y as f32 / radius,
            (radius - center.z as f32) / span,
        );
        let scale = Vec3::new(radius.recip(), radius.recip(), span.recip());
        let vp = Mat4::from_translation(bias) * Mat4::from_scale(scale) * rot;
        result.matrices[i] = vp.to_cols_array_2d();
        result.splits[i] = split;
        result.overlap[i] = overlap;
        result.texel_size[i] = texel;
        result.depth_span[i] = span;
        start = split;
    }
    result
}

/// Extrude each receiver slice toward the light so off-screen casters are
/// retained. This bound is independent of the sphere fitted by the light VP.
pub fn caster_bounds(view: &View, shadows: &Shadows, sun: Vec3, reach: f32) -> [Bounds; 4] {
    let tan_y = view.projection.y_axis.y.recip();
    let half = view.right.abs() * (view.aspect * tan_y) + view.up.abs() * tan_y;
    let extrusion = sun * reach.max(0.);
    std::array::from_fn(|i| {
        let near = shadows.overlap[i];
        let far = shadows.splits[i];
        let min = view.forward - half;
        let max = view.forward + half;
        let a = (min * near).min(min * far) + Vec3::ZERO.min(extrusion);
        let b = (max * near).max(max * far) + Vec3::ZERO.max(extrusion);
        Bounds {
            center: (a + b) * 0.5,
            half: (b - a) * 0.5,
        }
    })
}

/// Project a visible water AABB through the same jittered matrix used by the
/// main scene. Include exactly the Y flips used by the vertex and fragment
/// shaders for this projection mode.
pub fn project_water(view_proj: Mat4, bounds: Bounds, mode: ProjectionMode) -> UvRect {
    let mut rect = UvRect {
        min: [1.; 2],
        max: [0.; 2],
    };
    for corner in 0..8 {
        let sign = |bit| if (corner & bit) == 0 { -1. } else { 1. };
        let p = bounds.center + bounds.half * Vec3::new(sign(1), sign(2), sign(4));
        let mut clip = view_proj * p.extend(1.);
        if mode == ProjectionMode::Standard {
            clip.y = -clip.y;
        }
        if clip.w <= 0.0001 {
            return UvRect::FULL;
        }
        for i in 0..2 {
            let uv = (clip[i] / clip.w * 0.5 + 0.5).clamp(0., 1.);
            rect.min[i] = rect.min[i].min(uv);
            rect.max[i] = rect.max[i].max(uv);
        }
    }
    rect
}

/// The archived engine used a cofactor matrix in place of the inverse when
/// transforming its view basis. For a rotation this applies the original
/// world-to-camera orientation a second time. Keep its single-precision
/// fitting and snapping local to the explicit comparison mode.
fn reference_cascade(
    view: &View,
    origin: Vec3,
    rot: Mat4,
    [near, far]: [f32; 2],
    tan: f32,
    resolution: f32,
    reach: f32,
) -> (Mat4, f32, f32) {
    let View {
        forward, right, up, ..
    } = reference_orientation(view);
    let center = origin + forward * ((near + far) * 0.5);
    let mut radius = 0.0f32;
    for distance in [near, far] {
        let slice = origin + forward * distance;
        for sign_y in [-1., 1.] {
            for sign_x in [-1., 1.] {
                let corner = slice
                    + right * (tan * view.aspect * distance * sign_x)
                    + up * (tan * distance * sign_y);
                radius = radius.max((corner - center).length());
            }
        }
    }
    let step = (radius / resolution).max(1. / 1024.);
    let radius = (radius / step).ceil() * step;
    let texel = 2. * radius / resolution;
    let center = rot.transform_point3(center);
    let snapped = (center / texel).round() * texel;
    let mut min = snapped - radius;
    let mut max = snapped + radius;
    min.z = center.z - radius;
    max.z = center.z + radius + reach;
    let span = max - min;
    let mut ortho = Mat4::from_scale(Vec3::new(2., 2., 1.) / span);
    ortho.w_axis = Vec4::new(
        -(max.x + min.x) / span.x,
        -(max.y + min.y) / span.y,
        -min.z / span.z,
        1.,
    );
    (ortho * rot * Mat4::from_translation(origin), texel, span.z)
}

fn reference_orientation(view: &View) -> View {
    let cofactor = Mat3::from_cols(view.right, view.up, -view.forward).inverse();
    View {
        forward: -cofactor.z_axis.normalize(),
        right: cofactor.x_axis.normalize(),
        up: cofactor.y_axis.normalize(),
        ..*view
    }
}

/// Archived shadow submission used a one-chunk horizontal margin on the
/// extruded receiver slice and iterated whole columns, independent of Y.
/// Return inclusive world-space bounds for the column origins.
pub(crate) fn reference_columns(
    view: &View,
    origin: Vec3,
    shadows: &Shadows,
    sun: Vec3,
    reach: f32,
) -> [Bounds; 4] {
    const COLUMN_WIDTH: f32 = 16.;
    let orientation = reference_orientation(view);
    caster_bounds(&orientation, shadows, sun, reach).map(|bounds| {
        let min = ((origin + bounds.center - bounds.half) / COLUMN_WIDTH).floor() - 1.;
        let max = ((origin + bounds.center + bounds.half) / COLUMN_WIDTH).floor() + 1.;
        let mut coverage = Bounds {
            center: (min + max) * (COLUMN_WIDTH * 0.5),
            half: (max - min) * (COLUMN_WIDTH * 0.5),
        };
        coverage.center.y = 0.;
        coverage.half.y = f32::MAX;
        coverage
    })
}

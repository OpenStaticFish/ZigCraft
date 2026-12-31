//! A moving cloud field in world space. The cached geometry is relative to a
//! cell origin. Between grid crossings only the model transform changes.
use crate::Snapshot;
use glam::{DVec2, IVec2, Vec3};

const CELL: f32 = 32.;
const HALF: f32 = CELL / 2.;
// Cloud metadata is UNORM8. Keep the CPU topology and shader fade in sync.
const FADE: f32 = 14. / 255.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CloudSettings {
    pub radius: u16,
    pub height: f32,
    pub thickness: f32,
    pub seed: u32,
    pub volumetric: bool,
}
impl Default for CloudSettings {
    fn default() -> Self {
        Self {
            radius: 25,
            height: 192.,
            thickness: 16.,
            seed: 1337,
            volumetric: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quad {
    pub corners: [Vec3; 4],
    pub normal: Vec3,
    pub light: f32,
    pub threshold: f32,
    pub neighbor: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct GeometryKey {
    center: IVec2,
    radius: i32,
    seed: u32,
    thickness: f32,
}

#[derive(Debug, Default)]
pub struct CloudField {
    key: Option<GeometryKey>,
    // The sampled noise field is independent of the current weather.
    density: Vec<f32>,
    // Occupancy is constant while coverage lies in (lower, upper].
    lower: f32,
    upper: f32,
    quads: Vec<Quad>,
    origin: Vec3,
}

impl CloudField {
    pub fn quads(&self) -> &[Quad] {
        &self.quads
    }
    pub fn origin(&self) -> Vec3 {
        self.origin
    }
    /// The camera can move one full cell past the origin before recentering.
    pub fn fade_end(&self) -> f32 {
        self.key.map_or(0., |key| (key.radius as f32 - 1.5) * CELL)
    }
    pub fn volumetric(&self) -> bool {
        self.key.is_some_and(|key| key.thickness > 0.)
    }
    /// Returns true when a mesh upload is needed. Fractional offsets are
    /// carried separately so even very slow winds move the mesh smoothly.
    pub fn update(&mut self, settings: CloudSettings, camera: Vec3, snapshot: Snapshot) -> bool {
        let horizontal = DVec2::new(camera.x as f64, camera.z as f64) - snapshot.drift;
        let center = (horizontal / CELL as f64).floor().as_ivec2();
        let origin = center.as_dvec2() * CELL as f64 + snapshot.drift;
        self.origin = Vec3::new(origin.x as f32, settings.height, origin.y as f32);
        let thickness = if settings.volumetric && settings.thickness >= 0.01 {
            settings.thickness
        } else {
            0.
        };
        let radius = settings
            .radius
            .clamp(8, if thickness > 0. { 25 } else { 62 }) as i32;
        let key = GeometryKey {
            center,
            radius,
            seed: settings.seed,
            thickness,
        };
        let coverage = snapshot.weather.coverage;
        if self.key == Some(key) && self.lower < coverage && coverage <= self.upper {
            return false;
        }
        let side = radius * 2;
        if self
            .key
            .is_none_or(|old| old.center != center || old.radius != radius || old.seed != key.seed)
        {
            self.density.clear();
            self.density.reserve((side * side) as usize);
            for z in -radius..radius {
                for x in -radius..radius {
                    self.density.push(density(
                        center.x.saturating_add(x),
                        center.y.saturating_add(z),
                        key.seed,
                    ));
                }
            }
        }
        self.key = Some(key);
        self.lower = f32::NEG_INFINITY;
        self.upper = f32::INFINITY;
        for &threshold in &self.density {
            for boundary in [threshold, threshold + FADE] {
                if boundary < coverage {
                    self.lower = self.lower.max(boundary);
                } else {
                    self.upper = self.upper.min(boundary);
                }
            }
        }
        self.quads.clear();
        let sample = |x: i32, z: i32| {
            if (-radius..radius).contains(&x) && (-radius..radius).contains(&z) {
                self.density[((z + radius) * side + x + radius) as usize]
            } else {
                1.
            }
        };
        for z in -radius..radius {
            for x in -radius..radius {
                let threshold = sample(x, z);
                if threshold >= coverage {
                    continue;
                }
                let cx = x as f32 * CELL;
                let cz = z as f32 * CELL;
                let a = Vec3::new(cx - HALF, 0., cz - HALF);
                let b = Vec3::new(cx - HALF, 0., cz + HALF);
                let c = Vec3::new(cx + HALF, 0., cz + HALF);
                let d = Vec3::new(cx + HALF, 0., cz - HALF);
                let up = Vec3::Y * thickness;
                let mut face = |corners, normal, light, neighbor| {
                    self.quads.push(Quad {
                        corners,
                        normal,
                        light,
                        threshold,
                        neighbor,
                    })
                };
                face([a + up, b + up, c + up, d + up], Vec3::Y, 1., 1.);
                if thickness == 0. {
                    continue;
                }
                for (dx, dz, p, q, normal, light) in [
                    (0, -1, a, d, Vec3::NEG_Z, 0.82),
                    (1, 0, d, c, Vec3::X, 0.72),
                    (0, 1, c, b, Vec3::Z, 0.82),
                    (-1, 0, b, a, Vec3::NEG_X, 0.72),
                ] {
                    // The denser cell owns the shared wall until its neighbor
                    // becomes opaque. Fading in a cell must not open a hole.
                    let neighbor = sample(x + dx, z + dz);
                    if threshold < neighbor && coverage <= neighbor + FADE {
                        face([p + up, q + up, q, p], normal, light, neighbor);
                    }
                }
                face([b, a, d, c], Vec3::NEG_Y, 0.55, 1.);
            }
        }
        true
    }
}

fn hash(x: i32, z: i32, seed: u32) -> f32 {
    let mut h = (x as u32)
        .wrapping_mul(0x8da6b343)
        .wrapping_add((z as u32).wrapping_mul(0xd8163841))
        .wrapping_add(seed.wrapping_mul(0xcb1ab31f));
    h ^= h >> 13;
    h = h.wrapping_mul(0x85ebca6b);
    h ^= h >> 16;
    (h & 0xffff) as f32 / 32767.5 - 1.
}
fn noise(x: f32, z: f32, seed: u32) -> f32 {
    let x0 = x.floor() as i32;
    let z0 = z.floor() as i32;
    let smooth = |v: f32| v * v * (3. - 2. * v);
    let tx = smooth(x - x.floor());
    let tz = smooth(z - z.floor());
    let row = |z| {
        let a = hash(x0, z, seed);
        let b = hash(x0.saturating_add(1), z, seed);
        a + (b - a) * tx
    };
    row(z0) + (row(z0.saturating_add(1)) - row(z0)) * tz
}

fn density(x: i32, z: i32, seed: u32) -> f32 {
    let x = x as f32 * (CELL / 100.);
    let z = z as f32 * (CELL / 100.);
    let value = noise(x, z, seed)
        + noise(x * 2., z * 2., seed.wrapping_add(1)) * 0.5
        + noise(x * 4., z * 4., seed.wrapping_add(2)) * 0.25;
    let start = value / 1.75 * 0.5 + 0.5 - FADE * 0.5;
    (start * 255.).round().clamp(0., 240.) / 255.
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Environment;
    #[test]
    fn empty_then_dense_then_flat() {
        let mut snapshot = Environment::new(1, Default::default()).snapshot();
        let mut field = CloudField::default();
        let mut config = CloudSettings {
            radius: 8,
            ..Default::default()
        };
        snapshot.weather.coverage = 0.;
        assert!(field.update(config, Vec3::ZERO, snapshot));
        assert!(field.quads().is_empty());
        snapshot.weather.coverage = 1.;
        assert!(field.update(config, Vec3::ZERO, snapshot));
        assert_eq!(field.quads().len(), 16 * 16 * 2 + 4 * 16);
        for q in field.quads() {
            let [a, b, c, _] = q.corners;
            assert!((b - a).cross(c - a).dot(q.normal) > 0.);
        }
        config.volumetric = false;
        field.update(config, Vec3::ZERO, snapshot);
        assert_eq!(field.quads().len(), 16 * 16);
        config.radius = u16::MAX;
        field.update(config, Vec3::ZERO, snapshot);
        assert_eq!(field.quads().len(), 124 * 124);
    }
    #[test]
    fn moving_weather_uses_the_same_geometry_as_a_fresh_sample() {
        let mut env = Environment::new(
            12345,
            crate::weather::WeatherProfile {
                dynamic: true,
                ..Default::default()
            },
        );
        let mut field = CloudField::default();
        let camera = Vec3::new(-1., 72., -5.);
        let config = CloudSettings {
            radius: 8,
            ..Default::default()
        };
        let mut rebuilt = 0;
        for _ in 0..180 {
            env.advance(0.1);
            let snapshot = env.snapshot();
            rebuilt += usize::from(field.update(config, camera, snapshot));
            let mut fresh = CloudField::default();
            fresh.update(config, camera, snapshot);
            assert_eq!(fresh.quads(), field.quads());
            assert_eq!(fresh.origin(), field.origin());
        }
        assert!(rebuilt > 1 && rebuilt < 180);
    }

    #[test]
    fn exact_density_boundary_and_height_only_changes_do_not_rebuild() {
        let mut snapshot = Environment::new(1, Default::default()).snapshot();
        let mut field = CloudField::default();
        let mut config = CloudSettings {
            radius: 8,
            ..Default::default()
        };
        snapshot.weather.coverage = 0.;
        field.update(config, Vec3::ZERO, snapshot);
        snapshot.weather.coverage = field.upper;
        config.height += 10.;
        assert!(!field.update(config, Vec3::ZERO, snapshot));
        assert_eq!(field.origin().y, config.height);
        assert!(field.quads().is_empty());
        snapshot.weather.coverage = snapshot.weather.coverage.next_up();
        assert!(field.update(config, Vec3::ZERO, snapshot));
        assert!(!field.quads().is_empty());
    }
    #[test]
    fn fading_neighbors_keep_one_shared_wall_and_reuse_the_mesh() {
        let mut snapshot = Environment::new(1, Default::default()).snapshot();
        let mut field = CloudField::default();
        let settings = CloudSettings::default();
        snapshot.weather.coverage = 0.42;
        field.update(settings, Vec3::ZERO, snapshot);
        assert!(field.quads().iter().any(|q| {
            q.normal.y == 0.
                && q.threshold < q.neighbor
                && q.neighbor < snapshot.weather.coverage
                && q.neighbor + FADE > snapshot.weather.coverage
        }));
        snapshot.weather.coverage += 0.0001;
        assert!(!field.update(settings, Vec3::ZERO, snapshot));
        assert!(field.fade_end() <= (settings.radius as f32 - 1.) * CELL - HALF);
    }
    #[test]
    fn drift_and_cell_crossings() {
        let mut e = Environment::new(8, Default::default());
        let mut f = CloudField::default();
        let config = CloudSettings::default();
        let position = Vec3::new(-0.25, 100., 3.);
        assert!(f.update(config, position, e.snapshot()));
        assert_eq!(f.origin().x, -32.);
        assert!(!f.quads().is_empty());
        e.advance(0.25);
        assert!(!f.update(config, position, e.snapshot()));
        assert_eq!(f.origin().z, -0.5);
        assert!(f.update(config, position + Vec3::X, e.snapshot()));
        assert_eq!(f.origin().x, 0.);
        let mut other = CloudField::default();
        other.update(config, position + Vec3::X, e.snapshot());
        assert_eq!(f.quads(), other.quads());
    }
}

//! Large-scale terrain pacing, path connections and feature distribution.
use super::{lerp, random::Random};
const SIDE: i32 = 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mood {
    Calm,
    Sparse,
    Lush,
    Wild,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Transit,
    Destination,
    Boundary,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    None,
    Lake,
    Forest,
    Mountain,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Region {
    pub mood: Mood,
    pub role: Role,
    pub focus: Focus,
    pub center_x: i32,
    pub center_z: i32,
}

impl Region {
    pub(super) fn at(seed: u64, x: i32, z: i32) -> Self {
        Self::from_index(seed, x.div_euclid(SIDE), z.div_euclid(SIDE))
    }

    fn from_index(seed: u64, rx: i32, rz: i32) -> Self {
        let center =
            |n: i32| (i64::from(n) * 1024 + 512).clamp(i32::MIN as i64, i32::MAX as i64) as i32;
        let mut rng = Random::new(seed.wrapping_add(pair_seed(rx, rz)));
        let role = match rng.unit() {
            x if x < 0.50 => Role::Transit,
            x if x < 0.80 => Role::Destination,
            _ => Role::Boundary,
        };
        let mood = match rng.unit() {
            x if x < 0.30 => Mood::Calm,
            x if x < 0.60 => Mood::Sparse,
            x if x < 0.85 => Mood::Lush,
            _ => Mood::Wild,
        };
        let focus = if role == Role::Destination {
            match rng.unit() {
                x if x < 0.33 => Focus::Lake,
                x if x < 0.66 => Focus::Forest,
                _ => Focus::Mountain,
            }
        } else {
            Focus::None
        };
        Self {
            mood,
            role,
            focus,
            center_x: center(rx),
            center_z: center(rz),
        }
    }

    fn connection(self, other: Self) -> Option<(f32, f32, f32)> {
        use Role::*;
        let seed = pair_seed(
            self.center_x.min(other.center_x),
            self.center_z.min(other.center_z),
        )
        .wrapping_add((self.center_x.max(other.center_x) as u64).wrapping_mul(0xbb67ae8584caa73b))
        .wrapping_add((self.center_z.max(other.center_z) as u64).wrapping_mul(0x85ebca77b2a2a9b5));
        let roll = Random::new(seed).unit();
        // (width in blocks, cut depth, slope suppression)
        match (self.role, other.role) {
            (Destination, Destination) if roll < 0.4 => Some((32., 10., 0.6)),
            (Transit, Destination) | (Destination, Transit) if roll < 0.6 => Some((32., 10., 0.6)),
            (Destination, Destination)
                if self.focus == Focus::Mountain && other.focus == Focus::Lake && roll < 0.5 =>
            {
                Some((16., 15., 0.8))
            }
            (Transit, Transit) if roll < 0.5 => Some((12., 2., 0.9)),
            _ => None,
        }
    }
}

pub(super) fn pair_seed(x: i32, z: i32) -> u64 {
    (x as u64)
        .wrapping_mul(0x9e3779b97f4a7c15)
        .wrapping_add((z as u64).wrapping_mul(0xc6a4a7935bd1e995))
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Controls {
    pub height: f32,
    pub vegetation: f32,
    pub drama: f32,
    pub river: f32,
    pub subbiome: f32,
}

impl Controls {
    pub fn new(role: Role, focus: Focus) -> Self {
        let (height, vegetation, drama, river, subbiome) = match (role, focus) {
            (Role::Transit, _) => (0.4, 0.25, 0., 0., 0.),
            (Role::Boundary, _) => (1., 0.15, 1., 0., 0.),
            (_, Focus::Mountain) => (1.5, 0.4, 1., 1., 0.),
            (_, Focus::Forest) => (0.8, 1.5, 0., 1., 1.),
            (_, Focus::Lake) => (0.3, 0.5, 0., 1., 0.),
            (_, Focus::None) => (1., 1., 0., 1., 0.),
        };
        Self {
            height,
            vegetation,
            drama,
            river,
            subbiome,
        }
    }

    pub fn blended(seed: u64, x: i32, z: i32) -> Self {
        let (rx, rz) = (x.div_euclid(SIDE), z.div_euclid(SIDE));
        let t = |n: i32| {
            let t = n.rem_euclid(SIDE) as f32 / SIDE as f32;
            t * t * (3. - 2. * t)
        };
        let corners = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(dx, dz)| {
            let r = Region::from_index(seed, rx + dx, rz + dz);
            Self::new(r.role, r.focus)
        });
        Self::interpolate(corners, t(x), t(z))
    }

    fn interpolate([a, b, c, d]: [Self; 4], tx: f32, tz: f32) -> Self {
        let blend = |field: fn(Self) -> f32| {
            lerp(
                lerp(field(a), field(b), tx),
                lerp(field(c), field(d), tx),
                tz,
            )
        };
        Self {
            height: blend(|c| c.height),
            vegetation: blend(|c| c.vegetation),
            drama: blend(|c| c.drama),
            river: blend(|c| c.river),
            subbiome: blend(|c| c.subbiome),
        }
    }

    pub fn grid(seed: u64, ox: i32, oz: i32) -> impl Fn(i32, i32) -> Self {
        let xmax = ox.saturating_add(15);
        let zmax = oz.saturating_add(15);
        let corners = [(ox, oz), (xmax, oz), (ox, zmax), (xmax, zmax)]
            .map(|(x, z)| Self::blended(seed, x, z));
        move |x, z| {
            let t = |p: i32, a: i32, b: i32| {
                ((i64::from(p) - i64::from(a)) as f32 / (b - a).max(1) as f32).clamp(0., 1.)
            };
            Self::interpolate(corners, t(x, ox, xmax), t(z, oz, zmax))
        }
    }
}

#[derive(Default)]
pub(super) struct Path {
    pub depth: f32,
    pub suppression: f32,
}

pub(super) fn path(seed: u64, x: i32, z: i32) -> Path {
    let current = Region::at(seed, x, z);
    if current.role == Role::Boundary {
        return Path::default();
    }
    let (ax, az) = (current.center_x as f32, current.center_z as f32);
    let (px, pz) = (x as f32, z as f32);
    let mut best = 0.;
    let mut path = Path::default();
    for (dx, dz) in [
        (1, 0),
        (-1, 0),
        (0, 1),
        (0, -1),
        (1, 1),
        (-1, -1),
        (1, -1),
        (-1, 1),
    ] {
        let other = Region::from_index(seed, x.div_euclid(SIDE) + dx, z.div_euclid(SIDE) + dz);
        let Some((width, depth, suppression)) = current.connection(other) else {
            continue;
        };
        let (vx, vz) = (other.center_x as f32 - ax, other.center_z as f32 - az);
        let length = vx * vx + vz * vz;
        let t = if length == 0. {
            0.
        } else {
            (((px - ax) * vx + (pz - az) * vz) / length).clamp(0., 1.)
        };
        let (rx, rz) = (px - (ax + t * vx), pz - (az + t * vz));
        let distance = (rx * rx + rz * rz).sqrt();
        let influence = 1. - distance / width;
        if influence > best {
            best = influence;
            path = Path {
                depth: influence * depth,
                suppression: influence * suppression,
            };
        }
    }
    path
}

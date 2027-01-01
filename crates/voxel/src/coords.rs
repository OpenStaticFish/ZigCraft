use glam::{IVec3, Vec3};
use serde::{Deserialize, Serialize};

pub const CHUNK_SIZE_X: usize = 16;
pub const CHUNK_SIZE_Z: usize = 16;
pub const CHUNK_SIZE_Y: usize = 256;
pub const CHUNK_AREA: usize = CHUNK_SIZE_X * CHUNK_SIZE_Z;
pub const CHUNK_VOLUME: usize = CHUNK_AREA * CHUNK_SIZE_Y;
pub const REGION_SIDE: i32 = 32;
pub const SECTION_VOLUME: usize = CHUNK_AREA * 16;

/// The two supported vertical profiles. All public world coordinates are
/// signed. Dense buffers, section masks and lighting queues use local offsets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WorldBounds {
    #[default]
    Legacy,
    Tall,
}

impl WorldBounds {
    pub const fn min_y(self) -> i32 {
        match self {
            Self::Legacy => 0,
            Self::Tall => -64,
        }
    }
    pub const fn max_y_exclusive(self) -> i32 {
        match self {
            Self::Legacy => 256,
            Self::Tall => 320,
        }
    }
    pub const fn empty_height(self) -> i16 {
        (self.min_y() - 1) as i16
    }
    pub const fn height(self) -> usize {
        (self.max_y_exclusive() - self.min_y()) as usize
    }
    pub const fn volume(self) -> usize {
        self.height() * CHUNK_AREA
    }
    pub const fn sections(self) -> usize {
        self.height() / 16
    }
    pub const fn contains(self, y: i32) -> bool {
        y >= self.min_y() && y < self.max_y_exclusive()
    }
    pub fn offset(self, y: i32) -> Option<u16> {
        self.contains(y).then(|| (y - self.min_y()) as u16)
    }
    pub fn section(self, y: i32) -> Option<(usize, usize)> {
        let offset = usize::from(self.offset(y)?);
        Some((offset / 16, offset % 16))
    }
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub struct BlockPos {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

impl BlockPos {
    pub const fn new(x: i32, y: i32, z: i32) -> Self {
        Self { x, y, z }
    }

    pub fn from_point(v: Vec3) -> Self {
        let v = v.floor().as_ivec3();
        Self::new(v.x, v.y, v.z)
    }

    pub fn as_vec3(self) -> Vec3 {
        Vec3::new(self.x as f32, self.y as f32, self.z as f32)
    }

    pub const fn chunk(self) -> ChunkPos {
        ChunkPos::from_world(self.x, self.z)
    }

    pub fn local(self) -> Option<LocalPos> {
        self.local_in(WorldBounds::Legacy)
    }

    pub fn local_in(self, bounds: WorldBounds) -> Option<LocalPos> {
        Some(LocalPos {
            x: self.x.rem_euclid(CHUNK_SIZE_X as i32) as u8,
            y: bounds.offset(self.y)?,
            z: self.z.rem_euclid(CHUNK_SIZE_Z as i32) as u8,
        })
    }

    pub const fn neighbor(self, face: Face) -> Self {
        let normal = face.normal();
        Self::new(
            self.x.saturating_add(normal.x),
            self.y.saturating_add(normal.y),
            self.z.saturating_add(normal.z),
        )
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct LocalPos {
    pub x: u8,
    pub y: u16,
    pub z: u8,
}

impl LocalPos {
    pub const fn index(self) -> usize {
        crate::Chunk::index(self.x as usize, self.y as usize, self.z as usize)
    }
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub struct ChunkPos {
    pub x: i32,
    pub z: i32,
}

impl ChunkPos {
    pub const fn new(x: i32, z: i32) -> Self {
        Self { x, z }
    }

    pub const fn from_world(x: i32, z: i32) -> Self {
        Self::new(
            x.div_euclid(CHUNK_SIZE_X as i32),
            z.div_euclid(CHUNK_SIZE_Z as i32),
        )
    }

    pub const fn origin(self) -> (i32, i32) {
        (
            self.x.saturating_mul(CHUNK_SIZE_X as i32),
            self.z.saturating_mul(CHUNK_SIZE_Z as i32),
        )
    }

    pub const fn region(self) -> RegionPos {
        RegionPos {
            x: self.x.div_euclid(REGION_SIDE),
            z: self.z.div_euclid(REGION_SIDE),
        }
    }

    pub const fn region_local(self) -> (u8, u8) {
        (
            self.x.rem_euclid(REGION_SIDE) as u8,
            self.z.rem_euclid(REGION_SIDE) as u8,
        )
    }

    pub fn checked_offset(self, dx: i32, dz: i32) -> Option<Self> {
        Some(Self::new(self.x.checked_add(dx)?, self.z.checked_add(dz)?))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RegionPos {
    pub x: i32,
    pub z: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum Face {
    Top,
    Bottom,
    North,
    South,
    East,
    West,
}

impl Face {
    pub const ALL: [Self; 6] = [
        Self::Top,
        Self::Bottom,
        Self::North,
        Self::South,
        Self::East,
        Self::West,
    ];

    pub const fn normal(self) -> IVec3 {
        match self {
            Self::Top => IVec3::Y,
            Self::Bottom => IVec3::NEG_Y,
            Self::North => IVec3::NEG_Z,
            Self::South => IVec3::Z,
            Self::East => IVec3::X,
            Self::West => IVec3::NEG_X,
        }
    }

    pub const fn opposite(self) -> Face {
        Self::ALL[self as usize ^ 1]
    }

    pub const fn shade(self) -> f32 {
        match self {
            Self::Top => 1.0,
            Self::Bottom => 0.5,
            Self::North | Self::South => 0.8,
            Self::East | Self::West => 0.7,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn euclidean_chunk_region_round_trip() {
        for x in [
            i32::MIN,
            -513,
            -512,
            -511,
            -17,
            -16,
            -15,
            -1,
            0,
            1,
            15,
            16,
            17,
            511,
            512,
            513,
            i32::MAX,
        ] {
            let block = BlockPos::new(x, 255, !x);
            let pos = block.chunk();
            let local = block.local().unwrap();
            let (ox, oz) = pos.origin();
            assert_eq!(block.x, ox + i32::from(local.x));
            assert_eq!(block.z, oz + i32::from(local.z));
            let (cx, cz) = pos.region_local();
            assert_eq!(pos.x, pos.region().x * 32 + i32::from(cx));
            assert_eq!(pos.z, pos.region().z * 32 + i32::from(cz));
        }
        assert_eq!(BlockPos::new(0, -1, 1).local(), None);
        assert_eq!(BlockPos::new(0, 256, 1).local(), None);
        assert_eq!(
            BlockPos::from_point(Vec3::splat(-0.1)).chunk(),
            ChunkPos::new(-1, -1)
        );
    }

    #[test]
    fn face_pairs_have_opposite_unit_normals() {
        for face in Face::ALL {
            assert_eq!(face.normal().length_squared(), 1);
            assert_eq!(face.normal(), -face.opposite().normal());
        }
    }
}

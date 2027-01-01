//! A survey cell owns one reservation, including paths and a canopy buffer.
//! The inset makes reservations disjoint even at the maximum ferry span.
use super::{Atlas, Feature, Key, Sampler, id, mix};
use crate::MapWater;
use zc_voxel::{BlockId as B, Chunk};

const CELL: i64 = 128;
const DIRECTIONS: [Key; 4] = [(1, 0), (0, 1), (-1, 0), (0, -1)];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Landmark {
    Ferry,
    Beacon,
    Mine,
    Courtyard,
    Hull,
    Harbor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Site {
    pub kind: Landmark,
    pub center: (i64, i64),
    pub floor: i32,
    pub direction: (i64, i64),
    key: u64,
    banks: [i64; 2],
}

impl Atlas {
    /// Prepare the reservation once before dispatching the 3×3 collision
    /// neighborhood of a saved player. Include neighboring canopy roots
    /// and the rest of each root's site cell.
    pub fn prepare_arrival(&self, x: i32, z: i32) {
        self.start_near((x.into(), z.into()), 32 + 3 + CELL + 48);
    }

    /// Report the accepted plan in the survey cell containing this point.
    pub fn site(&self, x: i32, z: i32) -> Option<Site> {
        Site::plan(&mut Sampler::new(self), (x.into(), z.into()))
    }
}

impl Site {
    pub(super) fn cell((x, z): Key) -> Key {
        (x.div_euclid(CELL), z.div_euclid(CELL))
    }

    pub(super) fn plan(sampler: &mut Sampler<'_>, point: Key) -> Option<Self> {
        let cell = Self::cell(point);
        let roll = id(sampler.atlas.seed ^ 500, cell);
        if roll % 7 < 2 {
            return None;
        }
        // A proposal can be anywhere in this cell, with a 48-block buffer.
        let start = sampler.atlas.start_near(point, CELL + 48);
        for attempt in 0..4 {
            let key = mix(roll ^ attempt);
            let x = cell.0 * CELL + 26 + (key % 76) as i64;
            let z = cell.1 * CELL + 26 + (mix(key) % 76) as i64;
            if start.is_some_and(|s| x.abs_diff(s.x.into()) < 48 && z.abs_diff(s.z.into()) < 48) {
                continue;
            }
            let c = sampler.sample(x, z, 0.);
            let mut site = Self {
                kind: Landmark::Beacon,
                center: (x, z),
                floor: c.height,
                direction: DIRECTIONS[(key % 4) as usize],
                key,
                banks: [0, 0],
            };
            let mut at = |d: Key, n: i64| sampler.sample(x + n * d.0, z + n * d.1, 0.);
            match c.water {
                MapWater::Ocean => {
                    if !(48..=60).contains(&c.height) {
                        continue;
                    }
                    site.kind = if c.feature == Feature::Reef {
                        Landmark::Hull
                    } else if key % 8 == 1 && c.height >= 54 {
                        Landmark::Courtyard
                    } else {
                        continue;
                    };
                    if DIRECTIONS.iter().all(|&d| {
                        let p = at(d, 6);
                        p.water == MapWater::Ocean && p.height.abs_diff(c.height) <= 2
                    }) {
                        return Some(site);
                    }
                }
                MapWater::Inland => {
                    if c.feature == Feature::Lake {
                        continue;
                    }
                    for d in DIRECTIONS[..2].iter().copied() {
                        let mut banks = [0; 2];
                        for (end, sign) in banks.iter_mut().zip([-1, 1]) {
                            for n in 1..=16 {
                                let p = at(d, n * sign);
                                if p.water == MapWater::None {
                                    if p.height.abs_diff(c.level) <= 1 {
                                        *end = n * sign;
                                    }
                                    break;
                                }
                                if p.level != c.level {
                                    break;
                                }
                            }
                        }
                        if banks[0] < 0 && banks[1] > 0 && banks[1] - banks[0] >= 10 {
                            site.kind = Landmark::Ferry;
                            site.direction = d;
                            site.banks = banks;
                            site.floor = c.level + 1;
                            return Some(site);
                        }
                    }
                }
                MapWater::None => {
                    for d in DIRECTIONS {
                        let front = at(d, 12);
                        let back = at(d, -10);
                        if front.water == MapWater::Ocean
                            && c.height <= 67
                            && back.water == MapWater::None
                            && back.height.abs_diff(c.height) <= 2
                            && front.height <= 63
                        {
                            site.kind = Landmark::Harbor;
                            site.direction = d;
                            site.floor = c.height.max(65);
                            return Some(site);
                        }
                        if c.height > 89
                            && front.height >= c.height + 5
                            && back.height <= c.height + 1
                            && front.water == MapWater::None
                            && back.water == MapWater::None
                            && at(d, 6).height >= c.height + 3
                            && key % 3 == 1
                        {
                            site.kind = Landmark::Mine;
                            site.direction = d;
                            return Some(site);
                        }
                    }
                    if (c.feature == Feature::Bluff || c.relief.ridge > 0.3)
                        && key % 5 == 1
                        && DIRECTIONS
                            .iter()
                            .all(|&d| at(d, 4).height.abs_diff(c.height) <= 2)
                    {
                        return Some(site);
                    }
                }
            }
        }
        None
    }

    fn local(self, (x, z): Key) -> Key {
        let (x, z) = (x - self.center.0, z - self.center.1);
        let (dx, dz) = self.direction;
        (x * dx + z * dz, z * dx - x * dz)
    }

    pub(super) fn reserves(self, p: Key, margin: i64) -> bool {
        let (u, v) = self.local(p);
        let (lo, hi, w) = match self.kind {
            Landmark::Ferry => (self.banks[0] - 5, self.banks[1] + 5, 3),
            Landmark::Mine => (-6, 14, 4),
            Landmark::Harbor => (-11, 13, 10),
            Landmark::Beacon => (-7, 4, 4),
            Landmark::Courtyard => (-6, 6, 6),
            Landmark::Hull => (-7, 7, 3),
        };
        (lo - margin..=hi + margin).contains(&u) && v.abs() <= w + margin
    }

    /// A stamp is a vertical slice. The supporting terrain was generated by
    /// the same sampler. No column reads a neighbor's decorations or voxels.
    pub(super) fn stamp(self, chunk: &mut Chunk, i: usize, p: Key) {
        let (u, v) = self.local(p);
        let (a, b) = (u.abs(), v.abs());
        let ground = chunk.heightmap[i] as i32;
        let floor = self.floor;
        let hash = id(self.key, p);
        let stone = if hash % 5 < 2 {
            B::MOSSY_COBBLESTONE
        } else {
            B::COBBLESTONE
        };
        let timber = if self.key & 16 == 0 {
            B::SPRUCE_LOG
        } else {
            B::WOOD
        };
        let mut set = |y: i32, block: B| chunk.blocks[i + (floor + y + 64) as usize * 256] = block;
        let mut base = |material: B| {
            for y in (ground - floor + 1).min(0)..=0 {
                set(y, material);
            }
        };
        match self.kind {
            Landmark::Beacon => {
                if a.max(b) <= 3 {
                    base(stone);
                    let height = 8 + (self.key % 5) as i32;
                    let edge = a.max(b);
                    for y in 1..=height {
                        let radius = if y < 4 { 2 } else { 1 };
                        if (edge == radius || (y == 3 && edge == 1))
                            && !(u == -radius && v == 0 && y < 3)
                        {
                            set(y, stone);
                        } else if edge < radius {
                            set(y, B::AIR);
                        }
                    }
                    if edge <= 2 {
                        set(height + 1, B::STONE);
                        if edge == 0 {
                            set(height + 2, B::GLOWSTONE);
                        }
                        if edge == 2 && !hash.is_multiple_of(4) {
                            set(height + 2, stone);
                        }
                    }
                } else if u < 0 && b <= 1 {
                    set(ground - floor, B::GRAVEL);
                }
            }
            Landmark::Mine => {
                if u >= 0 && b <= 2 {
                    base(if b == 2 { stone } else { B::GRAVEL });
                    let frame = u % 4 == 0;
                    for y in 1..=4 {
                        let material = if frame && (b == 2 || y == 4) {
                            timber
                        } else if u >= 12 && y <= 1 + (hash % 3) as i32 {
                            if b == 1 { B::IRON_ORE } else { stone }
                        } else if b == 2 && u > 5 {
                            if y == 2 && hash % 3 == 1 {
                                B::IRON_ORE
                            } else {
                                B::STONE
                            }
                        } else {
                            B::AIR
                        };
                        set(y, material);
                    }
                } else if u < 0 && b <= 1 {
                    set(ground - floor, B::GRAVEL);
                }
            }
            Landmark::Ferry => {
                let end = if 2 * u < self.banks[0] + self.banks[1] {
                    self.banks[0]
                } else {
                    self.banks[1]
                };
                let offset = (u - end) * end.signum();
                if (-3..=1).contains(&offset) && b <= 1 {
                    if b == 1 && (offset == -3 || offset == 1) {
                        base(timber);
                        set(1, timber);
                        if offset == 1 && v == 1 {
                            set(2, timber);
                            set(3, B::GLOWSTONE);
                        }
                    } else {
                        set(0, B::WOOD);
                    }
                } else if offset > 1 && b <= 1 {
                    set(ground - floor, B::GRAVEL);
                }
            }
            Landmark::Courtyard => {
                if a.max(b) <= 6 {
                    base(if hash % 7 == 1 { B::GRAVEL } else { stone });
                    if a.max(b) == 6 && !(u == -6 && b <= 1) {
                        let height = if a == b { 5 } else { (hash % 4) as i32 };
                        for y in 1..=height {
                            set(y, stone);
                        }
                    } else if a.max(b) == 2 {
                        set(1, B::STONE);
                    }
                }
            }
            Landmark::Hull => {
                let width = if a >= 6 {
                    1
                } else if a >= 4 {
                    2
                } else {
                    3
                };
                if b <= width {
                    base(timber);
                    let ribs = b == width || a == 7;
                    if ribs {
                        for y in 1..=1 + (hash % 3) as i32 {
                            set(y, timber);
                        }
                    }
                    if u == -2 && v == 0 {
                        for y in 1..=6 {
                            set(y, B::WOOD);
                        }
                    }
                    if u == 3 && b < width {
                        set(1, B::WOOD);
                    }
                }
            }
            Landmark::Harbor => {
                if u >= 0 && b <= 1 {
                    if b == 1 && u % 4 == 0 {
                        base(timber);
                        set(1, timber);
                    } else {
                        set(0, B::WOOD);
                    }
                } else if u < 0 && (b <= 1 || ((u + 6).abs() <= 1 && b < 4)) {
                    base(B::GRAVEL);
                } else if (u + 6).abs() <= 3 && (b - 7).abs() <= 3 {
                    let wall = (u + 6).abs() == 3 || (b - 7).abs() == 3;
                    base(stone);
                    for y in 1..=3 {
                        let block = if !wall || (u == -6 && b == 4 && y < 3) {
                            B::AIR
                        } else if y == 2 && u == -3 && b == 7 {
                            B::GLASS
                        } else {
                            timber
                        };
                        set(y, block);
                    }
                    let roof = 4 + (3 - (b - 7).abs()) as i32 / 2;
                    if (u + 6).abs() == 3 {
                        for y in 4..roof {
                            set(y, timber);
                        }
                    }
                    set(roof, B::STONE);
                }
            }
        }
    }
}

#[test]
fn ferry_excludes_the_trunk_and_the_crown_in_the_next_cell() {
    use super::ecology;
    use zc_voxel::{ChunkPos, WorldBounds};
    let atlas = Atlas::new(42);
    // A real tree rooted two blocks east of the x=-1920 cell boundary.
    // Place a maximum-length west landing at the minimum site inset.
    let ferry = Site {
        kind: Landmark::Ferry,
        center: (-1920 + 26, -92),
        floor: 68,
        direction: (1, 0),
        key: 0,
        banks: [-16, 6],
    };
    let stamp = |x, reserved| {
        let pos = ChunkPos::from_world(x, -92);
        let origin = (i64::from(pos.x) * 16, i64::from(pos.z) * 16);
        let mut chunk = Chunk::with_bounds(pos, WorldBounds::Tall);
        let site_at = |p| (reserved && Site::cell(p) == Site::cell(ferry.center)).then_some(ferry);
        ecology::stamp(
            &mut chunk,
            origin,
            &mut Sampler::new(&atlas),
            site_at(origin),
            |_, p| site_at(p),
        );
        chunk
    };
    assert_ne!(stamp(-1918, false).block(2, 69 + 64, 4), B::AIR);
    assert!(stamp(-1921, false).block(15, 75 + 64, 4).is_leaves());
    assert_eq!(stamp(-1921, true).block(15, 75 + 64, 4), B::AIR);
    assert_eq!(stamp(-1918, true).block(2, 69 + 64, 4), B::AIR);
}

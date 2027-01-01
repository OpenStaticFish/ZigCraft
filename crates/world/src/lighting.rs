//! Lighting is a local fixed point. Worker-owned chunks start with vertical
//! sunlight and emissions. On arrival, edits and eviction the owner queues
//! only changed sources and boundary cells, then revisits adjacent cells
//! whenever an input rises or falls. The same relaxation handles removals.

use crate::{World, section_mask};
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use zc_voxel::{
    BlockId, BlockPos, CHUNK_AREA, Chunk, ChunkPos, GeneratorId, LocalPos, PackedLight, WorldBounds,
};

#[test]
fn tall_light_and_wet_cells_cross_local_section_boundaries() {
    let key = ChunkPos::new(-1, 1);
    let mut c = Chunk::with_bounds(key, WorldBounds::Tall);
    c.set_block(0, 255, 0, BlockId::GLOWSTONE);
    c.set_block(1, 63, 1, BlockId::KELP);
    c.set_block(1, 64, 1, BlockId::WATER);
    c.set_block(15, 383, 15, BlockId::WATER);
    initialize(&mut c);
    assert_eq!(c.light_at(0, 192, 0).sky(), 15);
    assert_ne!(c.light_at(0, 192, 0).rgb(), [0; 3]);
    assert_eq!(c.light_at(15, 318, 15).sky(), 14);
    let mask = crate::WaterMask::from_chunk(&c);
    assert_eq!(mask.bytes(), 12288);
    assert!(mask.contains(BlockPos::new(-15, -1, 17)));
    assert!(mask.contains(BlockPos::new(-1, 319, 31)));
    assert!(!mask.contains(BlockPos::new(-1, 320, 31)));
    let mut frontier = Frontier::default();
    for i in [65535, 65536, 98303] {
        frontier.push_local(key, i);
    }
    for i in [65535, 65536, 98303] {
        assert_eq!(frontier.pop(), Some((key, i)));
    }
}

/// Direct sunlight can only change at the first opaque block and at most
/// five water cells (15 → 13 → 11 → 9 → 7 → 6). Keep those heights per
/// column instead of storing an extra full-sized light field.
#[derive(Clone, Copy, Default)]
pub(crate) struct SunColumn {
    floor: u16,
    water: [u16; 5],
}

impl SunColumn {
    pub(crate) fn read(chunk: &Chunk, column: usize) -> Self {
        let mut sun = Self::default();
        let mut water = 0;
        for y in (0..chunk.bounds().height()).rev() {
            let block = chunk.blocks[y * CHUNK_AREA + column];
            if block.def().is_opaque() {
                sun.floor = y as u16 + 1;
                break;
            }
            if block == BlockId::WATER && water < sun.water.len() {
                sun.water[water] = y as u16;
                water += 1;
            }
        }
        sun
    }

    fn direct(self, y: u16) -> u8 {
        if y < self.floor {
            return 0;
        }
        if y >= self.water[0] {
            return 15;
        }
        let depth = self.water.iter().take_while(|&&height| height > y).count();
        [15, 13, 11, 9, 7, 6][depth]
    }
}

fn combine(a: PackedLight, b: PackedLight) -> PackedLight {
    let [r, g, l] = a.rgb();
    let [x, y, z] = b.rgb();
    PackedLight::new(a.sky().max(b.sky()), r.max(x), g.max(y), l.max(z))
}

fn attenuate(source: PackedLight, target: BlockId) -> PackedLight {
    let [r, g, b] = source.rgb().map(|v| v.saturating_sub(1));
    PackedLight::new(
        source.sky().saturating_sub(target.light_attenuation()),
        r,
        g,
        b,
    )
}

fn adjacent(i: usize, volume: usize) -> [Option<usize>; 6] {
    let x = i % 16;
    let z = (i / 16) % 16;
    [
        (x > 0).then_some(i.wrapping_sub(1)),
        (x < 15).then_some(i + 1),
        (z > 0).then_some(i.wrapping_sub(16)),
        (z < 15).then_some(i + 16),
        i.checked_sub(CHUNK_AREA),
        (i + CHUNK_AREA < volume).then_some(i + CHUNK_AREA),
    ]
}

/// Reproduce the generator's historical five-direction sky sweep, before
/// reconciling the chunk with the six-direction resident lighting graph.
pub fn seed_generation(chunk: &mut Chunk, id: GeneratorId) {
    if id == GeneratorId::Continents {
        return seed(chunk, None);
    }
    let emit = matches!(id, GeneratorId::Overworld | GeneratorId::ShadowTest);
    seed(chunk, Some(emit));
}

pub(crate) fn initialize(chunk: &mut Chunk) -> Box<[SunColumn; CHUNK_AREA]> {
    seed(chunk, None);
    Box::new(std::array::from_fn(|i| SunColumn::read(chunk, i)))
}

fn seed(chunk: &mut Chunk, legacy: Option<bool>) {
    let mut queue = VecDeque::new();
    for column in 0..CHUNK_AREA {
        let mut sky = 15;
        for y in (0..chunk.bounds().height()).rev() {
            let i = y * CHUNK_AREA + column;
            let block = chunk.blocks[i];
            let def = block.def();
            if def.is_opaque() {
                sky = 0;
            }
            let [r, g, b] = if legacy == Some(false) {
                [0; 3]
            } else {
                def.light_emission
            };
            chunk.light[i] = PackedLight::new(sky, r, g, b);
            if r | g | b != 0 {
                queue.push_back(i);
            }
            if sky != 0 || legacy.is_some() && !def.is_opaque() {
                sky = block.attenuate_vertical_skylight(sky);
            }
        }
    }
    // Seed only the open edges of the direct field. A completely open sky
    // never enters the queue.
    for i in 0..chunk.blocks.len() {
        let block = chunk.blocks[i];
        let value = chunk.light[i];
        if value.sky() >= 14 || block.def().is_opaque() {
            continue;
        }
        let mut brightest = 0;
        for j in adjacent(i, chunk.blocks.len()).into_iter().flatten() {
            if legacy.is_some() && j + CHUNK_AREA == i {
                continue;
            }
            brightest = brightest.max(chunk.light[j].sky());
        }
        let sky = brightest.saturating_sub(block.light_attenuation());
        if sky > value.sky() {
            chunk.light[i] = value.with_sky(sky);
            queue.push_back(i);
        }
    }
    while let Some(i) = queue.pop_front() {
        let source = chunk.light[i];
        for j in adjacent(i, chunk.blocks.len()).into_iter().flatten() {
            let block = chunk.blocks[j];
            if block.def().is_opaque() {
                continue;
            }
            let mut incoming = attenuate(source, block);
            if legacy.is_some() && j == i + CHUNK_AREA {
                incoming = incoming.with_sky(0);
            }
            let before = chunk.light[j];
            let after = combine(before, incoming);
            if after != before {
                chunk.light[j] = after;
                queue.push_back(j);
            }
        }
    }
}

struct Pending {
    bits: Box<[u64; WorldBounds::Tall.volume() / 64]>,
    queue: VecDeque<u32>,
}

impl Default for Pending {
    fn default() -> Self {
        Self {
            bits: Box::new([0; WorldBounds::Tall.volume() / 64]),
            queue: VecDeque::new(),
        }
    }
}

/// The bitsets put a hard upper bound of one outstanding obligation per
/// resident voxel. Rotate between active chunks so edits in a later chunk
/// cannot starve behind a large removal wave. Recycle empty queues.
#[derive(Default)]
pub(crate) struct Frontier {
    active: VecDeque<ChunkPos>,
    pending: HashMap<ChunkPos, Pending>,
    free: Vec<Pending>,
    count: usize,
}

impl Frontier {
    pub(crate) fn len(&self) -> usize {
        self.count
    }

    /// Direct light changes are vertical in one column. A propagation wave
    /// can travel at most 14 cells, so no source outside this 3×3 window can
    /// influence a chunk before crossing another queued boundary.
    pub(crate) fn settled(&self, pos: ChunkPos) -> bool {
        self.count == 0
            || (-1..=1).all(|dz| {
                (-1..=1).all(|dx| {
                    !self
                        .pending
                        .contains_key(&ChunkPos::new(pos.x + dx, pos.z + dz))
                })
            })
    }

    pub(crate) fn discard(&mut self, pos: ChunkPos) {
        if let Some(removed) = self.pending.remove(&pos) {
            self.count -= removed.queue.len();
            self.active.retain(|&key| key != pos);
        }
    }

    fn push_local(&mut self, pos: ChunkPos, index: usize) {
        let pending = self.pending.entry(pos).or_insert_with(|| {
            self.active.push_back(pos);
            self.free.pop().unwrap_or_default()
        });
        let entry = &mut pending.bits[index / 64];
        let mask = 1u64 << (index % 64);
        if *entry & mask == 0 {
            *entry |= mask;
            pending
                .queue
                .push_back(index.try_into().expect("column index"));
            self.count += 1;
        }
    }

    fn pop(&mut self) -> Option<(ChunkPos, usize)> {
        let key = self.active.pop_front()?;
        let pending = self.pending.get_mut(&key).unwrap();
        let i = pending.queue.pop_front().unwrap() as usize;
        pending.bits[i / 64] &= !(1 << (i % 64));
        self.count -= 1;
        if pending.queue.is_empty() {
            let empty = self.pending.remove(&key).unwrap();
            if self.free.len() < 16 && empty.queue.capacity() <= 4096 {
                self.free.push(empty);
            }
        } else {
            self.active.push_back(key);
        }
        Some((key, i))
    }
}

/// Avoid hashing six global coordinates on every relaxation. Interior
/// neighbors can read the same chunk by index. The four horizontal edge
/// cases wrap the local coordinate and advance the chunk key together.
fn world_neighbors(
    key: ChunkPos,
    i: usize,
    local: LocalPos,
    volume: usize,
) -> [Option<(ChunkPos, usize)>; 6] {
    let ChunkPos { x, z } = key;
    [
        Some(if local.x == 0 {
            (ChunkPos::new(x - 1, z), i + 15)
        } else {
            (key, i - 1)
        }),
        Some(if local.x == 15 {
            (ChunkPos::new(x + 1, z), i - 15)
        } else {
            (key, i + 1)
        }),
        Some(if local.z == 0 {
            (ChunkPos::new(x, z - 1), i + 240)
        } else {
            (key, i - 16)
        }),
        Some(if local.z == 15 {
            (ChunkPos::new(x, z + 1), i - 240)
        } else {
            (key, i + 16)
        }),
        i.checked_sub(CHUNK_AREA).map(|below| (key, below)),
        (i + CHUNK_AREA < volume).then_some((key, i + CHUNK_AREA)),
    ]
}

impl World {
    /// Recheck seams in both directions on arrival. On removal, seed only
    /// survivors which may have depended on light from the departing chunk.
    pub(crate) fn seams(&mut self, source: &Chunk, removing: bool) {
        for (dx, dz) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
            let Some(other) = source.pos.checked_offset(dx, dz) else {
                continue;
            };
            let Some(neighbor) = self.chunks.get(&other) else {
                continue;
            };
            for h in 0..16 {
                let x = if dx == 0 {
                    h
                } else if dx < 0 {
                    0
                } else {
                    15
                };
                let z = if dz == 0 {
                    h
                } else if dz < 0 {
                    0
                } else {
                    15
                };
                let col_a = Chunk::index(x, 0, z);
                let col_b = Chunk::index(
                    if dx == 0 { x } else { 15 - x },
                    0,
                    if dz == 0 { z } else { 15 - z },
                );
                for y in 0..source.bounds().height() {
                    let i = y * CHUNK_AREA + col_a;
                    let j = y * CHUNK_AREA + col_b;
                    let a = source.light[i];
                    let b = neighbor.chunk.light[j];
                    if a == b {
                        continue;
                    }
                    let block = neighbor.chunk.blocks[j];
                    if !block.def().is_opaque() {
                        let incoming = attenuate(a, block);
                        if removing && incoming != PackedLight::DARK || combine(incoming, b) != b {
                            self.light_queue.push_local(other, j);
                        }
                    }
                    let block = source.blocks[i];
                    if !removing && !block.def().is_opaque() && combine(attenuate(b, block), a) != a
                    {
                        self.light_queue.push_local(source.pos, i);
                    }
                }
            }
        }
    }

    pub(crate) fn relight_column(&mut self, pos: BlockPos) {
        let key = pos.chunk();
        let entry = self.chunks.get_mut(&key).unwrap();
        let bounds = entry.chunk.bounds();
        let index = pos.local_in(bounds).unwrap().index();
        let column = index % CHUNK_AREA;
        let before = entry.sun[column];
        let now = SunColumn::read(&entry.chunk, column);
        entry.sun[column] = now;
        for y in 0..bounds.height() as u16 {
            if before.direct(y) != now.direct(y) {
                self.light_queue
                    .push_local(key, usize::from(y) * CHUNK_AREA + column);
            }
        }
        self.light_queue.push_local(key, index);
    }

    pub(crate) fn process_light(&mut self, budget: usize) {
        for _ in 0..budget {
            let Some((key, i)) = self.light_queue.pop() else {
                break;
            };
            let Some(entry) = self.chunks.get(&key) else {
                continue;
            };
            let local = LocalPos {
                x: (i % 16) as u8,
                y: (i / CHUNK_AREA) as u16,
                z: ((i / 16) % 16) as u8,
            };
            let neighbors = world_neighbors(key, i, local, entry.chunk.blocks.len());
            let block = entry.chunk.blocks[i];
            let [r, g, b] = block.def().light_emission;
            let sky = entry.sun[i % CHUNK_AREA].direct(local.y);
            let mut light = PackedLight::new(sky, r, g, b);
            if !block.def().is_opaque() {
                let mut incoming = PackedLight::DARK;
                for (other, index) in neighbors.into_iter().flatten() {
                    let source = if other == key {
                        entry
                    } else if let Some(source) = self.chunks.get(&other) {
                        source
                    } else {
                        continue;
                    };
                    incoming = combine(incoming, source.chunk.light[index]);
                }
                light = combine(light, attenuate(incoming, block));
            }
            if entry.chunk.light[i] == light {
                continue;
            }
            let entry = self.chunks.get_mut(&key).unwrap();
            Arc::make_mut(&mut entry.chunk).light[i] = light;
            entry.modified_light();
            self.invalidate(key, local, section_mask(local.y));
            let entry = &self.chunks[&key];
            for (other, index) in neighbors.into_iter().flatten() {
                let target = if other == key {
                    entry
                } else if let Some(target) = self.chunks.get(&other) {
                    target
                } else {
                    continue;
                };
                if !target.chunk.blocks[index].def().is_opaque() {
                    self.light_queue.push_local(other, index);
                }
            }
        }
    }
}

//! Craftination chunk versions 2 and 3 retain the historical payload checksum.
//! Version 4 includes the coordinates, flags and section directory in its CRC.
//! Keep the serialized representation independent of native layout and endianness.

use crate::{Error, Result};
use zc_voxel::{Biome, BlockId, Chunk, ChunkPos, PackedLight, SECTION_VOLUME, WorldBounds};

const MAGIC: u32 = 0x5a43_4b00;
pub const VERSION: u8 = 3;
pub const HEADER_SIZE: usize = 18;
const LIGHT: u8 = 1;
const BIOMES: u8 = 2;
const HEIGHT: u8 = 4;
const LIGHT_CURRENT: u8 = 8;
const BLOCK_COUNT: usize = 16 * 256 * 16;
const COLUMNS: usize = 16 * 16;
pub const TALL_VERSION: u8 = 4;
const TALL: WorldBounds = WorldBounds::Tall;
const DIRECTORY: usize = HEADER_SIZE + 4;
const COLUMNS_START: usize = DIRECTORY + TALL.sections() * 2;
const DATA: usize = COLUMNS_START + COLUMNS * 3;
const FULL: usize = SECTION_VOLUME * 3;
pub const MAX_SIZE: usize = DATA + TALL.volume() * 3;

pub struct SavedChunk {
    pub chunk: Chunk,
    /// An edit can be stored before its light has been reconciled. Never use
    /// the light values from such a record as sources for the next generation.
    pub lighting_current: bool,
}

fn encoded_len(flags: u8) -> usize {
    HEADER_SIZE
        + BLOCK_COUNT
        + if flags & LIGHT != 0 {
            BLOCK_COUNT * 2
        } else {
            0
        }
        + if flags & BIOMES != 0 { COLUMNS } else { 0 }
        + if flags & HEIGHT != 0 { COLUMNS * 2 } else { 0 }
}

pub fn encode(chunk: &Chunk, lighting_current: bool) -> Vec<u8> {
    if chunk.bounds() == TALL {
        return encode_tall(chunk, lighting_current);
    }
    let mut flags = BIOMES | HEIGHT;
    if lighting_current {
        flags |= LIGHT_CURRENT;
    }
    if chunk.light.iter().any(|light| light.0 != 0) {
        flags |= LIGHT;
    }
    let mut out = Vec::with_capacity(encoded_len(flags));
    out.extend(MAGIC.to_le_bytes());
    out.extend([VERSION, flags, 0, 0, 0, 0]);
    out.extend(chunk.pos.x.to_le_bytes());
    out.extend(chunk.pos.z.to_le_bytes());
    out.extend(chunk.blocks.iter().map(|id| id.0));
    if flags & LIGHT != 0 {
        for light in chunk.light.iter() {
            out.extend(light.0.to_le_bytes());
        }
    }
    out.extend(chunk.biomes.iter().map(|id| *id as u8));
    for height in chunk.heightmap.iter() {
        out.extend(height.to_le_bytes());
    }
    debug_assert_eq!(out.len(), encoded_len(flags));
    let crc = crc32fast::hash(&out[HEADER_SIZE..]);
    out[6..10].copy_from_slice(&crc.to_le_bytes());
    out
}

pub fn decode(bytes: &[u8], expected: Option<ChunkPos>) -> Result<SavedChunk> {
    if bytes.len() < HEADER_SIZE {
        return Err(Error::Length);
    }
    if bytes[..4] != MAGIC.to_le_bytes() {
        return Err(Error::Magic);
    }
    let version = bytes[4];
    if !matches!(version, 2 | VERSION | TALL_VERSION) {
        return Err(Error::Version(version));
    }
    let flags = bytes[5];
    if flags & 0xf0 != 0 {
        return Err(Error::Flags(flags));
    }
    if version != TALL_VERSION && bytes.len() != encoded_len(flags) {
        return Err(Error::Length);
    }
    let pos = ChunkPos::new(
        i32::from_le_bytes(bytes[10..14].try_into().unwrap()),
        i32::from_le_bytes(bytes[14..18].try_into().unwrap()),
    );
    if let Some(requested) = expected
        && pos != requested
    {
        return Err(Error::Coordinates {
            requested,
            found: pos,
        });
    }
    if version == TALL_VERSION {
        return decode_tall(bytes, pos);
    }
    let mut payload = &bytes[HEADER_SIZE..];
    if bytes[6..10] != crc32fast::hash(payload).to_le_bytes() {
        return Err(Error::Checksum);
    }
    // All sections have exact sizes checked before allocating or decoding.
    let mut chunk = Chunk::new(pos);
    let (blocks, rest) = payload.split_at(BLOCK_COUNT);
    payload = rest;
    for (dst, &src) in chunk.blocks.iter_mut().zip(blocks) {
        *dst = BlockId(src);
    }
    if flags & LIGHT != 0 {
        let (values, rest) = payload.split_at(BLOCK_COUNT * 2);
        payload = rest;
        for (dst, pair) in chunk.light.iter_mut().zip(values.as_chunks::<2>().0) {
            *dst = PackedLight(u16::from_le_bytes(*pair));
        }
    } else {
        chunk.light.fill(PackedLight(0));
    }
    if flags & BIOMES != 0 {
        let (values, rest) = payload.split_at(COLUMNS);
        payload = rest;
        for (dst, &byte) in chunk.biomes.iter_mut().zip(values) {
            *dst = Biome::try_from(byte).map_err(|_| Error::Biome(byte))?;
        }
    } else {
        chunk.biomes.fill(Biome::Plains);
    }
    if flags & HEIGHT != 0 {
        for (dst, pair) in chunk.heightmap.iter_mut().zip(payload.as_chunks::<2>().0) {
            *dst = i16::from_le_bytes(*pair);
        }
    } else {
        chunk.heightmap.fill(0);
    }
    Ok(SavedChunk {
        chunk,
        lighting_current: version == VERSION && flags & LIGHT_CURRENT != 0,
    })
}

fn checksum(bytes: &[u8]) -> [u8; 4] {
    let mut crc = crc32fast::Hasher::new();
    crc.update(&bytes[..6]);
    crc.update(&bytes[10..]);
    crc.finalize().to_le_bytes()
}

// Each directory entry is an exact byte length. Zero means dark air;
// three bytes encode a uniform block/light pair (including sunlit air).
fn encode_tall(chunk: &Chunk, current: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(MAX_SIZE);
    out.extend(MAGIC.to_le_bytes());
    out.extend([
        TALL_VERSION,
        BIOMES | HEIGHT | LIGHT | if current { LIGHT_CURRENT } else { 0 },
        0,
        0,
        0,
        0,
    ]);
    out.extend(chunk.pos.x.to_le_bytes());
    out.extend(chunk.pos.z.to_le_bytes());
    out.extend((TALL.min_y() as i16).to_le_bytes());
    out.extend((TALL.max_y_exclusive() as i16).to_le_bytes());
    out.resize(COLUMNS_START, 0);
    out.extend(chunk.biomes.iter().map(|b| *b as u8));
    for h in &*chunk.heightmap {
        out.extend(h.to_le_bytes());
    }
    for (slot, (blocks, light)) in chunk
        .blocks
        .as_chunks::<SECTION_VOLUME>()
        .0
        .iter()
        .zip(chunk.light.as_chunks::<SECTION_VOLUME>().0)
        .enumerate()
    {
        let start = out.len();
        if blocks.iter().all(|&b| b == blocks[0]) && light.iter().all(|&l| l == light[0]) {
            if blocks[0] != BlockId::AIR || light[0] != PackedLight::DARK {
                out.push(blocks[0].0);
                out.extend(light[0].0.to_le_bytes());
            }
        } else {
            for (b, l) in blocks.iter().zip(light) {
                out.push(b.0);
                out.extend(l.0.to_le_bytes());
            }
        }
        let len = (out.len() - start) as u16;
        let i = DIRECTORY + slot * 2;
        out[i..i + 2].copy_from_slice(&len.to_le_bytes());
    }
    let crc = checksum(&out);
    out[6..10].copy_from_slice(&crc);
    out
}

fn decode_tall(bytes: &[u8], pos: ChunkPos) -> Result<SavedChunk> {
    if !(DATA..=MAX_SIZE).contains(&bytes.len()) {
        return Err(Error::Length);
    }
    if bytes[5] & !LIGHT_CURRENT != BIOMES | HEIGHT | LIGHT {
        return Err(Error::Flags(bytes[5]));
    }
    if checksum(bytes) != bytes[6..10] {
        return Err(Error::Checksum);
    }
    let signed = |i: usize| i16::from_le_bytes([bytes[i], bytes[i + 1]]);
    if signed(18) != TALL.min_y() as i16 || signed(20) != TALL.max_y_exclusive() as i16 {
        return Err(Error::Layout);
    }
    let mut sizes = [0; TALL.sections()];
    for (slot, size) in sizes.iter_mut().enumerate() {
        *size = signed(DIRECTORY + 2 * slot) as usize;
        if !matches!(*size, 0 | 3 | FULL) {
            return Err(Error::Length);
        }
    }
    if DATA + sizes.iter().sum::<usize>() != bytes.len() {
        return Err(Error::Length);
    }
    let mut chunk = Chunk::with_bounds(pos, TALL);
    for i in 0..COLUMNS {
        let b = bytes[COLUMNS_START + i];
        chunk.biomes[i] = Biome::try_from(b).map_err(|_| Error::Biome(b))?;
        let h = signed(COLUMNS_START + COLUMNS + 2 * i);
        if h != TALL.empty_height() && !TALL.contains(h.into()) {
            return Err(Error::Layout);
        }
        chunk.heightmap[i] = h;
    }
    let mut payload = &bytes[DATA..];
    for (slot, size) in sizes.into_iter().enumerate() {
        let (cells, rest) = payload.split_at(size);
        payload = rest;
        let range = slot * SECTION_VOLUME..(slot + 1) * SECTION_VOLUME;
        let blocks = &mut chunk.blocks[range.clone()];
        let light = &mut chunk.light[range];
        if size == 3 {
            blocks.fill(BlockId(cells[0]));
            light.fill(PackedLight(u16::from_le_bytes([cells[1], cells[2]])));
        } else {
            for (i, &[b, lo, hi]) in cells.as_chunks::<3>().0.iter().enumerate() {
                blocks[i] = BlockId(b);
                light[i] = PackedLight(u16::from_le_bytes([lo, hi]));
            }
        }
    }
    Ok(SavedChunk {
        chunk,
        lighting_current: bytes[5] & LIGHT_CURRENT != 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_tall_corruption_even_with_recomputed_checksum() {
        let data = encode(&Chunk::with_bounds(ChunkPos::default(), TALL), true);
        for i in [
            HEADER_SIZE,
            DIRECTORY,
            DIRECTORY + 2,
            COLUMNS_START + COLUMNS + 1,
        ] {
            let mut bad = data.clone();
            bad[i] ^= 0x10;
            assert!(matches!(decode(&bad, None), Err(Error::Checksum)));
            let crc = checksum(&bad);
            bad[6..10].copy_from_slice(&crc);
            assert!(matches!(
                decode(&bad, None),
                Err(Error::Length | Error::Layout)
            ));
        }
    }
}

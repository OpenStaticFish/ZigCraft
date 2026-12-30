//! Craftination chunk versions 2 and 3. The checksum covers the payload only.
//! Keep the serialized representation independent of native layout and endianness.

use crate::{Error, Result};
use zc_voxel::{Biome, BlockId, Chunk, ChunkPos, PackedLight};

const MAGIC: u32 = 0x5a43_4b00;
pub const VERSION: u8 = 3;
pub const HEADER_SIZE: usize = 18;
const LIGHT: u8 = 1;
const BIOMES: u8 = 2;
const HEIGHT: u8 = 4;
const LIGHT_CURRENT: u8 = 8;
const BLOCK_COUNT: usize = 16 * 256 * 16;
const COLUMNS: usize = 16 * 16;
pub const MAX_SIZE: usize = HEADER_SIZE + BLOCK_COUNT * 3 + COLUMNS * 3;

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
    if !matches!(version, 2 | VERSION) {
        return Err(Error::Version(version));
    }
    let flags = bytes[5];
    if flags & 0xf0 != 0 {
        return Err(Error::Flags(flags));
    }
    if bytes.len() != encoded_len(flags) {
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

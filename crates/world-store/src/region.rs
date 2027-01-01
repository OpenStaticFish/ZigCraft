//! Region storage. One 4 KiB big-endian location table followed by
//! sector-aligned zlib records. There is no timestamp sector.

use crate::{Error, Result, atomic, codec};
use flate2::{Compression, Decompress, FlushDecompress, Status, write::ZlibEncoder};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use zc_voxel::{Chunk, ChunkPos};

const SECTOR: usize = 4096;
const SLOTS: usize = 32 * 32;
const ZLIB: u8 = 2;

pub fn filename(pos: ChunkPos) -> PathBuf {
    let region = pos.region();
    PathBuf::from(format!("r.{}.{}.mca", region.x, region.z))
}

fn legacy_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".legacy");
    name.into()
}

fn slot(pos: ChunkPos) -> usize {
    let (x, z) = pos.region_local();
    usize::from(x) + 32 * usize::from(z)
}

#[derive(Clone, Copy, Default)]
struct Location {
    sector: u32,
    count: u8,
}

impl Location {
    fn bytes(self) -> u64 {
        u64::from(self.count) * SECTOR as u64
    }

    fn start(self) -> u64 {
        u64::from(self.sector) * SECTOR as u64
    }
}

struct Region {
    file: File,
    table: [Location; SLOTS],
}

impl Region {
    fn open_live(path: &Path) -> Result<Option<Self>> {
        let region = Self::open(path)?;
        if region.is_none() && atomic::open_file(&legacy_path(path))?.is_some() {
            return Err(Error::Region("missing region with a legacy backup"));
        }
        Ok(region)
    }

    fn open(path: &Path) -> Result<Option<Self>> {
        let Some(mut file) = atomic::open_file(path)? else {
            return Ok(None);
        };
        let len = file.metadata()?.len();
        if len < SECTOR as u64 {
            return Err(Error::Region("truncated header"));
        }
        let mut bytes = [0; SECTOR];
        file.read_exact(&mut bytes)?;
        let mut table = [Location::default(); SLOTS];
        let mut ranges = Vec::new();
        for (entry, raw) in table.iter_mut().zip(bytes.as_chunks::<4>().0) {
            let value = u32::from_be_bytes(*raw);
            if value == 0 {
                continue;
            }
            entry.sector = value >> 8;
            entry.count = value as u8;
            if entry.sector == 0 || entry.count == 0 || entry.start() + entry.bytes() > len {
                return Err(Error::Region("slot outside region"));
            }
            ranges.push((entry.sector, entry.sector + u32::from(entry.count)));
        }
        ranges.sort_unstable();
        if ranges.windows(2).any(|pair| pair[0].1 > pair[1].0) {
            return Err(Error::Region("overlapping sectors"));
        }
        Ok(Some(Self { file, table }))
    }

    fn read_raw(&mut self, pos: ChunkPos) -> Result<Option<Vec<u8>>> {
        let location = self.table[slot(pos)];
        if location.count == 0 {
            return Ok(None);
        }
        self.file.seek(SeekFrom::Start(location.start()))?;
        let mut header = [0; 5];
        self.file.read_exact(&mut header)?;
        let length = u32::from_be_bytes(header[..4].try_into().unwrap());
        if length <= 1 || u64::from(length) + 4 > location.bytes() {
            return Err(Error::Region("payload exceeds its assigned sectors"));
        }
        if header[4] != ZLIB {
            return Err(Error::Compression(header[4]));
        }
        let mut compressed = vec![0; length as usize - 1];
        self.file.read_exact(&mut compressed)?;
        // Refuse trailing garbage and truncated streams. A decompression bomb
        // cannot allocate more than a single maximum-sized chunk.
        let mut out = vec![0; codec::MAX_SIZE + 1];
        let mut decoder = Decompress::new(true);
        let status = decoder
            .decompress(&compressed, &mut out, FlushDecompress::Finish)
            .map_err(|_| Error::Region("bad zlib stream"))?;
        if status != Status::StreamEnd || decoder.total_in() != compressed.len() as u64 {
            return Err(Error::Region("incomplete or oversized zlib stream"));
        }
        out.truncate(decoder.total_out() as usize);
        if out.len() > codec::MAX_SIZE {
            return Err(Error::Length);
        }
        Ok(Some(out))
    }

    /// A single snapshot protects all original v2 records in this region.
    /// Other slots can change between successive migrations, so verify the
    /// actual record being replaced, including its uncompressed wire header.
    fn back_up_v2(&mut self, path: &Path, pos: ChunkPos, record: &[u8]) -> Result<()> {
        let backup = legacy_path(path);
        if let Some(mut existing) = Self::open(&backup)? {
            if existing.read_raw(pos)?.as_deref() != Some(record) {
                return Err(Error::Region("conflicting legacy region backup"));
            }
            return Ok(());
        }
        self.file.rewind()?;
        let len = self.file.metadata()?.len();
        atomic::create(&backup, |out| {
            if io::copy(&mut self.file, out)? != len {
                return Err(Error::Region("incomplete legacy region backup"));
            }
            Ok(())
        })
    }
}

pub fn read(path: &Path, pos: ChunkPos) -> Result<Option<codec::SavedChunk>> {
    match Region::open_live(path)? {
        Some(mut region) => region
            .read_raw(pos)?
            .map(|bytes| codec::decode(&bytes, Some(pos)))
            .transpose(),
        None => Ok(None),
    }
}

/// Replace a record after validating the previous one. Callers serialize
/// writers to a region (the session owns its writer lock).
pub fn write(path: &Path, chunk: &Chunk, lighting_current: bool) -> Result<()> {
    rewrite(
        path,
        chunk.pos,
        Some(codec::encode(chunk, lighting_current)),
    )
}

pub fn delete(path: &Path, pos: ChunkPos) -> Result<()> {
    rewrite(path, pos, None)
}

fn rewrite(path: &Path, pos: ChunkPos, data: Option<Vec<u8>>) -> Result<()> {
    let mut old = Region::open_live(path)?;
    if let Some(region) = &mut old
        && let Some(previous) = region.read_raw(pos)?
    {
        let old = codec::decode(&previous, Some(pos))?;
        if let Some(next) = &data
            && (next[4] == codec::TALL_VERSION)
                != (old.chunk.bounds() == zc_voxel::WorldBounds::Tall)
        {
            return Err(Error::Layout);
        }
        if previous[4] == 2 {
            region.back_up_v2(path, pos, &previous)?;
        }
    } else if data.is_none() {
        return Ok(());
    }
    let replacement = data.map(compress).transpose()?;
    atomic::replace(path, |out| {
        let mut header = [0u8; SECTOR];
        out.write_all(&header)?;
        let mut sector = 1u32;
        for (index, entry) in header.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let count = if index == slot(pos) {
                let Some(bytes) = &replacement else { continue };
                out.write_all(bytes)?;
                (bytes.len() / SECTOR) as u8
            } else {
                let Some(region) = &mut old else { continue };
                let previous = region.table[index];
                if previous.count == 0 {
                    continue;
                }
                region.file.seek(SeekFrom::Start(previous.start()))?;
                let mut source = (&mut region.file).take(previous.bytes());
                if io::copy(&mut source, out)? != previous.bytes() {
                    return Err(Error::Region("short read while copying region"));
                }
                previous.count
            };
            // With only 1024 slots and 255 sectors per slot this always
            // fits in the format's 24-bit offset, even during compaction.
            entry.copy_from_slice(&((sector << 8) | u32::from(count)).to_be_bytes());
            sector += u32::from(count);
        }
        out.rewind()?;
        out.write_all(&header)?;
        Ok(())
    })
}

fn compress(data: Vec<u8>) -> Result<Vec<u8>> {
    let mut encoder = ZlibEncoder::new(vec![0, 0, 0, 0, ZLIB], Compression::default());
    encoder.write_all(&data)?;
    let mut record = encoder.finish()?;
    let length = record.len() as u32 - 4;
    record[..4].copy_from_slice(&length.to_be_bytes());
    let sectors = record.len().div_ceil(SECTOR);
    if sectors > u8::MAX as usize {
        return Err(Error::Region("chunk too large"));
    }
    record.resize(sectors * SECTOR, 0);
    Ok(record)
}

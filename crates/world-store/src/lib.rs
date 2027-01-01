//! CPU-only Craftination world storage. An absent slot is distinct from a corrupt
//! one. A writer commits whole snapshots, a reader always sees a complete file.
#![forbid(unsafe_code)]

mod atomic;
mod catalog;
pub mod codec;
pub mod region;
mod worker;

use std::io;
use zc_voxel::ChunkPos;

pub use catalog::{Catalog, Entry, LIGHTING_VERSION, Level, PlayerMode};
pub use worker::{Reader, SaveAck, SaveJob, SaveWorker};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("world storage I/O failed: {0}")]
    Io(#[from] io::Error),
    #[error("invalid level.dat: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid level.dat: {0}")]
    Metadata(&'static str),
    #[error("unknown generator {0}")]
    Generator(String),
    #[error("world seed or generator differs from the saved world")]
    Identity,
    #[error("invalid world directory or symbolic link")]
    Path,
    #[error("this world is already open")]
    Busy,
    #[error("invalid chunk magic")]
    Magic,
    #[error("unsupported chunk version {0}")]
    Version(u8),
    #[error("unknown chunk flags {0:#04x}")]
    Flags(u8),
    #[error("invalid chunk payload size")]
    Length,
    #[error("invalid or incompatible vertical layout")]
    Layout,
    #[error("chunk checksum mismatch")]
    Checksum,
    #[error("chunk at {requested:?} belongs to {found:?}")]
    Coordinates {
        requested: ChunkPos,
        found: ChunkPos,
    },
    #[error("unknown biome {0}")]
    Biome(u8),
    #[error("invalid region: {0}")]
    Region(&'static str),
    #[error("unsupported region compression {0}")]
    Compression(u8),
    #[error("save worker terminated unexpectedly")]
    Worker,
}

pub type Result<T> = std::result::Result<T, Error>;

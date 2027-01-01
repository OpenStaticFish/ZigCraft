//! Both legacy menus and the save manager wrote JSON named level.dat. Read
//! either independently, write the union, and retain unrelated extension keys.

use crate::{Error, Result, atomic};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use zc_voxel::{GeneratorId, OverworldRevision};

pub const LIGHTING_VERSION: u32 = 1;
// Legacy readers cap level.dat at 4096 bytes. Do not silently publish a file a
// compatible client could not load.
const MAX_BYTES: u64 = 4096;

/// Retain the exact bytes read under the writer lock. A second tool, such
/// as an older client, may not honor that lock.
pub(crate) struct Original {
    bytes: Vec<u8>,
    legacy: bool,
}

impl Original {
    /// A crash after publishing the backup but before replacing level.dat
    /// is retryable. A different prior backup requires explicit recovery.
    pub(crate) fn needs_backup(&self, dir: &Path) -> Result<bool> {
        if !self.legacy {
            return Ok(false);
        }
        let Some(file) = atomic::open_file(&dir.join("level.dat.legacy"))? else {
            return Ok(true);
        };
        if read_bytes(file)? != self.bytes {
            return Err(Error::Metadata("conflicting level.dat.legacy backup"));
        }
        Ok(false)
    }
}

fn read_bytes(file: File) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(Error::Metadata("larger than 4096 bytes"));
    }
    Ok(bytes)
}

#[derive(Debug, Clone, Copy)]
pub struct PlayerMode {
    pub flying: bool,
    pub creative: bool,
    pub noclip: bool,
}

impl PlayerMode {
    pub const WALKING_START: Self = Self {
        flying: false,
        creative: true,
        noclip: false,
    };
}

#[derive(Debug, Clone, PartialEq)]
pub struct Level {
    pub name: String,
    pub seed: u64,
    pub generator: GeneratorId,
    pub overworld_revision: OverworldRevision,
    pub created_timestamp: i64,
    pub last_played: i64,
    pub spawn_x: i32,
    pub spawn_z: i32,
    pub spawn_ready: bool,
    pub player_position: Option<[f32; 3]>,
    pub player_flying: Option<bool>,
    pub player_creative: Option<bool>,
    pub player_noclip: bool,
    pub lighting_algorithm_version: u32,
    pub extra: BTreeMap<String, Value>,
}

// Pre-revision readers require a top-level seed. Nest the entire document,
// including extensions, so those readers fail before starting a writer.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    craftination_v2: VersionedLevel,
}

#[derive(Deserialize, Serialize)]
struct VersionedLevel {
    overworld_revision: u32,
    #[serde(flatten)]
    level: Metadata,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct TallEnvelope {
    craftination_v3: TallLevel,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct TallLevel {
    generator_revision: u32,
    min_y: i32,
    max_y_exclusive: i32,
    chunk_codec: u8,
    player_position: Option<[f32; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    player_flying: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    player_creative: Option<bool>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    player_noclip: bool,
    level: Metadata,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Document {
    // A top-level seed identifies the original schema. Every other unknown
    // field belongs to extensions, even if it resembles the new envelope.
    Original(Metadata),
    Versioned(Envelope),
    Tall(TallEnvelope),
}

#[derive(Deserialize, Serialize)]
struct Metadata {
    name: Option<String>,
    seed: u64,
    generator_id: Option<String>,
    generator_name: Option<String>,
    generator_index: Option<usize>,
    last_played: Option<i64>,
    last_played_timestamp: Option<i64>,
    created_timestamp: Option<i64>,
    spawn_x: Option<i32>,
    spawn_z: Option<i32>,
    lighting_algorithm_version: Option<u32>,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}

pub(crate) fn timestamp() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

impl Level {
    pub fn new(name: impl Into<String>, seed: u64, generator: GeneratorId) -> Self {
        let now = timestamp();
        Self {
            name: name.into(),
            seed,
            generator,
            overworld_revision: OverworldRevision::default(),
            created_timestamp: now,
            last_played: now,
            spawn_x: 8,
            spawn_z: 8,
            spawn_ready: generator != GeneratorId::Continents,
            player_position: None,
            player_flying: None,
            player_creative: None,
            player_noclip: false,
            lighting_algorithm_version: LIGHTING_VERSION,
            extra: BTreeMap::new(),
        }
    }

    pub fn record_position(&mut self, position: [f32; 3], mode: PlayerMode) {
        if self.generator == GeneratorId::Continents
            && position
                .iter()
                .all(|v| v.is_finite() && v.abs() <= 2_147_480_000.)
        {
            if !self.spawn_ready {
                self.spawn_x = position[0].floor() as i32;
                self.spawn_z = position[2].floor() as i32;
                self.spawn_ready = true;
            }
            self.player_position = Some(position);
            self.player_flying = Some(mode.flying);
            self.player_creative = Some(mode.creative);
            self.player_noclip = mode.creative && mode.flying && mode.noclip;
        }
    }

    pub fn read(dir: &Path) -> Result<Self> {
        Ok(Self::load(dir)?.0)
    }

    pub(crate) fn load(dir: &Path) -> Result<(Self, Original)> {
        let file = atomic::open_file(&dir.join("level.dat"))?
            .ok_or(io::Error::from(io::ErrorKind::NotFound))?;
        let bytes = read_bytes(file)?;
        let (meta, revision, player) = match serde_json::from_slice(&bytes)? {
            Document::Original(meta) => (meta, None, None),
            Document::Versioned(envelope) => {
                let inner = envelope.craftination_v2;
                (inner.level, Some(inner.overworld_revision), None)
            }
            Document::Tall(envelope) => {
                let inner = envelope.craftination_v3;
                let id = GeneratorId::Continents;
                if inner.generator_revision != id.version()
                    || inner.chunk_codec != crate::codec::TALL_VERSION
                    || inner.min_y != id.bounds().min_y()
                    || inner.max_y_exclusive != id.bounds().max_y_exclusive()
                    || inner.level.spawn_x.is_some() != inner.level.spawn_z.is_some()
                {
                    return Err(Error::Metadata("unsupported Continents revision or layout"));
                }
                if inner
                    .player_position
                    .is_some_and(|p| p.iter().any(|v| !v.is_finite() || v.abs() > 2_147_480_000.))
                {
                    return Err(Error::Metadata("invalid player position"));
                }
                (
                    inner.level,
                    None,
                    Some((
                        inner.player_position,
                        inner.player_flying,
                        inner.player_creative,
                        inner.player_noclip
                            && inner.player_position.is_some()
                            && inner.player_creative == Some(true)
                            && inner.player_flying == Some(true),
                    )),
                )
            }
        };
        let tall = player.is_some();
        let (player_position, player_flying, player_creative, player_noclip) =
            player.unwrap_or_default();
        // The old menu wrote the index and optional ID. The save manager
        // wrote only the display name. Rust always supplies all three.
        let legacy = matches!(
            (
                &meta.generator_name,
                meta.generator_index,
                &meta.generator_id
            ),
            (None, Some(_), _) | (Some(_), None, None)
        );
        let mut generators = Vec::with_capacity(3);
        for name in [meta.generator_id, meta.generator_name]
            .into_iter()
            .flatten()
        {
            let id = GeneratorId::parse(&name).ok_or(Error::Generator(name))?;
            generators.push(id);
        }
        if let Some(index) = meta.generator_index {
            generators.push(
                GeneratorId::from_index(index)
                    .ok_or_else(|| Error::Generator(index.to_string()))?,
            );
        }
        let &generator = generators
            .first()
            .ok_or(Error::Metadata("missing generator"))?;
        if generators.iter().any(|&id| id != generator) {
            return Err(Error::Metadata("conflicting generator fields"));
        }
        if tall != (generator == GeneratorId::Continents) {
            return Err(Error::Layout);
        }
        let overworld_revision = match (generator, revision) {
            (GeneratorId::Overworld, None) => OverworldRevision::V3,
            (GeneratorId::Overworld, Some(4)) => OverworldRevision::V4,
            (GeneratorId::Overworld, Some(5)) => OverworldRevision::V5,
            (_, None) => OverworldRevision::default(),
            _ => return Err(Error::Metadata("unsupported Overworld revision")),
        };
        let name = meta.name.unwrap_or_else(|| {
            dir.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        });
        let last_played = meta
            .last_played_timestamp
            .or(meta.last_played)
            .unwrap_or_default();
        let level = Self {
            name,
            seed: meta.seed,
            generator,
            overworld_revision,
            last_played,
            created_timestamp: meta.created_timestamp.unwrap_or(last_played),
            spawn_x: meta.spawn_x.unwrap_or(8),
            spawn_z: meta.spawn_z.unwrap_or(8),
            spawn_ready: !tall || meta.spawn_x.is_some(),
            player_position,
            player_flying,
            player_creative,
            player_noclip,
            lighting_algorithm_version: meta.lighting_algorithm_version.unwrap_or_default(),
            extra: meta.extra,
        };
        Ok((level, Original { bytes, legacy }))
    }

    fn encode(&self) -> Result<Vec<u8>> {
        if self.lighting_algorithm_version > LIGHTING_VERSION {
            return Err(Error::Metadata("unsupported lighting algorithm"));
        }
        let versioned = self.generator == GeneratorId::Overworld
            && self.overworld_revision != OverworldRevision::V3;
        let mut meta = Metadata {
            name: Some(self.name.clone()),
            seed: self.seed,
            generator_id: Some(self.generator.as_str().to_owned()),
            generator_index: Some(self.generator.index()),
            generator_name: Some(self.generator.name().to_owned()),
            created_timestamp: Some(self.created_timestamp),
            last_played: Some(self.last_played),
            last_played_timestamp: Some(self.last_played),
            spawn_x: Some(self.spawn_x),
            spawn_z: Some(self.spawn_z),
            lighting_algorithm_version: Some(self.lighting_algorithm_version),
            extra: BTreeMap::new(),
        };
        // The Zig runtime scans one field per line without tracking nesting.
        // Keep each extension on a single line, so a nested "seed" or
        // "generator_name" cannot override the real field in that reader.
        let known = serde_json::to_value(&meta)?;
        let fields = known.as_object().expect("metadata is a JSON object");
        if self
            .extra
            .keys()
            .any(|key| fields.contains_key(key) || (versioned && key == "overworld_revision"))
        {
            return Err(Error::Metadata("extension shadows a standard field"));
        }
        if self.generator == GeneratorId::Continents {
            if !self.spawn_ready {
                meta.spawn_x = None;
                meta.spawn_z = None;
            }
            meta.extra.clone_from(&self.extra);
            let bounds = self.generator.bounds();
            let bytes = serde_json::to_vec(&TallEnvelope {
                craftination_v3: TallLevel {
                    generator_revision: self.generator.version(),
                    min_y: bounds.min_y(),
                    max_y_exclusive: bounds.max_y_exclusive(),
                    chunk_codec: crate::codec::TALL_VERSION,
                    player_position: self.player_position,
                    player_flying: self.player_flying,
                    player_creative: self.player_creative,
                    player_noclip: self.player_noclip,
                    level: meta,
                },
            })?;
            if bytes.len() as u64 > MAX_BYTES {
                return Err(Error::Metadata("larger than 4096 bytes"));
            }
            return Ok(bytes);
        }
        if versioned {
            meta.extra.clone_from(&self.extra);
            let bytes = serde_json::to_vec(&Envelope {
                craftination_v2: VersionedLevel {
                    overworld_revision: self.overworld_revision as u32,
                    level: meta,
                },
            })?;
            if bytes.len() as u64 > MAX_BYTES {
                return Err(Error::Metadata("larger than 4096 bytes"));
            }
            return Ok(bytes);
        }
        let mut bytes = vec![b'{'];
        for (key, value) in fields.iter().chain(&self.extra) {
            if bytes.len() > 1 {
                bytes.push(b',');
            }
            bytes.extend_from_slice(b"\n  ");
            serde_json::to_writer(&mut bytes, key)?;
            bytes.extend_from_slice(b": ");
            serde_json::to_writer(&mut bytes, value)?;
        }
        bytes.extend_from_slice(b"\n}");
        if bytes.len() as u64 > MAX_BYTES {
            return Err(Error::Metadata("larger than 4096 bytes"));
        }
        Ok(bytes)
    }

    /// Check the expanded union schema and updated timestamp before any
    /// region write can be enqueued for a world we cannot save.
    pub(crate) fn preflight(&self) -> Result<()> {
        let mut updated = self.clone();
        updated.last_played = timestamp();
        updated.encode().map(drop)
    }

    pub(crate) fn create(&self, dir: &Path) -> Result<Original> {
        let bytes = self.encode()?;
        atomic::create(&dir.join("level.dat"), |file| {
            file.write_all(&bytes)?;
            Ok(())
        })?;
        Ok(Original {
            bytes,
            legacy: false,
        })
    }

    pub(crate) fn save(&self, dir: &Path, original: &mut Original) -> Result<()> {
        let bytes = self.encode()?;
        let path = dir.join("level.dat");
        let current = atomic::open_file(&path)?
            .ok_or(Error::Metadata("level.dat disappeared during this session"))?;
        if read_bytes(current)? != original.bytes {
            return Err(Error::Metadata("level.dat changed during this session"));
        }
        if original.needs_backup(dir)? {
            atomic::create(&dir.join("level.dat.legacy"), |file| {
                file.write_all(&original.bytes)?;
                Ok(())
            })?;
        }
        atomic::replace(&path, |file| {
            file.write_all(&bytes)?;
            Ok(())
        })?;
        *original = Original {
            bytes,
            legacy: false,
        };
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub dir: PathBuf,
    pub level: Level,
}

#[derive(Debug, Clone)]
pub struct Catalog {
    root: PathBuf,
}

impl Catalog {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// A missing root is an empty library. Damaged saves remain untouched and
    /// are reported separately so one damaged file cannot hide all other saves.
    pub fn scan(&self) -> Result<Vec<Entry>> {
        self.scan_with_errors(|path, error| tracing::warn!(?path, %error, "unreadable world"))
    }

    pub fn scan_with_errors(&self, mut rejected: impl FnMut(&Path, &Error)) -> Result<Vec<Entry>> {
        let mut entries = Vec::new();
        let children = match fs::read_dir(&self.root) {
            Ok(children) => children,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(entries),
            Err(e) => return Err(e.into()),
        };
        for item in children {
            let item = item?;
            if !item.file_type()?.is_dir() {
                continue;
            }
            let dir = item.path();
            match Level::read(&dir) {
                Ok(level) => entries.push(Entry { dir, level }),
                Err(e) => rejected(&dir, &e),
            }
        }
        entries.sort_by(|a, b| {
            b.level
                .last_played
                .cmp(&a.level.last_played)
                .then(a.dir.cmp(&b.dir))
        });
        Ok(entries)
    }

    pub fn create(&self, name: &str, seed: u64, generator: GeneratorId) -> Result<Entry> {
        self.create_level(Level::new(name, seed, generator))
    }

    /// Only this attempt owns the new directory. Keep it on success, after
    /// the writer has locked it, started its thread and published level.dat.
    pub fn create_writer(&self, level: Level) -> Result<(PathBuf, crate::SaveWorker)> {
        self.create_writer_with(level, crate::SaveWorker::create_new)
    }

    fn create_writer_with(
        &self,
        level: Level,
        open: impl FnOnce(&Path, Level) -> Result<crate::SaveWorker>,
    ) -> Result<(PathBuf, crate::SaveWorker)> {
        fs::create_dir_all(&self.root)?;
        let dir = tempfile::Builder::new()
            .prefix(&format!("world_{}_", level.created_timestamp))
            .tempdir_in(&self.root)?;
        atomic::sync_dir(&self.root)?;
        let writer = open(dir.path(), level)?;
        Ok((dir.keep(), writer))
    }

    pub fn create_level(&self, level: Level) -> Result<Entry> {
        fs::create_dir_all(&self.root)?;
        // Directory identity is unrelated to user input. Two creations in one
        // millisecond must still have separate save directories.
        for index in 0.. {
            let dir = self
                .root
                .join(format!("world_{}_{}", level.created_timestamp, index));
            match fs::create_dir(&dir) {
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.into()),
                Ok(()) => {}
            }
            if let Err(e) = level.create(&dir) {
                let _ = fs::remove_dir(&dir);
                return Err(e);
            }
            atomic::sync_dir(&self.root)?;
            return Ok(Entry { dir, level });
        }
        unreachable!()
    }

    fn checked_world(&self, dir: &Path) -> Result<(File, Level, Original)> {
        if dir.parent() != Some(self.root.as_path()) || dir.file_name().is_none() {
            return Err(Error::Path);
        }
        atomic::check_path(dir)?;
        // Validate before creating a lock file in an unrelated directory.
        // Re-read after locking in case another client changed the metadata.
        Level::read(dir)?;
        let lock = atomic::writer_lock(dir)?;
        let (level, original) = Level::load(dir)?;
        Ok((lock, level, original))
    }

    pub fn rename(&self, dir: &Path, name: &str) -> Result<()> {
        let (_lock, mut level, mut original) = self.checked_world(dir)?;
        level.name = name.to_owned();
        level.save(dir, &mut original)
    }

    pub fn delete(&self, dir: &Path) -> Result<()> {
        let _checked = self.checked_world(dir)?;
        fs::remove_dir_all(dir)?;
        atomic::sync_dir(&self.root)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_writer_handoff_removes_only_its_own_new_entry() -> Result<()> {
        let root = tempfile::tempdir()?;
        let catalog = Catalog::new(root.path());
        let keep = catalog.create("Inlet", 42, GeneratorId::Continents)?;
        let result = catalog.create_writer_with(keep.level.clone(), |dir, level| {
            let _writer = crate::SaveWorker::open(dir, level)?;
            assert!(dir.join("level.dat").is_file());
            Err(Error::Worker)
        });
        assert!(matches!(result, Err(Error::Worker)));
        assert_eq!(fs::read_dir(root.path())?.count(), 1);
        assert_eq!(catalog.scan()?.len(), 1);
        assert_eq!(Level::read(&keep.dir)?, keep.level);
        Ok(())
    }
}

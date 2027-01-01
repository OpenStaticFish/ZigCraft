use crate::{Error, LIGHTING_VERSION, Level, Result, atomic, catalog, codec, region};
use crossbeam_channel::{Receiver, Sender, TryRecvError, bounded};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;
use zc_voxel::{Chunk, ChunkPos, PackedLight};

const WARNING_FILE: &str = "save_failures.dat";
const MAX_PENDING: usize = 16;

/// A cheap clone for generation workers. Reads never create empty region files.
#[derive(Clone)]
pub struct Reader {
    root: Arc<PathBuf>,
    bounds: Option<zc_voxel::WorldBounds>,
}

impl Reader {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            root: Arc::new(dir.into()),
            bounds: None,
        }
    }

    pub fn load(&self, pos: ChunkPos) -> Result<Option<codec::SavedChunk>> {
        atomic::check_path(&self.root)?;
        let dir = self.root.join("regions");
        let mut record = region::read(&dir.join(region::filename(pos)), pos)?;
        if let Some(saved) = &record
            && self.bounds.is_some_and(|b| b != saved.chunk.bounds())
        {
            return Err(Error::Layout);
        }
        if let Some(saved) = &mut record
            && !saved.lighting_current
        {
            saved.chunk.light.fill(PackedLight::DARK);
        }
        Ok(record)
    }
}

/// The world holds back eviction until the matching acknowledgement. Edits
/// while saving use Arc::make_mut and keep their own dirty revision.
pub struct SaveJob {
    pub chunk: Arc<Chunk>,
    pub lighting_current: bool,
    pub revision: u64,
}

pub struct SaveAck {
    pub pos: ChunkPos,
    pub revision: u64,
    pub result: Result<()>,
    pub lighting_current: bool,
}

enum OpenMode {
    OpenOrCreate,
    Existing,
    CreateNew,
}

pub struct SaveWorker {
    dir: PathBuf,
    level: Level,
    original: catalog::Original,
    _lock: File,
    tx: Option<Sender<SaveJob>>,
    rx: Receiver<SaveAck>,
    thread: Option<JoinHandle<()>>,
    pending: usize,
    warnings: usize,
}

impl SaveWorker {
    pub fn open(dir: &Path, requested: Level) -> Result<Self> {
        Self::open_inner(dir, requested, OpenMode::OpenOrCreate)
    }

    /// Leave a new destination untouched. If the save disappears between
    /// this check and the locked read, fail instead of recreating it.
    pub fn open_if_present(dir: &Path, requested: Level) -> Result<Option<Self>> {
        if !dir.join("level.dat").try_exists()? {
            return Ok(None);
        }
        Self::open_inner(dir, requested, OpenMode::Existing).map(Some)
    }

    /// A start validated in memory must not attach to a different session's
    /// save, even if it appeared with the same seed during generation.
    pub fn create_new(dir: &Path, requested: Level) -> Result<Self> {
        Self::open_inner(dir, requested, OpenMode::CreateNew)
    }

    fn open_inner(dir: &Path, requested: Level, mode: OpenMode) -> Result<Self> {
        if !matches!(mode, OpenMode::Existing) {
            fs::create_dir_all(dir)?;
        }
        let lock = atomic::writer_lock(dir)?;
        let regions = dir.join("regions");
        atomic::check_path(&regions)?;
        let (level, original) = match Level::load(dir) {
            Ok(_) if matches!(mode, OpenMode::CreateNew) => {
                return Err(io::Error::from(io::ErrorKind::AlreadyExists).into());
            }
            Ok((level, original)) => {
                if level.generator != requested.generator || level.seed != requested.seed {
                    return Err(Error::Identity);
                }
                level.preflight()?;
                original.needs_backup(dir)?;
                (level, Some(original))
            }
            Err(Error::Io(e))
                if !matches!(mode, OpenMode::Existing) && e.kind() == io::ErrorKind::NotFound =>
            {
                // Refuse to relabel an orphaned region directory with a new
                // seed. A selected empty directory can safely start a world.
                if (regions.try_exists()? && fs::read_dir(&regions)?.next().is_some())
                    || atomic::open_file(&dir.join("level.dat.legacy"))?.is_some()
                {
                    return Err(Error::Metadata("missing level.dat for existing save"));
                }
                requested.preflight()?;
                (requested, None)
            }
            Err(e) => return Err(e),
        };
        fs::create_dir_all(&regions)?;
        let warnings = read_warnings(dir);
        let (tx, jobs) = bounded(MAX_PENDING);
        let (replies, rx) = bounded(MAX_PENDING);
        let root = dir.to_owned();
        let thread = thread::Builder::new()
            .name("world-save".to_owned())
            .spawn(move || save_loop(&root, jobs, replies))?;
        // Publish a new entry only after all writer setup has succeeded.
        let original = match original {
            Some(original) => original,
            None => match level.create(dir) {
                Ok(original) => original,
                Err(error) => {
                    drop(tx);
                    let _ = thread.join();
                    return Err(error);
                }
            },
        };
        Ok(Self {
            dir: dir.to_owned(),
            level,
            original,
            _lock: lock,
            tx: Some(tx),
            rx,
            thread: Some(thread),
            pending: 0,
            warnings,
        })
    }

    pub fn level(&self) -> &Level {
        &self.level
    }
    pub fn record_position(&mut self, position: [f32; 3], flying: bool, creative: bool) {
        self.level.record_position(position, flying, creative);
    }
    pub fn reader(&self) -> Reader {
        Reader {
            root: Arc::new(self.dir.clone()),
            bounds: Some(self.level.generator.bounds()),
        }
    }
    pub fn pending(&self) -> usize {
        self.pending
    }
    pub fn warnings(&self) -> usize {
        self.warnings
    }

    pub fn acknowledge_warnings(&mut self) -> Result<usize> {
        if self.pending != 0 {
            return Err(Error::Busy);
        }
        match fs::remove_file(self.dir.join(WARNING_FILE)) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        Ok(std::mem::take(&mut self.warnings))
    }

    /// Returns false under backpressure. The owning chunk remains dirty until
    /// the caller has submitted it and observed a successful acknowledgement.
    pub fn submit(&mut self, job: SaveJob) -> Result<bool> {
        if job.chunk.bounds() != self.level.generator.bounds() {
            return Err(Error::Layout);
        }
        if self.pending == MAX_PENDING {
            return Ok(false);
        }
        self.tx
            .as_ref()
            .ok_or(Error::Worker)?
            .send(job)
            .map_err(|_| Error::Worker)?;
        self.pending += 1;
        Ok(true)
    }

    pub fn poll(&mut self) -> Result<Option<SaveAck>> {
        match self.rx.try_recv() {
            Ok(ack) => Ok(Some(self.record(ack))),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => Err(Error::Worker),
        }
    }

    pub fn wait(&mut self) -> Result<Option<SaveAck>> {
        if self.pending == 0 {
            return Ok(None);
        }
        let ack = self.rx.recv().map_err(|_| Error::Worker)?;
        Ok(Some(self.record(ack)))
    }

    fn record(&mut self, ack: SaveAck) -> SaveAck {
        self.pending -= 1;
        if ack.result.is_err() {
            self.warnings = self.warnings.saturating_add(1);
        } else if ack.lighting_current {
            self.level.lighting_algorithm_version = LIGHTING_VERSION;
        }
        ack
    }

    pub fn save_metadata(&mut self) -> Result<()> {
        if self.pending != 0 {
            return Err(Error::Busy);
        }
        let mut updated = self.level.clone();
        updated.last_played = catalog::timestamp();
        updated.save(&self.dir, &mut self.original)?;
        self.level = updated;
        Ok(())
    }
}

impl Drop for SaveWorker {
    fn drop(&mut self) {
        // The combined count of queued jobs and unread acknowledgements never
        // exceeds the reply channel capacity, so this cannot block on replies.
        drop(self.tx.take());
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            tracing::error!("save worker panicked during shutdown");
        }
    }
}

fn read_warnings(dir: &Path) -> usize {
    let path = dir.join(WARNING_FILE);
    let Ok(Some(file)) = atomic::open_file(&path) else {
        return 0;
    };
    let mut text = String::new();
    let _ = file.take(128).read_to_string(&mut text);
    text.trim().parse().unwrap_or(0)
}

fn save_loop(root: &Path, jobs: Receiver<SaveJob>, replies: Sender<SaveAck>) {
    for job in jobs {
        let pos = job.chunk.pos;
        let path = root.join("regions").join(region::filename(pos));
        let write = || {
            atomic::check_path(root)?;
            region::write(&path, &job.chunk, job.lighting_current)
        };
        let mut result = write();
        for delay in [10, 50] {
            if !matches!(result, Err(Error::Io(_))) {
                break;
            }
            thread::sleep(Duration::from_millis(delay));
            result = write();
        }
        if let Err(e) = &result {
            tracing::error!(?pos, %e, "chunk save failed");
            let warnings = read_warnings(root).saturating_add(1);
            if let Err(e) = atomic::replace(&root.join(WARNING_FILE), |file| {
                writeln!(file, "{warnings}")?;
                Ok(())
            }) {
                tracing::error!(%e, "could not persist save warning");
            }
        }
        let ack = SaveAck {
            pos,
            revision: job.revision,
            result,
            lighting_current: job.lighting_current,
        };
        if replies.send(ack).is_err() {
            break;
        }
    }
}

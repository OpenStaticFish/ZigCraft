use crate::{Error, Result};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;
use tempfile::NamedTempFile;

pub(crate) fn check_path(path: &Path) -> Result<()> {
    match path.symlink_metadata() {
        Ok(m) if m.is_symlink() => Err(Error::Path),
        Ok(_) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// Reject links, directories and device files before attempting a possibly
/// blocking read. An absent file is distinct from any other error.
pub(crate) fn open_file(path: &Path) -> Result<Option<File>> {
    if let Some(dir) = path.parent() {
        check_path(dir)?;
    }
    match path.symlink_metadata() {
        Ok(m) if !m.is_file() => Err(Error::Path),
        Ok(_) => Ok(Some(File::open(path)?)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

pub(crate) fn sync_dir(dir: &Path) -> Result<()> {
    #[cfg(unix)]
    File::open(dir)?.sync_all()?;
    Ok(())
}

/// The old file stays authoritative until the new file is durable. The temp
/// file is on the same filesystem so the final rename is atomic for readers.
pub(crate) fn replace(path: &Path, fill: impl FnOnce(&mut File) -> Result<()>) -> Result<()> {
    publish(path, true, fill)
}

/// Use a no-clobber commit for new saves and migration backups. Never
/// truncate an existing file, even if another writer wins the race.
pub(crate) fn create(path: &Path, fill: impl FnOnce(&mut File) -> Result<()>) -> Result<()> {
    publish(path, false, fill)
}

fn publish(path: &Path, replace: bool, fill: impl FnOnce(&mut File) -> Result<()>) -> Result<()> {
    let dir = path.parent().ok_or(Error::Path)?;
    let dir = if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    };
    check_path(dir)?;
    check_path(path)?;
    let mut temp = NamedTempFile::new_in(dir)?;
    fill(temp.as_file_mut())?;
    temp.flush()?;
    temp.as_file().sync_all()?;
    if replace {
        temp.persist(path)
    } else {
        temp.persist_noclobber(path)
    }
    .map_err(|e| e.error)?;
    sync_dir(dir)
}

pub(crate) fn writer_lock(dir: &Path) -> Result<File> {
    check_path(dir)?;
    let path = dir.join(".zigcraft.lock");
    check_path(&path)?;
    if path.symlink_metadata().is_ok_and(|m| !m.is_file()) {
        return Err(Error::Path);
    }
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)?;
    file.try_lock().map_err(|e| match e {
        fs::TryLockError::WouldBlock => Error::Busy,
        fs::TryLockError::Error(e) => e.into(),
    })?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interrupted_write_preserves_previous_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("world");
        fs::write(&path, b"before").unwrap();
        let result = replace(&path, |file| {
            file.write_all(b"partial")?;
            Err(io::Error::from(io::ErrorKind::StorageFull).into())
        });
        assert!(result.is_err());
        assert_eq!(fs::read(path).unwrap(), b"before");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}

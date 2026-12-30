//! Every settings file is replaced via a sibling temporary file. Applying
//! both pages stages both writes first and restores the original bytes on a
//! failed preference change, including comments or unknown legacy fields.
use crate::{Paths, Settings, bindings::Bindings};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde_json::Value;
use std::{
    fs,
    io::{ErrorKind, Read, Write},
    path::Path,
};
use tempfile::NamedTempFile;

const MAX_BYTES: u64 = 1024 * 1024;

fn read(path: &Path) -> Result<Option<Vec<u8>>> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err.into()),
    };
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() <= MAX_BYTES as usize,
        "configuration exceeds 1 MiB"
    );
    Ok(Some(bytes))
}

pub(crate) fn read_json(path: &Path) -> Result<Option<Value>> {
    read(path)?
        .map(|bytes| serde_json::from_slice(&bytes).with_context(|| path.display().to_string()))
        .transpose()
}

fn parent(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

fn sync_directory(path: &Path) -> Result<()> {
    #[cfg(unix)]
    fs::File::open(parent(path))?.sync_all()?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

fn stage(path: &Path, bytes: &[u8]) -> Result<NamedTempFile> {
    fs::create_dir_all(parent(path))?;
    let mut file = NamedTempFile::new_in(parent(path))?;
    file.write_all(bytes)?;
    file.as_file_mut().sync_all()?;
    Ok(file)
}

fn stage_json(path: &Path, value: &impl Serialize) -> Result<NamedTempFile> {
    ensure!(
        !path.is_symlink(),
        "refusing to replace a settings symlink at {}",
        path.display()
    );
    let mut bytes = serde_json::to_vec_pretty(value)?;
    bytes.push(b'\n');
    ensure!(
        bytes.len() <= MAX_BYTES as usize,
        "configuration exceeds 1 MiB"
    );
    stage(path, &bytes)
}

pub(crate) fn write_json(path: &Path, value: &impl Serialize) -> Result<()> {
    stage_json(path, value)?.persist(path)?;
    sync_directory(path)
}

struct Replacement<'a> {
    path: &'a Path,
    next: Option<NamedTempFile>,
    previous: Option<NamedTempFile>,
    published: bool,
}

impl<'a> Replacement<'a> {
    fn new(path: &'a Path, value: &impl Serialize) -> Result<Self> {
        let staged = stage_json(path, value)?;
        let previous = read(path)?.map(|bytes| stage(path, &bytes)).transpose()?;
        Ok(Self {
            path,
            next: Some(staged),
            previous,
            published: false,
        })
    }

    fn publish(&mut self) -> Result<()> {
        self.next
            .take()
            .context("settings already published")?
            .persist(self.path)?;
        self.published = true;
        sync_directory(self.path)
    }

    fn restore(self) -> Result<()> {
        if self.published {
            if let Some(old) = self.previous {
                old.persist(self.path)?;
            } else {
                fs::remove_file(self.path)?;
            }
            sync_directory(self.path)?;
        }
        Ok(())
    }
}

impl Paths {
    /// Only touched pages are written. The caller rolls back any window
    /// changes on error. Each rename is atomic, not a cross-filesystem journal.
    pub fn apply_changes<T>(
        &self,
        settings: Option<&Settings>,
        bindings: Option<&Bindings>,
        apply: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        let mut writes = Vec::new();
        if let Some(settings) = settings {
            writes.push(Replacement::new(&self.graphics, settings)?);
        }
        if let Some(bindings) = bindings {
            writes.push(Replacement::new(&self.bindings, &bindings.serialized())?);
        }
        match writes
            .iter_mut()
            .try_for_each(Replacement::publish)
            .and_then(|()| apply())
        {
            Ok(result) => Ok(result),
            Err(mut error) => {
                for write in writes.into_iter().rev() {
                    let path = write.path;
                    if let Err(failure) = write.restore() {
                        error = error.context(format!(
                            "failed to restore {} ({failure:#})",
                            path.display()
                        ));
                    }
                }
                Err(error)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failed_apply_restores_exact_bytes_and_absent_bindings() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let paths = Paths::discover(Some(dir.path()));
        fs::create_dir_all(parent(&paths.graphics))?;
        let old = br#"{ "fov": 80, "future": [1234] }"#;
        fs::write(&paths.graphics, old)?;
        let next = Settings::default();
        let bindings = Bindings::default();
        let result: Result<()> = paths.apply_changes(Some(&next), Some(&bindings), || {
            assert!(paths.bindings.is_file());
            assert_eq!(Settings::load(&paths.graphics)?, next);
            anyhow::bail!("simulated texture allocation failure")
        });
        assert!(result.is_err());
        assert_eq!(fs::read(&paths.graphics)?, old);
        assert!(!paths.bindings.exists());
        paths.apply_changes(Some(&next), Some(&bindings), || Ok(()))?;
        assert_eq!(Bindings::load(&paths.bindings)?, bindings);
        assert_eq!(Settings::load(&paths.graphics)?, next);
        Ok(())
    }

    #[test]
    fn unwritable_second_destination_prevents_runtime_change() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let paths = Paths::discover(Some(dir.path()));
        fs::write(parent(&paths.bindings), b"file blocks directory")?;
        let result: Result<()> = paths.apply_changes(
            Some(&Settings::default()),
            Some(&Bindings::default()),
            || panic!("must not apply"),
        );
        assert!(result.is_err());
        assert!(!paths.graphics.exists());
        Ok(())
    }
}

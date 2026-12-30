//! A sequence of screenshots, replays or benchmarks must use a single build.
//! Cargo replaces its public executable when another task changes features.
//! Hold a private copy until all child processes have finished.
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{
    env, fs,
    ops::Deref,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

pub(super) struct Game {
    path: PathBuf,
    _directory: tempfile::TempDir,
}

impl Deref for Game {
    type Target = Path;

    fn deref(&self) -> &Self::Target {
        &self.path
    }
}

impl Game {
    fn pin(source: &Path) -> Result<Self> {
        let directory = tempfile::Builder::new()
            .prefix(".craftination-run-")
            .tempdir_in(source.parent().context("game has no parent directory")?)?;
        let path = directory
            .path()
            .join(source.file_name().context("missing executable name")?);
        fs::copy(source, &path).with_context(|| format!("pin game from {}", source.display()))?;
        Ok(Self {
            path,
            _directory: directory,
        })
    }
}

pub(super) fn game(release: bool) -> Result<Game> {
    build_game(release, false)
}

pub(super) fn build_game(release: bool, rmlui: bool) -> Result<Game> {
    Features {
        rmlui,
        ..Default::default()
    }
    .build(release)
}

#[derive(Default, clap::Args)]
pub(super) struct Features {
    /// Include the optional native RmlUi frontend.
    #[arg(long)]
    pub rmlui: bool,
    /// Exercise the built-in egui inspector without Dear ImGui.
    #[arg(long)]
    pub no_default_features: bool,
}

impl Features {
    pub fn build(&self, release: bool) -> Result<Game> {
        // Cargo unlocks its target directory before returning. Extend serialization
        // between xtask builds until we have copied the exact requested executable.
        // Running the game itself does not hold the lock.
        let dir =
            env::var_os("CARGO_TARGET_DIR").map_or_else(|| PathBuf::from("target"), PathBuf::from);
        fs::create_dir_all(&dir)?;
        let lock = fs::File::create(dir.join(".craftination-xtask-build.lock"))?;
        lock.lock()?;
        let mut cargo = Command::new(env!("CARGO"));
        cargo.args([
            "build",
            "--locked",
            "-p",
            "craftination",
            "--bin",
            "craftination",
            "--message-format=json-render-diagnostics",
        ]);
        if self.no_default_features {
            cargo.arg("--no-default-features");
        }
        if self.rmlui {
            cargo.args(["--features", "rmlui"]);
        }
        if release {
            cargo.arg("--release");
        }
        let result = cargo
            .stderr(Stdio::inherit())
            .output()
            .context("build the game")?;
        ensure!(
            result.status.success(),
            "{cargo:?} failed ({})",
            result.status
        );
        // Use Cargo's actual target path, including custom profiles and target triples.
        for line in result.stdout.split(|&b| b == b'\n') {
            if let Ok(message) = serde_json::from_slice::<Value>(line)
                && message["reason"] == "compiler-artifact"
                && message["target"]["name"] == "craftination"
                && let Some(path) = message["executable"].as_str()
            {
                return Game::pin(Path::new(path));
            }
        }
        anyhow::bail!("Cargo did not emit a Craftination executable")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concurrent_tasks_retain_their_own_build_and_release_it_on_drop() -> Result<()> {
        let target = tempfile::tempdir()?;
        let path = target.path().join("craftination");
        fs::write(&path, b"rmlui")?;
        let menu = Game::pin(&path)?;
        fs::write(&path, b"default")?;
        let capture = Game::pin(&path)?;
        fs::remove_file(&path)?;
        assert_eq!(fs::read(&*menu)?, b"rmlui");
        assert_eq!(fs::read(&*capture)?, b"default");
        let first = menu.to_path_buf();
        drop(menu);
        assert!(!first.exists());
        assert!(capture.is_file());
        drop(capture);
        assert_eq!(fs::read_dir(target.path())?.count(), 0);
        Ok(())
    }
}

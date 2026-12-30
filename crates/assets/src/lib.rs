//! Resource pack discovery and decoding. Callers decide when and where to upload.
#![forbid(unsafe_code)]

mod atlas;
mod names;
pub use atlas::{Atlas, MaterialMaps, TILE_SIZES, TILES_PER_ROW};

use anyhow::{Context, Result, ensure};
use image::{DynamicImage, ImageReader, Limits};
use std::{
    env, fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug)]
pub struct Assets {
    root: PathBuf,
}

// A release binary in the checkout must work even when started by an IDE
// from another directory. Recognize Cargo's target/[triple/]profile layout
// and xtask's private copy without baking a build-machine path into releases.
fn checkout_assets(directory: &Path) -> Option<PathBuf> {
    let target = directory
        .ancestors()
        .skip(1)
        .take(3)
        .find(|p| p.file_name().is_some_and(|name| name == "target"))?;
    let root = target.parent()?;
    (root.join("Cargo.toml").is_file() && root.join("apps/craftination/Cargo.toml").is_file())
        .then(|| root.join("assets"))
}

fn locate(directory: &Path, working: &Path) -> Option<PathBuf> {
    [
        directory.join("../share/craftination/assets"),
        directory.join("assets"),
        working.join("assets"),
    ]
    .into_iter()
    .chain(checkout_assets(directory))
    .find(|path| path.join("config/presets.json").is_file())
}

impl Assets {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }
    pub fn path(&self) -> &Path {
        &self.root
    }

    /// Resolve once at startup. Installed bundles work from any working directory.
    pub fn discover(override_dir: Option<&Path>) -> Result<Self> {
        if let Some(path) = override_dir {
            ensure!(
                path.is_dir(),
                "assets directory does not exist: {}",
                path.display()
            );
            return Ok(Self::new(path.canonicalize()?));
        }
        let binary = env::current_exe()?;
        let parent = binary.parent().context("executable missing parent")?;
        if let Some(candidate) = locate(parent, &env::current_dir()?) {
            return Ok(Self::new(candidate.canonicalize()?));
        }
        #[cfg(debug_assertions)]
        {
            let candidate = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
            if candidate.join("config/presets.json").is_file() {
                return Ok(Self::new(candidate.canonicalize()?));
            }
        }
        anyhow::bail!("could not locate Craftination assets, pass --assets <directory>")
    }

    pub fn packs(&self) -> Result<Vec<String>> {
        let mut packs = Vec::new();
        let path = self.root.join("textures");
        if path.is_dir() {
            for entry in fs::read_dir(path)? {
                let entry = entry?;
                if entry.file_type()?.is_dir()
                    && let Ok(name) = entry.file_name().into_string()
                    && !name.starts_with('.')
                {
                    packs.push(name);
                }
            }
        }
        packs.sort();
        Ok(packs)
    }

    pub fn environments(&self) -> Result<Vec<String>> {
        let mut names = vec![];
        for dir in [self.root.join("environments"), env::current_dir()?] {
            if dir.is_dir() {
                for file in fs::read_dir(dir)? {
                    let file = file?;
                    if !file.file_type()?.is_file() {
                        continue;
                    }
                    if let Ok(name) = file.file_name().into_string() {
                        let lower = name.to_ascii_lowercase();
                        if lower.ends_with(".exr")
                            || (lower.ends_with(".hdr") && !lower.ends_with(".exr.hdr"))
                        {
                            names.push(name);
                        }
                    }
                }
            }
        }
        names.sort();
        names.dedup();
        Ok(names)
    }
    pub fn environment(&self, name: &str) -> Result<EnvironmentMap> {
        if name == "default" {
            return Ok(EnvironmentMap::white());
        }
        ensure!(is_component(name), "invalid environment map name");
        let path = self.root.join("environments").join(name);
        let path = if path.is_file() {
            path
        } else {
            PathBuf::from(name)
        };
        let image = load(&path)?.into_rgba32f();
        let pixels = image
            .pixels()
            .map(|p| p.0.map(|value| if value.is_finite() { value } else { 0. }))
            .collect();
        Ok(EnvironmentMap {
            width: image.width(),
            height: image.height(),
            pixels,
        })
    }
}

fn is_component(name: &str) -> bool {
    Path::new(name).file_name() == Some(name.as_ref())
        && !name.is_empty()
        && !name.contains(['/', '\\'])
}

/// Decode a texture or environment with the same limits as the runtime.
pub fn load(path: &Path) -> Result<DynamicImage> {
    let mut reader = ImageReader::open(path).with_context(|| format!("open {}", path.display()))?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(512 * 1024 * 1024);
    reader.limits(limits);
    reader
        .decode()
        .with_context(|| format!("decode {}", path.display()))
}

pub struct EnvironmentMap {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<[f32; 4]>,
}
impl EnvironmentMap {
    pub fn white() -> Self {
        Self {
            width: 1,
            height: 1,
            pixels: vec![[1.; 4]],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assets_at(root: &Path) -> Result<PathBuf> {
        let assets = root.join("assets");
        fs::create_dir_all(assets.join("config"))?;
        fs::write(assets.join("config/presets.json"), "{}")?;
        Ok(assets)
    }

    #[test]
    fn release_and_pinned_binaries_find_their_own_checkout_only() -> Result<()> {
        let tree = tempfile::tempdir()?;
        let root = tree.path();
        let cwd = root.join("empty");
        let release = root.join("target/release");
        let assets = assets_at(root)?;
        assert_eq!(locate(&release, &cwd), None);
        fs::create_dir_all(root.join("apps/craftination"))?;
        fs::write(root.join("Cargo.toml"), "")?;
        fs::write(root.join("apps/craftination/Cargo.toml"), "")?;
        assert_eq!(locate(&release, &cwd).as_ref(), Some(&assets));
        let pinned = root.join("target/x86_64-unknown-linux-gnu/release/.craftination-run-abc");
        assert_eq!(locate(&pinned, &cwd).as_ref(), Some(&assets));
        assert_eq!(locate(&root.join("dist/bin"), &cwd), None);
        Ok(())
    }

    #[test]
    fn installed_assets_take_priority_over_working_directory() -> Result<()> {
        let tree = tempfile::tempdir()?;
        let bin = tree.path().join("app/bin");
        let working = assets_at(tree.path())?;
        assert_eq!(locate(&bin, tree.path()), Some(working));
        let adjacent = assets_at(&bin)?;
        assert_eq!(locate(&bin, tree.path()), Some(adjacent));
        let bundle = assets_at(&tree.path().join("app/share/craftination"))?;
        assert_eq!(
            locate(&bin, tree.path()).unwrap().canonicalize()?,
            bundle.canonicalize()?
        );
        Ok(())
    }
}

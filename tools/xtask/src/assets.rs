//! Process block texture maps and audit local Git assets without remote access.
use anyhow::{Context, Result, ensure};
use image::{DynamicImage, ImageFormat, imageops::FilterType};
use serde::Deserialize;
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(clap::Args)]
pub struct Args {
    #[command(subcommand)]
    action: Action,
}

#[derive(clap::Subcommand)]
enum Action {
    /// Generate PNG maps from a pack's block folders, or from one block folder.
    Process {
        /// Pack name in assets/textures, or a path to a pack or block.
        pack: PathBuf,
        /// Maximum edge length. Smaller inputs are scaled up proportionally.
        #[arg(default_value_t = 512, value_parser = clap::value_parser!(u32).range(1..=16_384))]
        resolution: u32,
        /// Show the matching source and output paths without writing files.
        #[arg(long)]
        dry_run: bool,
    },
    /// Check local asset budgets, texture decoding and licensing notices.
    Check {
        /// Compare with this local Git ref. Defaults to origin/dev, then HEAD.
        #[arg(long)]
        base_ref: Option<String>,
        #[arg(long, default_value = "docs/assets/budget.json")]
        budget_file: PathBuf,
        /// Audit individual sizes and images for unchanged files too.
        #[arg(long)]
        all: bool,
        /// Include new files that have not been staged. Git ignores still apply.
        #[arg(long)]
        include_untracked: bool,
        /// Require LICENSE or COPYING in each texture pack.
        #[arg(long)]
        strict_licenses: bool,
    },
}

pub fn run(args: Args) -> Result<()> {
    match args.action {
        Action::Process {
            pack,
            resolution,
            dry_run,
        } => {
            let pack = if pack.is_dir() {
                pack
            } else {
                Path::new("assets/textures").join(pack)
            };
            let count = process(&pack, resolution, dry_run)?;
            println!("Matched {count} texture maps in {}", pack.display());
            Ok(())
        }
        Action::Check {
            base_ref,
            budget_file,
            all,
            include_untracked,
            strict_licenses,
        } => {
            let budget: Budget = serde_json::from_slice(
                &fs::read(&budget_file)
                    .with_context(|| format!("read {}", budget_file.display()))?,
            )
            .with_context(|| format!("parse {}", budget_file.display()))?;
            let reference = base_ref.as_deref().unwrap_or_else(|| {
                if git(&["rev-parse", "--verify", "--quiet", "origin/dev"]).is_ok() {
                    "origin/dev"
                } else {
                    "HEAD"
                }
            });
            let tree = git(&[
                "rev-parse",
                "--verify",
                "--end-of-options",
                &format!("{reference}^{{tree}}"),
            ])?;
            let tree = tree.trim();
            let base = tree_bytes(&git(&["ls-tree", "-rlz", tree, "--", "assets"])?)?;
            let mut paths = git_paths(&["ls-files", "-z", "--", "assets"])?;
            let mut changed = git_paths(&[
                "diff",
                "--name-only",
                "-z",
                "--no-renames",
                "--diff-filter=AM",
                tree,
                "--",
                "assets",
            ])?;
            if include_untracked {
                let untracked = git_paths(&[
                    "ls-files",
                    "-z",
                    "--others",
                    "--exclude-standard",
                    "--",
                    "assets",
                ])?;
                paths.extend(untracked.iter().cloned());
                changed.extend(untracked);
            }
            let total = budget.audit(
                &paths,
                if all { &paths } else { &changed },
                strict_licenses,
                base,
            )?;
            let growth = i128::from(total) - i128::from(base);
            println!(
                "Asset budgets passed, {total} bytes total, growth {growth} bytes vs {reference}"
            );
            Ok(())
        }
    }
}

const MAPS: [(&str, &[&str]); 4] = [
    ("diff", &["diff", "albedo", "color"]),
    ("nor_gl", &["nor_gl", "normal", "nor"]),
    ("rough", &["rough"]),
    ("disp", &["disp", "height", "depth"]),
];

fn extension(path: &Path) -> String {
    path.extension()
        .and_then(|v| v.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

fn raster(extension: &str) -> bool {
    matches!(
        extension,
        "png" | "jpg" | "jpeg" | "exr" | "tga" | "webp" | "bmp" | "hdr"
    )
}

fn entries(path: &Path) -> Result<Vec<fs::DirEntry>> {
    let mut entries = fs::read_dir(path)
        .with_context(|| format!("open {}", path.display()))?
        .collect::<std::io::Result<Vec<_>>>()?;
    entries.sort_by_key(|v| v.file_name());
    Ok(entries)
}

fn process(pack: &Path, resolution: u32, dry_run: bool) -> Result<usize> {
    let mut blocks = Vec::new();
    for item in entries(pack)? {
        if item.file_type()?.is_dir() {
            blocks.push(item.path());
        }
    }
    if blocks.is_empty() {
        blocks.push(pack.to_owned());
    }
    let mut count = 0;
    for dir in blocks {
        let block = dir
            .file_name()
            .and_then(|name| name.to_str())
            .context("invalid block name")?;
        let names = MAPS.map(|(suffix, _)| format!("{block}_{suffix}.png"));
        let mut sources = Vec::new();
        for file in entries(&dir)? {
            let name = file.file_name().to_string_lossy().to_ascii_lowercase();
            // A second run must never consume an output of the previous run.
            if file.file_type()?.is_file()
                && raster(&extension(&file.path()))
                && !names
                    .iter()
                    .any(|target| target.eq_ignore_ascii_case(&name))
            {
                sources.push((name, file.path()));
            }
        }
        for ((_, patterns), name) in MAPS.into_iter().zip(names) {
            // Preserve legacy suffix precedence, then break ties by file name.
            let Some((_, source)) = patterns
                .iter()
                .find_map(|pattern| sources.iter().find(|(name, _)| name.contains(pattern)))
            else {
                continue;
            };
            let output = dir.join(name);
            println!(
                "{} -> {} ({resolution}px)",
                source.display(),
                output.display()
            );
            if !dry_run {
                convert(source, &output, resolution)
                    .with_context(|| format!("convert {}", source.display()))?;
            }
            count += 1;
        }
    }
    Ok(count)
}

fn convert(source: &Path, output: &Path, resolution: u32) -> Result<()> {
    let source = zc_assets::load(source)?;
    let longest = u64::from(source.width().max(source.height()));
    let shortest = u64::from(source.width().min(source.height()));
    ensure!(shortest > 0, "source image has an empty dimension");
    let edge = u64::from(resolution);
    let other = ((shortest * edge + longest / 2) / longest).max(1);
    let bytes = edge * other * u64::from(source.color().bytes_per_pixel());
    ensure!(
        image::Limits::default()
            .max_alloc
            .is_none_or(|limit| bytes <= limit),
        "resized image exceeds the image allocation budget"
    );
    let resized = source.resize(resolution, resolution, FilterType::Lanczos3);
    // PNG has no floating-point channels. Preserve precision for EXR height
    // maps and keep alpha on the four-channel path.
    let image = match resized {
        DynamicImage::ImageRgb32F(_) => DynamicImage::ImageRgb16(resized.to_rgb16()),
        DynamicImage::ImageRgba32F(_) => DynamicImage::ImageRgba16(resized.to_rgba16()),
        other => other,
    };
    let mut file =
        tempfile::NamedTempFile::new_in(output.parent().context("missing output directory")?)?;
    image.write_to(file.as_file_mut(), ImageFormat::Png)?;
    file.persist(output)?;
    Ok(())
}

fn git(args: &[&str]) -> Result<String> {
    let output = Command::new("git")
        .args(args)
        .output()
        .context("run local Git")?;
    ensure!(
        output.status.success(),
        "git {} failed\n{}",
        args.join(" "),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).context("non-UTF8 asset path")
}

fn git_paths(args: &[&str]) -> Result<BTreeSet<PathBuf>> {
    Ok(git(args)?
        .split_terminator('\0')
        .map(PathBuf::from)
        .collect())
}

fn tree_bytes(output: &str) -> Result<u64> {
    // The path after the first tab can itself contain tabs or newlines.
    let mut bytes = 0u64;
    for row in output.split_terminator('\0') {
        let (meta, _) = row
            .split_once('\t')
            .context("unexpected git ls-tree record")?;
        let mut fields = meta.split_whitespace();
        if fields.nth(1) == Some("blob") {
            bytes += fields
                .nth(1)
                .context("missing Git blob size")?
                .parse::<u64>()?;
        }
    }
    Ok(bytes)
}

#[derive(Deserialize)]
struct Limits {
    texture_bytes: u64,
    model_bytes: u64,
}

#[derive(Deserialize)]
struct Budget {
    per_asset: Limits,
    total_assets_growth_bytes: u64,
}

impl Budget {
    fn audit(
        &self,
        paths: &BTreeSet<PathBuf>,
        changed: &BTreeSet<PathBuf>,
        strict: bool,
        base: u64,
    ) -> Result<u64> {
        let mut failures = Vec::new();
        let mut packs = BTreeSet::new();
        let mut total = 0u64;
        for path in paths {
            if !path.try_exists()? || !path.symlink_metadata()?.is_file() {
                continue;
            }
            let bytes = fs::metadata(path)?.len();
            total += bytes;
            let ext = extension(path);
            let texture = raster(&ext) || matches!(ext.as_str(), "ktx" | "ktx2" | "dds");
            if texture && let Some(pack) = texture_pack(path) {
                packs.insert(pack);
            }
            if !changed.contains(path) {
                continue;
            }
            let limit = if texture {
                self.per_asset.texture_bytes
            } else if matches!(
                ext.as_str(),
                "obj" | "gltf" | "glb" | "fbx" | "dae" | "blend"
            ) {
                self.per_asset.model_bytes
            } else {
                continue;
            };
            if bytes > limit {
                failures.push(format!(
                    "{} is {bytes} bytes, limit is {limit}",
                    path.display()
                ));
            } else if raster(&ext)
                && let Err(err) = zc_assets::load(path)
            {
                failures.push(format!("cannot decode {} ({err:#})", path.display()));
            }
        }
        for pack in packs {
            if !has_license(pack, paths) {
                let warning = format!(
                    "{} has no pack LICENSE or COPYING file. Review attribution and rights before redistribution.",
                    pack.display()
                );
                if strict {
                    failures.push(warning);
                } else {
                    eprintln!("Warning! {warning}");
                }
            }
            if pack.ends_with("textures/default") {
                let notice = pack.parent().unwrap().join("README.md");
                if !nonempty(&notice, paths) {
                    failures.push(format!(
                        "missing placeholder attribution in {}",
                        notice.display()
                    ));
                }
            }
        }
        let growth = total.saturating_sub(base);
        if growth > self.total_assets_growth_bytes {
            failures.push(format!(
                "assets grew by {growth} bytes, limit is {}",
                self.total_assets_growth_bytes
            ));
        }
        ensure!(
            failures.is_empty(),
            "asset checks failed\n{}",
            failures.join("\n")
        );
        Ok(total)
    }
}

fn texture_pack(path: &Path) -> Option<&Path> {
    path.ancestors()
        .skip(1)
        .find(|dir| dir.parent().is_some_and(|p| p.ends_with("assets/textures")))
}

fn nonempty(path: &Path, paths: &BTreeSet<PathBuf>) -> bool {
    paths.contains(path)
        && path.symlink_metadata().is_ok_and(|meta| meta.is_file())
        && fs::read_to_string(path).is_ok_and(|s| !s.trim().is_empty())
}

fn has_license(pack: &Path, paths: &BTreeSet<PathBuf>) -> bool {
    paths.iter().any(|path| {
        path.parent() == Some(pack)
            && path
                .file_stem()
                .and_then(|s| s.to_str())
                .is_some_and(|stem| {
                    stem.eq_ignore_ascii_case("license") || stem.eq_ignore_ascii_case("copying")
                })
            && nonempty(path, paths)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(path: &Path, red: u8) {
        image::RgbaImage::from_pixel(8, 4, image::Rgba([red, 68, 30, 127]))
            .save(path)
            .unwrap();
    }

    #[test]
    fn process_pack_and_block_with_stable_priority() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let block = dir.path().join("red_sand");
        fs::create_dir(&block)?;
        fs::create_dir(dir.path().join("empty"))?;
        let license = dir.path().join("LICENSE");
        fs::write(&license, "Local test fixtures")?;
        source(&block.join("a-albedo.png"), 30);
        source(&block.join("c-diffuse.png"), 40);
        source(&block.join("b-DIFFUSE.PNG"), 50);
        source(&block.join("type_NORMAL.png"), 60);
        source(&block.join("type_roughness.png"), 70);
        source(&block.join("type_depth.png"), 80);
        let normal = block.join("red_sand_nor_gl.png");
        assert_eq!(process(dir.path(), 4, true)?, 4);
        assert!(!normal.exists());
        assert_eq!(process(dir.path(), 4, false)?, 4);
        for (i, (suffix, _)) in MAPS.iter().enumerate() {
            let pixels = image::open(block.join(format!("red_sand_{suffix}.png")))?.to_rgba8();
            assert_eq!(pixels.dimensions(), (4, 2));
            assert_eq!(pixels.get_pixel(0, 0).0, [50 + i as u8 * 10, 68, 30, 127]);
        }
        let keep = fs::read(&normal)?;
        fs::remove_file(block.join("type_NORMAL.png"))?;
        assert_eq!(process(&block, 8, false)?, 3);
        assert_eq!(fs::read(normal)?, keep);
        assert_eq!(fs::read_to_string(license)?, "Local test fixtures");
        assert_eq!(
            image::image_dimensions(block.join("b-DIFFUSE.PNG"))?,
            (8, 4)
        );
        Ok(())
    }

    #[test]
    fn floating_point_maps_keep_sixteen_bit_png_precision() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let block = dir.path().join("stone");
        fs::create_dir(&block)?;
        let pixel = image::Rgba([0.25f32, 0.0625, 1., 0.5]);
        image::Rgba32FImage::from_pixel(8, 8, pixel).save(block.join("height.exr"))?;
        assert_eq!(process(&block, 4, false)?, 1);
        let output = zc_assets::load(&block.join("stone_disp.png"))?;
        assert_eq!(output.color(), image::ColorType::Rgba16);
        assert_eq!(
            output.to_rgba16().get_pixel(2, 2).0,
            [16384, 4096, 65535, 32768]
        );
        Ok(())
    }

    #[test]
    fn output_survives_bad_source() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let block = dir.path().join("stone");
        fs::create_dir(&block)?;
        let output = block.join("stone_diff.png");
        source(&output, 50);
        let before = fs::read(&output)?;
        assert_eq!(process(&block, 512, false)?, 0);
        fs::write(block.join("albedo.png"), b"x")?;
        assert!(process(&block, 512, false).is_err());
        assert_eq!(fs::read(output)?, before);
        Ok(())
    }

    fn budget() -> Budget {
        Budget {
            per_asset: Limits {
                texture_bytes: 2048,
                model_bytes: 256,
            },
            total_assets_growth_bytes: 4096,
        }
    }

    #[test]
    fn changed_file_and_aggregate_limits_are_independent() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let image = dir.path().join("TEST.KTX2");
        let model = dir.path().join("scene.glb");
        let paths = BTreeSet::from([image.clone(), model.clone()]);
        fs::write(&image, vec![0u8; 4096])?;
        fs::write(&model, vec![0u8; 257])?;
        let changed = BTreeSet::from([model]);
        let errors = budget()
            .audit(&paths, &changed, false, 0)
            .unwrap_err()
            .to_string();
        assert!(errors.contains("scene.glb is 257 bytes"));
        assert!(!errors.contains("TEST.KTX2"));
        assert!(errors.contains("grew by 4353 bytes"));
        let errors = budget()
            .audit(&paths, &paths, false, 257)
            .unwrap_err()
            .to_string();
        assert!(errors.contains("TEST.KTX2 is 4096 bytes"));
        assert!(!errors.contains("grew by"));
        assert_eq!(budget().audit(&paths, &BTreeSet::new(), false, 4354)?, 4353);
        Ok(())
    }

    #[test]
    fn check_attribution_and_image_integrity() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("assets/textures");
        let block = root.join("default/wood");
        fs::create_dir_all(&block)?;
        let image = block.join("wood_diff.png");
        let license = root.join("default/license.txt");
        let notice = root.join("README.md");
        let paths = BTreeSet::from([license.clone(), image.clone(), notice.clone()]);
        source(&image, 48);
        assert!(budget().audit(&paths, &paths, false, 0).is_err());
        fs::write(&notice, "Development placeholders only")?;
        budget().audit(&paths, &paths, false, 0)?;
        assert!(budget().audit(&paths, &paths, true, 0).is_err());
        fs::write(&license, "\n")?;
        assert!(!has_license(&root.join("default"), &paths));
        fs::write(&license, "Dummy texture for a unit test")?;
        budget().audit(&paths, &paths, true, 0)?;
        fs::write(&image, "not a png")?;
        let errors = budget()
            .audit(&paths, &paths, true, 0)
            .unwrap_err()
            .to_string();
        assert!(errors.contains("cannot decode"));
        Ok(())
    }

    #[test]
    fn git_tree_sizes_handle_whitespace_and_submodules() {
        assert_eq!(
            tree_bytes(
                "100644 blob abc  128\tassets/a b\0\
                               160000 commit def -\tassets/module\0\
                               100644 blob xyz 5\tassets/a\nb\0"
            )
            .unwrap(),
            133
        );
        assert!(tree_bytes("100644 blob abc xyz\tfile\0").is_err());
    }
}

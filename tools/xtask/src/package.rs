//! Stage a local Linux installation, verify its real ELF and resource lookup
//! from an empty working directory, then rename it into place.
use crate::doctor::{bounded, output, probe_assets, runtime};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    path::{Component, Path, PathBuf},
};

const ASSETS: &str = "share/craftination/assets";
const LICENSES: &str = "share/licenses/craftination";
const LOCAL_NOTICE: &str = r#"# Local development only

Do not distribute this installation. The default and pbr-test texture packs
include development work with incomplete redistribution terms. Some default
textures come from third-party packs including Classic Faithful 64x Jappa.
Keep the original notice in share/craftination/assets/textures/README.md.

Run bin/craftination on this Linux host. The installation directory can move.
The native libraries, dynamic loader and graphics driver remain on the host.
Keep the libraries listed in manifest.json available, including any Nix store
paths. Run bin/craftination --check-assets for a display-independent check.

The project license is in share/licenses/craftination/LICENSE. See that directory
for dependency metadata and additional notices. Review licenses and replace
placeholder content before preparing any public build.
"#;

const NOTICES: &str = r#"# Third-party notices

Inter Variable, supplied here as Inter-Regular.ttf
Copyright 2016 The Inter Project Authors
SIL Open Font License, Version 1.1. See OFL.txt.

The Overworld V2 terrain equations and parameters derive from Luanti mapgen
v7, LGPL-2.1-or-later. Its noise helpers are BSD-style licensed.
https://github.com/luanti-org/luanti/blob/master/src/mapgen/mapgen_v7.cpp

The local build uses SDL3 and the Vulkan loader. Optional RmlUi builds also
use the Craftination RmlUi bridge, RmlUi and FreeType. The operating system
provides the shared libraries listed in manifest.json.

crates.json records the Cargo dependency graph's declared licenses.
The crates directory contains available license and notice files. These
records help with attribution. They do not certify distribution rights.
"#;

#[derive(clap::Args)]
pub struct Args {
    /// New installation directory. Existing paths are left untouched.
    #[arg(short, long, default_value = "dist/craftination-linux")]
    output: PathBuf,
    /// Build with the native RmlUi bridge, or require it in a supplied binary.
    #[arg(long)]
    rmlui: bool,
    /// Use the existing Cargo release executable.
    #[arg(long, conflicts_with = "binary")]
    no_build: bool,
    /// Package a specific trusted local executable without rebuilding.
    #[arg(long)]
    binary: Option<PathBuf>,
}

fn existing_release() -> Result<PathBuf> {
    let data = output(bounded(env!("CARGO")).args([
        "metadata",
        "--format-version=1",
        "--no-deps",
        "--locked",
        "--offline",
    ]))?;
    let metadata: Value = serde_json::from_str(&data)?;
    let mut dir = PathBuf::from(
        metadata["target_directory"]
            .as_str()
            .context("missing Cargo target directory")?,
    );
    if let Some(target) = env::var_os("CARGO_BUILD_TARGET") {
        dir.push(target);
    }
    Ok(dir.join("release/craftination"))
}

fn notice(path: &Path) -> bool {
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_uppercase();
    [
        "LICENSE",
        "LICENCE",
        "NOTICE",
        "COPYING",
        "ATTRIBUTION",
        "AUTHORS",
        "CREDITS",
    ]
    .iter()
    .any(|s| name.starts_with(s))
}

fn included(path: &Path) -> bool {
    if !path.components().all(|c| matches!(c, Component::Normal(_))) {
        return false;
    }
    let ext = path
        .extension()
        .and_then(|v| v.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    path == Path::new("config/presets.json")
        || path == Path::new("fonts/Inter-Regular.ttf")
        || path.starts_with("textures")
            && (ext == "png" || path.ends_with("README.md") || notice(path))
        || path.starts_with("ui") && matches!(ext.as_str(), "rml" | "rcss" | "png")
        || path.starts_with("environments") && matches!(ext.as_str(), "hdr" | "exr")
        || path.starts_with("fonts") && notice(path)
}

fn assets(destination: &Path) -> Result<Vec<PathBuf>> {
    // Restrict the package to project files. Personal packs, captures and
    // source textures in ignored or untracked directories stay local.
    let tracked = output(bounded("git").args(["ls-files", "-z", "--", "assets"]))?;
    let mut paths = Vec::new();
    let root = Path::new("assets").canonicalize()?;
    for entry in tracked.split_terminator('\0') {
        let relative = Path::new(entry).strip_prefix("assets")?;
        if !included(relative) {
            continue;
        }
        let source = root.join(relative);
        ensure!(
            source.symlink_metadata()?.is_file() && source.canonicalize()?.starts_with(&root),
            "unexpected asset link {entry}"
        );
        let target = destination.join(relative);
        fs::create_dir_all(target.parent().unwrap())?;
        fs::copy(&source, &target).with_context(|| format!("copy {entry}"))?;
        paths.push(relative.to_owned());
    }
    for required in [
        "config/presets.json",
        "fonts/Inter-Regular.ttf",
        "textures/README.md",
    ] {
        ensure!(
            destination
                .join(required)
                .metadata()
                .with_context(|| format!("missing {required}"))?
                .len()
                > 0,
            "empty {required}"
        );
    }
    Ok(paths)
}

fn install_binary(source: &Path, game: &Path) -> Result<crate::doctor::Runtime> {
    fs::create_dir_all(game.parent().unwrap())?;
    fs::copy(source, game).with_context(|| format!("copy {} into staging", source.display()))?;
    let host = runtime(game, false)?;
    let dirs: BTreeSet<_> = host
        .direct
        .values()
        .map(|lib| lib.parent().unwrap())
        .collect();
    let runpath = env::join_paths(dirs)?;
    output(
        bounded("patchelf")
            .arg("--set-rpath")
            .arg(runpath)
            .arg(game),
    )?;
    let verified = runtime(game, true)?;
    for (name, expected) in &host.direct {
        let actual = verified
            .direct
            .get(name)
            .with_context(|| format!("package lost {name}"))?;
        ensure!(
            actual.canonicalize()? == expected.canonicalize()?,
            "packaged {name} resolved to a different library"
        );
    }
    Ok(verified)
}

fn verify_assets(game: &Path, expected: &Path, require_rmlui: bool) -> Result<Value> {
    let mut data = probe_assets(game, true)?;
    let actual = Path::new(data["assets"].as_str().context("missing asset root")?);
    ensure!(
        actual.canonicalize()? == expected.canonicalize()?,
        "game used {} outside the installation",
        actual.display()
    );
    ensure!(
        !require_rmlui || data["rmlui"] == true,
        "binary lacks requested RmlUi support"
    );
    data["assets"] = json!(ASSETS);
    Ok(data)
}

fn metadata(rmlui: bool) -> Result<Value> {
    let compiler = env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let version = output(bounded(compiler).arg("-vV"))?;
    let host = version
        .lines()
        .find_map(|line| line.strip_prefix("host: "))
        .context("missing rustc host")?;
    let mut cmd = bounded(env!("CARGO"));
    cmd.args([
        "metadata",
        "--locked",
        "--offline",
        "--format-version=1",
        "--manifest-path",
        "apps/craftination/Cargo.toml",
        "--filter-platform",
        host,
    ]);
    if rmlui {
        cmd.args(["--features", "rmlui"]);
    }
    Ok(serde_json::from_str(&output(&mut cmd)?)?)
}

fn dependencies(data: &Value) -> Result<BTreeSet<&str>> {
    let root = data["resolve"]["root"]
        .as_str()
        .context("missing binary package")?;
    let mut nodes = BTreeMap::new();
    for node in data["resolve"]["nodes"]
        .as_array()
        .context("missing Cargo graph")?
    {
        nodes.insert(node["id"].as_str().context("missing package ID")?, node);
    }
    let mut wanted = BTreeSet::new();
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        if !wanted.insert(id) {
            continue;
        }
        let node = nodes.get(id).context("incomplete dependency graph")?;
        for dep in node["deps"].as_array().context("missing dependencies")? {
            if dep["dep_kinds"]
                .as_array()
                .context("missing dependency kind")?
                .iter()
                .any(|kind| kind["kind"] != "dev")
            {
                stack.push(dep["pkg"].as_str().context("missing dependency ID")?);
            }
        }
    }
    Ok(wanted)
}

fn licenses(destination: &Path, rmlui: bool) -> Result<()> {
    fs::create_dir_all(destination)?;
    fs::copy("LICENSE", destination.join("LICENSE"))?;
    fs::write(destination.join("THIRD-PARTY.md"), NOTICES)?;
    let data = metadata(rmlui)?;
    let wanted = dependencies(&data)?;
    let mut catalog = BTreeMap::new();
    for package in data["packages"]
        .as_array()
        .context("missing Cargo packages")?
    {
        let id = package["id"].as_str().context("missing package ID")?;
        if !wanted.contains(id) || package["source"].is_null() {
            continue;
        }
        let name = package["name"].as_str().context("missing crate name")?;
        let version = package["version"]
            .as_str()
            .context("missing crate version")?;
        let key = format!("{name}-{version}");
        let root = Path::new(
            package["manifest_path"]
                .as_str()
                .context("missing crate manifest")?,
        )
        .parent()
        .context("missing crate directory")?;
        let crate_dir = destination.join("crates").join(&key);
        let mut files = BTreeSet::new();
        let mut copy = |src: &Path| -> Result<()> {
            let relative = src.strip_prefix(root)?;
            ensure!(
                relative
                    .components()
                    .all(|c| matches!(c, Component::Normal(_)))
                    && src.symlink_metadata()?.is_file(),
                "invalid license file {}",
                src.display()
            );
            let dst = crate_dir.join(relative);
            fs::create_dir_all(dst.parent().unwrap())?;
            fs::copy(src, dst)?;
            files.insert(relative.to_owned());
            Ok(())
        };
        for entry in fs::read_dir(root)? {
            let entry = entry?;
            if entry.file_type()?.is_file() && notice(&entry.path()) {
                copy(&entry.path())?;
            }
        }
        if let Some(path) = package["license_file"].as_str() {
            copy(&root.join(path))?;
        }
        if name == "epaint_default_fonts" {
            let fonts = root.join("fonts");
            for entry in fs::read_dir(&fonts)? {
                let source = entry?.path();
                if source.extension() == Some("txt".as_ref()) {
                    copy(&source)?;
                }
            }
        }
        catalog.insert(key, json!({"license":package["license"],"files":files}));
    }
    fs::copy("assets/fonts/OFL.txt", destination.join("OFL.txt"))
        .context("copy Inter font license")?;
    ensure!(
        destination.join("OFL.txt").is_file(),
        "missing Inter font license"
    );
    fs::write(
        destination.join("crates.json"),
        serde_json::to_vec_pretty(&catalog)?,
    )?;
    Ok(())
}

fn ensure_new(output: &Path) -> Result<()> {
    ensure!(
        output
            .symlink_metadata()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound),
        "output {} already exists or is inaccessible. Choose a new --output directory",
        output.display()
    );
    Ok(())
}

pub fn run(args: Args) -> Result<()> {
    ensure!(
        cfg!(target_os = "linux"),
        "local packages currently support Linux only"
    );
    let destination = std::path::absolute(&args.output)?;
    ensure_new(&destination)?;
    let built;
    let (source, mode) = if let Some(path) = args.binary {
        (path, "provided executable")
    } else if args.no_build {
        (existing_release()?, "existing release")
    } else {
        built = super::build_game(true, args.rmlui)?;
        (built.to_path_buf(), "Cargo release")
    };
    let parent = destination
        .parent()
        .context("output needs a parent directory")?;
    fs::create_dir_all(parent)?;
    let stage = tempfile::Builder::new()
        .prefix(".craftination-package-")
        .tempdir_in(parent)?;
    let root = stage.path();
    let game = root.join("bin/craftination");
    let native = install_binary(&source, &game)?;
    let files = assets(&root.join(ASSETS))?;
    let check = verify_assets(&game, &root.join(ASSETS), args.rmlui)?;
    licenses(&root.join(LICENSES), check["rmlui"] == true)?;
    fs::write(root.join("LOCAL-DEVELOPMENT-ONLY.md"), LOCAL_NOTICE)?;
    let manifest = json!({
        "schema_version":1,
        "redistributable":false,
        "build":mode,
        "executable":"bin/craftination",
        "asset_probe":check,
        "asset_files":files,
        "host_runtime":native,
        "licenses":LICENSES,
    });
    fs::write(
        root.join("manifest.json"),
        serde_json::to_vec_pretty(&manifest)?,
    )?;
    ensure_new(&destination)?;
    fs::rename(root, &destination)?;
    println!(
        "Verified {} assets and {} native libraries",
        files.len(),
        native.resolved
    );
    println!(
        "Local development only. Keep the host libraries. Do not distribute placeholder packs."
    );
    println!("{}", destination.join("bin/craftination").display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installation_includes_runtime_files_and_pack_notices() {
        for name in [
            "fonts/Inter-Regular.ttf",
            "config/presets.json",
            "ui/rmlui/create_world.rml",
            "textures/default/grass.png",
            "textures/README.md",
            "textures/pack/LICENSE.txt",
            "textures/pack/stone/stone_nor_gl.png",
        ] {
            assert!(included(Path::new(name)), "omitted {name}");
        }
        for name in [
            "config/settings.json",
            "screenshots/hero.png",
            "shaders/vulkan/cull_draws.comp",
            "shaders/vulkan/terrain.vert.spv",
            "textures/../../outside.png",
            "/textures/stone.png",
            "textures/pack/stone/file_4k.exr",
            "textures/pack/.gitkeep",
        ] {
            assert!(!included(Path::new(name)), "included {name}");
        }
    }

    #[test]
    fn dependency_inventory_skips_unrelated_workspace_and_test_crates() -> Result<()> {
        let data = json!({
            "resolve":{
                "root":"host",
                "nodes":[
                    {"id":"host","deps":[
                        {"pkg":"a","dep_kinds":[{"kind":null}]},
                        {"pkg":"b","dep_kinds":[{"kind":"dev"}]}
                    ]},
                    {"id":"a","deps":[
                        {"pkg":"c","dep_kinds":[{"kind":"build"}]}
                    ]},
                    {"id":"b","deps":[]},
                    {"id":"c","deps":[]},
                    {"id":"other-tool","deps":[]}
                ]
            }
        });
        assert_eq!(dependencies(&data)?, BTreeSet::from(["a", "c", "host"]));
        Ok(())
    }

    #[test]
    fn package_preserves_existing_output_and_cleans_failed_staging() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let destination = dir.path().join("already-there");
        fs::create_dir(&destination)?;
        let keep = destination.join("keep");
        fs::write(&keep, b"existing")?;
        let options = |output| Args {
            output,
            rmlui: false,
            no_build: false,
            binary: Some(dir.path().join("missing-executable")),
        };
        let err = run(options(destination)).unwrap_err();
        assert!(err.to_string().contains("already exists") || !cfg!(target_os = "linux"));
        assert_eq!(fs::read(&keep)?, b"existing");
        assert!(run(options(dir.path().join("new"))).is_err());
        assert_eq!(fs::read_dir(dir.path())?.count(), 1);
        Ok(())
    }
}

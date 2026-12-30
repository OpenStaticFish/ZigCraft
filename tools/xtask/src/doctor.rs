//! Host toolchain and native runtime probes. The ELF loader can resolve
//! dynamically loaded Vulkan without opening a device or needing a display.
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    env,
    ffi::OsStr,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(clap::Args)]
pub struct Args {
    /// Require the native RmlUi bridge and FreeType.
    #[arg(long)]
    rmlui: bool,
    /// Check a trusted local executable, including the assets it finds.
    #[arg(long)]
    binary: Option<PathBuf>,
    /// Emit a machine-readable report and keep the normal exit status.
    #[arg(long)]
    json: bool,
}

#[derive(Serialize)]
struct Check {
    name: &'static str,
    required: bool,
    ok: bool,
    detail: String,
}

#[derive(Default, Serialize)]
struct Report {
    checks: Vec<Check>,
}

impl Report {
    fn probe(&mut self, name: &'static str, required: bool, result: Result<String>) {
        self.checks.push(Check {
            name,
            required,
            ok: result.is_ok(),
            detail: result.unwrap_or_else(|err| format!("{err:#}")),
        });
    }

    fn passed(&self) -> bool {
        self.checks.iter().all(|check| !check.required || check.ok)
    }

    fn finish(self, json: bool) -> Result<()> {
        if json {
            println!(
                "{}",
                serde_json::json!({"ok":self.passed(),"checks":self.checks})
            );
        } else {
            for check in &self.checks {
                let status = if check.ok {
                    "ok"
                } else if check.required {
                    "FAIL"
                } else {
                    "optional"
                };
                println!("{status:>8}  {:<21} {}", check.name, check.detail);
            }
        }
        ensure!(
            self.passed(),
            "required checks failed. Use the project development shell and review the failures above"
        );
        Ok(())
    }
}

pub(super) fn bounded(program: impl AsRef<OsStr>) -> Command {
    let mut cmd = Command::new("timeout");
    cmd.args(["--kill-after=3s", "20s"]).arg(program);
    cmd
}

pub(super) fn output(cmd: &mut Command) -> Result<String> {
    let out = cmd.output().with_context(|| format!("start {cmd:?}"))?;
    ensure!(
        out.status.success(),
        "{cmd:?} failed ({}) {}",
        out.status,
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(String::from_utf8(out.stdout)?.trim().to_owned())
}

fn version(tool: impl AsRef<OsStr>, flag: &str) -> Result<String> {
    let text = output(bounded(tool).arg(flag))?;
    Ok(text
        .lines()
        .next()
        .context("no version reported")?
        .to_owned())
}

fn check_pin(config: &str, actual: &str) -> Result<String> {
    let pin = config
        .lines()
        .filter_map(|line| line.split_once('='))
        .find(|(key, _)| key.trim() == "channel")
        .map(|(_, v)| v.trim().trim_matches('"'))
        .context("missing channel in rust-toolchain.toml")?;
    ensure!(
        actual.split_whitespace().nth(1) == Some(pin),
        "expected Rust {pin}, found {actual}"
    );
    Ok(actual.to_owned())
}

fn package(name: &str, minimum: Option<&str>, soname: Option<&str>) -> Result<String> {
    let pkg = env::var_os("PKG_CONFIG").unwrap_or_else(|| "pkg-config".into());
    let spec = minimum.map_or_else(|| name.to_owned(), |v| format!("{name} >= {v}"));
    let version = output(bounded(&pkg).args(["--print-errors", "--modversion", &spec]))?;
    if let Some(lib) = soname {
        let directory = output(bounded(&pkg).args(["--variable=libdir", name]))?;
        let path = Path::new(&directory).join(lib);
        ensure!(path.is_file(), "missing {}", path.display());
        return Ok(format!("{version} ({})", path.display()));
    }
    Ok(version)
}

fn bridge() -> Result<String> {
    let ui = package("zigcraft-rmlui-bridge", Some("6.2"), None)?;
    let font = package("freetype2", None, None)?;
    Ok(format!("bridge {ui}, FreeType {font}"))
}

/// The package records only direct ELF dependencies, the interpreter and
/// Vulkan. Transitive library lookup remains the responsibility of the OS.
#[derive(Serialize)]
pub(super) struct Runtime {
    pub interpreter: PathBuf,
    pub direct: BTreeMap<String, PathBuf>,
    pub resolved: usize,
}

fn libraries(list: &str) -> BTreeMap<String, PathBuf> {
    list.lines()
        .filter_map(|line| {
            let (name, path) = line.trim().split_once(" => ")?;
            let (path, _) = path.rsplit_once(" (0x")?;
            Some((name.to_owned(), PathBuf::from(path)))
        })
        .collect()
}

fn clean_environment(cmd: &mut Command) {
    cmd.env_clear()
        .env("PATH", env::var_os("PATH").unwrap_or_default());
}

pub(super) fn runtime(binary: &Path, clean: bool) -> Result<Runtime> {
    ensure!(cfg!(target_os = "linux"), "ELF inspection requires Linux");
    let binary = binary
        .canonicalize()
        .with_context(|| format!("resolve {}", binary.display()))?;
    let inspect = |flag: &str| output(bounded("patchelf").arg(flag).arg(&binary));
    let interpreter = PathBuf::from(inspect("--print-interpreter")?);
    ensure!(
        interpreter.is_absolute() && interpreter.is_file(),
        "missing ELF interpreter {}",
        interpreter.display()
    );
    let mut loader = bounded(&interpreter);
    if clean {
        clean_environment(&mut loader);
    }
    // ash dynamically opens libvulkan. Ask the same loader to resolve it
    // using the binary's own search path in addition to all DT_NEEDED names.
    let list = output(
        loader
            .args(["--preload", "libvulkan.so.1", "--list"])
            .arg(&binary),
    )?;
    let all = libraries(&list);
    let mut direct = BTreeMap::new();
    let needed = inspect("--print-needed")?;
    for name in needed.lines().chain(["libvulkan.so.1", "libSDL3.so.0"]) {
        if interpreter.file_name() == Some(OsStr::new(name)) {
            continue;
        }
        let path = all
            .get(name)
            .with_context(|| format!("loader could not resolve {name}"))?;
        ensure!(
            path.is_absolute() && path.is_file(),
            "invalid resolution for {name}"
        );
        direct.insert(name.to_owned(), path.clone());
    }
    Ok(Runtime {
        interpreter,
        direct,
        resolved: all.len(),
    })
}

pub(super) fn probe_assets(binary: &Path, clean: bool) -> Result<Value> {
    let cwd = tempfile::tempdir()?;
    let mut command = bounded(binary.canonicalize()?);
    if clean {
        clean_environment(&mut command);
    }
    for (key, _) in env::vars_os() {
        if key.to_string_lossy().starts_with("ZIGCRAFT_") {
            command.env_remove(key);
        }
    }
    let stdout = output(
        command
            .current_dir(cwd.path())
            .arg("--check-assets")
            .arg("--data-dir")
            .arg(cwd.path()),
    )?;
    let data: Value = serde_json::from_str(&stdout).context("parse --check-assets output")?;
    for key in ["font_bytes", "presets", "loaded_tiles"] {
        ensure!(
            data[key].as_u64().unwrap_or_default() > 0,
            "empty or missing {key} in asset check"
        );
    }
    Ok(data)
}

pub fn run(args: Args) -> Result<()> {
    let mut report = Report::default();
    let compiler = env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    report.probe(
        "Rust toolchain",
        true,
        version(compiler, "--version")
            .and_then(|v| check_pin(include_str!("../../../rust-toolchain.toml"), &v)),
    );
    for tool in [
        "cargo",
        "rustfmt",
        "cargo-clippy",
        "pkg-config",
        "glslangValidator",
        "spirv-val",
        "patchelf",
    ] {
        report.probe(tool, true, version(tool, "--version"));
    }
    for (var, default) in [("CC", "cc"), ("CXX", "c++")] {
        let tool = env::var_os(var).unwrap_or_else(|| default.into());
        report.probe(var, true, version(tool, "--version"));
    }
    report.probe(
        "SDL3",
        true,
        package("sdl3", Some("3.1.3"), Some("libSDL3.so.0")),
    );
    report.probe(
        "Vulkan loader",
        true,
        package("vulkan", Some("1.0"), Some("libvulkan.so.1")),
    );
    report.probe("RmlUi", args.rmlui, bridge());
    if let Some(binary) = args.binary {
        report.probe(
            "ELF dependencies",
            true,
            runtime(&binary, false)
                .map(|r| format!("{} libraries via {}", r.resolved, r.interpreter.display())),
        );
        report.probe(
            "Asset discovery",
            true,
            probe_assets(&binary, false).and_then(|v| {
                if args.rmlui {
                    ensure!(v["rmlui"] == true, "binary lacks RmlUi support");
                }
                Ok(format!(
                    "{} tiles and {} presets under {}",
                    v["loaded_tiles"], v["presets"], v["assets"]
                ))
            }),
        );
    }
    report.finish(args.json)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn diagnostics_preserve_paths_and_require_the_exact_toolchain() {
        let found = libraries(
            "linux-vdso.so.1 (0xbeef)\n  libfoo.so.2 => /a b/libfoo.so.2 (0xf00)\nlibbad.so => not found\n",
        );
        assert_eq!(found.len(), 1);
        assert_eq!(found["libfoo.so.2"], PathBuf::from("/a b/libfoo.so.2"));
        let config = "[toolchain]\nchannel = \"1.2.3\"";
        assert!(check_pin(config, "rustc 1.2.3 (abc)").is_ok());
        assert!(check_pin(config, "rustc 1.2.30 (abc)").is_err());
    }
    #[test]
    fn missing_optional_features_do_not_fail_default_workflow() {
        let mut report = Report::default();
        report.probe("optional", false, Err(anyhow::anyhow!("missing")));
        assert!(report.passed());
        report.probe("required", true, Err(anyhow::anyhow!("missing")));
        assert!(!report.passed());
    }
}

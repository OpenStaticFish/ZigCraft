//! Verify the module boundaries even when optional native features are off.
//! Only normal and build dependencies affect the production dependency graph.
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    process::Command,
};

#[derive(clap::Args)]
pub struct Args {
    /// Only inspect the package graph. Useful before doing a long build.
    #[arg(long)]
    boundaries: bool,
    /// Test the CPU libraries and tools with no SDL, shader tools or Vulkan.
    #[arg(long, conflicts_with = "all_features")]
    cpu_only: bool,
    /// Include the native RmlUi bridge as well as the default ImGui inspector.
    #[arg(long)]
    all_features: bool,
    /// Run tests and lints with release optimizations.
    #[arg(long)]
    release: bool,
    /// Limit build concurrency for local runs.
    #[arg(short = 'j', long)]
    jobs: Option<usize>,
}

#[derive(Deserialize)]
struct Metadata {
    packages: Vec<Package>,
}
#[derive(Deserialize)]
struct Package {
    name: String,
    dependencies: Vec<Dependency>,
}
#[derive(Deserialize)]
struct Dependency {
    name: String,
    kind: Option<String>,
}

const CPU: &[&str] = &[
    "zc-voxel",
    "zc-assets",
    "zc-meshing",
    "zc-environment",
    "zc-worldgen",
    "zc-world-store",
    "zc-world",
    "zc-game",
    "zc-render-api",
    "zc-renderer",
    "zc-benchmark",
    "xtask",
];

/// Define the public edges of the small engine libraries. The host and game
/// client compose these packages. The backend is selected by the host.
fn edges(name: &str) -> Option<&'static [&'static str]> {
    match name {
        "zc-voxel" | "zc-environment" | "zc-render-api" | "zc-platform" | "zc-shaders" => Some(&[]),
        "zc-worldgen" | "zc-world-store" | "zc-assets" | "zc-meshing" => Some(&["zc-voxel"]),
        "zc-game" => Some(&["zc-voxel", "zc-environment"]),
        "zc-world" => Some(&["zc-voxel", "zc-worldgen", "zc-world-store", "zc-meshing"]),
        "zc-renderer" | "zc-benchmark" => Some(&["zc-render-api"]),
        "zc-vulkan" => Some(&["zc-render-api", "zc-shaders"]),
        "zc-rmlui" => Some(&["zc-platform", "zc-renderer"]),
        _ => None,
    }
}

fn verify(graph: &BTreeMap<String, BTreeSet<String>>) -> Result<()> {
    for &name in CPU {
        ensure!(graph.contains_key(name), "missing CPU package {name}");
    }
    for (source, deps) in graph {
        for dep in deps {
            let (name, target) = (source.as_str(), dep.as_str());
            let error = || format!("unexpected production dependency {name} -> {target}");
            if let Some(allowed) = edges(name)
                && graph.contains_key(dep)
            {
                ensure!(allowed.contains(&target), "{}", error());
            }
            if CPU.contains(&name) {
                ensure!(
                    !graph.contains_key(dep) || CPU.contains(&target),
                    "{}",
                    error()
                );
                ensure!(
                    !matches!(
                        target,
                        "sdl3" | "sdl3-sys" | "ash" | "egui" | "imgui" | "wgpu" | "winit"
                    ),
                    "{}",
                    error()
                );
            }
            match target {
                "ash" => ensure!(name == "zc-vulkan", "{}", error()),
                "zc-vulkan" | "zc-client" => ensure!(name == "craftination", "{}", error()),
                "zc-benchmark" => ensure!(matches!(name, "craftination" | "xtask"), "{}", error()),
                "egui" | "imgui" | "zc-rmlui" => ensure!(name == "zc-client", "{}", error()),
                _ => {}
            }
            if matches!(target, "sdl3" | "sdl3-sys") {
                ensure!(
                    matches!(name, "zc-rmlui" | "zc-platform" | "zc-vulkan"),
                    "{}",
                    error()
                );
            }
        }
    }
    Ok(())
}

pub fn boundaries() -> Result<()> {
    let output = Command::new(env!("CARGO"))
        .args(["metadata", "--locked", "--format-version", "1", "--no-deps"])
        .output()?;
    ensure!(
        output.status.success(),
        "cargo metadata failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let data: Metadata =
        serde_json::from_slice(&output.stdout).context("read Cargo package graph")?;
    let graph = data
        .packages
        .into_iter()
        .map(|p| {
            (
                p.name,
                p.dependencies
                    .into_iter()
                    .filter(|dep| dep.kind.as_deref() != Some("dev"))
                    .map(|dep| dep.name)
                    .collect(),
            )
        })
        .collect();
    verify(&graph)?;
    println!(
        "Checked production dependencies of {} workspace packages",
        graph.len()
    );
    Ok(())
}

pub fn run(args: Args) -> Result<()> {
    boundaries()?;
    if args.boundaries {
        return Ok(());
    }
    super::run(Command::new(env!("CARGO")).args(["fmt", "--all", "--", "--check"]))?;
    for step in ["clippy", "test"] {
        let mut cmd = Command::new(env!("CARGO"));
        cmd.args([step, "--locked"]);
        if args.cpu_only {
            for &name in CPU {
                cmd.args(["-p", name]);
            }
        } else {
            cmd.arg("--workspace");
        }
        if args.release {
            cmd.arg("--release");
        }
        if args.all_features {
            cmd.arg("--all-features");
        }
        if let Some(count) = args.jobs {
            cmd.arg("-j").arg(count.to_string());
        }
        if step == "clippy" {
            cmd.args(["--all-targets", "--", "-D", "warnings"]);
        }
        super::run(&mut cmd)?;
    }
    // The workspace tests include the size check over the compiled shader bytes.
    super::run(Command::new(std::env::current_exe()?).arg("fuzz"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_graphics_in_the_simulation_and_backend_coupling() {
        let mut graph: BTreeMap<_, BTreeSet<_>> = CPU
            .iter()
            .map(|&n| (n.to_owned(), BTreeSet::new()))
            .collect();
        assert!(verify(&graph).is_ok());
        for (name, dep) in [
            ("zc-world", "sdl3"),
            ("zc-worldgen", "zc-world"),
            ("zc-game", "zc-renderer"),
            ("zc-renderer", "ash"),
            ("zc-client", "zc-vulkan"),
            ("craftination", "ash"),
            ("zc-client", "zc-benchmark"),
            ("craftination", "imgui"),
            ("zc-vulkan", "zc-client"),
        ] {
            graph.entry(name.into()).or_default().insert(dep.into());
            assert!(verify(&graph).is_err(), "{name} -> {dep}");
            graph.get_mut(name).unwrap().clear();
        }
        graph
            .get_mut("zc-world")
            .unwrap()
            .insert("zc-meshing".into());
        assert!(verify(&graph).is_ok());
    }
}

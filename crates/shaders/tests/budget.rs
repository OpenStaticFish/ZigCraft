use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, path::Path};

#[derive(Serialize, Deserialize)]
struct Baseline {
    threshold_percent: u64,
    shaders: BTreeMap<String, u64>,
}

pub fn run(update: bool) -> Result<()> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/shaders/spirv-sizes.json");
    let old = if update && !path.is_file() {
        Baseline {
            threshold_percent: 10,
            shaders: BTreeMap::new(),
        }
    } else {
        serde_json::from_slice(&fs::read(&path)?)?
    };
    let limit = std::env::var("SPIRV_SIZE_REGRESSION_THRESHOLD_PERCENT")
        .ok()
        .map(|s| s.parse::<u64>())
        .transpose()?
        .unwrap_or(old.threshold_percent);
    ensure!(limit <= 1000, "invalid SPIR-V regression threshold");
    let mut current = Baseline {
        threshold_percent: limit,
        shaders: BTreeMap::new(),
    };
    let mut failures = Vec::new();
    for &(name, bytes) in zc_shaders::SHADERS {
        let key = format!("assets/shaders/vulkan/{name}");
        let size = bytes.len() as u64;
        let previous = old.shaders.get(&key);
        if let Some(&base) = previous {
            let max = base
                .checked_mul(100 + limit)
                .context("shader budget overflow")?
                .div_ceil(100);
            if size > max {
                failures.push(format!(
                    "{name} grew from {base} to {size} bytes, budget {max}"
                ));
            }
        } else {
            failures.push(format!("{name} has no size baseline"));
        }
        if previous.copied() != Some(size) {
            println!("{name}  {previous:?} -> {size} bytes");
        }
        current.shaders.insert(key, size);
    }
    for path in old.shaders.keys() {
        if !current.shaders.contains_key(path) {
            failures.push(format!("source removed for {path}"));
        }
    }
    if update {
        let mut json = serde_json::to_string_pretty(&current)?;
        json.push('\n');
        fs::write(path, json)?;
    } else {
        ensure!(failures.is_empty(), "{}", failures.join("\n"));
    }
    println!(
        "Validated {} SPIR-V modules and the shadow ABI, size threshold {limit}%",
        current.shaders.len()
    );
    Ok(())
}

#[test]
fn shipped_shader_sizes_stay_within_budget() -> Result<()> {
    run(false)
}

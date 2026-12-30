//! Deterministic tracked-source report. Binary assets, generated files and
//! ignored local captures never contribute fake lines to the totals.
use anyhow::{Result, ensure};
use std::{collections::BTreeMap, fmt::Write, fs, path::Path, process::Command};

fn language(path: &Path) -> Option<&'static str> {
    Some(match path.extension()?.to_str()? {
        "rs" => "Rust",
        "c" | "h" | "cpp" | "hpp" => "C and C++",
        "glsl" | "vert" | "frag" | "geom" | "comp" => "GLSL",
        "sh" => "Shell",
        "py" => "Python",
        "rb" => "Ruby",
        "jq" => "jq",
        "js" | "ts" => "JavaScript and TypeScript",
        "json" | "jsonc" | "toml" | "yaml" | "yml" | "lock" => "Configuration and fixtures",
        "md" => "Markdown",
        "rcss" | "rml" | "css" | "html" => "Interface documents",
        "nix" => "Nix",
        _ => return None,
    })
}

fn markdown(root: &Path, files: &str) -> Result<String> {
    let mut groups = BTreeMap::<&str, Vec<(usize, &str)>>::new();
    for name in files.split_terminator('\0') {
        let path = root.join(name);
        let Some(lang) = language(&path) else {
            continue;
        };
        if path.is_symlink() || !path.is_file() {
            continue;
        }
        let bytes = fs::read(path)?;
        if let Ok(text) = std::str::from_utf8(&bytes)
            && !text.contains('\0')
        {
            groups
                .entry(lang)
                .or_default()
                .push((text.lines().count(), name));
        }
    }
    ensure!(!groups.is_empty(), "no tracked text sources found");
    let mut output = String::from(
        "# Craftination source report\n\nTracked text files, including blank lines and comments.\n\n| Language | Files | Lines |\n| --- | ---: | ---: |\n",
    );
    let mut totals = (0, 0);
    for (language, entries) in &groups {
        let lines = entries.iter().map(|(count, _)| count).sum::<usize>();
        writeln!(output, "| {language} | {} | {lines} |", entries.len())?;
        totals.0 += entries.len();
        totals.1 += lines;
    }
    writeln!(output, "| Total | {} | {} |", totals.0, totals.1)?;
    for (language, mut entries) in groups {
        entries.sort_unstable_by_key(|&(count, name)| (std::cmp::Reverse(count), name));
        writeln!(
            output,
            "\n## {language}\n\n| File | Lines |\n| --- | ---: |"
        )?;
        for (count, name) in entries {
            let name = name.replace('|', "\\|").replace(['\n', '\r', '`'], " ");
            writeln!(output, "| `{name}` | {count} |")?;
        }
    }
    Ok(output)
}

pub fn run(output: &Path) -> Result<()> {
    let tracked = Command::new("git").args(["ls-files", "-z"]).output()?;
    ensure!(
        tracked.status.success(),
        "could not enumerate tracked files"
    );
    let report = markdown(Path::new("."), std::str::from_utf8(&tracked.stdout)?)?;
    if let Some(parent) = output.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(output, report)?;
    println!("Source report written to {}", output.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn counts_only_tracked_source_including_final_unterminated_line() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        fs::write(root.join("a.rs"), "// A\nfn main(){}")?;
        fs::write(root.join("b.rs"), "// B")?;
        fs::write(root.join("c.rs"), [0, 1, 2])?;
        fs::write(root.join("d.png"), "placeholder")?;
        let report = markdown(root, "a.rs\0c.rs\0d.png\0")?;
        assert!(report.contains("| Rust | 1 | 2 |"));
        assert!(!report.contains("b.rs"));
        Ok(())
    }
}

//! Build the actual bytes that ship in the executable. Never modify assets/.
//! All outputs are confined to the Cargo profile and target in OUT_DIR.
use std::{env, fmt::Write, fs, path::Path, process::Command};

fn run(tool: &str, cmd: &mut Command) -> String {
    let result = cmd
        .output()
        .unwrap_or_else(|e| panic!("cannot run {tool} ({e}). Use devenv shell"));
    let stdout = String::from_utf8_lossy(&result.stdout);
    assert!(
        result.status.success(),
        "{cmd:?}\n{stdout}\n{}",
        String::from_utf8_lossy(&result.stderr)
    );
    stdout.into_owned()
}

fn check_shadows(name: &str, reflection: &str) {
    for (member, offset) in [
        ("light_space_matrices", 0),
        ("cascade_splits", 256),
        ("overlap_starts", 272),
        ("shadow_texel_sizes", 288),
        ("shadow_depth_spans", 304),
        ("shadow_params", 320),
        ("fade_params", 336),
    ] {
        let expected = format!("ShadowUniforms.{member}: offset {offset},");
        assert!(reflection.contains(&expected), "{name}: missing {expected}");
    }
    assert!(
        reflection.contains("ShadowUniforms.light_space_matrices: offset 0, type 8b5c, size 4,"),
        "{name}: expected four shadow matrices"
    );
    assert!(
        reflection
            .lines()
            .any(|line| line.starts_with("ShadowUniforms: ")
                && line.contains("size 352,")
                && line.contains("binding 2,")
                && line.contains("numMembers 7")),
        "{name}: expected a 352-byte shadow block with seven members at binding 2"
    );
}

fn main() {
    let root = Path::new("../../assets/shaders/vulkan");
    let out = env::var_os("OUT_DIR").unwrap();
    let out = Path::new(&out);
    println!("cargo:rerun-if-changed={}", root.display());
    let mut paths = fs::read_dir(root)
        .expect("Vulkan shader directory")
        .map(|e| e.unwrap().path())
        .filter(|p| {
            matches!(
                p.extension().and_then(|x| x.to_str()),
                Some("vert" | "frag" | "comp")
            )
        })
        .collect::<Vec<_>>();
    paths.sort();
    let mut list = String::from("pub const SHADERS: &[(&str, &[u8])] = &[\n");
    let mut accessor = String::from("#[macro_export]\nmacro_rules! shader {\n");
    for (i, path) in paths.iter().enumerate() {
        let name = path.file_name().unwrap().to_str().unwrap();
        let target = out.join(format!("{name}.spv"));
        let shadows = matches!(name, "terrain.frag" | "sky.frag");
        let mut compiler = Command::new("glslangValidator");
        compiler.arg("-V");
        if shadows {
            compiler.args(["-l", "-q", "--reflect-all-block-variables"]);
        }
        let log = run(
            "glslangValidator",
            compiler.arg(path).arg("-o").arg(&target),
        );
        if shadows {
            check_shadows(name, &log);
        }
        run(
            "spirv-val",
            Command::new("spirv-val")
                .args(["--target-env", "vulkan1.0"])
                .arg(&target),
        );
        writeln!(list, "({name:?},include_bytes!({target:?})),").unwrap();
        writeln!(accessor, "({name:?}) => {{ $crate::SHADERS[{i}].1 }};").unwrap();
    }
    fs::write(out.join("shaders.rs"), format!("{list}];\n{accessor}}}\n")).unwrap();
}

//! Record the compiler used to build the benchmark, even when it runs on
//! another machine with no toolchain installed.
use std::{env, process::Command};

fn main() {
    println!("cargo:rerun-if-env-changed=RUSTC");
    println!("cargo:rerun-if-changed=build.rs");
    let version = Command::new(env::var_os("RUSTC").expect("Cargo sets RUSTC"))
        .arg("--version")
        .output()
        .expect("invoke rustc for benchmark provenance");
    assert!(version.status.success(), "rustc --version failed");
    let version = String::from_utf8(version.stdout).expect("rustc version as UTF-8");
    println!("cargo:rustc-env=ZC_RUST_TOOLCHAIN={}", version.trim());
    println!(
        "cargo:rustc-env=ZC_BUILD_MODE={}",
        env::var("PROFILE").unwrap()
    );
    println!(
        "cargo:rustc-env=ZC_OPT_LEVEL={}",
        env::var("OPT_LEVEL").unwrap()
    );
}

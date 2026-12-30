fn main() {
    #[cfg(feature = "native")]
    link_bridge();
}

#[cfg(feature = "native")]
fn link_bridge() {
    let native = pkg_config::Config::new()
        .cargo_metadata(false)
        .atleast_version("6.2")
        .probe("zigcraft-rmlui-bridge")
        .expect(
            "RmlUi needs the Craftination bridge, SDL3 and FreeType from the development shell",
        );
    for dir in &native.link_paths {
        println!("cargo::rustc-link-search=native={}", dir.display());
    }
    for dir in &native.framework_paths {
        println!("cargo::rustc-link-search=framework={}", dir.display());
    }
    for framework in &native.frameworks {
        println!("cargo::rustc-link-lib=framework={framework}");
    }
    let linux = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux");
    for lib in &native.libs {
        // Nix builds the bridge and RmlUi as static libc++ archives. Keep
        // that runtime private to this feature, including when linked into
        // downstream executables whose loader search path only has SDL.
        let archive = format!("lib{lib}.a");
        let local_runtime = linux
            && matches!(lib.as_str(), "c++" | "c++abi")
            && native
                .link_paths
                .iter()
                .any(|dir| dir.join(&archive).is_file());
        if local_runtime {
            println!("cargo::rustc-link-lib=static={lib}");
        } else {
            println!("cargo::rustc-link-lib={lib}");
        }
    }
    for flags in &native.ld_args {
        println!("cargo::rustc-link-arg=-Wl,{}", flags.join(","));
    }
}

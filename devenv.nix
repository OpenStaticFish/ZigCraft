{ pkgs, lib, config, ... }:

let
  rmlui = pkgs.llvmPackages.libcxxStdenv.mkDerivation rec {
    pname = "rmlui-core";
    version = "6.2";

    src = pkgs.fetchFromGitHub {
      owner = "mikke89";
      repo = "RmlUi";
      rev = "2230d1a6e8e0848ed87a5761e2a5160b2a175ba4";
      hash = "sha256-K/znksrli3/FQ+lHgZgMgefFrWAGbxKNvFIIqtybOMc=";
    };

    nativeBuildInputs = [ pkgs.cmake pkgs.pkg-config ];
    buildInputs = [ pkgs.freetype ];

    # The upstream top-level target normally pulls the optional debugger
    # library too. Craftination consumes only Core through the C ABI bridge.
    postPatch = ''
      substituteInPlace Source/CMakeLists.txt --replace-fail 'add_subdirectory("Debugger")' ""
      substituteInPlace CMakeLists.txt --replace-fail 'target_link_libraries(rmlui INTERFACE rmlui_core rmlui_debugger)' 'target_link_libraries(rmlui INTERFACE rmlui_core)'
    '';

    cmakeFlags = [
      "-DBUILD_SHARED_LIBS=OFF"
      "-DBUILD_TESTING=OFF"
      "-DRMLUI_SAMPLES=OFF"
      "-DRMLUI_FONT_ENGINE=freetype"
      "-DRMLUI_LUA_BINDINGS=OFF"
      "-DRMLUI_LOTTIE_PLUGIN=OFF"
      "-DRMLUI_SVG_PLUGIN=OFF"
      "-DRMLUI_PRECOMPILED_HEADERS=OFF"
    ];
  };

  rmluiBridge = pkgs.llvmPackages.libcxxStdenv.mkDerivation {
    pname = "zigcraft-rmlui-bridge";
    version = "6.2";
    src = ./libs/rmlui_bridge;

    nativeBuildInputs = [ pkgs.pkg-config ];
    buildInputs = [ pkgs.sdl3 pkgs.freetype rmlui ];
    dontConfigure = true;

    buildPhase = ''
      runHook preBuild
      $CXX -std=c++17 -DRMLUI_STATIC_LIB -O2 -fPIC -I$src -I${rmlui}/include $(pkg-config --cflags sdl3) \
        -c $src/zigcraft_rmlui.cpp -o zigcraft_rmlui.o
      ar rcs libzigcraft_rmlui_bridge.a zigcraft_rmlui.o
      runHook postBuild
    '';

    installPhase = ''
      runHook preInstall
      mkdir -p $out/include/zigcraft $out/lib/pkgconfig
      cp $src/zigcraft_rmlui.h $out/include/zigcraft/
      cp libzigcraft_rmlui_bridge.a $out/lib/
      cat > $out/lib/pkgconfig/zigcraft-rmlui-bridge.pc <<EOF
      prefix=$out
      libdir=$out/lib
      includedir=$out/include

      Name: Craftination RmlUi bridge
      Description: C ABI bridge for RmlUi 6.2 Core and SDL3
      Version: 6.2
      Requires: sdl3 freetype2
      Libs: -L$out/lib -lzigcraft_rmlui_bridge -L${rmlui}/lib -lrmlui -L${pkgs.llvmPackages.libcxx}/lib -lc++ -lc++abi
      Cflags: -I$out/include
      EOF
      runHook postInstall
    '';
  };

  # This version defaults to cloning dependencies during configuration.
  # nixpkgs supplies every input, including the matching SPIR-V libraries.
  validationLayers = pkgs.vulkan-validation-layers.overrideAttrs (old: {
    cmakeFlags = (old.cmakeFlags or []) ++ [ "-DUPDATE_DEPS=OFF" ];
  });

  # A private headless compositor has no keyboard seat for GTK. Keep
  # libdecor's Cairo plugin isolated from normal interactive windows.
  headlessDecor = pkgs.runCommand "craftination-headless-decor" { } ''
    mkdir -p $out
    ln -s ${pkgs.libdecor}/lib/libdecor/plugins-1/libdecor-cairo.so $out/
  '';

  # Host Mesa can require a newer glibc than the game's. Expose matching
  # hardware ICDs through XDG discovery without adding a CPU fallback.
  mesaHardware = pkgs.runCommand "craftination-mesa-hardware" { } ''
    mkdir -p "$out/share/vulkan/icd.d"
    for manifest in ${pkgs.mesa}/share/vulkan/icd.d/*.json; do
      case "$manifest" in */lvp_icd*.json) continue ;; esac
      ln -s "$manifest" "$out/share/vulkan/icd.d/"
    done
  '';

  graphics = {
    craftination.addMesaHardware = false;
    packages = lib.optionals pkgs.stdenv.isLinux [
      pkgs.mesa
      pkgs.weston
      pkgs.vulkan-tools
      validationLayers
    ];
    env = lib.optionalAttrs pkgs.stdenv.isLinux {
      ZIGCRAFT_HEADLESS_DECOR = "${headlessDecor}";
      VK_ADD_LAYER_PATH = "${validationLayers}/share/vulkan/explicit_layer.d";
      ZIGCRAFT_LAVAPIPE_ICD = "${pkgs.mesa}/share/vulkan/icd.d/lvp_icd.${pkgs.stdenv.hostPlatform.parsed.cpu.name}.json";
    };
  };

  runtime = lib.makeLibraryPath [
    pkgs.sdl3
    pkgs.vulkan-loader
    pkgs.stdenv.cc.cc.lib
    pkgs.freetype
  ];
in
{
  imports = [
    {
      options.craftination.addMesaHardware = lib.mkOption {
        type = lib.types.bool;
        default = true;
        description = "Expose pinned Mesa hardware drivers for plain Linux game launches.";
      };
    }
  ];

  # rust-toolchain.toml pins rustc, rustfmt, Clippy and rust-analyzer.
  # RmlUi is linked only by Cargo builds enabling the rmlui feature.
  packages = [
    pkgs.rustup
    pkgs.pkg-config
    pkgs.coreutils
    pkgs.shellcheck
    pkgs.glslang
    pkgs.spirv-tools
    pkgs.sdl3
    pkgs.vulkan-loader
    pkgs.vulkan-headers
    pkgs.freetype
    rmluiBridge
    rmlui
  ] ++ lib.optionals pkgs.stdenv.isLinux [ pkgs.patchelf pkgs.sccache ]
    ++ lib.optional (pkgs.stdenv.isLinux && config.craftination.addMesaHardware) mesaHardware;

  env = lib.optionalAttrs pkgs.stdenv.isLinux {
    # Vulkan opens its loader at runtime, including for offscreen tests.
    LD_LIBRARY_PATH = runtime;
    # Avoid linking the host libm with a different Nix loader version.
    RUSTFLAGS = "-Lnative=${pkgs.glibc}/lib";
  };

  tasks."craftination:build".exec = ''
    set -euo pipefail
    cargo build --locked --release -p craftination
  '';

  enterShell = ''
    echo "Craftination • $(rustc --version) • SDL $(pkg-config --modversion sdl3)"
  '';

  profiles = {
    default.module = graphics;
    unit.module = { craftination.addMesaHardware = false; };
    coverage.module = {
      craftination.addMesaHardware = false;
      packages = [ pkgs.cargo-llvm-cov ];
    };
    graphics.module = graphics;
  };
}

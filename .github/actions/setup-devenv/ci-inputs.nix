{ nixpkgs }:
let
  pkgs = import nixpkgs { config = {}; overlays = []; };
  shell = import ../../../devenv.nix {
    inherit pkgs;
    inherit (pkgs) lib;
    # CI uses the named profiles; graphics already includes full Mesa.
    config.craftination.addMesaHardware = false;
  };
in
shell.packages ++ shell.profiles.graphics.module.packages ++ shell.profiles.coverage.module.packages

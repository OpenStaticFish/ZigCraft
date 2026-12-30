{ nixpkgs }:
let
  pkgs = import nixpkgs { config = {}; overlays = []; };
  shell = import ../../../devenv.nix { inherit pkgs; inherit (pkgs) lib; };
in
shell.packages ++ shell.profiles.graphics.module.packages ++ shell.profiles.coverage.module.packages

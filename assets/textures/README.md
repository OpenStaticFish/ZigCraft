# Texture Assets

The textures in `default/` are development placeholders used for local visual testing while the engine, atlas, and resource-pack systems are evolving.

Some placeholder textures are imported from external Minecraft-compatible resource packs, including Classic Faithful 64x Jappa. They are not final Craftination art, and this project does not claim ownership of third-party texture assets.

The six 64×64 foliage tiles (`leaves.png` and the spruce, birch, acacia,
jungle and mangrove `_leaves.png` variants) are original Craftination art
for #1053, under the repository's MIT license. They were drawn procedurally
from overlapping tapered blades and stems on a wrapping grid, with separate
branch spacing, blade shapes and highlights for each species. No pixels from
the previous placeholders were used. The diffuse maps were processed at
native size with `cargo xtask assets process <source-pack> 64`.

Before public release or redistribution, replace placeholder textures with original assets or assets with license terms that are explicitly compatible with the project.

When adding or replacing textures:
- Keep source attribution and license information with the asset pack.
- Prefer stable project-facing filenames in `default/` so block mappings do not need one-off code changes.
- Preview high-resolution PBR conversions with `cargo xtask assets process <pack> 512 --dry-run`. Omit `--dry-run` to write PNG files, then run `cargo xtask assets check --all --include-untracked`.

#!/usr/bin/env bash

set -euo pipefail

source scripts/github_actions_common.sh

input_module="${INPUT_MODULE:-}"
modules=(
    "engine/graphics"
    "engine/core"
    "engine/math"
    "engine/input"
    "engine/ui"
    "engine/atmosphere"
    "engine/audio"
    "engine/ecs"
    "engine/physics"
    "world"
    "world/meshing"
    "world/worldgen"
    "game"
    "world/persistence"
    "tooling"
)

if [[ -n "$input_module" ]]; then
    selected="$input_module"
else
    day=$((10#$(date +%j)))
    index=$((day % ${#modules[@]}))
    selected="${modules[$index]}"
    printf 'Scheduled run: day=%s index=%s -> %s\n' "$day" "$index" "$selected"
fi

case "$selected" in
    engine/graphics)    path="crates/render-api/src crates/renderer/src crates/vulkan/src crates/shaders/src" ;;
    engine/core)        path="crates/world/src/jobs.rs crates/platform/src/diagnostics.rs apps/craftination/src" ;;
    engine/math)        path="crates/renderer/src/camera.rs crates/voxel/src" ;;
    engine/input)       path="crates/platform/src/input.rs crates/client/src/bindings.rs" ;;
    engine/ui)          path="crates/client/src crates/rmlui/src" ;;
    engine/atmosphere)  path="crates/environment/src" ;;
    engine/audio)       path="crates/platform/src/audio.rs" ;;
    engine/ecs)         path="crates/game/src/actors.rs crates/game/src/actors" ;;
    engine/physics)     path="crates/game/src/player.rs crates/voxel/src" ;;
    world)              path="crates/voxel/src crates/world/src" ;;
    world/meshing)      path="crates/meshing/src" ;;
    world/worldgen)     path="crates/worldgen/src" ;;
    world/persistence)  path="crates/world-store/src" ;;
    game)               path="crates/game/src crates/client/src apps/craftination/src" ;;
    tooling)            path="tools/xtask/src tools/benchmark/src" ;;
    *) echo "Unknown audit module" >&2; exit 1 ;;
esac

for source_path in $path; do
    [[ -e "$source_path" ]]
done
write_output module "$selected"
write_output scan_paths "$path"

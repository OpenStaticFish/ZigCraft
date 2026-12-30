#!/usr/bin/env bash

set -euo pipefail

source scripts/github_actions_common.sh

input_module="${INPUT_MODULE:-}"
base_branch="${BASE_BRANCH:-dev}"

graphics_modules=(
    "graphics/vulkan-device"
    "graphics/vulkan-resources"
    "graphics/vulkan-pipelines"
    "graphics/vulkan-swapchain"
    "graphics/vulkan-frame"
    "graphics/rhi-types"
    "graphics/shadows"
    "graphics/post-process"
)

other_modules=(
    "engine/core"
    "engine/math"
    "engine/input"
    "engine/atmosphere"
    "engine/audio"
    "world"
    "world/meshing"
    "world/persistence"
    "world/lighting"
    "world/worldgen"
    "engine/ecs"
    "game"
)

if [[ -n "$input_module" ]]; then
    selected="$input_module"
else
    graphics_count=${#graphics_modules[@]}
    other_count=${#other_modules[@]}
    slot=$(($(date +%s) / 28800))
    parity=$((slot % 2))

    if [[ "$parity" -eq 0 ]]; then
        index=$((slot / 2 % graphics_count))
        selected="${graphics_modules[$index]}"
        printf 'Graphics slot: parity=%s index=%s -> %s\n' "$parity" "$index" "$selected"
    else
        index=$((slot / 2 % other_count))
        selected="${other_modules[$index]}"
        printf 'Other slot: parity=%s index=%s -> %s\n' "$parity" "$index" "$selected"
    fi
fi

branch_name="test/$(printf '%s' "$selected" | tr '/' '-')"

# Each proposal belongs to one Cargo package. Keep the public dispatch names
# stable while selecting the files and test directory from the Rust tree.
case "$selected" in
    graphics/vulkan-device)     crate=vulkan; files="device.rs diagnostics.rs" ;;
    graphics/vulkan-resources)  crate=vulkan; files="memory.rs resources.rs targets.rs" ;;
    graphics/vulkan-pipelines)  crate=vulkan; files="pipeline.rs record/draws.rs" ;;
    graphics/vulkan-swapchain)  crate=vulkan; files="swapchain.rs" ;;
    graphics/vulkan-frame)      crate=vulkan; files="frame.rs record.rs profile.rs" ;;
    graphics/rhi-types)         crate=render-api; files="lib.rs" ;;
    graphics/shadows)           crate=renderer; files="camera.rs camera/probe.rs" ;;
    graphics/post-process)      crate=renderer; files="resolution.rs lib.rs" ;;
    engine/core)                crate=world; files="jobs.rs stream.rs" ;;
    engine/math)                crate=renderer; files="camera.rs" ;;
    engine/input)               crate=platform; files="input.rs" ;;
    engine/atmosphere)          crate=environment; files="atmosphere.rs clouds.rs weather.rs clock.rs" ;;
    engine/audio)               crate=platform; files="audio.rs" ;;
    engine/ecs)                 crate=game; files="actors.rs actors/snapshot.rs" ;;
    world)                      crate=voxel; files="lib.rs block.rs" ;;
    world/meshing)              crate=meshing; files="lib.rs" ;;
    world/worldgen)             crate=worldgen; files="lib.rs overworld/terrain.rs overworld/biome.rs" ;;
    world/persistence)          crate=world-store; files="codec.rs region.rs catalog.rs" ;;
    world/lighting)             crate=world; files="lighting.rs lpv.rs" ;;
    game)                       crate=game; files="lib.rs player.rs inventory.rs" ;;
    *) echo "Unknown test-writer module" >&2; exit 1 ;;
esac

root="crates/$crate"
scan_paths=()
for file in $files; do
    [[ -f "$root/src/$file" ]]
    scan_paths+=("$root/src/$file")
done
write_output crate "$crate"
write_output test_root "$root/tests"
write_output module "$selected"
write_output branch "$branch_name"
write_output base_branch "$base_branch"
write_output scan_paths "${scan_paths[*]}"

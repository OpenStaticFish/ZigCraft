---
name: headless-screenshot
description: Capture offscreen PNG screenshots, inspect menus or terrain and compare lighting channels in Craftination.
---

## Capture

Use the graphics devenv shell with an outer timeout. The capture tool creates temporary game data and forces `--skip-present`. Keep images under `screenshots/` or the user's chosen output. Use the same seed, world, settings, driver, camera and frame for comparisons.

```sh
timeout 600s devenv shell --profile graphics -- cargo xtask capture --validation --output screenshots/world.png -- --auto-world normal --seed 12345 --preset medium --settle --screenshot-frame 60
timeout 600s devenv shell --profile graphics -- cargo xtask capture --validation --output screenshots/water.png -- --scene water --debug-shader 0 --screenshot-frame 60
timeout 1800s devenv shell --profile graphics -- cargo xtask capture --matrix lighting --output screenshots/current --validation
```

Arguments after the separate `--` go to the game. Omit world selection to capture the home screen. Use `--no-hud` to hide the hand and overlays. To compare a full matrix add `--reference screenshots/reference` before the game arguments.

## Verify

Inspect the image, including dimensions, geometry, camera, textures, lighting and UI. Confirm the process exited successfully and the file came from this run. For two images, use the following display-independent command.

```sh
devenv shell --profile unit -- cargo xtask diff screenshots/before.png screenshots/after.png --image screenshots/difference.png
```

The matrix emits per-channel errors and difference images when a reference is supplied. Keep standard and reference projection captures separate. Include paths, settings, driver and actual discrepancies in the result.

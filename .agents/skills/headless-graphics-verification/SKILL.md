---
name: headless-graphics-verification
description: Verify Craftination Vulkan, shaders, render passes, graphics settings, UI, screenshots, swapchain and offscreen work.
---

## Local checks

Use devenv and bound every launch with a timeout. Keep all tests off the user's desktop. Offscreen tests need a Vulkan device. The presentation test launches and tears down its own private Weston compositor.

```sh
devenv shell --profile unit -- cargo xtask check --all-features
devenv shell --profile unit -- cargo xtask shaders check
devenv shell --profile graphics -- cargo build --locked --release
timeout 1200s devenv shell --profile graphics -- cargo xtask graphics all --rmlui --output screenshots/hardware
timeout 1200s devenv shell --profile graphics -- bash -c 'VK_DRIVER_FILES="$ZIGCRAFT_LAVAPIPE_ICD" LP_NUM_THREADS=6 cargo xtask graphics all --rmlui --output screenshots/software'
```

The graphics shell supplies validation layers. Check the game device log and the validation summary. Pin `VK_DRIVER_FILES` to a specific hardware ICD when comparing devices or timing runs. A clean Weston exit alone does not verify its client.

## Focused verification

- `graphics smoke` captures each generator. `graphics robustness` probes the device feature.
- `graphics integration` includes Vulkan readback, shader and lifecycle checks, the two-process saved edit, dynamic actors and scripted wind changes. Select `graphics actors` or `graphics weather` to run one recording.
- `graphics ui --rmlui` runs the menu, keyboard and inspector recordings. `graphics dpi --rmlui` repeats the menu recordings at 1080p and 1440p with scaled pointer positions.
- `graphics presentation` tests the real SDL surface, swapchain, resize and a short game launch. Use `--compositor pixman` for software rasterization.
- For edited GLSL, run `cargo xtask shaders check`. Review unexpected changes before running `cargo xtask shaders update`. Shader compilation and reflection use Cargo's build output.
- Use the screenshot skill for channel comparisons and the benchmark skill for timing checks. Run timing comparisons sequentially without competing builds.

Report suite counts, device, validation errors, capture paths, timeouts, skips and untested paths. Check the child process status in every case.

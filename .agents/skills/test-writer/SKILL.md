---
name: test-writer
description: Write focused Rust tests for Craftination game rules, engine contracts, rendering preparation, persistence and local tooling.
---

## Choose an observable behavior

Read the owning crate and its existing tests first. Exercise the actual function, transition, failure, serialization, layout or render command. A regression in that behavior must fail the test. Avoid copied production branches, unexecuted helpers, self-equality and assertions about setup alone.

Use a small group of focused tests. Check a positive case, the important boundary and a failure path when relevant. Keep unit tests with private helpers in a `#[cfg(test)]` module. Put public workflows in `tests/*.rs` under the owning crate. Cargo discovers these files automatically. No central registration is required.

## Test fixtures

- Use fixed seeds, explicit ticks and in-memory inputs. Allocate temporary save and configuration directories with `tempfile`. Never modify the user's library.
- Test voxel boundaries on both sides of zero and across chunk or region seams. Exercise canceled work, stale mesh generations, out-of-order acknowledgements and retained dirty snapshots.
- Test the simulation via `zc_game::Terrain` and recorded input. Environment sampling and cloud geometry can run without SDL.
- For CPU rendering tests, pass `zc_renderer::recording::Recorder` into `Renderer::new`. Test real camera math, resource lifetime, failed uploads or pass ordering. Check shared layouts with `size_of::<T>()` and `offset_of!`.
- Keep tests that actually use Vulkan or a display in the opt-in suites under `crates/vulkan/tests`. Never pass fake handles to native functions. Use the headless graphics verification skill to run those suites.
- For a test-only request, keep changes in the tests. Preserve the user's branch and publication instructions.

## Verify locally

Run a specific newly added test by name. Check the output for a nonzero test count, then run the broad local checks.

```sh
devenv shell --profile unit -- cargo test --locked -p zc-world dirty_data_survives_writer_errors_and_retries
devenv shell --profile unit -- cargo fmt --all -- --check
devenv shell --profile unit -- cargo xtask check --all-features
```

Use `cargo xtask check --cpu-only` for the pure CPU subset and `cargo xtask fuzz` for the bounded fuzz corpus. For GPU, presentation or runtime changes, also run the appropriate bounded graphics suite in the graphics shell. Report the tests run, concrete findings and any skipped coverage.

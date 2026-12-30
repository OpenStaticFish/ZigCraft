# Vulkan shaders

Edit the GLSL in [vulkan](vulkan/). The build script in
[zc-shaders](../../crates/shaders/build.rs) discovers the vertex, fragment
and compute entry points, compiles and validates SPIR-V and embeds the
modules in the Rust build. Compiled files live under Cargo's `OUT_DIR`.
A clean checkout needs `glslangValidator` and `spirv-val` from the
development shell.

```sh
cargo xtask shaders check
cargo test --locked -p zc-shaders -p zc-render-api
cargo xtask graphics integration
```

For an intentional size change, inspect the new module, run
`cargo xtask shaders update` and review the diff in
[the size budget](../../docs/shaders/spirv-sizes.json). Recheck the budget
and the [lighting scenes](../../docs/lighting-phase0-baselines.md) before
accepting a change.

Keep every binding, struct offset, vertex attribute and push constant in
sync with `zc-render-api` and `zc-vulkan`. The four-cascade shadow uniform
uses binding 2 and occupies 352 bytes. Shared layouts are checked against
the compiled modules. Identical shader bindings can see different data in
terrain and water passes. Allocate separate immutable descriptor sets when
a recorded draw needs a different resource.

See [rendering a frame](../../crates/renderer/README.md) and
[lighting architecture](../../docs/lighting-architecture.md).

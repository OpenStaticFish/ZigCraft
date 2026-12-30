# Rendering a frame

The client extracts an immutable `Frame` from the current game state. It supplies
the camera, sky and lighting samples, draws, screen-space triangles and quality
settings. Weather and cloud simulation stay in the environment crate. The
renderer has no world or session reference.

| Crate | Responsibility |
| --- | --- |
| `zc-render-api` | Safe frame and backend contracts, resource names, shader-facing layouts and pass dependencies |
| `zc-renderer` | Mesh bounds, camera-relative transforms, visibility, light cascades, temporal history and render scale |
| `zc-vulkan` | Device resources, pipeline cache, command recording, synchronization, presentation and readback |

For CPU tests, supply `recording::Recorder` to `Renderer::new`. For real frames,
construct `Vulkan` with the SDL window or use `skip_present` for an offscreen
device. The renderer and all device resources stay on the render thread.

## Device requirements

The loader and driver can expose Vulkan 1.0 or newer. The engine needs one
graphics queue with compute support, renderable HDR color and D32 depth
attachments, and support for the selected texture sizes and formats. A
window also needs swapchain and presentation support on that queue. LPV
lighting uses six storage images per compute stage.

The backend uses dynamic rendering and synchronization2 on Vulkan 1.3 when
both features are available. Otherwise it uses core render passes, barriers
and framebuffers. Both paths use the same frame graph, SPIR-V, clear values,
attachment lifetimes and readback. [Render pass compatibility](https://docs.vulkan.org/spec/latest/chapters/renderpass.html#renderpass-compatibility)
allows the pipeline to share format and sample descriptions across different
load and store operations. The device caches passes, and each set of render
targets owns the framebuffers for its specific views.

To exercise the 1.0 path locally on a newer driver, use
`ZIGCRAFT_VULKAN_COMPAT=1`. Check the initialization log for
`api_minor=0 dynamic_rendering=false`. This also disables optional queries
that need Vulkan 1.1. Device-specific extensions and limits still depend
on the installed driver.

## Frame lifetime

1. Upload immutable meshes and register textures before rendering. Each upload
   returns a fresh mesh generation. When replacing a mesh, upload first, update
   the scene handle and then remove the old generation. Failed uploads leave
   existing draws usable.
2. `Renderer::render` fits the light volumes and prepares separate draw lists
   for the camera, reflection and four shadow cascades. The backend borrows
   these lists until submit returns. Water is sorted back to front. A caster
   can lie outside the camera frustum.
3. The Vulkan backend resolves each generation to a vertex page and checks
   the pass schedule before recording. Transfers and rendering use the same
   queue family. An indirect command's first instance selects the original
   draw's model matrix even when commands are grouped by page.
4. Each of two frame slots owns its command pool, descriptors, staging buffers,
   timestamps and fence. A slot resets only after its fence signals. Descriptor
   sets are immutable for a submission. A replaced texture or removed vertex
   range stays alive through its last possible use.
5. The output is composed at display resolution. The windowed path acquires a
   swapchain image late and chains its first layout transition to the acquire
   semaphore at the transfer stage. Completion semaphores belong to swapchain
   images. Native-resolution UI and capture retain their dimensions when the
   scene resolution changes.
6. The returned frame number identifies the accepted submission. A skipped
   frame leaves camera history alone. GPU results arrive later with their own
   submission numbers. Call `collect_pending_timings` once at the end of a
   benchmark to collect the last slots. Total GPU time includes setup and
   presentation copies. Named pass intervals exclude initial uploads.

For opt-in diagnostics, read `Renderer::camera_draw_indices` immediately
after a rendered frame. It borrows the CPU list for that frame. The client
maps mesh generations to streaming targets and reports the
[visibility breakdown](../../docs/commands.md#environment-compatibility).
This list cannot establish whether a fragment survived depth testing.

The backend discards speculative layouts after a recoverable recording failure
and retries pending uploads on the next frame. A logical device that returns
`RenderError::DeviceLost` is terminal. When supported, `VK_EXT_device_fault`
provides a single bounded diagnostic. The owner must recreate the renderer
and upload its resources again.

## Coordinates, lighting and color

- The camera looks down local −Z. Reverse-Z clears depth to zero. Terrain and
  water vertices use a world-space model with camera translation removed once.
  The hand uses camera space and a fresh depth clear.
- `ProjectionMode::Standard` fits the actual camera frustum and snaps cascades
  in light space. It reconstructs water depth from the camera's near and far
  planes and rotates world normals into view space for ambient occlusion.
  `ProjectionMode::Reference` is for archived comparisons. It preserves the
  previous cofactor transform, column margins, reflection inputs and SSAO
  convention. Both paths use the same safe resource ownership.
- `csm_split_lambda` blends uniform and logarithmic splits. `csm_overlap`
  adjusts receiver overlap. `csm_max_caster_reach` extends projection depth.
  `shadow_caster_distance` controls the separate search for geometry.
- Use `lpv_origin` for the CPU light and occupancy extraction. Occupancy uses
  `x + size * (y + size * z)`. A volume update can be reused until its interval
  expires. A changed grid origin or light count forces an earlier update.
- The scene is linear HDR. Use `UiVertex::linear_rgba` for straight-alpha
  sRGB vertex colors. The windowed target encodes sRGB in hardware. Offscreen
  captures use linear RGBA8 and one software conversion for the archived
  capture convention. `Capture` always returns top-left sRGB RGBA8.
- The geometry prepass provides normals, velocity and sampled scene depth.
  Disabling it suspends SSAO and temporal antialiasing. Adaptive resolution
  replaces scaled scene targets and preserves fixed display, shadow and light
  volume resources. Temporal history resets when its size becomes invalid.

## GPU memory and frame pacing

One graphics queue shares a single four-layer D32 shadow image between frame
slots. At 4096 × 4096 each layer needs 64 MiB before driver overhead. One
barrier prepares the array for four ordered clears and draws into disjoint
layers. A second barrier publishes the complete array for sampling. Keep
these passes consecutive when editing the graph.

The scene and reflection depth attachments are disposable after their render
scopes. Geometry depth stays available to water and SSAO. Normals and velocity
are stored only when SSAO and TAA respectively need them. The multisample
color attachment is disposable after resolving to the sampled HDR image.
Final color survives composition, UI, presentation and optional readback.

Mesh slices become reusable after their last fence. Completely free pages
remain available for 120 submitted frames, then release their allocations
without moving other pages. A contiguous mesh that would exceed the budget
can reclaim empty pages sooner. Slot scratch buffers and the CPU mesh upload
stream release capacities of at least 1 MiB after 120 frames at or below
quarter utilization. Upload and readback buffers prefer coherent system
memory when the device offers it.

Set `ZIGCRAFT_GPU_DIAGNOSTICS=1` with INFO logging for a diagnostic run.
The Vulkan backend logs the first completed submission, then windows of 120
retirements and any partial window at idle or shutdown. Leave the variable
unset for timed comparisons. In each `Vulkan retirement` record,

- `waited_frame` identifies the submission with the longest host fence wait.
  `wait_ms`, `gpu_ms`, `gap_ms` and `upload_mib` describe that submission.
  `submit_to_retire_ms` includes time before the host checked the fence.
- `gap_ms` measures the interval from the preceding GPU end timestamp to this
  submission's first GPU timestamp. Overlap counts as zero. This interval
  can include CPU submission gaps or device scheduling delays. The GPU
  duration and gap are omitted when timestamps are unavailable.
- `max_gap_ms` and `max_upload_mib` are independent peaks over the window.
  `app_local_mib` and `app_nonlocal_mib` count Vulkan memory allocations
  on each heap class at report time. Images, live and reserved meshes, and
  scratch fields are breakdowns of those totals.
- Drivers advertising `VK_EXT_memory_budget` provide additional
  `Vulkan memory budget` records for each heap. These are driver estimates
  of process usage and budget. The budget may change as other processes
  allocate memory. A gap alone cannot establish a residency problem.

## Extending the engine

Declare a pass and its inputs and outputs in `zc-render-api::graph`. Supply a
neutral initialized resource for any optional producer. Extend the Vulkan
program's binding signature and the appropriate draw, effect or compute
recorder. Keep CPU sizes and offsets checked against the GLSL interface.
Add a recording test for scheduling and a small GPU test that checks the
specific pixel, depth or buffer behavior independently of game assets.

The production mesher runs on the CPU. The separate compute meshing and
reverse-Z pyramid probes exercise seam handling, overflow and conservative
visibility without changing normal rendering. GPU frustum culling for
indirect opaque commands is independent of those probes.

## Local checks

Run these from the workspace root. The graphics runs need a Vulkan driver and
Khronos validation layers. The presentation suite uses a private Weston
compositor. Choose GL for a hardware driver and pixman for Lavapipe.

```sh
timeout 180s devenv shell --profile graphics -- cargo test -p zc-render-api -p zc-renderer -p zc-vulkan
timeout 180s devenv shell --profile graphics -- env VK_LAYER_VALIDATE_SYNC=1 cargo test -p zc-vulkan --test render -- --ignored --test-threads=1
timeout 600s devenv shell --profile graphics -- env VK_LAYER_VALIDATE_SYNC=1 cargo xtask graphics presentation
```

Craftination is a Rust 2024 workspace with Vulkan, SDL3 and fixed-step simulation.
Check linked issue requirements and revisit earlier findings against the current
diff. Acknowledge fixes without counting them again. Cite current file and line
evidence for unresolved issues.

- Check Vulkan and SDL thread ownership, unsafe lifetimes, queue transfers,
  immutable per-stream descriptors, fence retirement and partial failure cleanup.
- Compare zc-render-api, zc-renderer, zc-vulkan and GLSL layouts, offsets,
  vertex formats and all four shadow cascades.
- Check worker cancellation, immutable snapshots and stale revisions after edits,
  eviction or reload. Flag unbounded queues and synchronous frame stalls.
- Check negative coordinates through BlockPos and ChunkPos, generator identity,
  old saves, writer retries and flushes when switching worlds.
- Trace weather, camera interpolation and input across multiple ticks, pause
  and focus changes.
- Verify Cargo discovers new tests and that they exercise real public behavior.
  Repeated fixture assertions and fake device handles offer limited evidence.
  Distinguish observed checks from suggested formatting, all-feature, shader
  and bounded graphics tests.

Keep medium and low findings as actionable follow-ups. Only unresolved critical
and high findings block a completed review. Confidence and recommendations are
advisory. Never raise severity to enforce an optional change.

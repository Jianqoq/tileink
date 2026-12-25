---
sidebar_position: 5
title: Debugging and profiling
---

# Debugging and profiling

## Sampling GPU time at intervals

An interactive app can request timestamps on selected frames. Clone the presentation
context before creating scene renderers and textures.

```rust
let mut scene = display_context.clone();
let clock = scene.gpu_timing_control()?;
let renderer = tileink::scene3d::Renderer3D::new(&scene);
clock.set_enabled(sample_this_frame);
```

Switch the clock before submitting each frame. Resources created from the scene handle
inherit this control. The original display context keeps its own policy. Track the flag
with each queued frame and call `wait_with_gpu_time()` for the sampled submissions.
This requires `gpu_timestamps`. Internal clocks and explicit per-command profiling
remain independent. Use interval sampling for monitoring. Measure every frame in
the benchmark window when reporting P95 and worst-frame times.

## Inspect a frame

```rust
renderer.set_profile_capacity(120);
renderer.set_scroll_reuse(true);
renderer.render_retained(&scene)?.wait()?;
if let Some(frame) = renderer.frame_profiles().back() {
    println!("{:?} / {} tiles", frame.cpu_time(), frame.stats.dirty_tiles);
}
```

Run `cargo run --release --example frame_inspector -- report.html` in the repository.
Open the local file and select a frame to inspect timings, GPU uploads and copied pixels.
The example compares scalar and batched chart recording and alternates conventional
and scroll-aware frames. Wall time includes waiting for completion and excludes
presentation. Applications can read samples without inserting waits. Set
`TILEINK_NATIVE_GPU` to a physical adapter ID for repeatable device selection.

Scroll reuse snapshots overlapping pixels in a temporary texture and uploads only
draws crossing the exposed tiles. It requires valid output history and fewer dirty
tiles below the redraw threshold. Compare completed frame times on your own workload.

Use `NativeContextOptions { validation: true, ..Default::default() }` to request API validation. Rendering returns an explicit submission receipt. When CPU pixels are needed, call `render_to_image(...).readback()`.

`incremental_render_stats()` reports redraw reason, dirty tiles, rebuilt chunks/fragments, copied/uploaded bytes, surface reuse, draw batches, and arena usage.

Set `IncrementalRenderConfig::capture_active_tiles` to collect active tile IDs and bounds in the retained statistics. For performance changes, pin the physical device, scene, dimensions and toolchain, measure actual application frame time, and remove temporary measurement code after validation.

`IncrementalRenderConfig` provides `mode`, `full_redraw_ratio`, `capture_active_tiles`
and `retained_texture_budget_bytes`. The redraw ratio accepts finite values in
`(0, 1]`; the native retained texture cache defaults to a 256 MiB budget.

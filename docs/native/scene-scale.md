# Large scenes and per-view budgets

The [scene scale example](../../examples/scene_scale/workload.rs) renders 528 instances from one mesh family. It uses only the 3D API. A single white texel supplies albedo. The material tint, transform and selected level vary independently.

## Build a scene

Create all assets with the same native context. The example below assumes the host has uploaded two indexed meshes and has bounded their geometric deviation in the same units as the vertex positions.

```rust
use tileink::scene3d::*;

let image = context.create_texture(1, 1)?;
image.upload_rgba8(vec![255; 4])?.wait()?;
let mut geometry = LodChain::new(&original);
geometry.push(&simplified, max_deviation)?;
let mut scene = Scene3D::new(&context);
scene.set(42, SceneInstance {
    geometry: &geometry,
    albedo: &image,
    tint: [1.; 4],
    model: glam::Mat4::IDENTITY,
})?;

let size = [1280, 720];
let target = context.create_texture(size[0], size[1])?;
let mut renderer = Renderer3D::new(&context);
let settings = RenderSettings {
    max_error_pixels: 1.0,
    surface_budget: Some(attachment_bytes(size)?),
};
let frame = scene.render(&mut renderer, &target, size, View::default(), settings)?;
let stats = frame.wait()?;
```

Keep geometry and material textures alive while borrowed. Replacing an ID preserves draw order. Smaller IDs draw first. A successful `set` advances the scene revision. A failed update leaves the old instance intact. Removing an unknown ID returns false without advancing the revision. Texture writes and camera changes are independent of this revision. Each nonzero view renders its entire target.

## Choosing detail

Each additional mesh must have fewer triangles and a strictly greater finite error bound relative to the original. Include the cumulative error when generating a level from a previous simplification. The renderer cannot infer this bound from the triangle count. Include silhouette changes, keep UVs and seams consistent, and preserve material boundaries.

Selection uses the camera frustum and projected error. A near-plane crossing retains the original mesh.

Contiguous draws with identical albedo reuse the texture binding. Mesh changes within that run only rebind the vertex and index buffers. This avoids redundant driver calls while preserving draw order and equal-depth behavior. Only selected triangles enter the GPU passes.

## Memory

`attachment_bytes(size)` counts the basic depth and color attachments. A view exceeding `surface_budget` returns an error. Account separately for optional effects, upscaling and renderer caches.

`NativeContext::memory_usage()` samples the driver without waiting. DXGI reports local memory for node zero. Vulkan sums local heaps when `VK_EXT_memory_budget` is available. Metal uses allocated resource size and the recommended working set. These counters have different scopes across drivers. They can include allocations outside Tileink. A missing query returns `None`. A sampled peak may miss transient allocations.

## Reproduce the measurements

```sh
cargo run --release --example scene_scale
cargo run --release --example scene_scale -- --gpu
cargo run --release --example scene_scale -- --stress 16384
cargo test --release --test scene_scale --test viewport_coverage --test viewport -- --test-threads=1
```

For Vulkan, insert `--no-default-features --features vulkan` before the example or test selection. Use `TILEINK_NATIVE_GPU` to pin the adapter and `RAYON_NUM_THREADS=1`. The benchmark alternates render order each frame. It writes `target/scale-full.png` and `target/scale-lod.png` after timing. It checks that each covered pixel in either image has a covered pixel in the other within a 3 × 3 neighborhood.

### Historical Windows results

These figures predate the removal of 3D lighting. The current workload exercises the two views without a shadow budget.

[Measurement record](benchmarks/scene-scale-windows-2026-12-13.json) for an RTX 4090 on Windows 11 with driver 32.0.16.1088. Each run renders 1280 × 720 with eight warm-up frames and 48 samples for each path. Each reported percentile is the median of six within-run percentiles. CPU measures through submission. Wall time includes the driver sample and waits for all passes. GPU is the sum of timestamp intervals from separate runs. First-frame values are in the record. The full path initializes shared pipelines first.

| Backend and path | CPU p50 / p95 (ms) | GPU p50 / p95 (ms) | Wall p50 / p95 (ms) |
| --- | --- | --- | --- |
| DX12 full | 0.669 / 0.834 | 0.908 / 0.922 | 1.220 / 1.420 |
| DX12 selected | 0.661 / 0.868 | 0.317 / 0.321 | 0.776 / 0.990 |
| Vulkan full | 0.193 / 0.268 | 0.895 / 0.916 | 1.032 / 1.171 |
| Vulkan selected | 0.188 / 0.247 | 0.319 / 0.324 | 0.467 / 0.601 |

The selected path reduced median time through completion by 36% on DX12 and 55% on Vulkan. DX12 CPU p95 increased by 0.034 ms. The measured wall p95 still improved on both backends. These are serial frame latency measurements with a wait after each view. A pipelined host may see different throughput.

The last view reduced 4,866,048 triangles to 729,792 before raster pass multiplication. It culled 143 instances and simplified 357. Both backends had 622 changed coverage pixels, all within the one-pixel neighborhood. The full-detail image on each backend matched its corresponding pre-binding-optimization PNG byte for byte.

The endurance run uses four sizes, including portrait and odd dimensions, with two independent cameras on one queue. Each backend completed 16,384 cycles, including 1,130 suspended views and 15,822 shadow fallbacks. Both resumed views matched fresh renders exactly. Sampled device usage peaked at 21,368,832 bytes on DX12 and 14,790,656 on Vulkan. Four checkpoints per backend are in the record. This exercise covers repeated resource replacement and recovery over a fixed workload. It cannot establish a bound on arbitrary driver caches.

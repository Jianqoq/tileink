# Large scenes and per-view budgets

The [scene scale example](../../examples/scene_scale/workload.rs) renders 528 instances from one mesh family. It uses only the 3D API. A single white texel supplies albedo and constant environment radiance. The material tint, transform and selected level vary independently.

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
    model: Mat4::IDENTITY,
    material: Material::new(&image),
})?;

let size = [1280, 720];
let target = context.create_texture(size[0], size[1])?;
let mut renderer = Renderer3D::new(&context);
let settings = RenderSettings {
    max_error_pixels: 1.0,
    surface_budget: Some(attachment_bytes(size, false)?),
    allow_shadow_fallback: true,
};
let light = Lighting {
    shadow: Some(ShadowMap { center: Vec3::ZERO, radius: 5.0, bias: 0.001 }),
    ..Lighting::new(&image)
};
let frame = scene.render(&mut renderer, &target, size, View::default(), light, settings)?;
let stats = frame.wait()?;
assert!(!stats.shadows);
```

Keep geometry, material textures and the environment alive while borrowed. Replacing an ID preserves draw order. Smaller IDs draw first. A successful `set` advances the scene revision. A failed update leaves the old instance intact. Removing an unknown ID returns false without advancing the revision. Texture writes and camera changes are independent of this revision. Each nonzero view renders its entire target.

## Choosing detail

Each additional mesh must have fewer triangles and a strictly greater finite error bound relative to the original. Include the cumulative error when generating a level from a previous simplification. The renderer cannot infer this bound from the triangle count. Include silhouette changes, keep UVs and seams consistent, and preserve material boundaries.

Selection runs on the CPU. It tests the union of all indexed vertex bounds against homogeneous clip planes. A visible object can be outside the light volume, and a shadow caster can be outside the camera. Either view retains the object. For a visible box, a bound on the perspective divide converts geometric displacement to pixels. The stricter projection wins. A near-plane crossing keeps the original mesh. Zero error disables simplification. The position bound does not constrain color differences from normals, highlights or alpha tests.

Contiguous draws with identical albedo reuse the texture binding. Mesh changes within that run only rebind the vertex and index buffers. This avoids redundant driver calls while preserving draw order and equal-depth behavior. Only selected triangles enter the GPU passes.

## Memory and degradation

For a view with postprocessing, add `width × height × mode.bytes_per_pixel() + mode.lookup_bytes()` to `attachment_bytes`. The scene budget and `SceneStats::surface_bytes` include this amount. FXAA holds one color texture. SMAA holds color, edges, blending weights and a fixed 60 KiB lookup atlas. TAA holds current and prior color, prior depth and both object maps. The per-draw motion table is separate from attachment storage. Disabling reconstruction releases these textures as outstanding submissions retire.

Use a separate `Renderer3D` and output texture for each active view. The scene and asset references can be shared. A zero width or height pauses submission and keeps previous contents. To give up retained resources, drop the renderer and retire outstanding receipts.

`attachment_bytes` counts D32, three RGBA8 material and depth maps, RGBA16F radiance, an optional RGBA8 shadow map and a private RGBA8 color attachment on DX12 and Vulkan. The budget excludes imported textures, meshes, allocation padding, queued frames and driver caches. It is checked before submitting. Opt in to `allow_shadow_fallback` to omit the shadow pass when the smaller configuration fits. An insufficient budget otherwise returns an error. Inspect `stats.shadows` and `stats.surface_bytes` for the actual choice. A missing graphics queue still requires a host decision such as rendering a 2D placeholder.

`NativeContext::memory_usage()` samples the driver without waiting. DXGI reports local memory for node zero. Vulkan sums local heaps when `VK_EXT_memory_budget` is available. Metal uses allocated resource size and the recommended working set. These counters have different scopes across drivers. They can include allocations outside Tileink. A missing query returns `None`. A sampled peak may miss transient allocations.

## Reproduce the measurements

```sh
cargo run --release --example scene_scale
cargo run --release --example scene_scale -- --gpu
cargo run --release --example scene_scale -- --stress 16384
cargo test --release --test scene_scale --test physical_lighting --test viewport -- --test-threads=1
```

For Vulkan, insert `--no-default-features --features vulkan` before the example or test selection. Use `TILEINK_NATIVE_GPU` to pin the adapter and `RAYON_NUM_THREADS=1`. The benchmark alternates render order each frame. It writes `target/scale-full.png` and `target/scale-lod.png` after timing. It checks that each covered pixel in either image has a covered pixel in the other within a 3 × 3 neighborhood.

### Windows results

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

# Native ray extensions and Blender

Tileink has two extension boundaries. Blender owns the scene, dependency graph, camera and display. The native renderer owns visibility, transport, temporal history, GPU submission and presentation. The [Blender engine](../../scripts/blender/README.md) uses the same renderer as the native examples. It does not load third-party code from a scene.

## Native API

A single filter can opt into `RayPlugin::separates_sunlight()` in addition to sharing the surface targets and opting out of split RGB. The default is false. On eligible 1 SPP frames with a one-plane split atlas, a negative receiver ID in the second optical plane marks resolved sunlight on a rough diffuse sheet. Its yzw channels contain linear RGB already included in combined radiance. The pixel has no dominant optical distance. Subtract this term before reconstruction and integrate it once at the projected sample position during composition. A zero or positive ID retains the original interpretation. See [the wind animation comparison](forest-ptlas-rr.md).

For a single filter, `RayPlugin::needs_split_radiance()` defaults to `true`. Keep the default if the filter reads diffuse or specular RGB. The built-in RR filter opts out. At 1 SPP, eligible Deferred Local views with secondary motion can supply a four-plane atlas. Its rows store the two hit distances in xy, world normal and roughness, diffuse albedo, and F0 with the dominant specular distance. Combined HDR, primary motion and reflected motion remain independent inputs. The frame still reports `split_signals`. NRD, chains with additional consumers, multisample coverage and cache training keep their existing layouts. See [the forest measurements](hybrid-filtered-local.md).

A sole filter that opts out of split RGB can implement `RayPass::surface_targets()`. Allocate three distinct full-resolution, single-layer RGBA16F textures with `pbr::plugins::create_surface_target` on the same device. Retain the textures in the pass and return references in the order given here. They store normalized world normal and roughness, diffuse albedo with zero alpha, and F0 with zero alpha. The default is `None`. Inspect the split atlas height every frame. When it equals the viewport height, lighting has populated the three textures. Read diffuse and specular distances from the atlas xy channels, and the dominant optical distance from w on plane two of the secondary atlas. A positive dominant distance overrides the specular distance. In all other layouts ignore the targets and decode the atlas as usual. Changes to lights or materials can switch layouts without changing the filter session.

The built-in RR pass supplies the targets through either registration route. Direct writes currently require the fixed-level, single-cutout, single-sun and sky variant with secondary motion, one sample and roulette off. Extra effects keep the public atlas. See [the measurements and precision checks](hybrid-rr-surface.md).

For multisample Hybrid, see [primary visibility and denoising](hybrid-coverage.md) for the guide layout, memory cost and remaining limitations. The 1 SPP measurements below do not measure multisample performance.

The source-level [Rust API](../../src/native/scene3d/pbr/plugins.rs) accepts trusted, linked implementations. It has no dynamic Rust ABI. For a built-in filter, use either the existing `RaySettings.filter` or register a filter in a chain, never both.

```rust
use tileink::{NativeError, scene3d::{
    Renderer3D, sampling::scene::RayFilter,
}};

fn configure(renderer: &mut Renderer3D, enabled: bool) -> Result<(), NativeError> {
    if enabled {
        renderer.set_ray_plugins(vec![Box::new(RayFilter::Reblur)])
    } else {
        renderer.set_ray_plugins(Vec::new())
    }
}
```

Register when configuration changes. Replacing a nonempty chain releases view-local state, including filter history. Previously submitted work retains the resources it needs. Empty-to-empty registration preserves the current view. Clear `RaySettings.filter` too when removing a legacy filter.

1. **Plan.** A factory advertises a stable name and stage. The host accepts at most one reconstruction filter first, followed by ordered linear effects. It rejects duplicate registered names and late filters before replacing the view. Motion, jitter, split lighting, cache and direct lighting are resolved before allocation. A filter requests split signals. Compatible Hybrid views can use Deferred with RR, REBLUR or RELAX, including fixed-topology poses and alpha masks. The built-in filters read the split lighting guides directly. Custom factories default to `needs_screen_materials() == true` so that `transport.signals(primary)` can supply its material atlas. Opt out only if no pass needs that atlas. See the [filtered Hybrid measurements](hybrid-filtered.md). RR requests surface and reflection motion by default. Native Hybrid multi-sample frames integrate the pixel footprint around a stable center. Other RR paths retain projection jitter. See the [filter contract](hybrid-coverage.md). A color-only effect does not force guides. Other rendering features can still require motion. `ray_plan()` reports the actual direct-lighting choice after raster visibility has been evaluated.
2. **Create.** Each active factory receives a device and extent. Its session owns private scratch and SDK state. The host provides each stage with a separate full-resolution RGBA32F output. `scratch_bytes_per_pixel` contributes to the view estimate. This estimate excludes opaque SDK allocations. Use device memory telemetry for a process-wide comparison.
3. **Record.** A `RayPass` borrows the latest linear color, original visibility and transport, the filter camera and an output resource in a host batch. Record a complete write and preserve valid-sample alpha. The host checks for a writable output binding. The shader author remains responsible for covering every pixel. The host submits the batch and calls `accepted` only after queue acceptance. The raw signals survive for subsequent passes.
4. **Reset.** A cut, changed view configuration, explicit reset or a failed frame invalidates the relevant history. A partially failed chain resets earlier passes as well. `ray_output()` and `ray_plan()` return no result after a failed frame. Replacing a chain while the GPU is busy is covered by the [two-effect GPU test](../../tests/sampling_query/plugins.rs).
5. **Disabled.** No factories and no legacy filter produce an empty chain. There is no plugin texture, guide, shader dispatch, copy, queue submission or wait. The display stage consumes the original transport output. This is a GPU work guarantee. It does not imply identical wall-clock timings.

A deformation such as a Blender Ocean modifier belongs before visibility. The Blender dependency graph supplies a newly evaluated mesh. The renderer sees its changed geometry and reuses unrelated assets. This avoids a second implementation of Ocean in a post-lighting filter. Game-side ocean simulation and contact queries remain separate from Blender. General simulation plugins, arbitrary Blender shader nodes and an untrusted binary plugin loader are outside this API.

## Validation workload

The baseline was the release build of `b8096159`. The comparison used the executables extracted from the validated Windows x64 Blender ZIP. Both ran on an RTX 4090 with driver 621.47. The watch, atrium, car and lounge came from the same Blender exports. Each native run used Hybrid, Local, 1 SPP, six bounces, roulette off, full motion and native output. The unfiltered path used deferred direct lighting. Both versions ran the same raster visibility, G-buffer resolve, Hybrid lighting and ray display stages.

Each configuration alternated version order. A run used 12 warm-up frames, 240 measured frames for Off or 120 for filter controls, then a fresh renderer replayed identical motion for captures at phases 0, 30, 60 and 90. The reference score uses the matching phase 0 linear RGB against Cycles 512 SPP. Other phases compare the same motion across builds. FPS uses total measured wall time. Frame times and GPU timestamps are in milliseconds. P99 is the nearest rank. A slow frame exceeds 1.5 times its own run's wall median. Peak MiB samples the process's local GPU memory usage after each measured frame. It can miss transient peaks.

[Frame summaries](plugin-benchmark.csv) · [Image hashes, differences and Cycles scores](plugin-quality.csv) · [Additional paired runs](plugin-repeat.csv) · [Blender F12 checks](plugin-blender.csv)

### Plugins off

Cells give before → after. FPS and times are medians across the four scenes. Memory is the maximum across scenes and both versions.

| Height | Backend | FPS | Wall P50 | GPU P50 | Wall P99 | Peak MiB |
|---|---|---:|---:|---:|---:|---:|
| 1080 | DX12 | 188.34 → 188.17 | 5.19 → 5.18 | 4.93 → 4.93 | 6.28 → 6.09 | 438.2 |
| 1080 | Vulkan | 198.32 → 198.71 | 4.94 → 4.95 | 4.72 → 4.72 | 5.82 → 5.75 | 453.9 |
| 1440 | DX12 | 111.21 → 113.51 | 8.98 → 8.67 | 8.72 → 8.43 | 10.05 → 9.62 | 637.6 |
| 1440 | Vulkan | 115.03 → 116.17 | 8.63 → 8.50 | 8.33 → 8.21 | 9.60 → 9.45 | 653.1 |
| 2160 | DX12 | 51.62 → 50.63 | 19.43 → 19.76 | 19.16 → 19.50 | 21.06 → 21.68 | 1073.3 |
| 2160 | Vulkan | 51.54 → 51.21 | 19.42 → 19.93 | 19.11 → 19.62 | 21.00 → 20.78 | 1089.3 |

The median of the 24 paired changes was −0.06% for wall P50, −0.03% for GPU P50 and −0.78% for wall P99. The stage lists and sampled peak memory were identical in every pair. All 96 unfiltered RGB captures matched byte for byte. Two frames before and one after crossed the slow-frame threshold out of 5,760 measured frames per build. This sample is too small to establish a change in rare stalls.

The 4K scene-median FPS fell by 1.9% on DX12 and 0.6% on Vulkan. The largest increase in individual median frame time was 6.41% on the 4K Vulkan car. A separate earlier run had a different timing profile, including +3.6% on the DX12 lounge at 1080p. To check repeatability, these rows include additional interleaved timing runs. Positive values mean slower. Each repeat column uses the median of the three within-pair changes.

| Scene | Height | API | Pairs × frames | Main wall P50 | Repeat wall P50 | Repeat GPU P50 | Repeat wall P99 |
|---|---:|---|---:|---:|---:|---:|---:|
| lounge | 1080 | DX12 | 3 × 480 | +1.16% | +0.89% | +0.30% | +2.35% |
| watch | 1080 | DX12 | 3 × 240 | +4.86% | +3.09% | -2.02% | -10.65% |
| watch | 2160 | Vulkan | 3 × 240 | +4.90% | -0.10% | -0.24% | -1.25% |
| car | 2160 | Vulkan | 3 × 120 | +6.41% | +0.53% | +0.46% | +1.01% |
| atrium | 2160 | Vulkan | 3 × 120 | +3.91% | -0.33% | -0.71% | -0.47% |

The large Vulkan wall-time changes on the watch, car and atrium at 4K did not persist in these repeats. The DX12 1080p watch remained mixed. Wall P50 increased by 3.09% in the median of its three repeats, while GPU P50 decreased by 2.02%. Two wall-time pairs were slower and one was faster. There is no evidence here of new GPU passes. A per-scene CPU or frame-pacing regression cannot be ruled out by this sample.

### Active filter controls

Each pair uses the moving watch at native 1080p, with cold SDK creation outside the measurement interval. The final column counts byte-identical RGB captures out of four.

| Backend | Filter | FPS | Wall P50 | GPU P50 | Wall P99 | Peak MiB | Identical |
|---|---|---:|---:|---:|---:|---:|---:|
| DX12 | REBLUR | 49.19 → 51.38 | 20.35 → 19.42 | 13.35 → 12.66 | 21.53 → 21.25 | 1639.9 | 4 |
| DX12 | RELAX | 51.02 → 51.39 | 19.44 → 19.39 | 12.72 → 12.68 | 21.56 → 21.14 | 1660.6 | 4 |
| DX12 | RR | 48.93 → 49.63 | 20.36 → 20.16 | 13.26 → 13.47 | 21.66 → 21.20 | 1995.9 | 4 |
| Vulkan | REBLUR | 57.42 → 59.38 | 17.34 → 16.77 | 13.26 → 12.72 | 18.71 → 18.04 | 1675.9 | 4 |
| Vulkan | RELAX | 57.34 → 58.63 | 17.38 → 16.92 | 13.17 → 12.73 | 18.91 → 18.33 | 1697.0 | 1 |
| Vulkan | RR | 53.97 → 53.22 | 18.54 → 18.65 | 14.09 → 14.21 | 20.31 → 21.01 | 1999.8 | 4 |

All six active controls had the same measured peak memory before and after. Of 24 RGB comparisons, 21 matched byte for byte. Vulkan RELAX differed at phases 0, 30 and 90 by 4, 3 and 1 pixels, respectively. The maximum frame RMSE between versions was 1.65 × 10⁻⁷ or less. Two additional runs of the unmodified baseline differed by up to 7.65 × 10⁻⁷. This puts the observed difference within the measured repeat variation, without establishing its exact source.

The packaged Vulkan RR run had a 48.86 ms wall frame at index 55, with 13.94 ms of timed GPU work. The baseline DX12 RELAX run had one 29.64 ms wall frame. Three more 120-frame pairs of Vulkan RR gave **before** (0 slow frames, max 20.26 ms) and **after** (0 slow frames, max 19.48 ms). These tests cannot attribute a single long frame to the driver, scheduling or the filter. Explicitly enabling a reconstruction filter is relatively expensive. It also requests split transport signals and changes deferred lighting to integrated lighting. The Off guarantee only covers the disabled configuration.

### Blender checks and image interpretation

Blender 5.3.1 rendered and saved 24 full-frame EXRs through the new engine. The files were reread to verify dimensions, finite values, nonzero energy and opaque alpha. The CSV includes cold render and save time, which covers Blender, worker launch and readback. The earlier build had no Blender engine. The performance comparison therefore uses the same native workload on both sides. Raw viewports were also exercised interactively on both backends with a transform update. The packaged test changes Ocean geometry, switches filters and verifies recovery after invalid input.

The additional atrium comparison at 768 × 432 uses a centered perspective camera and the same Blender color transform. The raw Vulkan render at 64 SPP contains speckle. Comparing to raw 512 SPP and Cycles 512 SPP reveals that some bright pixels change, while continuous highlights on the metal remain. In this single frame, REBLUR and RELAX lose diagonal shadows on the columns. RR retains more of the shadows but softens the ring. These images start without temporal history. They do not establish quality in motion or interchangeability with Cycles. No output clamping, sample reduction, scaling or driver changes were introduced.

## Reproduction

Build the two release versions in separate checkouts, each with `cargo build --release --no-default-features --features dx12 --example reference_trace`, then copy the executable to the appropriate version directory as `dx12.exe`. Repeat with `vulkan` and `vulkan.exe`. The extension build also supplies both executables in `target/blender/tileink/bin`. Use the existing reference library under `artifacts/native-hdri/library`, Python 3 with NumPy 1.22 or later, and unused output directories. Set the SDK environment as documented for Blender.

```powershell
python scripts/blender/benchmark_plugins.py target/baseline target/blender/tileink/bin target/plugin-off
python scripts/blender/benchmark_plugins.py target/baseline target/blender/tileink/bin target/plugin-fx --scenes watch --heights 1080 --frames 120 --filters reblur relax rr
```

Omit the second command's scene and height restrictions for an extended filter study. Use `--timing-only --repeat 3` for additional trials without capture. The tool saves per-frame times and summary CSVs, scores captures before discarding them and fails on any raw image hash difference. For a validation-enabled Vulkan test run, point `VK_LAYER_PATH` at an installed Khronos validation layer before setting `TILEINK_TEST_VALIDATION=1`.

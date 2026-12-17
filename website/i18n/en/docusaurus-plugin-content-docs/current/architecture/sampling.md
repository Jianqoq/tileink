---
title: Independent sampling
---

# Independent sampling

`tileink::scene3d::sampling` manages sample counts, locations, probabilities and weights. Creating a plan requires no GPU dispatch. Ordinary 3D views and Studio keep their unlit output.

## Address a draw

Use a seed, frame, pixel, domain, bounce, dimension and index. Assign independent variables separate dimensions. A scalar is the first coordinate of a two-dimensional draw at the same address. Z++ uses a dedicated construction for three dimensions.

```rust
use tileink::scene3d::sampling::{
    Address, Allocation, Domain, SamplingError, SamplingPlan, Sequence, Sequences,
    distribution::Direction,
};

fn draw() -> Result<Option<[f32; 3]>, SamplingError> {
    let routes = Sequences::default()
        .with(Domain::Camera, Sequence::ZPlusPlus)
        .with(Domain::Reservoir, Sequence::Pcg);
    let plan = SamplingPlan::new(42, routes, Allocation::Fixed(8))?;
    let frame = plan.frame(7);
    let addr = Address::new([310, 120], Domain::ScatterDirection).at(1, 0);
    Ok(frame.sample_2d(addr, 3)
        .and_then(|uv| Direction::Cosine.sample(uv))
        .map(|s| s.value))
}
```

The default is Owen-scrambled Sobol. Choose PCG, spatiotemporal blue noise (STBN) or Z++ independently for each domain. A draw runs only its selected sequence. STBN uses three independent scalar rank masks in a 32-wide tile. Upload the immutable table once with `SamplingDevice::blue_noise` and share it across views on the same device.

## Distributions and weights

| Task | Interface |
| --- | --- |
| Disk, sphere, hemisphere and cosine sampling | `distribution::disk` and `Direction` |
| Discrete choice | `Cdf` uses one coordinate, `AliasTable` uses two for constant-time lookup |
| Two-dimensional weights | `Grid` selects a row and column, `Slices` samples continuous equal-mass rectangles |
| Combine proposals | `Mis` uses balance or power weights in the same measure |
| Stochastic termination | `roulette` returns a survival multiplier or zero |
| Reuse candidates | `Reservoir` stores a representative and weights, `Gate` tests surface compatibility |

Feed `sample_bits` to `Slices::sample` to preserve all 32 bits. Use the actual piecewise-constant area density returned by `pdf` for MIS. Re-evaluate a donor's target at each recipient. Correlated donors, different support or changed occlusion can bias reuse.

## Allocation and history

Fixed counts require no allocation pass. Adaptive counts use 8×8 blocks with a minimum, integer target average, maximum, exploration floor and change gain. Each block spends exactly its target times the number of active pixels. Frame stride depends on capacity, so changing the target keeps blocks disjoint.

Use `budget::History` on the CPU or alternate two `GpuBudget` instances on the GPU. Start with an independent pilot. Supply current-to-previous motion in pixels. A positive W channel accepts an already validated donor. Reset on a cut, resize or skipped frame. Keep history and `TimeController` local to each view and feed the controller completed GPU timings.

Rare events can be absent from a short history. Compare adaptive results against fixed counts before using them.

## ReSTIR

Keep one `Restir` or `GpuRestir` per view. Choose the strategy according to the integral.

| Strategy | Domain |
| --- | --- |
| `Direct` | Direct endpoints in a common measure |
| `Indirect` | Secondary vertex reconnection with solid angle correction |
| `Path` | Random replay and geometric reconnection |
| `Enhanced` | Unified direct and indirect candidates, reciprocal neighbors, dual footprints, alternate motion and duplication scores |

```rust
use tileink::scene3d::sampling::restir::{Frame, Restir, Settings, Strategy};

fn estimate(input: &Frame) -> Result<(), Box<dyn std::error::Error>> {
    let mut settings = Settings::new(Strategy::Enhanced);
    settings.duplication = None;
    let mut view = Restir::new(settings)?;
    let estimates = view.run(input)?;
    println!("{:?}", estimates[0].rgb);
    Ok(())
}
```

Reuse the view across consecutive frames. Increment `generation` on cuts or changes to key identity. Include path family probabilities in proposal densities and count terminated draws. Enhanced returns marginalized RGB. Applying a second contribution weight or adding a separate direct estimator would double count contributions.

Use `GpuRestir` for finite catalogs and CPU comparisons. For large domains, use CPU `Restir::run_with` or GPU `GpuSparse` to evaluate 32-bit keys on demand. The application supplies proposal, replay and evaluation functions, including surface queries, visibility and densities.

### GPU-resident sampling

- In `resident`, build a CDF, grid, alias table or equal-mass slices from a texture using `GpuDistribution`. Alias tables support up to 1024 entries and slices support 16 levels. `GpuTiles` checks the entire distribution to catch collapsed probability intervals.
- Pass completed timings to `GpuController`. Its output feeds `GpuBudget::controlled` directly. Use the resulting allocation map with `GpuSparse`.
- Stack normals and depth, surface IDs, primary and alternate motion, and custom payloads vertically. Alternate two images and keep each intact until the next frame is submitted. With history, three pools storing the selected path use 192 bytes per pixel plus 16 bytes for optional duplication scoring.
- Set `compact_replay` to queue live jobs by depth within each 8×8 group. The default uses inline replay to avoid synchronization for short paths. Disable footprint testing independently with `settings.enhancements = Enhancements::ALL.without(Enhancements::FOOTPRINTS)`. Other switches include `PAIRS`, `FORCE_NEE`, `ALTERNATE` and `MARGINALIZE`.

The default Enhanced strategy shortens history for duplicated samples. This can introduce bias. Use `None` for a fixed history limit. See [ReSTIR PT Enhanced](https://research.nvidia.com/labs/rtr/publication/lin2026restirptenhanced/).

## GPU scene queries

Use `device.supports_ray_queries()` to check for DXR 1.1 or Vulkan inline queries with non-uniform storage buffer indexing. Request `PresentationOptions::ray_queries` on Vulkan presentation devices. Use the existing `Scene3D` or `pbr::Scene` as `scene`. Set `target_id` to a scene ID or material instance `motion_id`. Supply finite camera matrices with clip depth from 0 to 1.

```rust
use tileink::scene3d::sampling::{
    SamplingDevice,
    restir::{Settings, Strategy},
    scene::{CameraFrame, GpuSceneSampler, QueryCache, QueryFlags},
};

let device = SamplingDevice::new(&context);
let mut cache = QueryCache::new(&device);
let settings = Settings { compact_replay: true, ..Settings::new(Strategy::Enhanced) };
let mut sampler = GpuSceneSampler::new(&device, [640, 360], settings, 3)?;
for (i, view_projection) in cameras.into_iter().enumerate() {
    let view = scene.queries(&mut cache, |id| QueryFlags {
        endpoints: id == target_id,
        ..QueryFlags::default()
    })?;
    let _job = sampler.run(view, CameraFrame {
        view_projection, number: i as u32, generation: 0,
        draws: 4, candidates: 1, allocation: None,
    })?;
    let reservoirs = sampler.texture();
}
```

Rendering and queries share indexed geometry. Submit any skin or morph update before preparing the view. Use `view.instance_id(hit)` to resolve a hit, since slots can change. A zero mask excludes an instance. `Scene3D::tracked_queries` follows a per-cache journal for rigid geometry with default flags. The callback API evaluates each instance. `RayLod` can impose distance, error and page limits. Disk pages load in the background while a complete coarser level remains available. For exact topology, poll `mesh.prefetch_exact()?` before use. A cold exact request can wait for disk reads.

Each query cache defaults to `TlasMode::Standard`. To require PTLAS, set `cache.policy.tlas.mode = TlasMode::Partitioned` during loading. Check `device.supports_partitioned_queries()` first. Unsupported devices and excess partition counts return an error. The default group size is 256. Use `view.tlas_mode()`, `view.stats().partitions_touched_upper_bound` and `view.acceleration_bytes().total()` to inspect the layout, update scope and memory.

Instance counts, motion and frame times never change the selected layout. Refits, capacity growth and age-based rebuilds preserve the mode. Only an explicit mode change requests a different layout and requires a full rebuild.

Both modes share BLAS and reuse vacant slots for batch edits. Full PTLAS builds group instances by Morton code. Updates keep the grouping until the next rebuild. Benchmark both modes when much of the scene moves at once.

`cache.policy.growth` accepts `Growth::Exact`, `Step`, `Balanced` (default, 12.5% growth rounded up to four slots), or `Percent(100)` for doubling. Set `min_capacity` independently. Spare slots use a valid BLAS with zero visibility. Growth rebuilds the TLAS. Use `view.capacity()` and `view.stats()` to inspect updates and upload bytes. `cache.compact_static()?` schedules static BLAS copies once GPU size reports are available. Reprojection uses prior transforms and deformed vertices. Reuse still rechecks selected paths. Structural edits invalidate history.

### Standalone primary visibility

Create `GpuVisibility::new(&device, size)?` once and call `run(view, camera)` per frame. Set `PrimaryCamera::reverse_z` for reversed depth, including infinite projections. The four vertical planes of `hits()` contain normal and distance, instance and primitive indices with barycentrics, pixel motion, and world position with validity.

- `enable_motion()` tracks rigid, skin and morph changes. `enable_surfaces()?` produces a 3×3 atlas of world-space frames, vertex color, four UV sets and their gradients.
- `set_materials(atlas, materials)?` enables reconstruction and emits a 4×4 parameter atlas. Set it again after material edits. The pass excludes lighting and denoising.
- `inspect(Some(DebugView::Barycentrics))?` selects an additional diagnostic image. Use `inspect(None)?` to release it. All stages share one primary query.

After the initial submission, fixed-topology scenes can supply three RGBA32F planes of affine rows in hit-slot order through `cache.gpu_transforms(&rows)?`. Submit skin and morph updates before supplying these rows. The GPU detects changes and emits native descriptors. PTLAS refits emit only changed transforms and poses. A standard TLAS reuses its storage when capacity matches. A queue barrier orders the update after earlier queries. Growing capacity or switching layouts requires a rebuild. GPU Morton grouping can reorder instances within each cell. Sparse update statistics give an upper bound on affected partitions. The host manages topology, allocation and scheduling.

Use `set_packed_surfaces(true)?` for four packed attribute planes. Keep full precision for high UV repeats. `request_materials` supports a per-pixel mask and the four-plane `MaterialOutput::Core`. Pass the configured visibility object to `GpuSceneSampler::with_visibility` and run only the sampler. Its `visibility()` exposes the same results. Optional `detail_budget(Some(min))?` allocates trials by roughness and normal deviation and excludes an external allocation.

Use `edit_transforms` for sparse fixed-topology edits by slot. `run_queued` dispatches directly for opaque and constant-cutoff geometry. With opacity maps bound, the GPU checks 64 positions. It compacts rays by interval and direction if fewer than 16 are active and they span at least three signed dominant axes. Otherwise it traverses in screen order. Both routes check the full input. Compare the cost with direct dispatch.

The built-in scene sampler stores three planes per reservoir for all path lengths. Read estimated visibility and age from the second plane. The third caches the selected endpoint IDs and replay signature. Moving to a new receiver still requires prefix replay and a fresh visibility check. Custom callbacks use four planes.

Before the first camera submission, call `sampler.prewarm_transforms(TransformStream::Local)` to move compilation of the next frame's transform pipeline into startup. Match the input stream with `Local`, `LocalDirty`, `World` or `WorldDirty`.

One submission covers primary rays, receivers, proposals, replay, occlusion and spatiotemporal reuse. Pass an optional GPU allocation texture through `allocation`. The second output plane holds estimated visibility and history age. Reserve `read()` for diagnostics. Increment `generation` on camera cuts.

The geometric estimator connects to triangles of instances marked `endpoints`, replaying uniform directions for intermediate segments. Triangles are two-sided. Material queries use MASK cutoffs and a BLEND threshold for closest hits (default 0.5). Terminal anchors use alpha coverage. Connection segments and `GpuQueries::transmittance` multiply 1 − α across blended intersections. Direct, indirect, path and enhanced modes use one, two, fixed and mixed segment counts respectively. Use `GpuQueries` for independent rays or `GpuSparse::new_scene` and `run_scene` for custom sampling. These interfaces perform no lighting integration or denoising.

### Incremental updates and time budgets

- After the initial submission, call `cache.gpu_dirty_transforms(&rows, &slots)?` with the full three-plane transform image and a second RGBA32F image. Supply every changed zero-based hit slot in X. Negative values pad the list. The GPU processes duplicates once. A layout rebuild, version wrap or pose update may still read all transforms. Resubmit the scene when topology changes.
- After a full Grid `update`, use `GpuDistribution::update_rows` with the full weights and a 1 × height mask. Nonzero X marks a changed row. The GPU refreshes those horizontal prefixes, then updates all probabilities and validity flags.
- `sampler.adaptive_budget(Some((1, 0.4)))?` sets a one-draw floor and a soft 0.4 ms target. `CameraFrame::draws` caps each pixel. The GPU uses prior submission timestamps, reprojected variance, confidence and motion. A camera cut or invalid history restores the ceiling. `sampler.allocation()` exposes count, mean, variance and scale. Pass `None` to disable. This mode requires GPU timestamps and excludes `detail_budget` and external allocation textures.

## Measure

The ReSTIR table compares one draw and five reuse configurations against an exact sum of four RGB candidates. Each static and moving sequence has 16 measured frames. Motion residuals use reprojected errors. The benchmark excludes scene intersection and lighting.

Run `cargo run --release --example sampling_lab -- target/sampling-dx 120` and `cargo run --release --no-default-features --features vulkan --example sampling_lab -- target/sampling-vk 120`. Build a local report with `python scripts/sampling_report.py target/sampling-dx target/sampling-vk target/sampling-lab.html`. The measured throughput covers the sampling workload only.

On Windows, run `./scripts/run_sampling_regression.ps1 -Output target/sample-base`. Run again with `-Output target/sample-new -Baseline target/sample-base` to compare error, GPU median and P95 times, throughput and logical memory on both backends. The HTML report includes ten sparse configurations to isolate each change. The independent FP64 formulas, enumeration and statistical checks cover the tested distributions.

## World coordinates and long replays

Select a nearby grid point with `SceneOrigin::near(camera_position, 256.0)?`. Choose the spacing in scene units. Keep the initial transforms and projection in FP64 until calling `origin.model` and `origin.view_projection`. For resident animation, arrange the four rows returned by `SceneOrigin::world_rows` into four vertically stacked RGBA32F planes in slot order. Call `cache.gpu_world_transforms(&rows, origin, dirty)?`. The GPU subtracts split translations before traversal. Crossing a cell updates every slot and invalidates history. Hit positions are relative to that origin. World streams retain the last valid split translation in 24 bytes per active instance.

Per-pixel feedback is the default. Use `sampler.adaptive_budget_at(Some((1, 0.4)), FeedbackRate::Quad)?` to share a draw count across each 2×2 block. The representative rotates for reprojection, while the variance tracks the block mean. Individual pixels retain independent keys and visibility queries. Each dimension of `allocation()` is halved, rounding up. Small occlusion changes may take longer to register.

On Windows with hardware ray queries, run `python scripts/query_regression.py target/query-base`, then `python scripts/query_regression.py target/query-next --baseline target/query-base/summary.json`. Each case measures 1003 frames by default. Logs retain individual timings, FPS, GPU median, P95, P99, maximum and heap usage. Compare runs on the same device, driver and power policy. The workloads exclude lighting integration, denoising and presentation. Use `--max-frame-ms` to check individual samples including flight warmup. Use `--max-first-gap-ms` to bound elapsed time between completion of flight frames 0 and 1, including CPU preparation. The report separates motion error from reconstructed position error.

On Windows with `nvidia-smi`, use `python scripts/query_cold_start.py target/startup-study/final --baseline target/startup-study/before` for cold starts. Place `dx12/query_flight.exe` and `vulkan/query_flight.exe` under each version directory and run the script on the baseline directory first. Each launch uses a fresh process and application caches while preserving driver caches. The default is 100 launches per backend. The script checks shader digests and output signatures, then reports GPU percentiles for first frames, worst frames per launch and all frames. The runtime prepares missing pipelines in batches, verifies DXC once per batch and compiles at most six shaders concurrently. Independent native pipelines may be created in parallel and are published only after the batch succeeds.

## Compiling pipelines during scene loading

On DX12 and Vulkan, record a representative session on one logical device. Include animation and the chosen TLAS or PTLAS variant. The capture deduplicates dynamic kernels from accepted submissions. Precompiling these kernels does not create a scene or advance sampling history. Initial RGBA32F records use a direct texture transfer.

```rust
// During development, start recording before the first scene submission.
ctx.begin_pipeline_capture()?;
// Load and run the scene here.
std::fs::write("forest.pipelines", ctx.finish_pipeline_capture()?)?;

// In a subsequent process, use the same backend and a trusted manifest.
let planned = ctx.start_pipeline_warmup(&std::fs::read("forest.pipelines")?)?;
// Build meshes, textures and instances while the worker runs.
let installed_now = ctx.finish_pipeline_warmup()?;
```

Manifests contain application shader source. Load only trusted build artifacts, keep separate versions for each scene and backend, and recapture after source or layout changes. The bytecode and driver caches remain device specific. One job can run per device. A submission promotes and waits for the modules it needs. Other modules can continue compiling in the background. Call `finish_pipeline_warmup` at the loading boundary to handle delays and compilation errors there. It returns the number installed by that call, or zero if already installed. DX12 validation joins immediately to isolate debug messages.

Use `start_pipeline_warmup_prioritized(&bytes, &["compose_joints", "deform"])` to prioritize entry points or layout keys. Demand overrides queued priority. Compiles already in the driver run to completion. `pipeline_warmup_progress()` reports the missing layout count at launch, successes, failures and publications. Successes include published layouts. The method returns `None` after the job ends.

### Sampling inputs and profiling

On DX12 and Vulkan, `SamplingDevice::upload_reusable` prepares static floating-point grids for repeated reads. It needs one temporary image and one extra dispatch during loading. Use `upload` for one-shot inputs and bind GPU-produced grids directly.

- Call `NativeContext::track_allocations()` before resource creation. Its `snapshot()` reports allocation types, sizes, live usage and peak usage observed for this device on this thread. Earlier allocations, imports and private driver memory are excluded.
- Call `ctx.set_pass_profiling(true)?` before creating the sampling device. Retrieve timestamps, bound resources and dispatch barrier intervals with `submission.wait_with_gpu_profile()?`. Logical bandwidth uses binding sizes or transfer bytes. Hardware bandwidth requires device counters. Disable diagnostics for performance baselines.
- Run `query_flight` with `TILEINK_QUERY_PROFILE=flight.json`, then `python scripts/query_profile.py flight.json` to inspect frames 0 and 6 as CSV. Set `TILEINK_QUERY_ALLOCATIONS=memory.json` to export a separate memory snapshot.

For `query_flight tlas`, set `TILEINK_QUERY_PIPELINE_RECORD` to a writable file path. On the next launch unset it and point `TILEINK_QUERY_PIPELINE_MANIFEST` to the saved file. Capture a separate manifest when switching to `ptlas`.

### Animated meshes with fixed placement

After submitting a local scene, use `cache.gpu_poses()?` for skeletal or morph changes that leave instance placement unchanged. The GPU keeps the submitted transforms and updates bounds, visibility and motion. Ordinary TLAS builds reuse descriptors. PTLAS updates still write the affected partitions. Use `gpu_transforms` or a dirty list for moving instances and `gpu_world_transforms` for origin changes. Cuts and skipped snapshots force a complete history capture.

`BuildPolicy::pose_top_refits` defaults to `None`, inheriting `max_refits`. Extend the top-level interval only for bounded local animation. Dynamic mesh maintenance retains its original interval. The caller still selects the structure.

- The optional `compute_invocations` counter includes padded workgroup lanes. Build commands report nested `blas` and `tlas` or `ptlas` intervals. These are already included in the total.
- For Vulkan compiler statistics set `TILEINK_QUERY_EXECUTABLE_STATS=1` before creating a supported device. Register counts describe compiled code. Unset this variable before performance runs.
- Run `sampling_lab` with each backend and check convergence and agreement with `python scripts/query_quality.py target/dx-report target/vk-report`. Copy each backend's release examples into a separate directory and run `python scripts/query_scale.py --dx12 target/dx --vulkan target/vk --output target/scale`. Both suites measure sampling data only.

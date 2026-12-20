---
title: Independent sampling
---

# Independent sampling

`tileink::scene3d::sampling` manages sample counts, locations, probabilities and weights. Creating a plan requires no GPU dispatch. In Studio, enable ray tracing per viewport.

## GPU light transport

RR tracks smooth dielectric reflections independently of surface motion. At 1 SPP, eligible Deferred Local configurations with a shared G-buffer, one directional light and a concentrated HDR sky resolve direct sunlight on rough diffuse sheets using pixel coverage. Higher sample counts retain multisample coverage. Third-party filters receive the tagged optical data only if they opt into `RayPlugin::separates_sunlight()`.

The live viewport accepts `RaySettings::path_guiding` with `reuse = Off`. Set `TRACE_GUIDING=on` in `reference_trace live` to try it. Guiding uses world-space directions from the previous frame and leaves radiance caching under separate control. Fixed-budget ReSTIR reads the scene material table directly. A full screen material atlas is generated only when requested by a plugin.

Create one `scene::GpuTransport` per view after setting up primary visibility. Hybrid consumes primary hits and traces secondary rays. Path traces the camera rays. Reference starts from a fresh jittered film. Use `render_raster` to supply a matching external visibility atlas in Hybrid mode.

The live `pbr::Scene::render_rays` viewport rasterizes pixel-center instance and primitive IDs for Hybrid. Its resolved hits feed the downstream passes. An unchanged camera, scene and history generation can reuse those hits when motion is unnecessary. Cutouts and blended coverage use the same closest-hit threshold, base color texture, vertex alpha and material alpha as the ray tracer before writing depth. Shadow segments accumulate continuous transmittance through blended layers. RR, REBLUR and RELAX reuse the resolved hits and lighting guides. Fixed-topology deformation shares the current pose with the acceleration structure. Offscreen instances still cast shadows and appear in reflections. Mixed vertex layouts, GPU-authored instance transforms, missing primitive IDs or IDs that exceed the packing limit use ray queries. Solid medium boundaries use precise per-pixel queries. Path skips the separate center pass when it has no temporal dependencies.

Select Direct lighting → Deferred on a Hybrid camera in Studio or set `direct_lighting: pbr::DirectLighting::Deferred` in `pbr::RaySettings`. First-hit lighting and scattering share material evaluation and trace visibility rays without a full-screen direct-light texture. For up to 64 active analytic lights, clusters with up to eight relevant directional, point or spot lights evaluate them individually. Larger sets retain light-tree sampling. Panels, meshes and the sky keep their stochastic estimators. With mixed emitters, thin diffuse transmission uses two-sided light-tree sampling. When exact lighting leaves only the environment on other surfaces, the remaining draw samples it directly.

Fixed-budget Hybrid views with raster visibility can combine Deferred with RR, NRD, NRC or SHaRC. Megakernel supports 1–4 SPP. Local also supports higher sample counts with a filter or cache. With split lighting and mixed emitters, each path draws one direct light from the light tree to avoid tracing both sun and sky shadow rays. Filtered views without a cache use the raster hit for sample zero and test each later subpixel independently. Choose at most one cache. Both caches keep measured indirect diffuse light in a separate training plane and share the first hit across samples.

A single built-in RR, REBLUR or RELAX filter can receive its SDK inputs directly from lighting on eligible 1 SPP Deferred Local paths. Shading, radiance accumulation and motion calculations stay in FP32. The filter still runs reconstruction and composition. Custom plugins receive the full guides by default. A distance-only filter can still supply three half-precision textures via `RayPass::surface_targets` and check the split atlas height each frame.

Each view shares one `bounces` limit across reflection, refraction and GI after the camera hit. It defaults to 4. Deferred Hybrid specializes shading using the entire scene, including offscreen objects visible in mirrors. To reduce work after the first indirect hit, choose **Russian roulette** under **Indirect paths** in Studio or set `path_roulette: true`. Surviving paths receive reciprocal probability weights. After transmission through glass, paths continue without roulette up to the same depth limit. Camera SPP stays fixed, though individual frames can be noisier. This option defaults to off and has no effect below two bounces or with Integrated lighting.

Select Local under **Ray tracing → Path schedule** for the Scene or Game camera in Studio. Set `schedule` to `PathSchedule::Local` on `pbr::RaySettings`, `GpuTransport` or `GpuReferenceTracer`. Bevy projects use `rays::Options::local_paths` with `wavefront` disabled. Megakernel remains the default. Read `Renderer3D::ray_schedule()` or the underlying tracer's `active_schedule()` to check which schedule produced the image. Depth limits below two leave no eligible continuation and use Megakernel.

Local works with Hybrid (Integrated or Deferred), Path and offline Reference. It packs surviving paths within 40×40 pixel regions, usually after the second indirect hit. With roulette off, Vulkan waits until the third indirect hit for standard materials without maps or solid media under environment lighting alone. Bands and samples share one full-precision path buffer. Samples accumulate in order, split caustic branches finish together and clustered lighting runs in screen order. Adaptive sampling, guiding, reservoirs, caches and denoisers keep their own eligibility rules. Scheduling leaves the direct lighting setting, sample budget and roulette policy intact.

Hybrid Deferred can specialize Local for a single directional light and the environment at 1 SPP with roulette off. The scene must use rough standard materials, fixed-level base color sampling and regular binary cutouts, with no specular transmission or volume media. Diffuse transmission through thin sheets remains available. The renderer rechecks eligibility when lights, materials or output requirements change.

On supported Windows NVIDIA Vulkan devices with ray tracing pipelines, shader objects and opacity micromaps, RAW, split NRD outputs without a separate secondary motion request and shared RR guides can finish all bounces with inline queries in one ray-generation dispatch. Each filter keeps its required signals. The Local preference stays in effect and `ray_schedule()` reports `Megakernel` for that frame. Device memory usage reported by the driver can increase even after removing the queue.

When lighting is the only consumer of the raster hit, it resolves instance and triangle IDs during material decoding. Ambiguous raster edges still use hardware intersection. For the cutout configuration above, a single built-in filter on DX12 or a Vulkan device with fused execution can use guides written by lighting. RR keeps separate surface and reflection velocities. NRD uses surface motion. Multisample coverage, other plugins that need the guides and ineligible materials retain separate resolve and filter preparation.

DX12 keeps separate dispatches. Eligible RAW paths pack the tile-relative pixel position and the instance slot into one word without rounding. More than 2²⁰ slots require the general record. For NRD, the producer queues the first indirect hit. Each pending pixel temporarily stores its albedo and roughness in its own full-precision output slot until the continuation writes the completed radiance.

Local uses scene-wide checks to decide which fields to save. For standard materials without maps, the committed instance, triangle, barycentrics and distance let the next pass restore the hit without tracing the ray again. Under environment lighting alone a queued hit can omit the previous receiver. Nested standard glass retains the ordered instance stack and recovers indices of refraction from the material table. Texture footprints, shader graphs and free flight retain the full state they need.

`indirect_denoise` controls spatial filter strengths from 0 to 1 for diffuse GI, reflection and refraction, in that order. All three use the full camera sample budget. The filter defaults to off. These controls require Deferred Hybrid with raw output, Megakernel or Local, and a fixed 1–4 SPP. Requesting spatial filtering together with a cache selects Integrated. Adaptive allocation, temporal reuse, guiding, caustic splitting and unsupported raster scenes use Integrated. Combining nonzero spatial strengths with an SDK denoiser selects Integrated with SDK denoising.

```rust
use tileink::scene3d::sampling::scene::{
    GpuTransport, TransportMode, TransportReuse, TransportSettings,
};
let mut transport = GpuTransport::new(&primary)?;
let mut settings = TransportSettings {
    mode: TransportMode::Hybrid,
    reuse: TransportReuse::Enhanced,
    ..Default::default()
};
settings.rays.max_bounces = 3;
transport.render(scene, &primary, &lights, settings)?.wait()?;
```

Keep the instance between frames and advance both visibility and `settings.frame`. Reuse options are Off, Direct, Indirect, Path and Enhanced. Reuse runs with one pixel-centre sample. Indirect, Path and Enhanced use the same surface replay with different prefix lengths. Request matching primary guides with `signals(&primary)`. Radiance remains unfiltered.

Use `Light::lumens` for point, spot and rectangular lights, or `Light::lux` for directional emitters. Point sources accept Type C IES profiles with TILT=NONE. Decode Radiance RGBE panoramas with `GpuEnvironment::from_hdr`.

`PathSampling::Stratified` scrambles a separate 2D Sobol sequence for each use, including camera jitter, light selection, lobe selection and scattering direction. With the same seed, pixel, frame and path settings, raising the budget from 128 to 144 SPP preserves the first 128 draws. Each render still computes the full budget. A few bright paths can increase the error in an individual image.

With stratified sampling and a denoiser that uses separate lighting signals, Hybrid Deferred on the Local schedule assigns more samples to narrow HDRI highlights when they concentrate much of the environment energy. At the first hit, each 2 × 2 pixel group stratifies light and scattering directions separately. Alternating latitude samples along both axes reduces errors that line up in columns along moving shadow edges. Light selection still uses the full environment power. Sample and bounce budgets stay fixed.

With `PathSampling::Adaptive`, set `adaptive_target_error` on `GpuTransport` or `pbr::RaySettings`. The default of 0.01 targets the predicted standard error of `log2(1 + Y)` after reducing samples, where Y is linear luminance. Zero disables early stopping. Budgets of 1 or 2 SPP use all stratified samples. Larger budgets require reliable history to drop paths. The fourth component of `allocation_history()` records the actual count. The method returns `None` when allocation is inactive. Short histories can miss rare highlights.

On DX12 or Vulkan, submit visibility, materials and lights, then call `GpuReferenceTracer::new(&primary)` and `render(scene, &primary, &lights, settings)`. Wait for the last submission before reading scene-linear RGB from `output()`. Alpha reports the valid sample fraction. Reject reference frames below one. Each call starts fresh and allows up to 32 secondary hits.

Run `python scripts/reference/run.py --blender blender` from the repository root for source assets, Cycles comparisons, EXR, PNG and numerical results from both backends. Choose workshop, automotive, interior, machine or glass with `--scene`. The default uses three views and OptiX. Pass `--cpu` for CPU Cycles. Tileink transport stays on the GPU.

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

For deforming meshes that share a repeating alpha mask with a positive cutoff, Tileink can use opacity micromaps to discard fully transparent regions. The original shader still evaluates leaf edges and uncertain regions. Vertex position updates reuse the maps. A change to the transparent regions triggers a rebuild. Continuous blending keeps its original evaluation.

Vulkan requires the opacity micromap extension enabled at device creation. DX12 requires DXR 1.2 and a runtime that supports the pipeline flag for existing shaders. The host selects its runtime at startup. Pass an extracted Microsoft Agility SDK 1.620 package to the Blender build script with `-AgilitySdk` to export the SDK version and path from the DX12 worker and deploy `Tileink.D3D12.620/D3D12Core.dll` alongside it. Imported devices retain the host runtime. Unsupported devices keep the original per-hit tests.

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

### Choose ray geometry

`pbr::RaySettings::geometry` defaults to `RayGeometry::Tileink`. Select `RayGeometry::RtxMegaGeometry` to build triangle clusters and cluster BLAS using NVAPI on DX12 or `VK_NV_cluster_acceleration_structure` on Vulkan. Check `SamplingDevice::supports_rtx_mega_geometry()` first. Unsupported requests return an error. For standalone queries use `cache.set_ray_geometry(...)?`. Inspect `view.ray_geometry()` and `view.ray_clusters()` to see the active representation and unique cluster count.

Use `Mesh::with_spatial_ray_clusters(ctx, vertices, indices, attributes)?` to group triangles spatially at upload. For authored groups, pass one `u32` per original triangle to `Mesh::with_ray_clusters(ctx, vertices, indices, attributes, ids)?`. Equal labels may span disjoint ranges. Each cluster can have up to 256 triangles and 256 distinct vertex indices. Ordinary uploads use contiguous ranges. Both backends retain original hit IDs. Grouping alone preserves detail and keeps offscreen geometry available to reflections, shadows and indirect lighting.

**Geometry detail is independent of ray acceleration.** Build a hierarchy with `Mesh::with_continuous_lod(ctx, vertices, indices, attributes)?`. A `pbr::Scene::max_error_pixels` value of zero retains the original triangles. A positive tolerance lets rasterization and tracing use the same complete set of pages. `Renderer3D::ray_scene()` exposes the actual selection from the last ray draw. Standalone `Scene::queries` follows the caller’s query policy. Hits retain the source instance ID. Triangle indices on simplified surfaces are local to the current page.

`Renderer3D::set_lod_cache_budget(bytes)` limits inactive page buffers and their static bottom-level acceleration structures together. The default is 64 MiB. Zero releases idle pages. Active geometry keeps the requested detail. Projected geometric error cannot bound changes in a magnified reflection or a cast shadow. Use zero error for reference renders.

For evaluated poses, `deform::Stream::from_lod_vertices(&mesh, vertices)?` tracks displacement relative to the bind mesh. Instances sharing a pose use the finest requested level per group. Missing bounds retain full detail. Animated RTX meshes reuse cluster templates where possible. Clusters with opacity micromaps use direct builds. Both paths update only clusters with changed positions.

For positions and normals evaluated outside Tileink, use `deform::Stream::from_evaluated_vertices` to create a 32-byte pose per vertex. Call `update_vertices` in bind order while topology stays fixed. Snapshots return zero tangents. For GPU skinning or morph targets, allocate a 48-byte pose with `Deformer::stream` or `Stream::from_vertices` so the deformer can write tangents.

For multiple streams, keep a `deform::VertexUploads::default()` across frames. Submit each changed stream once in bind order with `uploads.submit(&[(&stream_a, &verts_a), (&stream_b, &verts_b)])?`. Empty batches, repeated targets, mixed devices and invalid poses fail before submission. You can reuse the CPU staging memory immediately and draw on the same queue. For GPU skinning, pass the same `&Pose` to multiple parts in `deform::evaluate_batch` to share joint matrices while producing separate vertex streams.

Once a standard TLAS has been built, pose changes alone preserve both the instance descriptors and shader instance table. In this case `SceneStats::upload_bytes` can be zero. It excludes separately submitted vertex uploads. Changed meshes still update bounds and acceleration structures, and temporal reprojection can still use previous vertices.

Hybrid and Path accept a `TlasPolicy` in `pbr::RaySettings::tlas` independently of `geometry` and mesh detail. Inspect `tlas_mode()`, `partition_count()` and `acceleration_bytes()` on the snapshot returned by `renderer.ray_scene()`. The `stats().partitions_touched_upper_bound` field bounds the number of partitions touched. Partitioning can avoid work in unchanged regions and can also affect traversal. Measure build time, lighting and the whole frame separately.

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

### Light selection and path reuse

Create a shared light list and one sampler per view and active strategy. The following code assumes a sampling device named `device`, a prepared `view` and a consecutive frame number `frame`. Use the same coordinate origin for the camera, emitters and scene.

```rust
use tileink::scene3d::sampling::{
    Domain, Sampler, Sequence, Sequences,
    scene::{CandidateBudget, LightStrategy},
    scene::{LightReuse, GpuLights, GpuLightSampler, GpuVisibility, Light, LightDraw,
            LightKind, LightClipmap, LightSelection, PrimaryCamera, RestirLights},
};

let lamp = Light::new(
    LightKind::Point { position: [0., 2., 0.] },
    [5., 3., 1.],
);
let mut lights = GpuLights::new(&device, &[lamp])?;
let mut primary = GpuVisibility::new(&device, [1280, 720])?;
primary.enable_motion();
let mut draws = GpuLightSampler::new(&primary)?;
draws.selection = LightSelection::ReGirClipmap(LightClipmap::default());
draws.reuse = LightReuse::Restir(RestirLights {
    strategy: LightStrategy::Direct,
    budget: CandidateBudget::Fixed(4),
    history_limit: 32, neighbors: 4,
});
let routes = Sequences::default()
    .with(Domain::LightChoice, Sequence::OwenSobol)
    .with(Domain::LightSurface, Sequence::Stbn);
let sampler = Sampler::new(42, routes, 4)?;

// Submit per frame. Increment generation on camera cuts.
let _hits = primary.run(view, PrimaryCamera::default())?;
let _draw = draws.run(view, &primary, &lights, LightDraw {
    sampler: sampler.frame(frame), index: 0, mask: 255,
})?;
let candidates = draws.output();
```

- `LightSelection::LightBvh` is the default. Each receiver traverses a hierarchy of light bounds and power estimates. Individual importance multipliers affect selection only.
- `LightSelection::ReGir(LightGrid::default())` shares a bank of resampled candidates in each cell of a fixed world grid. The origin specifies the minimum corner.
- `LightSelection::ReGirClipmap(LightClipmap::default())` follows the camera with four nested grids. Each successive level doubles the cell size. Newly exposed cells refresh immediately. Other slots rotate over `refresh_period` frames. A light list change refreshes the entire grid. Both grid modes use the BVH beyond the outer bounds.

Each mode supports independent draws and reservoir reuse. The latter needs 1 to 64 consecutive candidates starting at `index` within the frame block. Set `history_limit` to zero to disable temporal reuse and `neighbors` to zero to disable spatial reuse. The limits are 65535 and 8. Current visibility is tested after resampling. Enhanced retains the post-spatial bank. Other modes keep pre-spatial history. Camera cuts, skipped frames or replacing the light table invalidate history.

### Mesh emitters and sky

The mesh light references a stable instance ID in the query scene. The GPU uses the current posed geometry. The environment expects linear RGB pixels in row-major latitude-longitude order, starting at +Y. Longitude increases from +X towards +Z.

```rust
use tileink::scene3d::sampling::scene::{GpuEnvironment, MeshLight};

lights.set_mesh_lights(&[MeshLight {
    instance,
    emission: [6., 2., 1.],
    two_sided: false,
}])?;
let sky = GpuEnvironment::from_latlong(&device, [width, height], pixels)?;
let q = glam::Quat::from_rotation_y(yaw_radians);
lights.set_environment(Some(sky.rotated(q.to_array())?))?;
```

`rotated` takes an absolute map-to-world quaternion in XYZW order. Rotation reuses the GPU panorama and importance distribution. Sampling and inverse PDF evaluation use the same orientation. For a native ray viewport, pass the map to `Renderer3D::set_ray_environment`. Pass `None` to restore `RaySettings::environment`.

Each mesh has constant emission. Each triangle, analytic source and active sky takes one of up to 1,048,576 leaves. Pass an empty mesh list or `set_environment(None)` to remove these sources. A new query scene regenerates the combined table if mesh lights are present.

The output consists of at least three vertically stacked RGBA32F planes.

| Plane | RGB | Alpha |
| --- | --- | --- |
| 0 | Unit direction | Distance or maximum finite float for distant sources |
| 1 | Emission | One-based light ID in analytic, mesh instance and sky order. Zero marks a null sample |
| 2 | Correction weight W, conditional solid-angle density and cone falloff | Current transmittance |

Multiply by W. For rectangles, triangles and sky, also divide by the conditional density. Discrete directions have a zero density marker. W is the inverse selection probability for an independent BVH draw and a generalized reservoir weight for grid proposals and ReSTIR. Count blocked and null draws in the budget.

### Path ranges and proposals

The emitter API accepts `LightStrategy::Direct` and `LightStrategy::Enhanced(EnhancedLights { .. })`. Direct connects the primary surface to a light. Enhanced chooses a bounce count in the inclusive range `min_bounces..=max_bounces` within 0 to 7. Zero connects directly. The final connection does not count as a bounce. Changing the domain invalidates history. The geometry test harness still exercises isolated reconnection and fixed replay.

| Candidate budget | Allocation |
| --- | --- |
| `Fixed(n)` | Draw n times uniformly across the allowed lengths |
| `Split { direct, indirect }` | Assign independent quotas to zero and positive bounce counts |
| `Combined { direct, enhanced }` | Merge direct-only proposals with uniform proposals that can also draw zero bounces |
| `Adaptive { min, max }` | Choose count and allocation on the GPU from prior relative variance, history validity, motion and available material features |

Reserve the maximum number of candidates in the sampler block, up to 64. Each active stratum needs positive support. An adaptive mixed domain needs at least two draws. A history miss requests the maximum. The heuristic decides before seeing the new candidates.

With L allowed lengths, let q be their mixture PMF weighted by the number of proposals per technique. Two direct draws and two uniform draws over 0 to 2 bounces yield masses 2/3, 1/6 and 1/6. Each offer incorporates `1 / (L × q)` into W. Receivers replay the selected length and report a canonical probability of `1/L`. Divide by this output once. Dividing again by q would apply the correction twice.

`PrefixProposal::Reconnect` samples the final intermediate surface by area and converts its density to solid angle at the current receiver. Earlier steps use uniform hemispheres. `Hemisphere` replays directions on all steps. A prefix miss counts as a null sample even when the blocker mask is zero.

`Material(Scatter)` uses a common proposal at every step. Choices include cosine-weighted Lambert, isotropic GGX visible normals, perfect reflection, smooth dielectric reflection and transmission, and layered base and coat proposals. Eta is incident IOR divided by transmitted IOR. The mixture sums continuous densities and handles coincident specular atoms separately. Invalid reflected directions count as null draws.

`PrefixProposal::Surface` uses the instance, primitive and barycentrics of each hit. Call `request_materials` or `set_materials` before primary visibility. Enhanced can read a fully evaluated primary hit directly. With Core, outside a demand mask or on a secondary surface it evaluates the resident mesh and material table. A missing row invalidates the prefix. Fixed direct-only sampling needs no material binding.

Enhanced output plane 3 holds the final position and segment count. Plane 4 holds two 16-bit replay seed halves, the product of prefix densities or discrete masses and the canonical length probability. Bits 16 and above in the second channel mark discrete events, starting at the first bounce. Divide by both probability factors when estimating a path sum.

`GpuLightBatch` runs identical requests once per batch. It matches selection, reuse configuration, sample index and mask. Retrieve outputs by original request index. Distinct requests own separate histories. Use a Combined budget to weight overlapping proposals. Samplers sharing a light set can reuse its last matching ReGIR grid, seed and frame. At 1080p the default Enhanced output and two compact histories use 411.3 MiB. `storage_bytes()` excludes shared assets, in-flight resources and driver padding.

### GPU path sampling by bounce

`GpuPathSampler` shares primary visibility, acceleration structures and emitters. Each hit produces a pair of proposals for a downstream consumer. This stage does not accumulate radiance or denoise.

```rust
let mut paths = GpuPathSampler::new(&primary)?;
let budget = PathBudget {
    max_bounces: 5,
    roulette: Some(Roulette { start: 2, survival: 0.8 }),
    exterior_ior: 1.0,
};
let job = paths.run(scene, &primary, &lights, draw, budget)?;
```

`max_bounces` counts secondary hits from 0 through 7. At zero the primary hit still produces local proposals. Roulette starts on the outgoing edge at the specified depth. The prefix PDF already includes survival. Do not divide by survival a second time. Light choice, emitter coordinates, scatter choice, scatter direction and termination use separate routed sampler domains.

Position and direction differentials start from separate horizontal and vertical pixel offsets. Specular reflection and refraction propagate them using vertex normal gradients. Rough events and degenerate axes fall back to ray cones. All four UV sets share the primary mip and anisotropic filters. Normal maps have no independent differential. Coverage and material textures together may occupy up to 14 pages.

The proposal mixes diffuse reflection and transmission, visible anisotropic GGX normals, rough refraction with a half-vector Jacobian, clearcoat with its own normal, Charlie sheen and three-wavelength thin-film interference. Mixture weights allocate samples. Invalid geometric sides count as null draws. A delta event carries discrete mass separately from solid-angle densities.

Positive thickness marks a consistently wound, closed volume with a unique instance. A reverse query from the first hit on a solid can recover nested and overlapping camera media within 128 intersections. Up to eight active volumes use last-entered priority. Leaving a buried volume preserves the current IOR. Only transmission changes membership. Thin sheets transmit straight through. The model omits volume absorption and scattering.

Both strategies condition on one Light BVH leaf. At a sampled direction, let a and b be the selection mass times each conditional directional PDF. The light weight is `a² / (a² + b²)`. At the BSDF sample, swap the techniques. Only compatible measures compete. Never substitute the ReSTIR normalization for a PDF or add two overlapping estimates without weighting.

Use `GpuLightBatch::partitioned` to combine disjoint depths. It checks visibility masks and requires one owner for every depth. Query the request index with `ContributionPlan::owner`. Pool overlapping proposals in a single Combined budget. Ordinary batches remain useful for independent comparisons.

The host records the maximum number of waves. GPU lanes append surviving pixel indices from opposite ends of the queue by transmission class and update indirect dispatch arguments. Stable pixel identities keep random addresses invariant under queue permutations. Use `run_with_vertices` to record a GPU consumer after each wave. Check depth because terminated lanes retain their last vertex. The final `output()` contains the last reached vertex only. Per pixel the result uses 192 bytes, state uses 192 and the two queues use 8 total, plus counters and dispatch arguments.

| Row-major 3×4 RGBA32F tile | Channels |
| --- | --- |
| 0 | Position XYZ, stop code. Primary misses clear all tiles |
| 1 | Scatter direction XYZ, local PDF or mass |
| 2 | Shading normal XYZ, depth |
| 3 | UV0, cone diameter, spread |
| 4 | Incident and outgoing IOR, incoming stack depth, transmission flag |
| 5 | Incoming log₂ joint prefix PDF, cumulative survival, local survival, delta bits |
| 6 | Emitter direction XYZ, distance |
| 7 | Joint light and BSDF PDFs at the light draw, MIS weight, public emitter ID |
| 8 | Joint BSDF and light PDFs at the BSDF draw, MIS weight, emitter distance or zero |
| 9 | Both segment transmittances, leaf selection mass, emitter kind |
| 10 | Linear base RGB and perceptual roughness |
| 11 | Instance slot, primitive, material row, reverse local PDF or mass |

Stop codes are 0 primary miss, 1 budget, 2 null, 3 roulette, 4 escape, 5 missing material and 6 invalid nesting. A valid proposal with code 0 during recording belongs to a continuing lane.

### Enhanced reuse with real emitters

```rust
use tileink::scene3d::sampling::{
    restir::Enhancements,
    scene::EnhancedLights,
};

draws.reuse = LightReuse::Restir(RestirLights {
    strategy: LightStrategy::Enhanced(EnhancedLights {
        min_bounces: 0, max_bounces: 3,
        enhancements: Enhancements::ALL,
        duplication: Some(0.1),
        ..Default::default()
    }),
    budget: CandidateBudget::Combined { direct: 1, enhanced: 3 },
    history_limit: 32,
    neighbors: 2,
});
```

`neighbors` specifies zero to eight spatial rounds with a default radius of four pixels. Use `Enhancements::ALL.without(Enhancements::PAIRS)` for independent neighbor selection. The other switches can be disabled individually as well.

| Switch | Enabled | Disabled |
| --- | --- | --- |
| `FOOTPRINTS` | Compare both projected footprints to `footprint_scale` times the camera footprint | Use `min_distance` |
| `FORCE_NEE` | Preserve the sampled emitter and its coordinates | Replay the original selection variates at the receiving surface and correct the weight |
| `ALTERNATE` | Try a secondary displacement when the primary reprojection fails | Only use the primary motion vector |
| `MARGINALIZE` | Combine weighted RGB terms in the last reuse round | Keep only the weighted representative |

Set `draws.alternate_motion` to a viewport-sized RGBA32F texture with previous minus current pixel coordinates in XY. With a single motion vector, the fallback searches only the same primitive near a valid reprojection. Camera cuts and light list changes invalidate history.

`duplication` controls how repeated seeds in a 17×17 neighborhood shorten temporal history. This sample-dependent cap can introduce bias. Set it to `None` for a fixed cap. The `defensive` fraction reserves a minimum share for the receiving pixel.

The fourth Enhanced history plane holds weighted visible emission and representative transmittance. A fifth plane is allocated only when FORCE_NEE is disabled. The RGB statistic already includes W.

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

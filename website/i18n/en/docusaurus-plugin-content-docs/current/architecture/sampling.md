---
title: Independent sampling
---

# Independent sampling

`tileink::scene3d::sampling` manages sample counts, locations, probabilities and weights. Creating a plan requires no GPU dispatch. In Studio, enable ray tracing per viewport.

## GPU light transport

RR receives surface motion and reflection motion separately. Smooth interfaces can also contribute transmission information.

Enable `RaySettings::path_guiding` in the live viewport or use `TRACE_GUIDING=on` with `reference_trace live`. Guiding samples directions from the previous frame in world space. Keep the radiance cache off when guiding.

Create one `scene::GpuTransport` per view after setting up primary visibility. Hybrid consumes primary hits and traces secondary rays. Path traces the camera rays. Reference starts from a fresh jittered film. Use `render_raster` to supply a matching external visibility atlas in Hybrid mode.

The live `pbr::Scene::render_rays` viewport rasterizes pixel-center instance and primitive IDs for Hybrid. Its resolved hits feed the downstream passes. An unchanged camera, scene and history generation can reuse those hits when motion is unnecessary. Cutouts and blended coverage use the same closest-hit threshold, base color texture, vertex alpha and material alpha as the ray tracer before writing depth. Shadow segments accumulate continuous transmittance through blended layers. RR reuse the resolved hits and lighting guides. Fixed-topology deformation shares the current pose with the acceleration structure. Offscreen instances still cast shadows and appear in reflections. Mixed vertex layouts, GPU-authored instance transforms, missing primitive IDs or IDs that exceed the packing limit use ray queries. Solid medium boundaries use precise per-pixel queries. Path skips the separate center pass when it has no temporal dependencies.

Select Direct lighting → Deferred on a Hybrid camera in Studio or set `direct_lighting: pbr::DirectLighting::Deferred` in `pbr::RaySettings`. First-hit lighting and scattering share material evaluation and trace visibility rays without a full-screen direct-light texture. For up to 64 active analytic lights, clusters with up to eight relevant directional, point or spot lights evaluate them individually. Larger sets retain light-tree sampling. Panels, meshes and the sky keep their stochastic estimators. With mixed emitters, thin diffuse transmission uses two-sided light-tree sampling. When exact lighting leaves only the environment on other surfaces, the remaining draw samples it directly.

Fixed-budget Hybrid views with raster visibility can combine Deferred with RR. Megakernel supports 1–4 SPP. Local with a filter supports higher counts. Sample zero uses the raster hit and each further sample tests its own subpixel location. Split lighting signals use a single direct draw from the light tree for mixed lighting.

The built-in RR uses combined HDR, reverse-Z depth, both motion vectors, both albedos and packed normal/roughness. External plugins can request split lighting separately.

Each view shares one `bounces` limit across reflection, refraction and GI after the camera hit. It defaults to 4. Deferred Hybrid specializes shading using the entire scene, including offscreen objects visible in mirrors. Path and Deferred Hybrid can probabilistically terminate weak paths after the first indirect hit. Choose **Russian roulette** under **Indirect paths** in Studio, enable **Russian roulette** in Blender, or set `path_roulette: true`. Surviving paths receive reciprocal probability weights. Each sampled transmission through glass or water skips roulette for that event. Roulette resumes on the next reflection or diffuse scatter. The bounce limit stays the same. Camera SPP stays fixed, though individual frames can be noisier. This option defaults to off and has no effect below two bounces or in Hybrid with Integrated lighting. Path can use ORCA and roulette together. Seed pixels skip roulette. A cache hit supplies the remaining indirect light. Other paths still use the selected threshold.

For fused, filtered 1 SPP Path with rough non-emitting surfaces, no area lights, specular transmission, media or cache, the first survival test occurs after finding the indirect receiver and before shading it. Primary direct lighting and BSDF paths reaching the sky on this segment retain their full contribution. Other paths keep the post-shading decision.

**Threshold (%)** sets the throughput at which continuation is guaranteed. Studio shows 25% by default, equivalent to `roulette_threshold = 0.25` in Blender and Rust. At 5% (`0.05`), a path whose largest throughput channel is 0.05 always continues. A path at 0.025 continues half the time. The minimum probability is 1/8. Lower thresholds keep more weak paths.

Select Local under **Ray tracing → Path schedule** for the Scene or Game camera in Studio. Set `schedule` to `PathSchedule::Local` on `pbr::RaySettings`, `GpuTransport` or `GpuReferenceTracer`. Bevy projects use `rays::Options::local_paths` with `wavefront` disabled. Megakernel remains the default. Read `Renderer3D::ray_schedule()` or the underlying tracer's `active_schedule()` to check which schedule produced the image. Depth limits below two leave no eligible continuation and use Megakernel.

Local works with Hybrid (Integrated or Deferred), Path and offline Reference. It packs surviving paths within 40×40 pixel regions, usually after the second indirect hit. With roulette off, Vulkan waits until the third indirect hit for standard materials without maps or solid media under environment lighting alone. Bands and samples share one full-precision path buffer. Samples accumulate in order, split caustic branches finish together and clustered lighting runs in screen order. Adaptive sampling, guiding, caching and denoisers keep their own eligibility rules. Scheduling leaves the direct lighting setting, sample budget and roulette policy intact.


Both Hybrid Deferred and eligible Path configurations can specialize Local for a single directional light and the environment at 1 SPP with roulette off. The scene must use rough standard materials, fixed-level base color sampling and regular binary cutouts, with no specular transmission or volume media. Diffuse transmission through thin sheets remains available. Opaque surfaces keep an independent sampling dimension for light selection. The renderer rechecks eligibility when lights, materials or output requirements change.

DX12 and Vulkan use `PathEntry::Compute` by default for fused Local paths. Eligible single-sample Path renders perform the camera query, all bounces and RR guide output in one dispatch. Both entries use inline ray queries. Removing the queue can still increase driver-reported device memory.

Call `renderer.set_path_entry(pbr::PathEntry::RayGeneration)` to request RayGen. Unsupported devices, grids or algorithms use Compute. `renderer.ray_entry()` reports the entry used by the last published image. Changing the preference preserves history. The schedule reported by `ray_schedule()` is `Megakernel` for a single fused dispatch, while the Local preference stays in effect.

The current material palette and lights determine the shader variant. Volume work is omitted only when the entire palette needs no solid medium stack. Profile lookups are omitted when no IES profiles are bound. A change to the materials or profiles selects the corresponding variant on the next render.

When lighting is the only consumer of the raster hit, it resolves instance and triangle IDs during material decoding. Ambiguous raster edges still use hardware intersection.

DX12 keeps separate dispatches. Eligible RAW paths pack the tile-relative pixel position and the instance slot into one word without rounding. More than 2²⁰ slots require the general record.

Local uses scene-wide checks to decide which fields to save. For standard materials without maps, the committed instance, triangle, barycentrics and distance let the next pass restore the hit without tracing the ray again. Under environment lighting alone a queued hit can omit the previous receiver. Nested standard glass retains the ordered instance stack and recovers indices of refraction from the material table. Texture footprints, shader graphs and free flight retain the full state they need.

`indirect_denoise` controls spatial filter strengths from 0 to 1 for diffuse GI, reflection and refraction, in that order. All three use the full camera sample budget. The filter defaults to off. These controls require Deferred Hybrid with raw output, Megakernel or Local, and a fixed 1–4 SPP. Adaptive allocation, guiding, caustic splitting and unsupported raster scenes use Integrated. Combining nonzero spatial strengths with an SDK denoiser selects Integrated with SDK denoising.

```rust
use tileink::scene3d::sampling::scene::{
    GpuTransport, TransportMode, TransportSettings,
};
let mut transport = GpuTransport::new(&primary)?;
let mut settings = TransportSettings {
    mode: TransportMode::Hybrid,
    ..Default::default()
};
settings.rays.max_bounces = 3;
transport.render(scene, &primary, &lights, settings)?.wait()?;
```

Keep the instance between frames and advance visibility and `settings.frame` together. Request matching guides with `signals(&primary)`. Radiance remains unfiltered.

Use `Light::lumens` for point, spot and rectangular lights, or `Light::lux` for directional emitters. Point sources accept Type C IES profiles with TILT=NONE. Decode Radiance RGBE panoramas with `GpuEnvironment::from_hdr`.

`PathSampling::Stratified` scrambles a separate 2D Sobol sequence for each use, including camera jitter, light selection, lobe selection and scattering direction. With the same seed, pixel, frame and path settings, raising the budget from 128 to 144 SPP preserves the first 128 draws. Each render still computes the full budget. A few bright paths can increase the error in an individual image.

With stratified sampling and a denoiser that uses separate lighting signals, Hybrid Deferred on the Local schedule assigns more samples to narrow HDRI highlights when they concentrate much of the environment energy. At the first hit, each 2 × 2 pixel group stratifies light and scattering directions separately. Alternating latitude samples along both axes reduces errors that line up in columns along moving shadow edges. Light selection still uses the full environment power. Sample and bounce budgets stay fixed.

With `PathSampling::Adaptive`, set `adaptive_target_error` on `GpuTransport` or `pbr::RaySettings`. The default of 0.01 targets the predicted standard error of `log2(1 + Y)` after reducing samples, where Y is linear luminance. Zero disables early stopping. Budgets of 1 or 2 SPP use all stratified samples. Larger budgets require reliable history to drop paths. The fourth component of `allocation_history()` records the actual count. The method returns `None` when allocation is inactive. Short histories can miss rare highlights.

On DX12 or Vulkan, submit visibility, materials and lights, then call `GpuReferenceTracer::new(&primary)` and `render(scene, &primary, &lights, settings)`. Wait for the last submission before reading scene-linear RGB from `output()`. Alpha reports the valid sample fraction. Reject reference frames below one. Each call starts fresh and allows up to 32 secondary hits.

Run `python scripts/reference/run.py --blender blender` from the repository root for source assets, Cycles comparisons, EXR, PNG and numerical results from both backends. Choose workshop, automotive, interior, machine or glass with `--scene`. The default uses three views and OptiX. Pass `--cpu` for CPU Cycles. Tileink transport stays on the GPU.

Path uses a single jittered guide position per frame. Up to three surface layers contribute to one set of guides for a single RR evaluation.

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

## Exposure and tone mapping in the ray viewport

The DX12 and Vulkan ray viewports default to fixed exposure and the ACES approximation. For a camera moving between indoor and outdoor lighting, this example selects the Hable curve and limits automatic gain to −4 through +6 stops.

```rust
renderer.set_ray_display(pbr::RayDisplay {
    tone_map: pbr::RayToneMap::Hable,
    auto_exposure: Some([-4.0, 6.0]),
})?;
settings.exposure = 0.6;
```

In automatic mode, `RaySettings::exposure` is exposure compensation. After reconstruction the GPU meters the current HDR frame at reduced resolution using log-average luminance. It limits automatic gain before adding compensation and caps total gain at ±6 stops. With `auto_exposure: None`, the exposure is fixed. Both modes encode sRGB once for display and preserve the linear `ray_output()` and reconstruction history.

## NEE-AT light sampling

On DX12 and Vulkan, enable `pbr::RaySettings::nee_at`, `GpuTransport::nee_at` or Bevy's `rays::Options::nee_at`. All default to off. Use Path, a single stratified sample, joint MIS and the Local or Megakernel schedule. RR and path roulette are compatible. Disable ReSTIR PT, radiance caches, path guiding, caustic splitting, vertex merging and photon estimation. Blender exposes **NEE-AT** under the same conditions. The scene player accepts `--nee-at` and `--no-nee-at`.

The global table combines current power with feedback. Nearby emissive triangles of comparable power can share a sampling entry. Each group retains global support. Sampling resolves the original triangle, texture and visibility. Changed lights get a power boost in the proposal distribution. A current-frame spatial grid supplies nearby candidates even for newly visible surfaces.

An 8×8 tile contributes reprojected preferences after object and depth checks. Its share falls as the ray spreads. Four candidates compete for at most one visibility query at the first surface. Secondary bounces without local support use two. In scenes with transmission, a nearby emitter can guide the first diffuse continuation through real interfaces. Direct and BSDF estimates use matching proposal probabilities. Only sampling preferences persist. `nee_at_history_index()` returns zero on a reset and `None` when off or when fewer than two lights are active.

Both samplers support emissive textures on PBR materials. Four subtriangle centroids estimate each triangle's power. Direct samples and ray hits evaluate the texture at the actual interpolated UVs.

## ReSTIR PT Enhanced

On native DX12 and Vulkan, `pbr::RaySettings::restir_pt` and `GpuTransport::restir_pt` default to `None`. Set either field to `Some(RestirPtEnhanced::default())` for Path with one stratified sample per pixel, joint MIS and Local or Megakernel scheduling. Disable radiance caching, path guiding, caustic splitting, vertex merging and photon estimation. Russian roulette and RR remain available. Leave this setting at `None` for independent high-sample reference images.

- `spatial_reuse` defaults to true. Each pixel exchanges one selected path with a reciprocal partner in its 8×8 workgroup. The group boundaries shift between frames. Partners share both shift evaluations and never wrap across viewport edges.
- When `max_history` exceeds 1, a separate pass counts duplicates from the same source pixel and frame in a 17×17 neighborhood. It lowers the confidence of repeated paths in place without allocating another image.
- `max_history` caps the confidence of a reprojected sample relative to a fresh one. The range is 0 to 255 and the default is 1. Zero releases both history buffers and leaves spatial reuse active. At least one reuse method must be enabled. Temporal storage costs 2 × 64 bytes per pixel, about 253 MiB at native 1080p.
- A single reservoir covers direct and indirect lighting, including both light samples and BSDF hits on the sky and emitters. Replay rechecks visibility. The original path handles transport beyond a medium boundary. Denoising keeps separate history. Motion, visibility changes and low sample counts can still affect detail.
- Reconnection uses the first eligible vertex that passes both footprint tests. If there is no earlier pivot, a direct sample keeps the original light or sky direction. The receiving pixel recomputes the proposal probability and visibility.
- Temporal reuse follows the previous pose and can use the occluder's motion to find newly revealed background. Neighboring triangles can share history if their positions and normals agree. Dynamic RAW views may also need storage for a previous pose. On supported 32-lane waves, spare lanes take inverse replay work without changing the sample budget.
- Compare the same frame before and after ray plugins with `Renderer3D::ray_transport_output()` and `ray_output()`. Both report linear radiance. The `restir_history_index()` counter restarts at zero and returns `None` without temporal storage. Individual pixels still require valid reprojection.

In Blender choose **Path**, **1 Sample** and **Radiance cache Off**, then check **ReSTIR PT Enhanced**. Incompatible modes suspend reuse and preserve the controls. Check frame time and error before and after filtering. Resampling adds ray queries and the benefit after denoising depends on the scene.

## ORCA current-frame indirect light cache

`RadianceCache::Native` is the default and appears as Off in the UI. Pass `RadianceCache::Orca { seed_percent: 6.25, voxel_size: 0.0625 }` to `GpuTransport::set_cache` or set `pbr::RaySettings::cache`. The percentage controls the seed pixel count. The cell size gives the finest grid spacing in scene units. Every pixel traces a camera ray. Eligible diffuse secondary hits can share indirect light from this frame’s seeds. Misses continue tracing. Sharing can alter indirect detail. Use Off for reference frames.

Use Path, Local, stratified sampling, 1 SPP and at least two bounces. Disable roulette, guiding, caustic splitting and photons. Set a positive percentage up to 100%. At 100% the renderer bypasses the cache. Temporal denoising retains its own history.

For eligible binary cutouts with shared RR guides, seed pixels trace to completion. At the first indirect hit, only paths that still need tracing enter the continuation queue. Off requires no cache grid.

## GPU scene queries

Use `device.supports_ray_queries()` to check for DXR 1.1 or Vulkan inline queries with non-uniform storage buffer indexing. Request `PresentationOptions::ray_queries` on Vulkan presentation devices. Use the existing `Scene3D` or `pbr::Scene` as `scene`. Set `target_id` to a scene ID or material instance `motion_id`. Supply finite camera matrices with clip depth from 0 to 1.

For deforming meshes that share a repeating alpha mask with a positive cutoff, Tileink can use opacity micromaps to discard fully transparent regions. The original shader still evaluates leaf edges and uncertain regions. Vertex position updates reuse the maps. A change to the transparent regions triggers a rebuild. Continuous blending keeps its original evaluation.

Vulkan requires the opacity micromap extension enabled at device creation. DX12 requires DXR 1.2 and a runtime that supports the pipeline flag for existing shaders. The host selects its runtime at startup. Pass an extracted Microsoft Agility SDK 1.620 package to the Blender build script with `-AgilitySdk` to export the SDK version and path from the DX12 worker and deploy `Tileink.D3D12.620/D3D12Core.dll` alongside it. Imported devices retain the host runtime. Unsupported devices keep the original per-hit tests.

```rust
use tileink::scene3d::sampling::{
    SamplingDevice,
    scene::{GpuVisibility, PrimaryCamera, QueryCache, QueryFlags},
};

let device = SamplingDevice::new(&context);
let mut cache = QueryCache::new(&device);
let mut primary = GpuVisibility::new(&device, [640, 360])?;
primary.enable_motion();
for view_projection in cameras {
    let view = scene.queries(&mut cache, |_| QueryFlags::default())?;
    let camera = PrimaryCamera { view_projection, ..Default::default() };
    let _job = primary.run(view, camera)?;
    let hits = primary.hits();
}
```

Rendering and queries share indexed geometry. Submit any skin or morph update before preparing the view. Use `view.instance_id(hit)` to resolve a hit, since slots can change. A zero mask excludes an instance. `Scene3D::tracked_queries` follows a per-cache journal for rigid geometry with default flags. The callback API evaluates each instance. `RayLod` can impose distance, error and page limits. Disk pages load in the background while a complete coarser level remains available. For exact topology, poll `mesh.prefetch_exact()?` before use. A cold exact request can wait for disk reads.

### Choose ray geometry

`pbr::RaySettings::geometry` defaults to `RayGeometry::Tileink`. Select `RayGeometry::RtxMegaGeometry` to build triangle clusters and cluster BLAS using NVAPI on DX12 or `VK_NV_cluster_acceleration_structure` on Vulkan. Check `SamplingDevice::supports_rtx_mega_geometry()` first. Unsupported requests return an error. For standalone queries use `cache.set_ray_geometry(...)?`. Inspect `view.ray_geometry()` and `view.ray_clusters()` to see the active representation and unique cluster count.

Use `Mesh::with_spatial_ray_clusters(ctx, vertices, indices, attributes)?` to group triangles spatially at upload. For authored groups, pass one `u32` per original triangle to `Mesh::with_ray_clusters(ctx, vertices, indices, attributes, ids)?`. Equal labels may span disjoint ranges. Each cluster can have up to 256 triangles and 256 distinct vertex indices. Ordinary uploads use contiguous ranges. Both backends retain original hit IDs. Grouping alone preserves detail and keeps offscreen geometry available to reflections, shadows and indirect lighting.

Configure `scene3d::MegaGeometrySettings` via `ctx.set_mega_geometry_settings(settings)?` before upload. Context clones share settings. Automatic clusters default to at most 128 triangles and 128 vertices. Simplification targets 32 clusters per group and the shared traversal tree has a maximum fanout of 8. Re-upload meshes after changing these layout parameters. Authored face groups take precedence. For continuous LOD assign `ctx.mega_geometry_settings().lod_error_pixels` to the scene's `max_error_pixels`. The initial tolerance is 1 px.

`clas_pool_mib` and `geometry_pool_mib` each default to 2048 MiB and grow on demand. Zero disables idle retention in the respective pool. Current views and pending commands can exceed the target. `ctx.mega_geometry_usage()` reports managed cluster acceleration bytes and vertex/index bytes. Textures, atlases, scratch, TLAS and RR have separate allocations.

Use `SamplingDevice::supports_opacity_micromaps()` to check hardware support. Tileink bakes opacity micromaps (OMMs) on eligible posed cutouts even when binary UV0 corners have no repeating order. Only regions proven fully transparent are skipped. The shader still handles uncertain coverage. `view.opacity_mapped_triangles()` counts each shared mesh and pose once.

**Geometry detail is independent of ray acceleration.** Build a hierarchy with `Mesh::with_continuous_lod(ctx, vertices, indices, attributes)?`. A `pbr::Scene::max_error_pixels` value of zero retains the original triangles. A positive tolerance lets rasterization and tracing use the same complete set of pages. `Renderer3D::ray_scene()` exposes the actual selection from the last ray draw. Standalone `Scene::queries` follows the caller’s query policy. Hits retain the source instance ID. Triangle indices on simplified surfaces are local to the current page.

`Renderer3D::set_lod_cache_budget(bytes)` limits inactive page buffers and their static bottom-level acceleration structures together. The default is 64 MiB. Zero releases idle pages. Active geometry keeps the requested detail. Projected geometric error cannot bound changes in a magnified reflection or a cast shadow. Use zero error for reference renders.

For evaluated poses, `deform::Stream::from_lod_vertices(&mesh, vertices)?` tracks displacement relative to the bind mesh. Instances sharing a pose use the finest requested level per group. Missing bounds retain full detail. Animated RTX meshes reuse cluster templates where possible. Clusters with opacity micromaps use direct builds. Both paths update only clusters with changed positions.

For positions and normals evaluated outside Tileink, use `deform::Stream::from_evaluated_vertices` to create a 32-byte pose per vertex. Call `update_vertices` in bind order while topology stays fixed. Snapshots return zero tangents. For GPU skinning or morph targets, allocate a 48-byte pose with `Deformer::stream` or `Stream::from_vertices` so the deformer can write tangents.

For multiple streams, keep a `deform::VertexUploads::default()` across frames. Submit each changed stream once in bind order with `uploads.submit(&[(&stream_a, &verts_a), (&stream_b, &verts_b)])?`. Empty batches, repeated targets, mixed devices and invalid poses fail before submission. You can reuse the CPU staging memory immediately and draw on the same queue. For GPU skinning, pass the same `&Pose` to multiple parts in `deform::evaluate_batch` to share joint matrices while producing separate vertex streams.

In Path mode with a standard TLAS, material parts that move together can share one BLAS. Motion history stores one transform per compound instance and retains separate hit IDs and vertex poses for its parts. If grouping changes across consecutive frames, reprojection resolves transforms using the previous grouping. DX12 batches the resource transitions for independent pose copies within each build phase and completes the copies before building acceleration structures.

Once a standard TLAS has been built, pose changes alone preserve both the instance descriptors and shader instance table. In this case `SceneStats::upload_bytes` can be zero. It excludes separately submitted vertex uploads. Changed meshes still update bounds and acceleration structures, and temporal reprojection can still use previous vertices.

Hybrid and Path accept a `TlasPolicy` in `pbr::RaySettings::tlas` independently of `geometry` and mesh detail. Inspect `tlas_mode()`, `partition_count()` and `acceleration_bytes()` on the snapshot returned by `renderer.ray_scene()`. The `stats().partitions_touched_upper_bound` field bounds the number of partitions touched. Partitioning can avoid work in unchanged regions and can also affect traversal. Measure build time, lighting and the whole frame separately.

Each query cache defaults to `TlasMode::Standard`. To require PTLAS, set `cache.policy.tlas.mode = TlasMode::Partitioned` during loading. Check `device.supports_partitioned_queries()` first. Unsupported devices and excess partition counts return an error. The default group size is 256. Use `view.tlas_mode()`, `view.stats().partitions_touched_upper_bound` and `view.acceleration_bytes().total()` to inspect the layout, update scope and memory.

Instance counts, motion and frame times never change the selected layout. Refits, capacity growth and age-based rebuilds preserve the mode. Only an explicit mode change requests a different layout and requires a full rebuild.

Both modes share BLAS and reuse vacant slots for batch edits. Full PTLAS builds split host placements along the widest axis at whole partition boundaries. GPU-authored transforms use an on-device Morton sort to avoid readback. Updates keep the grouping until the next rebuild. Benchmark both modes when much of the scene moves at once.

On DX12 and Vulkan, PBR viewports with a standard TLAS use deformation and GPU timestamps to schedule dynamic BLAS maintenance. Each eligible BLAS uses 128 fixed indexed corners to estimate the benefit of a new spatial partition. The scheduler budgets optional rebuilds against the 90th percentile of recent refit-only times. If a rebuild would exceed the estimate, the viewport refits with current vertices. Sustained load can delay rebuilds. Initial construction and topology changes can still cause spikes.

When feedback is unavailable or unreliable, the Path viewport retains staggered periodic rebuilds for groups of posed meshes. Each group counts only updates that change one or more of its parts. All pose changes take effect in the current frame.

`cache.policy.growth` accepts `Growth::Exact`, `Step`, `Balanced` (default, 12.5% growth rounded up to four slots), or `Percent(100)` for doubling. Set `min_capacity` independently. Spare slots use a valid BLAS with zero visibility. Growth rebuilds the TLAS. Use `view.capacity()` and `view.stats()` to inspect updates and upload bytes. `cache.compact_static()?` schedules static BLAS copies once GPU size reports are available. Reprojection uses prior transforms and deformed vertices. Reuse still rechecks selected paths. Structural edits invalidate history.

### Standalone primary visibility

Create `GpuVisibility::new(&device, size)?` once and call `run(view, camera)` per frame. Set `PrimaryCamera::reverse_z` for reversed depth, including infinite projections. The four vertical planes of `hits()` contain normal and distance, instance and primitive indices with barycentrics, pixel motion, and world position with validity.

- `enable_motion()` tracks rigid, skin and morph changes. `enable_surfaces()?` produces a 3×3 atlas of world-space frames, vertex color, four UV sets and their gradients.
- `set_materials(atlas, materials)?` enables reconstruction and emits a 4×4 parameter atlas. Set it again after material edits. The pass excludes lighting and denoising.
- `inspect(Some(DebugView::Barycentrics))?` selects an additional diagnostic image. Use `inspect(None)?` to release it. All stages share one primary query.

After the initial submission, fixed-topology scenes can supply three RGBA32F planes of affine rows in hit-slot order through `cache.gpu_transforms(&rows)?`. Submit skin and morph updates before supplying these rows. The GPU detects changes and emits native descriptors. PTLAS refits emit only changed transforms and poses. A standard TLAS reuses its storage when capacity matches. A queue barrier orders the update after earlier queries. Growing capacity or switching layouts requires a rebuild. GPU Morton grouping can reorder instances within each cell. Sparse update statistics give an upper bound on affected partitions. The host manages topology, allocation and scheduling.

Use `set_packed_surfaces(true)?` for four packed attribute planes. Keep full precision for high UV repeats. `request_materials` supports a per-pixel mask and the four-plane `MaterialOutput::Core`.

Use `edit_transforms` for sparse fixed-topology edits by slot. `run_queued` dispatches directly for opaque and constant-cutoff geometry. With opacity maps bound, the GPU checks 64 positions. It compacts rays by interval and direction if fewer than 16 are active and they span at least three signed dominant axes. Otherwise it traverses in screen order. Both routes check the full input. Compare the cost with direct dispatch.

### Light selection at a primary hit

Create a shared light list and one sampler per view and active strategy. The following code assumes a sampling device named `device`, a prepared `view` and a consecutive frame number `frame`. Use the same coordinate origin for the camera, emitters and scene.

```rust
use tileink::scene3d::sampling::{
    Domain, Sampler, Sequence, Sequences,
    scene::{GpuLights, GpuLightSampler, GpuVisibility, Light, LightDraw,
            LightKind, LightClipmap, LightSelection, PrimaryCamera},
};

let lamp = Light::new(
    LightKind::Point { position: [0., 2., 0.] },
    [5., 3., 1.],
);
let lights = GpuLights::new(&device, &[lamp])?;
let mut primary = GpuVisibility::new(&device, [1280, 720])?;
primary.enable_motion();
let mut draws = GpuLightSampler::new(&primary)?;
draws.selection = LightSelection::ReGirClipmap(LightClipmap::default());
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

For several draw requests on the same primary hits use `GpuLightBatch`. Requests with the same `LightRequest` selection, index and mask share a result.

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

Each explicit MeshLight has constant emission. Each triangle, analytic source and active sky takes one of up to 1,048,576 leaves. Pass an empty mesh list or `set_environment(None)` to remove these sources. A new query scene regenerates the combined table if mesh lights are present.

The output consists of three vertically stacked RGBA32F planes.

| Plane | RGB | Alpha |
| --- | --- | --- |
| 0 | Unit direction | Distance or maximum finite float for distant sources |
| 1 | Emission | One-based light ID in analytic, mesh instance and sky order. Zero marks a null sample |
| 2 | Correction weight W, conditional solid-angle density and cone falloff | Current transmittance |

Multiply by W. For rectangles, triangles and sky, also divide by the conditional density. Discrete directions have a zero density marker. W is the inverse selection probability for an independent BVH draw and the streaming RIS weight for grid proposals. Count blocked and null draws in the budget.

### GPU deformation with fixed topology

Use `deform::evaluate_gpu` to write compact pose streams in one submission. Supply the shader, static inputs and bounds that enclose the animation. Keep vertex order and UVs stable. On DX12 and Vulkan, `Mesh::with_pose_levels` can share a pose across multiple index levels. Rasterization, shadow rays and reflections use the level selected for each placement by projected error. Include offscreen casters. Make the original vertices resident before selecting zero error for full detail.

On DX12 and Vulkan, `deform::evaluate_gpu_resident` can write directly to resident ray vertices. Match each `GpuDestination` on every call. Use the existing texture layout for `Atlas`. For `Vertices`, bind a writable byte-address buffer and store `(position, 1)` and `(normal, 0)` as two `float4` values at byte offsets `32 * i` and `32 * i + 16`. Write the final row including padding to 256 vertices. Handles belong to this batch only. Texture-only plugins can continue using `deform::evaluate_gpu`.

For animated instances outside the frustum, `PoseView` estimates geometric error from the width of a one-pixel camera cone at the nearest distance to the motion bounds. It accounts for scale and shear. Each placement keeps the selected geometry through subsequent bounces. The tolerance does not bound color error. Use original detail when curved reflections magnify the subject or when rendering references.

With the Rust wind plugin, put trunks, branches and blades in separate `lod::Surface` packets to bound motion and simplification independently on one rig. The plugin can fit isolated narrow or folded strips with a common pivot. Call `Model::prepare` with all views and placements after changing the camera or tolerance. A zero-error view restores the original vertices and normal neighborhoods.

The shared geometry system selects the wind levels generated by `Model::new`. With continuous LOD and a positive tolerance, each instance can select from the available levels. Both triangle BLAS and RTX Mega Geometry use that selection. For original geometry, set both the `PoseView` tolerance and the scene’s `max_error_pixels` to zero, call `prepare` and bind the restored meshes.

Submit the scene once with `Scene::render_rays`. For changes limited to poses, the camera or analytic lights, check `Renderer3D::can_render_ray_poses(view)` before calling `render_ray_poses`. Resubmit the scene if a required level is missing or if placements of deforming meshes, materials, mesh lights, target size, bounds or settings change.

Use `Renderer3D::render_ray_transforms(&target, view, &lights, &[(index, model)])` for rigid placements. First submit a scene without deformation streams and with `max_error_pixels = 0.` through `Scene::render_rays`. Each zero-based index refers to `Scene::instances` in the most recent full submission. Supply absolute object-to-world matrices. Omitted instances keep their previous placement. Duplicate or unknown indices and singular or non-affine transforms reject the batch. A new full submission restores the caller's placements.

On DX12 and Vulkan, `Renderer3D::render_ray_meshes` replaces individual rigid meshes in a resident scene. First submit the full scene with `max_error_pixels = 0.` and an ordinary TLAS. Each edit pairs an instance index from the last full submission with a `&Mesh`. Other instances can animate. Replacements preserve transforms, materials and motion IDs. They require a dedicated, fixed mesh slot with standard `Vertex` data. Use a full submission for alpha-tested, deforming, aliased, shared or grouped slots and for scenes with mesh emitters, virtual pages or a partitioned TLAS.

Use `scene3d::streaming::GeometryStream` to load these meshes on demand. Retain the same `MeshPage` handles across frames. Pass every active streamed slot to `Renderer3D::render_streamed_rays`, including off-camera geometry needed for shadows, reflections and indirect lighting. A miss waits for the exact mesh. Required read and validation failures return an error. Optional `prefetch` hints affect only when preparation starts.

`StreamBudget` limits worker count and sets host and device cache targets. Enable GPU timestamps and retire frames normally to schedule early uploads using measured CPU, GPU and transfer costs. Without timing data or device headroom, hints only prepare host data. Eviction starts with idle pages and accounts for their BLAS leases. Visible work may exceed the target. Outstanding submissions keep their own resources until retirement.

On DX12 and Vulkan, small immutable meshes uploaded together can share device memory. Rigid moves in a retained standard TLAS reuse mesh addresses and material data. A batch uploads a 16-byte header and 52 bytes per changed instance, preserving FP32 transforms. PTLAS continues to update partitions.

The Path viewport can combine repeated, adjacent posed parts into one bottom-level BVH while retaining individual materials and poses. All occurrences must share the same part order and matching transforms and query policies. Independent part transforms invalidate the grouping. With a standard TLAS, `BuildPolicy::pose_top_refits` controls the top-level update age independently of bottom-level maintenance. Eligible filtered Local paths can run in one dispatch at one stratified sample per pixel, including fixed base-level texture reads with no emissive surfaces or solid media. In that case `ray_schedule()` reports `Megakernel`.

### Incremental updates

- After the initial submission, call `cache.gpu_dirty_transforms(&rows, &slots)?` with the full three-plane transform image and a second RGBA32F image. Supply every changed zero-based hit slot in X. Negative values pad the list. The GPU processes duplicates once. A layout rebuild, version wrap or pose update may still read all transforms. Resubmit the scene when topology changes.
- After a full Grid `update`, use `GpuDistribution::update_rows` with the full weights and a 1 × height mask. Nonzero X marks a changed row. The GPU refreshes those horizontal prefixes, then updates all probabilities and validity flags.

## Measure

Run `cargo run --release --example sampling_lab -- target/sampling-dx 120` and `cargo run --release --no-default-features --features vulkan --example sampling_lab -- target/sampling-vk 120`. Build a local report with `python scripts/sampling_report.py target/sampling-dx target/sampling-vk target/sampling-lab.html`. The measured throughput covers the sampling workload only.

On Windows, record a baseline with `./scripts/run_sampling_regression.ps1 -Output target/sample-base`. Change the output folder and add `-Baseline target/sample-base` to compare error, GPU timings and memory.

## World coordinates and long replays

Select a nearby grid point with `SceneOrigin::near(camera_position, 256.0)?`. Choose the spacing in scene units. Keep the initial transforms and projection in FP64 until calling `origin.model` and `origin.view_projection`. For resident animation, arrange the four rows returned by `SceneOrigin::world_rows` into four vertically stacked RGBA32F planes in slot order. Call `cache.gpu_world_transforms(&rows, origin, dirty)?`. The GPU subtracts split translations before traversal. Crossing a cell updates every slot and invalidates history. Hit positions are relative to that origin. World streams retain the last valid split translation in 24 bytes per active instance.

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

For direct `QueryCache` use, `BuildPolicy::pose_top_refits` defaults to `None`, inheriting `max_refits`. Extend the top-level interval only for bounded local animation. This setting leaves mesh maintenance unchanged. The caller still selects the structure.

- The optional `compute_invocations` counter includes padded workgroup lanes. Build commands report nested `blas` and `tlas` or `ptlas` intervals. These are already included in the total.
- For Vulkan compiler statistics set `TILEINK_QUERY_EXECUTABLE_STATS=1` before creating a supported device. Register counts describe compiled code. Unset this variable before performance runs.
- Run `sampling_lab` with each backend and check convergence and agreement with `python scripts/query_quality.py target/dx-report target/vk-report`. Copy each backend's release examples into a separate directory and run `python scripts/query_scale.py --dx12 target/dx --vulkan target/vk --output target/scale`. Both suites measure sampling data only.

## GPU simulation and materials in Blender

Tileink Renderer 0.1.11 accepts a simulation step through `GpuPose.step`. A provider can keep two alternating GPU textures with `program.state`. Sequential steps swap the textures after submission. Repeated steps reuse outputs. Seeking restarts from the initial data. The renderer and mesh deformation can read material layers generated by `program.material` in the same GPU submission.

Install the separate Tileink Fluid extension, select the water surface and choose SWE + PBF or narrow band FLIP / APIC under **Physics → Tileink Fluid**. Use a single-valued, fixed-topology mesh with local Z up. The narrow band adds surface particles to the shallow-water interior. Overturning waves, detached spray and enclosed bubbles remain unsupported.

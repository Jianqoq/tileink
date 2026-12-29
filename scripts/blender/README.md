# Tileink for Blender

The exporter preserves the Radius of Blender point lights. A positive radius gives the light a finite extent for shadows and glossy reflections. Set Radius to zero for an ideal point source.

The Windows x64 extension supplies a Blender render engine with F12 output and a perspective Rendered viewport. It was tested with Blender 5.3.1 on an RTX 4090. The manifest targets Blender 5.0 and later. The example worker is built locally from this repository for each graphics API.

For a generated wind test with fully modeled leaves, attached branches and animated grass, see the [Blender tree study](wind_trees/README.md). Its files stay independent of the extension and can also be rendered in Cycles.

## Build and run

From the repository root, with a Windows Rust toolchain and Blender installed, run

```powershell
./scripts/ps1/build_blender.ps1 -Blender "F:/Blender/blender.exe"
```

In Blender Preferences choose **Install from Disk**, select `target/blender/tileink-windows-x64.zip`, and enable **Tileink Renderer**. Set **Render Engine → Tileink**. Select DX12 or Vulkan, the sample count and bounce limit in Render Properties. Select perspective view and Rendered shading for interactive updates. For F12 use a centered perspective camera, square pixels and the full frame. Save the Combined pass as 32-bit OpenEXR for linear output. PNG follows Blender's display transform.

The worker requires a supported hardware ray query device and Tileink's normal shader compiler setup. If discovery fails set `TILEINK_NATIVE_DXC_PATH` to the DXC executable before starting Blender. For a source checkout you can override the two worker paths with `TILEINK_BLENDER_DX12` and `TILEINK_BLENDER_VULKAN`. Use absolute paths to trusted executables.

### Standalone scene player on Windows

Check out the private [tileink_demo](https://github.com/Jianqoq/tileink_demo) repository beside Tileink. In the Demo choose **F12 → Rendering → Scene → Open scene** and select a trusted local `.blend` or `scene.json`. **Add folder** lists projects without opening each one. For a direct launch from the Tileink root, run

```powershell
cargo run --release --manifest-path ../tileink_demo/Cargo.toml -- "D:/Scenes/Demo.blend" --size 1920x1080
```

Direct import runs the installed Blender in the background with factory settings and automatic script execution disabled. For a portable setup, set `TILEINK_BLENDER` to the absolute path of `blender.exe` and `TILEINK_BLENDER_EXPORTER` to the absolute path of `scripts/blender/export_player.py`. Keep the Python package next to the script. The Demo also checks the Windows file association, PATH and Blender Foundation install folders for Blender, and checks the executable's `blender` subfolder and the sibling Tileink checkout for the exporter.

Save a centered perspective camera and bake simulations first. The imported frame uses the active view layer's render visibility and final modifiers. Camera movement remains interactive. Geometry and simulations stay at that pose. Only the bridge's supported material nodes are translated. For a world mixing a separate camera sky with the lighting sky using **Is Camera Ray**, the bridge uses the lighting sky for both. A large project may need several GiB of temporary storage. Switching away cancels pending conversion and releases temporary files when the scene is discarded.

To avoid rerunning Blender for repeat launches, export a bridge v2 package into an empty folder. Keep the binary assets beside `scene.json`. Pass `--render-graph` for the same render evaluation as direct import. Omitting that flag retains the original viewport evaluation.

```powershell
& "F:/Blender/blender.exe" -b --factory-startup --disable-autoexec "D:/Scenes/Demo.blend" --python-exit-code 1 -P scripts/blender/export_player.py -- target/scene-player/Demo --render-graph
cargo run --release --manifest-path ../tileink_demo/Cargo.toml -- target/scene-player/Demo --size 1280x720
cargo run --release --no-default-features --features vulkan --manifest-path ../tileink_demo/Cargo.toml -- target/scene-player/Demo
```

Package playback runs without Blender and can replay exported emissive keyframes. The default export uses original mesh detail, Path, 1 SPP, six bounces and RAW. Configure `TILEINK_DLSS_RR` with the absolute path to your local bridge and pass `--rr` at export or `--rr-f` at launch for RR F. Use `--raw` to override reconstruction. On supported hardware `--mg` selects cluster acceleration. `--lod-error 0` keeps original geometry and `--lod-error 1` requests continuous detail at a one-pixel tolerance. These controls are independent.

For a Blender import retaining the original glTF UVs and source names, add `--rtxpt-scene "D:/Assets/demo.scene.json"` to the export command. Set `RTXPTModel` on the material and use `RTXPTMaterial` if the name changed. The importer checks `Materials/demo.scene/` before `Materials/` next to the JSON. It reads original 2D DX10 BC7 mip chains, restores the original V coordinate before tangent generation, and converts the specular/gloss maps at shading time. Keep the local asset tree intact during export. Materials without a match keep Blender inputs. The LDR resize option does not shrink the original DDS data. Use this option separately from `--rtxpt-materials`.

For transmissive source materials, the exporter checks the directed edges of each material's triangles by position, including repeated edges at touching shells. Open surfaces and explicit `ThinSurface` materials stay thin. A closed mesh retains its volume attenuation even when the source interleaves faces from several shells. A ray can enter overlapping shells of the same instance up to the eight-entry medium stack limit. The overlap absorbs once per unit of travel.

When the matching SampleGame prop collections exist, export resolves the initial untagged pose and light states. The analytic lights use the transformed radius, and spotlights keep their smooth angular response. The interactive player loops stepped material emission tracks. Prop transforms and analytic controllers remain at time zero. For repeatable worker captures, set `animation_seconds` explicitly (default zero). Path tracing can use `Light::radius` and `Light::smooth_spot` for point/spot size and spot profiles, and `Material::front_emission_only` to keep a sheet visible on both sides while emitting from its front. All three settings default to the existing behavior.

The export keeps source image dimensions by default. The bridge groups materials with shared maps and uploads large texture sets across atlas pages. The maps for one material must fit together on one page. Masked surfaces also need opacity bindings. If the scene exceeds the device's memory or available bindings, use `--max-texture-edge N` at export to limit LDR image sizes explicitly.

The optional `--open-sheets` marks transmissive materials on open meshes as thin walls for this export, including other uses of a shared material. These options do not save changes to the blend file. By default the player reads Blender exposure in stops and uses the original ACES approximation. Blender color management and compositing stay in Blender.

The Blender worker and scene player sample tangent-space normal maps at the closest mip level for the ray footprint with bilinear filtering inside that level. Close views keep the original resolution. The lighting and RR guides share this filtered normal. This change also applies to existing exported scenes and does not resize the source image.

For an outdoor camera with automatic metering, append `--tone-map Hable --auto-exposure -4 6 --exposure 0.6` to the **export** command. The player meters a downsampled view of the entire HDR frame on the GPU each frame and adds the exposure compensation after limiting the metered gain. Compensation defaults to zero with automatic metering. Without metering, `--exposure` sets a fixed gain in stops. These controls leave linear render output unchanged.

In an existing manifest the same camera settings are `"display": {"tone_map":"Hable","auto_exposure":[-4,6]}, "display_exposure":0.6`. Remove the auto exposure range to use fixed exposure. The choices for the tone curve are `Aces` and `Hable`.

To compare player appearance, meter each full HDR frame with the same camera settings before cropping. To compare light transport, use the original linear buffers or one shared fixed exposure. Label these comparisons separately. A fixed gain can differ substantially from the player’s automatic exposure.

Hold the right mouse button to look around. Use WASD to move, Q/E to descend or ascend, Shift to move faster and Home to restore the camera. Esc exits. In the standalone player, **F12** opens and closes the settings panel. This leaves camera and RR history intact. In Blender, F12 still renders an image. Use **Save PNG** in the player to write a scene-only frame to `captures/` in the working directory. Normal presentation stays on the GPU.

- **Rendering** controls reconstruction, samples per pixel, maximum bounces, lighting percentage, path roulette, ORCA, SHaRC, Reflex and queue ahead. Grayed controls indicate unavailable hardware or incompatible options. Use the mouse wheel over the panel on a short window.
- **Tuning & timing** adjusts display exposure, roulette threshold and ORCA parameters. **3D GPU** divides 1,000 by the mean GPU milliseconds for completed scene submissions, including path tracing, RR and display conversion. The panel and presentation run separately. The timing tab shows stage averages over recent samples and P95 over up to 60 samples. Without timestamps this value stays unavailable. **Presented** uses elapsed time between presents, including the UI and waits.
- Set `--reflex`, `--reflex-boost` or `--no-reflex` on startup. Reflex is off by default. The player uses NVAPI on DX12 or `VK_NV_low_latency2` on Vulkan and continues with Reflex disabled if the driver cannot enable it. Boost can draw more power. Use `--orca` / `--no-orca` and `--sharc` / `--no-sharc` independently to override the package.
- **Sample interval** controls how often to measure scene GPU time (500 ms initially). Pin **3D GPU** and **Presented** independently. With the panel hidden and both counters unpinned, interactive timing is off.
- **Run benchmark** warms up for 30 frames, then times 30 consecutive scene frames and saves a report in `benchmarks/`. For a repeatable headless run, use `cargo run --release --manifest-path ../tileink_demo/Cargo.toml -- target/scene-player/Demo --size 1920x1080 --benchmark --warmup 30 --frames 30 --output report.json --snapshot image.png`. Choose new output names per run. Use `--rr` for RR F with a local bridge.

### Cycles references for RTXPT assets

For a local RTXPT scene imported with `RTXPTModel` material tags, call
`rtxpt_cycles.apply_reference_materials(bpy.data.materials, scene_json_path)`
from the Blender reference-capture script before rendering. The helper reads
the local asset's material library with the same scene override precedence
as the native export. It restores the tagged opaque specular/glossiness
workflow using Blender nodes and restores constant metallic/roughness
properties on matching tagged materials. For constant thin dielectric sheets,
it also restores the transmission weight and enables the Principled Thin Wall
input when available. This keeps the metalness, index of refraction and
transmission weight consistent with the same source material. Run the capture
from an unmodified `.blend` and save it as a separate reference. See the
[Bistro reference validation](../../docs/native/experiments/bistro-path-reference.md)
and [credits D28, D42 and D45](../../docs/native/research-credits.md).

### DLSS Ray Reconstruction

Under **Render Properties → Tileink → Ray filter**, choose **RR · RTXPT** (`RR_RTXPT`) for the runtime preset or **RR · RTXPT (F)** (`RR_RTXPT_F`) for preset F. Re-select the filter in projects that used a removed preset. Rebuild both workers and the ABI 5 bridge together. Older DLLs cannot be loaded.

The bridge follows the [RTXPT 1.9 RR bindings](https://github.com/NVIDIA-RTX/RTXPT/blob/303b408ab81790a5051abd7573830b7a4112eb8e/Rtxpt/Sample.cpp#L3712-L3776). Each frame sends combined HDR, reverse-Z hardware depth, surface and reflection motion, diffuse and specular albedo and packed world normal/roughness to one RR evaluation. Reflection distance is used locally. No hit-distance textures, transparency layers, separate sunlight or residual correction are submitted. The copy to the viewport restores only the sample-validity alpha.

Tileink still performs intersection, material evaluation and light transport. The camera sample drives up to three guide layers. Smooth branches can require additional intersection queries. Path uses a single jittered guide position even at multiple SPP.

For Path with RR, each camera sample follows one lighting path through smooth glass. In uncached Local tracing, the first two eligible pure-glass events use a balanced reflection and transmission draw with Fresnel compensation. Index matching and total internal reflection remain deterministic. The material split exclusion only affects the RR guide walks. At 1 SPP, check for noise in dark interiors and reflections.

**SPP counts camera samples.** Each mode sends one combined HDR image to one RR evaluation and keeps no additional temporal image. RAW, caustic fanout and caches keep their existing sampling policies.

Rust viewports use `RayFilter::Rtxpt(RayModel::F)` or `RayFilter::Rtxpt(RayModel::Default)`. For standalone `GpuRayFilter` use, set `GpuTransport.rtxpt_guides` before tracing. The reference worker accepts `TRACE_FX=rr` and `TRACE_FX=rr-f`.

### NEE-AT

Path tracing runs with Local scheduling. The worker selects the compatible fused or queued kernel for each frame. The request and reply carry no scheduler selection.

All direct light sampling uses NEE-AT. Stratified paths with joint MIS use local feedback at 1 SPP and higher without caching, guiding or caustic branching. All samples share the current table. The worker reports `nee_at` and the age of compatible feedback in `nee_at_history_index`. Other sampling configurations use current light probabilities without temporal feedback. Emissive textures participate in both cases.

During ordinary realtime Path + RR playback with NEE-AT, changing just mesh emission color or strength updates direct lighting without clearing the camera history. When emissive instances enter or leave the active list, feedback follows surviving instances and their primitive offsets. Disappearing lights lose their votes. The renderer computes new radiance and visibility for the current frame. Camera cuts, changes to surface shading or an incompatible history still reset accumulation. Custom ray passes reset on an emission change unless they opt in by handling `RayPass::emission_changed`.

Under Material → Tileink, **Ignore for direct light shadows** lets direct light pass through a surface while keeping it visible to camera, reflection and transmission rays. This artistic approximation can add energy. It defaults to off. For static exports, `--rtxpt-materials DIR` reads explicit `ExcludeFromNEE` settings from `model.material.material.json`. For opaque specular/gloss materials with an explicit `IoR`, it also restores the dielectric IOR and neutral Principled Specular IOR Level. Linked inputs and transmissive surfaces retain their shader values. The Blender bridge converts constant opaque Specular IOR Level to normal-incidence reflectance, with 0.5 preserving the IOR response. Set the Blender material's `RTXPTModel` property and optionally `RTXPTMaterial` for the original material name. Repeat the argument with a scene directory for overrides.

**Lighting pixels** controls the fraction of pixels that trace lighting paths per frame. Choose 100% (default), 75%, 50% or 25%. RR runs at native resolution in DLAA mode for every choice. Camera visibility, visible emission and guides cover the whole frame. Selected pixels rotate and receive inverse probability weights for lighting. Low rates can cause noise or flicker on moving highlights and disocclusions. This setting is independent of output size.

Use `--rr --trace-percent 75` with `export_player.py` or `tileink_demo`. Open **F12 → Rendering → Lighting pixels** in the player to choose a rate. For rates below 100%, select 1 SPP with RR and switch off both caches. Blender keeps the saved preference but exports 100% while other options conflict. A bridge request that explicitly sets an incompatible `trace_percent` fails validation. Older manifests default to 100%.

Both `export_player.py` and `tileink_demo` support `--max-bounces 0..32` and `--roulette` / `--no-roulette`. Export defaults to six secondary interactions and roulette enabled. The player uses the saved settings unless overridden. Regenerate old Hybrid exports as Path and remove retired light-selection flags.

### Ray geometry

From 0.1.5, **Render Properties → Tileink → Ray geometry** defaults to **Tileink** (triangle BLAS). **RTX Mega Geometry** uses NVAPI on DX12 and `VK_NV_cluster_acceleration_structure` on Vulkan. Select it only on compatible devices. The worker rejects unsupported requests. The setting changes ray acceleration and preserves the complete Blender mesh, camera resolution, sampling budget and shading. It does not turn on distance simplification. See the [forest comparison](../../docs/native/rtx-mega-geometry.md).

From 0.1.7, **Top level** selects the instance acceleration structure independently of **Ray geometry**. Keep **TLAS** (default) for reference renders and as a baseline. Try **PTLAS** on a compatible device for large worlds with spatially localized changes. An unsupported selection reports an error. Both options use the same poses, alpha tests, shadows and reflections. PTLAS does not simplify geometry or freeze distant animation. Switching rebuilds the view and starts a new history. The worker reports the active `tlas_mode` and partition count. See the [wind animation comparison](../../docs/native/forest-ptlas-rr.md).

Version 0.1.6 adds **Geometry detail** for both ray modes.

- **Original (no LOD)** is the default, including for older scenes. Every camera, reflection, shadow and indirect ray sees the original triangles. The idle cache budget cannot reduce this detail. Dynamic RTX clusters still update where positions change.
- **Continuous LOD** chooses a complete set of geometry pages before raster visibility and ray tracing. **LOD error (px)** sets a projected geometric tolerance. In 0.1.8 the initial tolerance for continuous LOD is 1 px. Zero selects the original mesh. This tolerance does not bound reflected colors or shadow displacement. For a reference render choose Original.
- **Idle LOD cache (MiB)** keeps inactive geometry pages and their static ray acceleration structures together. The default is 64 MiB. Zero releases inactive pages at the next selection. Live pages, in-flight submissions, dynamic acceleration structures, textures and reconstruction have separate memory requirements.

Explicit face groups and fixed partitions retain the original mesh. Automatic groups keep cutouts, transmission, emissive and reflective surfaces at source detail. Off-camera regions can still cast shadows and appear in reflections. Instances driven by the same deformation share the finest requested detail at each refinement group.

### Tileink Mega Geometry (0.1.8)

Select **RTX Mega Geometry** or **Continuous LOD** under **Render Properties → Tileink**. The controls shown depend on the selected modes. Rust uses `scene3d::MegaGeometrySettings`. Blender exposes the same fields on `bpy.context.scene.tileink`. Worker requests use the names in the table as optional top-level fields.

| Property | Default | Meaning |
| --- | ---: | --- |
| `lod_error_pixels` | 1 | Projected tolerance in px, 0–20 in Blender. Original always uses 0. |
| `cluster_triangles` | 128 | Maximum 1–256 triangles per automatic or fixed cluster. |
| `cluster_vertices` | 128 | Maximum 3–256 vertices per automatic or fixed cluster. |
| `cluster_group_size` | 32 | Target of 2–256 clusters simplified together. Actual sizes follow connectivity. |
| `node_width` | 8 | Maximum 2–64 children per node during shared LOD traversal. |
| `clas_pool_mib` | 2048 | Residency target for CLAS, cluster BLAS, templates and pose storage. |
| `geometry_pool_mib` | 2048 | Residency target for managed vertex/index buffers and streamed child pages. |

The two pools accept 0–65536 MiB each. Allocations grow on demand. Zero disables idle retention in that pool. Live meshes, required roots and GPU work in flight may exceed a target. Changing a budget preserves mesh uploads and history. Changing the active cluster layout rebuilds the affected meshes. The reply includes `mega_geometry`, `mega_geometry_usage` (managed bytes for cluster acceleration and vertex/index buffers) and `omm_triangles` (unique posed triangles backed by opacity micromaps). These counters exclude whole-frame costs such as textures, TLAS and RR.

Tileink bakes supported posed cutouts on both ordinary and clustered ray geometry. Binary UV corners need no fixed triangle order. A mask only skips proven transparent coverage. Mixed opaque placements, arbitrary UVs and unsupported filters retain shader alpha testing. See the [measurements and Rust example](../../docs/native/mega-geometry-settings.md).

Use `tileink_demo --queue-ahead` to submit one frame before waiting for the previous one. The player composites on the primary queue. This can raise throughput and increase input latency. The default waits for the current render.

The worker accepts `queue_ahead: true` for the same scheduling in static `timing_only` runs. It defaults to false. When `timing.frames_behind` is 1, GPU stages describe the preceding frame and `render_ms` includes waiting for it. Ignore the pipeline fill response with `timing.completed` false. Time a continuous sequence for throughput. Image readbacks drain pending work and always return the requested frame.

The worker accepts optional `lod_mode` (`Original` or `Continuous`), `lod_error_pixels` and `lod_cache_mib`. A missing mode always means Original. Continuous requires a finite nonnegative error and uses 1 px when omitted. Results include `lod_instances`, `lod_pages`, `lod_upload_bytes`, `lod_resident_bytes` (page buffers) and `lod_acceleration_bytes` (their static acceleration structures). See the [shared LOD measurements](../../docs/native/rtx-mega-geometry-streaming.md). With `TILEINK_BLENDER_PROFILE`, a benchmark can set `timing_only` to skip the output readback and file write. Do not use that option for image comparisons. Setting `cluster_diagnostics` reads back the compacted update count after timing and reports `template_builds`, `cluster_updates` and `bottom_bytes`.

**Cluster source** offers three choices.

- **Face IDs or automatic** reads the named integer attribute on the Face domain, by default `tileink_cluster`. You can author it in Geometry Nodes with Store Named Attribute. Each triangle inherits the evaluated polygon’s nonnegative ID. Groups are local to one evaluated mesh and material slot. An absent attribute selects spatial grouping. Invalid attributes or oversized groups raise an error.
- **Automatic** ignores labels and uses the mesh’s bind positions. It retains the resulting partition across topology-preserving deformations.
- **Fixed size** groups consecutive triangles, allowing three vertices per triangle. The batch limit is the smaller of the triangle cap and the vertex cap divided by three, rounded down. Existing `cluster_size` values remain available through `cluster_triangles`.

An authored cluster supports up to 256 triangles and 256 distinct exported vertex indices. UV, normal and per-triangle corner splits can increase that vertex count. Each object record may reference an immutable `.cls` file by numeric asset ID, with one little-endian u32 per triangle in the exported material slot. Requests that omit `ray_geometry` retain Tileink behavior.

With the two worker paths set, run the focused Blender check on a machine supporting both CLAS and PTLAS.

```powershell
blender --background --factory-startup --python-exit-code 1 --python scripts/blender/test_ray_clusters.py
```

### Automatic DX12 runtime selection

The DX12 worker and Demo automatically select the verified Microsoft.Direct3D.D3D12 1.620.1 runtime from the application directory or local toolchain cache. See [DX12 setup and fallback](../../docs/native/toolchain-discovery.md#windows-dx12-performance-runs). To build a separate local zip with the runtime already beside the worker, extract 1.620.1 to `target/agilitysdk`.

```powershell
./scripts/ps1/build_blender.ps1 -Blender "F:/Blender/blender.exe" -AgilitySdk "target/agilitysdk"
```

Install `target/blender-620/tileink-windows-x64.zip` from disk. This version packages Microsoft's signed x64 `D3D12Core.dll` and exports the SDK selection from the DX12 executable at startup. The renderer and NGX share the same runtime. The standard package and any system-wide settings stay unchanged. A worker path override takes precedence over the bundled worker.

With the per-user runtime installed, the default Demo build needs no additional flags. Adjust the path if you set `CARGO_TARGET_DIR`.

```powershell
cargo build --locked --release --manifest-path ../tileink_demo/Cargo.toml
if ($LASTEXITCODE) { throw "Demo build failed" }
$player = "../tileink_demo/target/release"
& "$player/tileink_demo.exe" target/scene-player/Demo --rr
```

Both DX12 and Vulkan use hardware opacity micromaps when supported for eligible posed meshes and for rigid cutouts with repeated UV triangles and compatible BC7 alpha tests. Unknown coverage still goes through the shader. No export flag is needed.

### Optional NVIDIA bridge

With the Vulkan SDK installed, run `./scripts/ps1/build_ray_filters.ps1 -AcceptDlssLicense` after reviewing the DLSS license. Alternatively pass `-VulkanHeaders` with the path to the include directory.

The ZIP contains no vendor bridge DLLs. The extension uses the same native SDK adapters as the renderer. For example, with existing bridges built in this checkout, start Blender from the following environment.

```powershell
$env:TILEINK_DLSS_RR = (Resolve-Path target/rr/Release/tileink_rr.dll).Path
$env:PATH = "$(Resolve-Path target/rr/Release);$env:PATH"
& "F:/Blender/blender.exe"
```

**Russian roulette** defaults to off. With Path and at least two bounces, it can terminate weak paths after the first indirect hit. Surviving paths receive reciprocal probability weights. Each glass or water transmission skips roulette for that event. Later reflection and diffuse events use the normal probability again. Camera samples and the bounce limit stay fixed, but noise can increase. Path can use both caches with roulette. Seed pixels skip roulette. A cache hit supplies the remaining indirect light. Other paths still use the selected threshold. The worker accepts `path_roulette` (optional, default `false`) and returns the effective flag in its reply.

For fused, filtered 1 SPP Path with rough non-emitting surfaces, no area lights, specular transmission, media or cache, the first survival test occurs after finding the indirect receiver and before shading it. Primary direct lighting and BSDF paths reaching the sky on this segment retain their full contribution. Other paths keep the post-shading decision.

**Survival threshold** sets the path throughput at which continuation is guaranteed. Lower values keep more indirect samples. The Blender field accepts `0.0001` to `1.0` and defaults to `0.25`. For example, `0.05` matches 5% in Studio. A path with largest throughput channel 0.025 then continues with probability 0.5. The probability has a floor of 1/8. The worker accepts an optional `roulette_threshold` and returns its effective value or `null` when disabled. To match the valley test with a 3.125% threshold in Studio, set **Survival threshold** to `0.03125` in Blender.

Use [test_path_roulette.py](test_path_roulette.py) with the two release workers to check the default, switching and restoration. Add `-- --rr` to the Blender command to check RR F history across switches with the local bridge.

For indirect lighting reuse, set **Samples → 1**, **Bounces → 2** or higher and **Lighting pixels → 100%**. Enable the **ORCA** and **SHaRC** checkboxes independently. Both default to off. **ORCA seed pixels** is a manual percentage in (0, 100], initially 6.25. **ORCA cell size** is the smallest cell edge in scene units, initially 0.0625. Both settings stay fixed until edited. The ORCA implementation is inspired by [ORCA](https://advances.realtimerendering.com/s2026/index.html) and needs no separate cache SDK.

At 1920 × 1080, 6.25% selects 129,600 seed pixels. All 2,073,600 pixels still trace their own camera ray. An eligible diffuse secondary hit can share a seed path's remaining radiance. Misses trace normally. Spatial sharing is approximate and can soften indirect lighting. A full ORCA seed budget bypasses ORCA. SHaRC can stay on. Disable both for independent paths. RR maintains its own history.

**SHaRC** reuses indirect lighting in a world-space grid. At 1080p it traces 32,400 extra update paths per frame, one per 8×8 region. The update can read the prepared primary hit and uses its own scene-linear brightness estimate to limit outliers. Every pixel still gets a camera path. With both caches enabled, ORCA sets the shared update percentage and the renderer tries ORCA first, then SHaRC. The caches trade extra memory and update time for fewer indirect bounces. Use Off for reference renders.

**NVIDIA NRC** is an independent, optional RTXGI integration. Follow [the setup instructions](../../docs/native/nrc.md) before launching Blender. Use 1 SPP, full lighting, at least two bounces and disable ORCA and SHaRC. The worker reports `nrc_active` after each frame. A missing library or unsupported device keeps normal tracing. Leave NRC off for references.

Worker requests use `cache: "Orca"`, `orca_seed_percent` and `orca_voxel_size`. Check `orca_active`, `orca_seed_pixels` and `orca_effective_percent` in the reply. The count measures selected pixels. Set `sharc: true` to request temporal reuse and check `sharc_active` and `sharc_seed_pixels`. Omitted `sharc` defaults to false for older packages. Use `cache: "Off"` with `sharc: false` for independent paths. Run `scripts/blender/test_orca.py` with the two release workers to check the add-on settings, pixel counts and bypass behavior.

RR uses DLSS Ray Reconstruction at native resolution. These settings apply to Tileink renders. Blender's Cycles denoiser is independent. Off is the default. Each F12 render starts with empty temporal history. Sequencing independent F12 images also restarts RR on every frame. Use **Render Animation** (Ctrl+F12) for temporal reconstruction. A viewport owns its worker. An animation retains its own worker per scene, view layer and backend until completion or cancellation, even with Persistent Data disabled. History starts over at a camera switch or nonconsecutive animation frame. The worker reply reports the accepted filter frame in `history_index` (zero on reset, null without a filter). A single frame can lose shadows or fine reflections with temporal reconstruction, so check the raw output as well.

## What crosses the boundary

See the [material compatibility audit](materials.md) for supported connections, silent defaults and the limits of water and foliage export.

* Each session owns a local child process, a private temporary directory, a scene cache and at most one in-flight request. The process reads versioned JSON on stdin, local mesh and texture files named by numeric IDs and one optional HDR environment. The only per-frame readback is a scene-linear float image. Stdout carries status and errors. No network service or project scripts are required.
* The dependency graph supplies evaluated meshes, curves, text, surfaces and instances. For each material slot, the bridge exports positions, corner normals and the active UV map in local space. Camera and transform edits reuse GPU meshes. Material edits update instance parameters. Ocean waves can update a shared pose in place. Changing grid resolution requires a new bind mesh. Studio's own spectral ocean, physics and hull contacts are separate.
* The bridge reads a subset of Principled BSDF and Emission, including directly connected emission color textures. Unsupported links on Principled inputs generally produce a warning. Some settings, including Volume and Displacement connections, are ignored silently. The bridge supports a constant background or an equirectangular environment with yaw, point, spot, sun and rectangular lamps. Disk and ellipse lamps are approximated by rectangles. Complex shader networks, volumes, simulation attributes such as foam, arbitrary camera projection, render borders and multi-pass compositing are outside this version.
* The viewport reuses the worker until a backend change, cancellation or failure. It redraws on edits, without a continuous progressive render loop. Scene export, file exchange, linear image readback and Blender display are additional host costs. Native frame rates measure the separate renderer workload.

### Generated geometry and foliage

Blender runs the add-on, modifiers and simulations. Tileink reads their evaluated results through `depsgraph.object_instances`. Collection copies share a geometry stream per evaluated source and material slot. Geometry Nodes can produce both an empty host and separate instance meshes. Distinguish these by evaluated data identity, keeping the motion ID tied to the object, parent, slot and persistent instance path. For a deforming source, a fresh evaluated data ID triggers a new position and normal upload. The bridge checks the bind source, point and corner order, triangle loops, material slots, active UVs and a point-domain integer `id` attribute when present. A compatible update retains the native mesh and pose stream. The GPU uses the current triangle and barycentric coordinates to reproject the previous pose through the previous object and camera transforms. Topology or correspondence changes start new history. Without persistent point IDs, a generator must preserve point semantics under identical connectivity. Arbitrary remeshing cannot provide that guarantee.

The v2 worker protocol stores an indexed pose as a vertex stream and a shared triangle list. The exporter preserves triangle order, each leading corner and all UV seams. It shares other corners by point only when normals are point attributes and UVs agree within the material slot. Otherwise it reuses only identical Blender loops. A change to the normal domain also invalidates the layout. The worker still accepts v1 triangle streams. Update the extension and workers together when using custom executable paths.

Each request groups instances with identical shading inputs into one material row. Names, vertex counts and transforms can differ. Texture slots, glass, thin sheets, alpha thresholds and blending participate in the comparison. The worker reports the resulting count in `material_rows`. An instance changing to another existing row restarts history even if the material table itself stays unchanged.

Large animated meshes are exported in stable batches per material slot. One native pose texture holds 256 vertices per row across at most 16,384 rows. The bridge partitions the corner stream on complete triangles before indexing, with at most 1,398,101 triangles per batch. Fixed and authored clusters stay together. Batching preserves every corner, normal and UV. A stable layout retains each batch's pose identity on the next update. Batching does not reduce triangle count or cap overall VRAM. Run `blender --factory-startup --background --python-exit-code 1 -P scripts/blender/test_pose_streams.py` to verify boundaries, topology and pose updates.

Standalone stills use the latest evaluated mesh directly. Live RAW rendering and denoised rendering share deforming vertex streams. Switching filters resets the filter history and preserves the current pose. RR receives current-to-previous surface and reflected motion in separate textures. A rejected mirror path can no longer erase the motion of a thin foreground object.

For textured foliage the following two inputs have separate roles.

* Connect the same image's Color to Base Color and its Alpha through Math → Round to Alpha for a 0.5 cutout. A direct Alpha link uses the renderer's blend policy. A color texture alone leaves coverage opaque.
* Where Blender exposes Principled Thin Wall, a constant enabled flag maps Subsurface Weight to Tileink's thin diffuse transmission. The weight can come from a number, a Value node, an object scalar attribute or a small tree of Subtract nodes. This redistributes diffuse energy between sides of the surface. It does not model full subsurface transport or prescribe the resulting pixel brightness.

Cutouts use base, vertex and texture alpha. Round selects a hard 0.5 cutoff. Direct Alpha links use the renderer's blend cutoff for closest hits and continuous transmittance on shadow rays. Thin Wall controls backlighting independently.

Fixed-topology Blender poses upload two RGBA32F texels per vertex for position and normal. The raster and ray passes share this layout. The bind mesh supplies UVs and indices, and motion history retains the previous positions.

For diagnostics, launch Blender with `TILEINK_BLENDER_PROFILE=1`. The worker includes `timing` in each reply on timestamp-capable devices. `render_ms` covers the native render call through completion of its submissions, excluding stream transfer, asset upload and output readback. `gpu_ms` sums submission timestamps. `used_bytes` samples the backend's memory report after rendering, before readback. Leave the variable unset for normal rendering.

When bridge v2 resubmits an unchanged object list, the worker reuses the resident ray scene. It still evaluates GPU producers, updates acceleration structures and renders the current camera and lights. Changes to placements, image bindings, producer bounds, render settings or an incompatible LOD selection require a full scene submission. A timeline rewind that recreates GPU material pages also invalidates the old bindings. With `cluster_diagnostics` enabled the reply reports `resident_scene`. This reuse does not skip Blender dependency graph evaluation, Python export or display transfer. Timing-only replay excludes image readback and is not a viewport FPS measurement.

### GPU deformation providers (0.1.9)

Choose **Original (no LOD)** or zero pixel error for full detail. A GPU pose provider can opt into **Continuous LOD** with `GpuPose(..., lod_scale=scale)`. The finite scale must be at least one and must bound how much the deformation can amplify local simplification error over the animation. Include all poses in the local bounds. Omit the scale when no such bound is known. The mesh then retains its original indices. The worker selects an index level per placement while preserving the provider's original vertex order. Cutouts, blended surfaces, glass, emitters and custom materials retain their original geometry. Explicit ray clusters take precedence over automatic pose simplification.

A trusted add-on can call `tileink.register_pose_provider(provider)` and remove it with `tileink.unregister_pose_provider(provider)`. The callback receives the evaluated object and dependency graph. Return `None` to leave it on ordinary Blender evaluation. A single provider may claim each object by returning `tileink.GpuPose(revision, parameters, bounds, build)`. Never read shader code or executable paths from untrusted scene properties.

- Keep the hashable revision stable across parameter-only changes. Change it whenever the shader, bind point order, topology, UVs, input data, parameter layout or packet mapping changes.
- Supply 4 to 16,384 finite parameters in multiples of four and conservative local-space minimum and maximum positions. Reuse the same parameter length within a revision.
- At bind time `build(program, mesh)` receives the evaluated mesh. Use each output's `points` and `corners` to map exported vertices to the source mesh. A vertex can occur in several packet outputs. Copy required data during this call.
- Use `program.table` for finite RGBA32F data, `program.scratch` for intermediate storage and `program.dispatch` for each trusted HLSL pass. Bind reads in order, then one writable texture. Write every output texel, including padding. Each 512-texel row stores up to 256 vertices in adjacent position and normal texels. Use the same vertex order as the bind mesh.

See [the two-pass example](test_gpu_poses.py) for a complete provider including registration, invalidation and teardown. Automatic export still reads evaluated Blender geometry for objects without a provider. A simulation or Geometry Nodes graph needs its own GPU implementation to use this interface.

### Stateful providers and GPU materials (0.1.11)

A provider can set `GpuPose(..., step=scene.frame_current, coordinates=bind_uv)`. The optional `bind_uv(mesh, xyz)` returns one finite UV pair per bind point. Use `program.state(initial)` for a persistent pair of RGBA32F textures. Read the first handle and write the second. The worker swaps them after submission. A repeated step with the same streams reuses the results. Seeking, changing the bind revision or restarting the worker starts the simulation from its initial data. Change the revision to invalidate a previously simulated step.

Use `program.material(slot, width, height, base=0, surface=1, transmission=1, normal=2, factors=...)` to bind a stacked RGBA8 image. Indices are dense and start at zero. Base RGB uses sRGB encoding. Roughness uses linear green, metalness blue, transmission red and tangent normals encoded RGB. Factors still multiply the sampled channels. Write every layer in the producer. A later pass can read this image in the same GPU submission. The native equivalent is `Atlas::from_gpu_layers`.

[Tileink Fluid](../../plugins/fluid/README.md) is an independent example. Install both extensions, select the river and use **Physics → Tileink Fluid**. Play consecutive frames for the simulation. Solver settings and HLSL belong to the extension. The renderer only sees a compute program, texture layers and vertex streams.

## Regression tests

The [3D snapshot test](../../tests/transport_quality/README.md) renders the same procedural scenes with hybrid tracing or native Path RR F at 1 and 4 SPP. The Rust test supplies the camera, lights, triangles and materials to [the Cycles baker](bake_transport.py) once per new case. It saves one denoised 8192 SPP reference PNG. Normal runs reuse that file without starting Blender.

From a writable repository root, after packaging,

```powershell
$env:TILEINK_BLENDER_DX12 = (Resolve-Path target/blender/tileink/bin/dx12.exe).Path
$env:TILEINK_BLENDER_VULKAN = (Resolve-Path target/blender/tileink/bin/vulkan.exe).Path
& "F:/Blender/blender.exe" -b --factory-startup --disable-autoexec --python-exit-code 1 -P scripts/blender/test_emission.py -- dx12
& "F:/Blender/blender.exe" -b --factory-startup --disable-autoexec --python-exit-code 1 -P scripts/blender/test_emission.py -- vulkan
& "F:/Blender/blender.exe" -b --factory-startup --disable-autoexec --python-exit-code 1 -P scripts/blender/test_tileink.py -- --sdk
& "F:/Blender/blender.exe" -b --factory-startup --disable-autoexec --python-exit-code 1 -P scripts/blender/test_evaluated.py
```

Omit `--sdk` on hosts without the optional bridges. The test changes an Ocean modifier, moves objects, checks asset reuse, sends a bad protocol version, verifies recovery and rereads an F12 EXR. With the SDKs it also switches filters, checks RR indices through Ocean deformation, resets on a resolution change and runs Blender animation with Persistent Data disabled. With `TILEINK_BLENDER_PROFILE=1`, the worker also reports `timing.stages_ms` for each pass, summed across sample chunks. This excludes export, readback and file writing. See the [native plugins and benchmark](../../docs/native/render-plugins.md) for the native A/B matrix.

The evaluated-mesh test uses Blender's built-in Geometry Nodes, cloth and rigid body tools. It also checks a backlit textured sheet in Path on both backends. The thin-sheet test requires a Blender version exposing Principled Thin Wall. No third-party generators are required to run the tests.

---
title: Independent sampling
---

# Independent sampling

`tileink::scene3d::sampling` manages sample counts, locations, probabilities and weights. Creating a plan requires no GPU dispatch. In Studio, enable ray tracing per viewport.

Applications using one nearest-sampled color atlas can call `pbr::Atlas::set_point_path_program` to supply trusted HLSL for material detail, textured emission, sky radiance and medium boundaries. Each frame can update eight parameter rows and an optional data table. The optional `TI_POINT_REFLECTION` hook calls `ti_program_reflection` to composite transient effects in front of the nearest hit on reflected rays. Keep resource packs data-only. See `docs/native/point-path.md` in the source tree.

## Hybrid rendering

Optical passes and selected diffuse GI stages use RayGen when the device supports the dispatch. Other devices and software traversal use compute.

On DX12 and Vulkan, keep one `scene3d::hybrid::Renderer` per camera. Pass the PBR scene, output texture, view, `hybrid::Settings` and lights to `render`. The returned frame exposes HDR before the display transform through `linear()`. Use `report()` to check the actual intersection path, triangle count with opacity micromaps, denoisers, reconstruction method and input and output sizes. Call `reset()` or advance `generation` on camera cuts.

Primary visibility uses rasterization when available and camera rays otherwise. ReSTIR DI reuses direct light samples. The key light has its own shadow ray. Diffuse indirect lighting can use ReSTIR GI, ORCA + SHaRC, or NVIDIA NRC. Reflections can reuse matching screen hits from the current frame. Occluded and off-screen hits use the scene geometry. Set `Reflections::screen_steps` to zero to disable screen reuse. Hardware queries take priority. Static and rigid meshes can also use the software BVH if their source data is retained. GPU-only deformation is unsupported on that path.

Hybrid ray tracing supports RGB dispersion through closed dielectrics. `Material::dispersion` gives the offset from the central index to red and blue. For physical glass, set `Material::abbe_number` to the effective Abbe number and leave `dispersion` at zero. Path tracing and progressive Reference use the central index.

Path tracing and progressive Reference account for colored transmission through thin glass on direct-only analytic light connections such as point and spot lights. A connection through several sheets uses the product of their transmittances.

`RaySettings::thin_glass_direct_lighting` is enabled by default in Path mode. Disable it at runtime to select the ordinary shadow shader and restart the lighting history. Progressive Reference always evaluates this transmission.

Optionally set `Reflections::max_optical_bounces` to shorten a chain of camera reflections and refractions. Entry, total internal reflection and exit each count as one event. An emitter is still visible at the endpoint. Omit the setting to keep the internal step bound derived from `transmission_layers`.

`Reflections::max_roughness` limits the glossy reflection ray budget. Eligible clear-glass transmission uses the rear receiver's depth, normal, and motion for NRD independently of this limit. The front-surface reflection keeps its own signal.

For an occluded area light, diffuse reconstruction uses the distance to the blocker to preserve contact shadows.

A visible diffuse receiver can sample mesh emitters by way of a flat mirror in the current frame. Both segments are tested for visibility.

When rotating pose streams, pass the previous submission to `with_stream`. Tileink validates its identity and layout, then checks orientation changes locally so stationary pixels keep history.

Indirect light can end on a perfect mirror. A final visibility ray checks mesh emission and sky along its reflected direction. Diffuse and analytic lighting remain separate.

Hybrid rays retain their departure primitive even in cutout scenes. Unknown micromap regions still evaluate coverage. Software visibility reconstructs the hit on its triangle so nearby blockers can cast shadows without shadowing the source.

Diffuse receivers in a mirror sample mesh lights reflected by the last perfect plane. Visibility is checked on both legs. Finite mirror extent and tint are preserved, and unregistered emitters retain ordinary path sampling.

Guides follow successive perfect mirrors to a diffuse receiver and unfold position, normal and motion in reverse order. Emissive or rough reflectors keep their optical path.

For a diffuse object inside rough glass, four stratified samples of the first diffuse direction reduce grain from infrequent emitter hits. These continuations cost extra only on affected paths. Directly seen emitters retain the refractive guide.

Hybrid traces both lobes of a rough closed dielectric. When the two lobes share a specular filter, its footprint accounts for refraction and uses the nearer valid hit distance.

After a smooth internal turn, the diffuse guide follows the path to its receiver. Motion vectors account for the reflecting planes in both poses.

For a closed glass interface with both lobes enabled, Hybrid traces both sides of up to three secondary splits per camera branch. Beyond those splits it samples one side according to relative reflected and transmitted energy. A rear diffuse guide replaces only the through path and leaves internal reflections visible.

Hybrid calculates direct in-scattering in closed homogeneous media. With indirect lighting enabled, it also estimates multiple scattering up to the remaining optical depth budget, with at least one order. The phase ray stops at the next surface.

Inspect reflections and transmission separately with `ViewMode::Reflections` and `ViewMode::Transmission`. In Beauty, specular NRD can reconstruct both signals together. With indirect lighting enabled, sharp reflections can also reuse diffuse irradiance on the same receiving surface. The renderer clears this table every frame and allocates up to 10 MiB for it. A thin sheet accounts for both interfaces. Closed media retain individual boundary crossings.

A sharp mirror can show a material with both a glossy finish and a diffuse base. With current-frame irradiance reuse enabled, the renderer samples both responses over successive draws. Each draw follows one direction. Diffuse lighting can be shared with matching surfaces, while each pixel keeps its own highlights.

With indirect light and both NRD lighting filters active, Beauty can use an opaque diffuse surface behind a fully transmissive thin sheet to guide diffuse REBLUR. The renderer restores the glass surface guides for specular REBLUR. This uses the existing denoisers and gives the two surfaces separate depth, normal and motion information. Layered glass, strong highlights and unsupported motion still use the optical path. Narrow highlights may remain noisy in motion.

Diffuse NRD can filter the combined diffuse direct and indirect lighting signal. After a history reset, Tileink TSR gradually increases the weight of previous frames on stationary surfaces. It constrains color to the current neighborhood and reduces history weight during camera motion.


With per-pixel GI and REBLUR guides for the receiver behind glass, hosts can use `hybrid::Settings::glass_diffuse_reduction` to shorten diffuse paths behind thin sheets or open refractive interfaces. The option defaults to off. High glass coverage can reduce indirect fill behind the pane. Direct shadows and reflections use their regular paths. Full diffuse tracing resumes as glass coverage falls. Lumenfold adjusts the setting using completed GPU frame times.

With hardware ReSTIR GI, `hybrid::Settings::rear_matte_queue_mib` caps GPU memory for the behind-glass diffuse queue. The range is 0–128 MiB and the default is 128 MiB. The queue supports optics with diffuse and specular denoising disabled, and DX12 open interfaces with NRD receiver guides and a fixed continuation budget. Setting it to zero or filling the queue leaves the same paths in the original pass. In Lumenfold, find the slider under F7 → Advanced → Reflections and Transmission.

Hosts can give `hybrid::AdaptiveQuality` a target of 30–169 FPS and quality ranges for diffuse paths behind glass, rough reflections, and ReSTIR GI continuation. The controller adjusts individual budgets from completed GPU frame times and restores quality when there is headroom. In Lumenfold, the F7 home page has a slider for the frame-rate target. Use Advanced to enable adaptation and edit its ranges.

Use `ViewMode::Contact` to inspect short-range contact shadows from the main directional light. Set the search distance with `occlusion.contact`. Zero disables the contact pass's screen-space search. Use `ViewMode::Indirect` to inspect indirect lighting.

`restir_gi` selects the optional RTXDI ReSTIR GI preview for diffuse indirect lighting. Diffuse indirect lighting defaults to off in the Rust API. When selecting ReSTIR GI, set `TILEINK_RTXDI_INCLUDE` to the Include directory of the local SDK and configure the bounce, history, and neighbor budgets. Enable `RestirGi::continuation_roulette` to trace fewer continuation rays for multi-segment candidates. Fewer samples can increase indirect lighting variance. The option is off by default.

`orca_sharc` shares a seed pass between current-frame ORCA and persistent SHaRC. `nrc` uses the optional NVIDIA RTXGI NRC SDK and disables diffuse indirect lighting when the SDK is unavailable. ReSTIR GI also requires the RTXDI headers and hardware traversal. Select one preview at a time and check `report()` for the active method.

Select one reconstruction method. TSR accepts a per-axis scale of 50%–100%. DLSS offers DLAA, Quality, Balanced and Performance. FSR 3.1.4 offers Native AA, Quality, Balanced and Performance. Check `fsr_version` for the version reported by the active provider. It is empty when unavailable. Missing upscalers fall back to TSR. Diagnostic views run directly at output resolution.

### Denoising by signal

Set `Settings.shadows`, `diffuse` and `specular` independently for the key light’s soft shadows, direct diffuse lighting and reflections. Each accepts `Denoiser::Off` or `Nrd` (the default). Hybrid denoising runs separately from final anti-aliasing and does not use RR.

Under `Settings.filters.nrd`, use `common` for shared controls, `sigma` for shadows, and `reblur` for diffuse and specular lighting. This example sets the REBLUR history limit.

```rust
use tileink::scene3d::hybrid::{Denoiser, Settings};

let mut settings = Settings {
    diffuse: Denoiser::Nrd,
    ..Settings::default()
};
settings.filters.nrd.reblur.history_frames = 36;
settings.filters.validate()?;
```

Diffuse REBLUR requires Tileink NRD bridge ABI 6. If the library is missing or an older bridge cannot honor an override, the affected signals use the current frame's samples. Check `report()` for the active methods. Set `filters.nrd.common.split_screen = 0.5` to compare the input on the left with the output on the right for signals running NRD. Changing filter settings resets history.

## GPU light transport

The player waits for the current frame by default. With `--queue-ahead`, the CPU submits the next frame before waiting for the preceding frame. Tracing, RR and display processing stay in order on one GPU queue. This can increase throughput and input latency. Automatic exposure reuses each viewport's metering textures and recalculates the gain from the current image every frame.

RR receives surface motion and reflection motion separately. Smooth interfaces can also contribute transmission information.

Primary surface replacement (PSR) follows the reflected object when a mirror has one effective ideal reflection and allows virtual motion. Tileink separates camera-visible emission on that surface before RR, then composites it using the current frame's samples after a single reconstruction. This adds no history buffer. To anchor motion at a material's surface, set its motion block to `Full`.

Enable `RaySettings::path_guiding` in the live viewport or use `TRACE_GUIDING=on` with `reference_trace live`. Guiding samples directions from the previous frame in world space. Keep the radiance cache off when guiding.

Create one `scene::GpuTransport` per view. Live Path and offline Reference trace camera rays. Independent raster rendering remains available. Migrate legacy Hybrid requests to Path explicitly.

The built-in RR uses combined HDR, reverse-Z depth, both motion vectors, both albedos and packed normal/roughness. External plugins can request split lighting separately.

Each view shares one `bounces` limit across reflection, refraction and GI after the camera hit. It defaults to 4. Path can probabilistically terminate weak paths after the first indirect hit. Choose **Russian roulette** under **Indirect paths** in Studio, enable **Russian roulette** in Blender, or set `path_roulette: true`. Surviving paths receive reciprocal probability weights. Each sampled transmission through glass or water skips roulette for that event. Roulette resumes on the next reflection or diffuse scatter. The bounce limit stays the same. Camera SPP stays fixed, though individual frames can be noisier. This option defaults to off and has no effect below two bounces. Path can use ORCA and roulette together. A cache hit supplies the remaining indirect light. With roulette enabled, standalone ORCA uses the same survival probabilities and compensation for seeds and other pixels on the lightweight reconstruction path. General cache updates and SHaRC seeds still skip roulette.

For fused, filtered 1 SPP Path with rough non-emitting surfaces, no area lights, specular transmission, media or cache, the first survival test occurs after finding the indirect receiver and before shading it. Primary direct lighting and BSDF paths reaching the sky on this segment retain their full contribution. Other paths keep the post-shading decision.

**Threshold (%)** sets the throughput at which continuation is guaranteed. Studio shows 25% by default, equivalent to `roulette_threshold = 0.25` in Blender and Rust. At 5% (`0.05`), a path whose largest throughput channel is 0.05 always continues. A path at 0.025 continues half the time. The minimum probability is 1/8. Lower thresholds keep more weak paths.

Path and offline Reference both use Local. There is no schedule selector in Studio, Blender or Rust. Saved preferences for earlier schedulers are ignored. When the bounce limit is zero or one, the shader completes each sample without allocating a continuation queue.

Local packs surviving paths within 40×40 pixel regions, usually after the second indirect hit. With roulette off, Vulkan waits until the third indirect hit for standard materials without maps or solid media under environment lighting alone. Bands and samples share one full-precision path buffer. Samples accumulate in order, split caustic branches finish together and clustered lighting runs in screen order. Adaptive sampling, guiding, caching and denoisers keep their own eligibility rules. Scheduling leaves the direct lighting setting, sample budget and roulette policy intact.

Eligible Path configurations can specialize Local for a single directional light and the environment at 1 SPP with roulette off. The scene must use rough standard materials, fixed-level base color sampling and regular binary cutouts, with no specular transmission or volume media. Diffuse transmission through thin sheets remains available. Opaque surfaces keep an independent sampling dimension for light selection. The renderer rechecks eligibility when lights, materials or output requirements change.

DX12 and Vulkan use `PathEntry::Compute` by default for fused Local paths. Eligible single-sample Path renders perform the camera query, all bounces and RR guide output in one dispatch. Both entries use inline ray queries. Removing the queue can still increase driver-reported device memory.

For 1 SPP Path renders that prepare RR guides separately and use an NEE-AT Local queue, both lighting passes default to RayGen on compatible devices. Camera guides still use Compute. The dispatch limit applies to the padded tile grid. Call `renderer.set_path_entry(pbr::PathEntry::Compute)` to request Compute for both passes. The entry can affect floating-point rounding.

Eligible raw DX12 paths at 1 SPP trace the full dielectric path in a single RayGen dispatch. Standard untextured materials without alpha cutouts or volume scattering can use this entry and omit the continuation queue. Camera and bounce sampling follow the existing path. Explicitly requesting Compute selects the staged entry.

Each continuing path enters the queue once. Eligible full-pixel 1 SPP paths with separate RR guides, mesh emitters and a partitioned sky enqueue the outgoing ray. The second RayGen pass evaluates a miss against the sky or dispatches the committed triangle to ClosestHit. SER uses a termination hint. ClosestHit evaluates the material, NEE-AT, visibility and the next scatter. Remaining bounces run without further queue passes. Sample counts and bounce limits stay unchanged.

Hit dispatch is automatic on DX12 with DXR 1.2, SM 6.9, hardware reordering and a compatible DXC, and on Vulkan with the `VK_EXT_ray_tracing_invocation_reorder` feature. Devices lacking those capabilities and paths requiring extra segment state such as free-flight sampling or analytic panels retain inline traversal. Floating-point rounding can change subsequent adaptive light choices.

On Vulkan devices with update-after-bind support for every binding, each retired frame slot can reuse a recorded continuation launch for the same pipeline, descriptor set and grid. Each frame still updates resources and traces all rays. A pipeline or grid change requires a new recording. Partitioned acceleration structures and per-pass profiling use the same shader with direct command recording.

On SER-capable DX12 devices, the continuation uses the regular DXC if it supports SM 6.9. With the pinned 1.8 compiler, Tileink automatically looks for a side-by-side installation of `dxc-v1.9.2609`. On Windows x64, run `python .github/actions/setup-dxc/install.py --ser` from the repository root to install it. Without a compatible compiler the continuation uses ordinary RayGen. An explicit absolute path in `TILEINK_NATIVE_SER_DXC_PATH` takes precedence and an invalid override is an error. The first pass, Vulkan and other shaders keep the regular compiler.

Call `renderer.set_path_entry(pbr::PathEntry::RayGeneration)` to request RayGen. Unsupported devices, grids or algorithms use Compute. `renderer.ray_entry()` reports the entry used by the last published image. Changing the preference preserves history.

The current material palette and lights determine the shader variant. Volume work is omitted only when the entire palette needs no solid medium stack. Profile lookups are omitted when no IES profiles are bound. A change to the materials or profiles selects the corresponding variant on the next render.

Eligible RAW paths with separate dispatches pack the tile-relative pixel position and the instance slot into one word without rounding. More than 2²⁰ slots require the general record.

Local uses scene-wide checks to decide which fields to save. For standard materials without maps, the committed instance, triangle, barycentrics and distance let the next pass restore the hit without tracing the ray again. Under environment lighting alone a queued hit can omit the previous receiver. Nested standard glass retains the ordered instance stack and recovers indices of refraction from the material table. Texture footprints, shader graphs and free flight retain the full state they need.

```rust
use tileink::scene3d::sampling::scene::{
    GpuTransport, TransportMode, TransportSettings,
};
let mut transport = GpuTransport::new(&primary)?;
let mut settings = TransportSettings {
    mode: TransportMode::Path,
    ..Default::default()
};
settings.rays.max_bounces = 3;
transport.render(scene, &primary, &lights, settings)?.wait()?;
```

Keep the instance between frames and advance visibility and `settings.frame` together. Request matching guides with `signals(&primary)`. Radiance remains unfiltered.

Use `Light::lumens` for point, spot and rectangular lights, or `Light::lux` for directional emitters. Point sources accept Type C IES profiles with TILT=NONE. Decode Radiance RGBE panoramas with `GpuEnvironment::from_hdr`.

Use `scene3d::sampling::scene::Daylight::bake` to light traced surfaces with an Earth sky. The local zenith is +Y and the sun direction points towards the included solar disk. Cache the result and use `GpuEnvironment::rotated` for azimuth changes. Bake again when solar elevation, observer altitude or aerosol density changes.

`PathSampling::Stratified` scrambles a separate 2D Sobol sequence for each use, including camera jitter, light selection, lobe selection and scattering direction. With the same seed, pixel, frame and path settings, raising the budget from 128 to 144 SPP preserves the first 128 draws. Each render still computes the full budget. A few bright paths can increase the error in an individual image.

With `PathSampling::Adaptive`, set `adaptive_target_error` on `GpuTransport` or `pbr::RaySettings`. The default of 0.01 targets the predicted standard error of `log2(1 + Y)` after reducing samples, where Y is linear luminance. Zero disables early stopping. Budgets of 1 or 2 SPP use all stratified samples. Larger budgets require reliable history to drop paths. The fourth component of `allocation_history()` records the actual count. The method returns `None` when allocation is inactive. Short histories can miss rare highlights.

On DX12 or Vulkan, submit visibility, materials and lights, then call `GpuReferenceTracer::new(&primary)` and `render(scene, &primary, &lights, settings)`. Wait for the last submission before reading scene-linear RGB from `output()`. Alpha reports the valid sample fraction. Reject reference frames below one. Each call starts fresh and allows up to 32 secondary hits.

The repository stores individual 1080p PNGs by scene in `tests/transport_quality`. Each case shares one denoised Cycles 8192 SPP reference PNG. Follow that directory's README to run the Rust test with `quality-hybrid` or `quality-path`. Use the launcher in `tests` to review per-image Git changes in the gallery.

Path uses a single jittered guide position per frame. Up to three surface layers contribute to one set of guides for a single RR evaluation.

Continuous RR F at native resolution with full lighting coverage and stratified sampling uses scene density to choose the camera jitter period when radiance caches, path guiding and the caustic solver are off. If the instance-weighted triangle count exceeds eight times the pixel count when history starts, the camera cycles through 128 positions. The first eight match the regular cycle. This estimate includes offscreen geometry. The period stays fixed until history resets and the number of paths per frame stays the same.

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

Automatic exposure treats `RaySettings::exposure` as compensation. Fixed exposure uses `auto_exposure: None`. The display pass meters reconstructed scene-linear HDR before UI composition and preserves `ray_output()`. The automatic gain is bounded first, then compensation is applied and the total is limited to ±6 EV.

`renderer.set_ray_metering(None)` keeps the log-average meter. Use `renderer.set_ray_metering(Some(pbr::RayMetering::default()))?` to enable a 64-bin histogram while automatic exposure is active. The default keeps the central 5–95% of weighted pixels and gives the screen centre extra weight. `EyeAdaptation` independently controls the speed toward bright and dark scenes. Set `adaptation` to `None` for an immediate response. After a cut, call `renderer.reset_ray_exposure()` to use the next reading immediately. With manual exposure, neither meter runs.

Built-in `RayFilter::Rtxpt` accepts `set_super_resolution` with `SuperResolution::Quality`, `Balanced` or `Performance`. The optional runtime supplies the tracing size. One RR pass reconstructs to the target size. DLAA, Off and bridges without sizing support keep native resolution. Resubmit the scene after switching modes. `ray_transport_output()` exposes the actual tracing size. `RayLightingRate` controls stochastic lighting coverage within that input.

`set_path_tuning` validates `PathTuning` before applying changes to roulette timing and minimum survival, NEE-AT candidates, ORCA lookup and SHaRC updates. `PathTuning::default()` restores the original policy.

## NEE-AT light sampling

`pbr::Material::exclude_from_nee` defaults to false. Opting in passes direct light through a cover while keeping camera and continuation visibility. This artistic control can bias lighting.

NEE-AT selects lights on DX12 and Vulkan. Forward draws and reverse MIS use matching discrete probabilities from current light power. One light takes unit probability. A pair can use exact local scores. Single-sample stratified paths can still supply feedback during cache updates and lookups. Adaptive, guided and offline paths use proposals independent of previous feedback.

Stratified Path with joint MIS and no cache, guiding or caustic branching enables local feedback. All samples share the current table. Feedback advances once per frame. Nearby triangles of comparable power and consistent orientation can share a sampling entry. Sampling resolves the original triangle, texture and visibility. Edits respond to current power.

Each 8×8 tile stores 64 pixel votes and 64 stratified samples from nearby 2×2 neighborhoods. The frequency of each light in the 128 entries determines its local probability. Reprojection requires matching object and depth. Surface candidates use the directional BSDF density and peak color channel. Mesh emitters compete using a power estimate. Only the selected sample resolves its emission texture and opacity. By default, five candidates compete for at most one visibility query per direct estimate. A valid tile supplies three local draws alongside two global draws. At the first surface a nearby world-space light can take one of the local slots. Without valid history this spatial candidate remains available and the other draws use the global distribution. Wide cones and volume events use only global draws. In scenes with transmission, a nearby emitter can guide the first diffuse continuation through real interfaces. Direct and BSDF estimates use matching proposal probabilities. Only sampling preferences persist. `nee_at_history_index()` returns zero on a reset and `None` without feedback or when fewer than two lights are active.

All modes support emissive textures on PBR materials. Four subtriangle centroids estimate each triangle's power. Direct samples and ray hits evaluate the texture at the actual interpolated UVs.

## Lighting pixels per frame with RR

`pbr::RaySettings::lighting_rate` selects the pixels that trace lighting paths each frame. Camera visibility, visible emission and RR guides retain native resolution. RR uses DLAA with equal input and output dimensions. The default traces lighting at every pixel.

| `pbr::RayLightingRate` | Percentage | Lighting samples per complete 2 × 2 quad |
| --- | ---: | ---: |
| `Full` | 100% | 4 |
| `ThreeQuarters` | 75% | 3 |
| `Half` | 50% | 2 |
| `Quarter` | 25% | 1 |

Selected pixels rotate over time. Their lighting receives inverse probability weighting. Lower rates add noise, especially on moving edges, highlights and newly visible surfaces. Switching rates resets RR history. At 1080p, 75% permits up to 1,555,200 lighting paths while still producing guides for 2,073,600 pixels. Only part of the rendering cost scales with the percentage.

Below 100%, use RR with Path, one stratified sample and joint MIS. Disable radiance caching, path guiding and caustic branches. External plugins opt in through `supports_sparse_lighting`. Use **Lighting pixels** in Blender or open **F12 → Rendering → Lighting pixels** in the scene player. ORCA has a separate seed percentage that controls how many paths populate the indirect lighting cache.

## Interactive reference rendering

Enable **F12 → Rendering → Reference → Progressive** in the Demo. Moving the camera shows live frames. Once still, Tileink holds the pose and animation time and accumulates independent scene-linear paths with the current bounce limit. The reference bypasses live denoising and radiance caches. **Select region** restricts sampling to the dragged rectangle while preserving full-frame projection, texture filtering and sample addresses. Choose **Full frame** to clear the region.

In **Wipe**, the frozen live frame is on the left and the reference is on the right. Drag in the viewport or adjust **Divider**. **Error heatmap** shows the mean absolute sRGB channel difference per pixel under shared exposure and tone mapping. Black indicates agreement, red marks the selected **Heat scale** or higher, and magenta flags invalid paths. Noise in an unfinished reference affects this difference.

**Target SPP** defaults to 4096. Raise it to continue sampling. The adjacent download icon exports the linear region as EXR. **Noise limit** allows early stopping based on estimated relative standard error in luminance. Hiding the panel keeps sampling. Turn off **Progressive** to release the film. Rust applications use `Renderer3D::begin_ray_reference`, then `advance` to accumulate and `present` to compare. Recreate the session after a new live frame.

- **Noise heatmap** shows the standard error of linear luminance relative to its mean. **Heat scale** sets the red endpoint.
- **Confidence** scores stability from sample count and noise relative to **Noise at 50%**. The scale only affects scoring. Black indicates high stability. Red indicates low or unknown stability. The score cannot measure systematic error.
- Select **Pixel Inspector → Pick pixel** and click in the region for linear RGB, noise, sample count and first-hit material values. The adjacent icon exports JSON including available RR guides and a separate replay of the first reference path. Esc ends picking.

Use `advance_batch` to advance all pixels by up to eight samples between previews. Use `ReferencePreview::Noise` or `ReferencePreview::Confidence` for the maps and `inspect_pixel` for a snapshot.

## Render layers and linear EXR

In the Demo press F12 and open **Rendering → Diagnostics**. **Render layer** selects Beauty, Raw, Direct, Indirect, Emission + sky, Diffuse, Reflection or Transmission. **RR inspection** selects the actual RR input and output, diffuse and specular albedo, normal, roughness, depth, motion or reflection motion. Click the download icon beside the active dropdown to export that view as a single RGBA32F EXR before display processing. Depth keeps reverse device Z. Motion keeps normalized UV displacement.

Lighting components share the same frame's path samples and retain pre-RR noise. Use 100% lighting and disable radiance caches. RR guides require RR. F12 controls panel visibility. Return to **Beauty** to disable inspection and release the extra textures. Rust callers can use `Renderer3D::set_ray_view` and `capture_ray_view` to inspect the same frame without extra rays or RR evaluations.

## Optional NVIDIA NRC indirect lighting cache

Enable **NVIDIA NRC** in the Demo F12 cache panel or Blender, or set `RaySettings.nrc = true`. It defaults off. Use full lighting, Path, stratified 1 SPP and at least two bounces. Turn off ORCA and SHaRC. NRC learns online from the view's paths and replaces eligible indirect path tails. Lighting can drift while the network learns a new scene. Training consumes GPU time and memory.

On Windows build the local adapter with `scripts/ps1/build_nrc.ps1` and set `TILEINK_NRC` to its absolute path. Missing libraries and unsupported devices keep the ordinary path. Check `Renderer3D::nrc_active()` or the benchmark field `nrc_active` for actual use. The SDK ships separately.

## ORCA and SHaRC indirect lighting caches

`RadianceCache::Native` is the default and appears as Off in the UI. Pass `RadianceCache::Orca { seed_percent: 6.25, voxel_size: 0.0625 }` to `GpuTransport::set_cache` or set `pbr::RaySettings::cache`. The percentage controls the seed pixel count. The cell size gives the finest grid spacing in scene units. Every pixel traces a camera ray. Eligible diffuse secondary hits can share indirect light from this frame’s seeds. Misses continue tracing. Sharing can alter indirect detail. Use Off for reference frames.

Use Path, stratified sampling, 1 SPP and at least two bounces. Disable guiding, caustic splitting and photons. Set a positive percentage up to 100%. A 100% seed budget bypasses only ORCA. Temporal denoising retains its own history.

Standalone ORCA supports lightweight reconstruction at full lighting coverage with 1 SPP, a separate camera guide pass, Local scheduling, NEE-AT, core texture maps and simple BSDF lobes. Each region selects one of two symmetric seed candidates, favoring the larger diffuse sampling probability. Narrow reflections and refractions continue tracing. Eligible first indirect hits evaluate emission, mapped material properties and normals before probing the finest cell and its parent. A hit skips full scattering, light sampling and later bounces at that point. Misses continue tracing. Other ORCA configurations, including combined SHaRC updates, keep the five-level grid.

Use `RadianceCache::Native.with_orca(true).with_sharc(true)` for both caches. On its own, `RadianceCache::Sharc` traces one update path per 64 pixels on average, or 32,400 at 1080p. Updates can reuse the prepared primary hit, limit outliers using scene brightness and propagate lighting to the three preceding vertices. A valid estimate from an earlier frame can end an update early. The grid uses world position, distance level and geometric normal orientation. When the camera translates, new cells can borrow history from an adjacent level. Every pixel still gets a camera path. Reuse requires an eligible indirect surface and a sufficiently wide ray footprint.

With both caches enabled, the ORCA percentage sets the shared update budget. Updates can reuse SHaRC history. Rendering tries ORCA first and SHaRC on a miss. Each path can substitute its remaining radiance only once. This independent implementation requires no NVIDIA cache SDK. Its speed depends on how many bounces the cache saves. Off allocates no cache grid.

## GPU scene queries

Use `device.supports_ray_queries()` to check for DXR 1.1 or Vulkan inline queries with non-uniform storage buffer indexing. Request `PresentationOptions::ray_queries` on Vulkan presentation devices. Use the existing `Scene3D` or `pbr::Scene` as `scene`. Set `target_id` to a scene ID or material instance `motion_id`. Supply finite camera matrices with clip depth from 0 to 1.

For deforming meshes that share a repeating alpha mask with a positive cutoff, Tileink can use opacity micromaps to discard fully transparent regions. The original shader still evaluates leaf edges and uncertain regions. Vertex position updates reuse the maps. A change to the transparent regions triggers a rebuild. Continuous blending keeps its original evaluation.

Vulkan requires the opacity micromap extension enabled at device creation. DX12 requires DXR 1.2 and a runtime that supports the pipeline flag. Windows x64 MSVC builds of the Demo, Blender worker and shared test host prefer the verified Agility SDK 1.620.1 beside the executable or in the user toolchain cache. A missing or mismatched core selects the system runtime. Eligible DX12 continuation shaders automatically use an available DXC 1.9. Devices without hardware reordering or micromaps retain the corresponding ordinary paths. Imported devices retain the host runtime.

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

RTX MG supports original geometry and continuous LOD. Rigid instances can reuse selected pages at a fixed view and projection. Moving the camera or zooming triggers a new selection. If page expansion would exceed the 24-bit query ID capacity, each large repeated rigid mesh selects shared geometry by projected error. Each group satisfies its strictest member. Partly visible and offscreen copies of these meshes retain their original geometry and can share the top-level acceleration structure with selected pages. After sharing, the renderer checks the remaining ID capacity so other meshes can still replace individual pages when space permits.

When a TLAS includes fixed clusters or a deformation stream, full-resolution static LOD sources and rigid cuts packed from multiple pages can use ordinary triangle BLASes. Independent pages and deformed meshes still use clusters. Both representations use the same selected triangles. If a packed cut is the only geometry, requesting RTX MG still builds clusters.

`clas_pool_mib` and `geometry_pool_mib` each default to 2048 MiB and grow on demand. Zero disables idle retention in the respective pool. Current views and pending commands can exceed the target. `ctx.mega_geometry_usage()` reports managed cluster acceleration bytes and vertex/index bytes. Textures, atlases, scratch, TLAS and RR have separate allocations.

Use `SamplingDevice::supports_opacity_micromaps()` to check hardware support. Tileink bakes opacity micromaps (OMMs) on eligible cutouts. Posed meshes can use binary UV0 corners in any order. Rigid triangle meshes can use arbitrary repeated UV triangles when the map and index data fit the geometry budget and every shared instance has a compatible BC7 alpha test. Only regions proven fully transparent are skipped. The shader handles uncertain coverage, conflicting instances and devices without OMM support. `view.opacity_mapped_triangles()` counts each shared mesh and pose once.

The shared UV table works on devices with inline ray queries even when OMMs are unavailable. For rigid cutouts with repeating block-compressed masks, Local can read all three full-precision UV0 corners from a shared table. Every masked mesh must qualify and the table must average at most 8 bytes per triangle. The original vertex reads remain available for deforming meshes, vertex opacity and expensive layouts.

**Geometry detail is independent of ray acceleration.** Build a hierarchy with `Mesh::with_continuous_lod(ctx, vertices, indices, attributes)?`. A `pbr::Scene::max_error_pixels` value of zero retains the original triangles. A positive tolerance lets rasterization and tracing use the same complete set of pages. `Renderer3D::ray_scene()` exposes the actual selection from the last ray draw. Standalone `Scene::queries` follows the caller’s query policy. Hits retain the source instance ID. Triangle indices on simplified surfaces are local to the current page.

`Renderer3D::set_lod_cache_budget(bytes)` limits inactive page buffers and their static bottom-level acceleration structures together. The default is 64 MiB. Zero releases idle pages. Active geometry keeps the requested detail. Projected geometric error cannot bound changes in a magnified reflection or a cast shadow. Use zero error for reference renders.

For evaluated poses, `deform::Stream::from_lod_vertices(&mesh, vertices)?` tracks displacement relative to the bind mesh. Instances sharing a pose use the finest requested level per group. Missing bounds retain full detail. Animated RTX meshes reuse cluster templates where possible. Clusters with opacity micromaps use direct builds. Both paths update only clusters with changed positions.

For positions and normals evaluated outside Tileink, use `deform::Stream::from_evaluated_vertices` to create a 32-byte pose per vertex. Call `update_vertices` in bind order while topology stays fixed. Snapshots return zero tangents. For GPU skinning or morph targets, allocate a 48-byte pose with `Deformer::stream` or `Stream::from_vertices` so the deformer can write tangents.

For multiple streams, keep a `deform::VertexUploads::default()` across frames. Submit each changed stream once in bind order with `uploads.submit(&[(&stream_a, &verts_a), (&stream_b, &verts_b)])?`. Empty batches, repeated targets, mixed devices and invalid poses fail before submission. You can reuse the CPU staging memory immediately and draw on the same queue. For GPU skinning, pass the same `&Pose` to multiple parts in `deform::evaluate_batch` to share joint matrices while producing separate vertex streams.

In Path mode with a standard TLAS, material parts that move together can share one BLAS. Motion history stores one transform per compound instance and retains separate hit IDs and vertex poses for its parts. If grouping changes across consecutive frames, reprojection resolves transforms using the previous grouping. DX12 batches the resource transitions for independent pose copies within each build phase and completes the copies before building acceleration structures.

Once a standard TLAS has been built, pose changes alone preserve both the instance descriptors and shader instance table. In this case `SceneStats::upload_bytes` can be zero. It excludes separately submitted vertex uploads. Changed meshes still update bounds and acceleration structures, and temporal reprojection can still use previous vertices.

Path accepts a `TlasPolicy` in `pbr::RaySettings::tlas` independently of `geometry` and mesh detail. Inspect `tlas_mode()`, `partition_count()` and `acceleration_bytes()` on the snapshot returned by `renderer.ray_scene()`. The `stats().partitions_touched_upper_bound` field bounds the number of partitions touched. Partitioning can avoid work in unchanged regions and can also affect traversal. Measure build time, lighting and the whole frame separately.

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

Use `edit_transforms` for sparse fixed-topology edits by slot. For a standalone batch of rays, `GpuQueries::run` writes each closest hit to the corresponding input pixel. Invalid rays have hit status -1.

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

- `LightSelection::NeeAt` uses the current NEE-AT distribution by default. Importance multipliers affect selection only.
- `LightSelection::ReGir(LightGrid::default())` shares a bank of resampled candidates in each cell of a fixed world grid. The origin specifies the minimum corner.
- `LightSelection::ReGirClipmap(LightClipmap::default())` follows the camera with four nested grids. Each successive level doubles the cell size. Newly exposed cells refresh immediately. Other slots rotate over `refresh_period` frames. A light list change refreshes the entire grid. Both grid modes draw candidates from NEE-AT and use it directly beyond the outer bounds.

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

Multiply by W. For rectangles, triangles and sky, also divide by the conditional density. Discrete directions have a zero density marker. W is the inverse selection probability for an independent NEE-AT draw and the streaming RIS weight for grid proposals. Count blocked and null draws in the budget.

### GPU deformation with fixed topology

Use `deform::evaluate_gpu` to write compact pose streams in one submission. Supply the shader, static inputs and bounds that enclose the animation. Keep vertex order and UVs stable. On DX12 and Vulkan, `Mesh::with_pose_levels` can share a pose across multiple index levels. Rasterization, shadow rays and reflections use the level selected for each placement by projected error. Include offscreen casters. Make the original vertices resident before selecting zero error for full detail.

On DX12 and Vulkan, `deform::evaluate_gpu_resident` can write directly to resident ray vertices. Match each `GpuDestination` on every call. Use the existing texture layout for `Atlas`. For `Vertices`, bind a writable byte-address buffer and store `(position, 1)` and `(normal, 0)` as two `float4` values at byte offsets `32 * i` and `32 * i + 16`. Write the final row including padding to 256 vertices. Handles belong to this batch only. Texture-only plugins can continue using `deform::evaluate_gpu`.

For animated instances outside the frustum, `PoseView` estimates geometric error from the width of a one-pixel camera cone at the nearest distance to the motion bounds. It accounts for scale and shear. Each placement keeps the selected geometry through subsequent bounces. The tolerance does not bound color error. Use original detail when curved reflections magnify the subject or when rendering references.

With the Rust wind plugin, put trunks, branches and blades in separate `lod::Surface` packets to bound motion and simplification independently on one rig. The plugin can fit isolated narrow or folded strips with a common pivot. Call `Model::prepare` with all views and placements after changing the camera or tolerance. A zero-error view restores the original vertices and normal neighborhoods.

The shared geometry system selects the wind levels generated by `Model::new`. With continuous LOD and a positive tolerance, each instance can select from the available levels. Both triangle BLAS and RTX Mega Geometry use that selection. For original geometry, set both the `PoseView` tolerance and the scene’s `max_error_pixels` to zero, call `prepare` and bind the restored meshes.

Submit the scene once with `Scene::render_rays`. For changes limited to poses, the camera or analytic lights, check `Renderer3D::can_render_ray_poses(view)` before calling `render_ray_poses`. Resubmit the scene if a required level is missing or if placements of deforming meshes, materials, mesh lights, target size, bounds or settings change.

Use `Renderer3D::render_ray_transforms(&target, view, &lights, &[(index, model)])` for rigid placements. First submit a scene without deformation streams and with `max_error_pixels = 0.` through `Scene::render_rays`. Each zero-based index refers to `Scene::instances` in the most recent full submission. Supply absolute object-to-world matrices. Omitted instances keep their previous placement. Duplicate or unknown indices and singular or non-affine transforms reject the batch. A new full submission restores the caller's placements.

**Preparing streamed geometry**

On DX12 and Vulkan, call `renderer.prepare_ray_meshes(&[&mesh_a, &mesh_b])?` for each nonempty batch of resident static triangle meshes as it arrives. Limit the number of outstanding submissions and retire each one. Keep the same mesh objects alive for the complete scene submission on the same renderer. Queue ordering allows the host to continue without waiting after every batch. Preparation leaves the visible scene and its history untouched. Changes in geometry or acceleration format and eviction from the geometry cache may require rebuilding.

Enable `renderer.set_ray_streaming(true)` separately for changing membership. Use stable, unique motion IDs and reset history at camera cuts or world changes. On Vulkan devices with partial binding support and sufficient descriptor capacity, this also reserves geometry slots and lets point-sampled masks switch between cached UV charts and vertex reads without changing the shader variant. The table can grow past its reservation. Other devices continue to size the table on demand.

Call `NativeContext::set_runtime_cache_directory(&absolute_path)?` before creating devices or starting compiler threads to select a trusted, writable local directory. Contexts in the same linked runtime share the choice. The `runtime-shaders` and `native-pipelines` subdirectories store shader binaries and device-specific pipeline caches. The `TILEINK_NATIVE_SHADER_CACHE_DIR` and `TILEINK_NATIVE_PIPELINE_CACHE_DIR` environment overrides take precedence independently. Applications that omit the call retain their original defaults. Changing the configured root requires restarting the process.

On DX12 and Vulkan, `Renderer3D::render_ray_meshes` replaces individual rigid meshes in a resident scene. First submit the full scene with `max_error_pixels = 0.` and an ordinary TLAS. Each edit pairs an instance index from the last full submission with a `&Mesh`. Other instances can animate. Replacements preserve transforms, materials and motion IDs. They require a dedicated, fixed mesh slot with standard `Vertex` data. Use a full submission for alpha-tested, deforming, aliased, shared or grouped slots and for scenes with mesh emitters, virtual pages or a partitioned TLAS.

Use `scene3d::streaming::GeometryStream` to load these meshes on demand. Retain the same `MeshPage` handles across frames. Pass every active streamed slot to `Renderer3D::render_streamed_rays`, including off-camera geometry needed for shadows, reflections and indirect lighting. A miss waits for the exact mesh. Required read and validation failures return an error. Optional `prefetch` hints affect only when preparation starts.

`StreamBudget` limits worker count and sets host and device cache targets. Enable GPU timestamps and retire frames normally to schedule early uploads using measured CPU, GPU and transfer costs. Without timing data or device headroom, hints only prepare host data. Eviction starts with idle pages and accounts for their BLAS leases. Visible work may exceed the target. Outstanding submissions keep their own resources until retirement.

On DX12 and Vulkan, small immutable meshes uploaded together can share device memory. Rigid moves in a retained standard TLAS reuse mesh addresses and material data. A batch uploads a 16-byte header and 52 bytes per changed instance, preserving FP32 transforms. PTLAS continues to update partitions.

The Path viewport can combine repeated, adjacent posed parts into one bottom-level BVH while retaining individual materials and poses. All occurrences must share the same part order and matching transforms and query policies. Independent part transforms invalidate the grouping. With a standard TLAS, `BuildPolicy::pose_top_refits` controls the top-level update age independently of bottom-level maintenance. Eligible filtered Local paths can run in one dispatch at one stratified sample per pixel, including fixed base-level texture reads with no emissive surfaces or solid media.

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

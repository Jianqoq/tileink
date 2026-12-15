# Ray queries and lighting

Tileink owns ray traversal, sampling, filtering and queue lifetimes. An application supplies meshes, placements, materials, lights and a camera. The Bevy adapter extracts those values from the world. A host can use the native APIs without Bevy.

## Choose the work for a frame

| Mode | First visible surface | Subsequent lighting | Typical use |
| --- | --- | --- | --- |
| Hybrid RT | Raster depth and PBR | GPU rays for shadows, reflections and indirect light | Interactive play |
| Live camera paths | Primary rays | Up to three surface hits per path with explicit direct lights | Preview and comparison |

Studio exposes these two modes under **Render → Lighting → Ray tracing…**. Ray shadows default to on in Hybrid RT. Disabling them removes the shadow contribution. Legacy cascades, shadow atlases and page controls have been removed. FSR and DLSS operate on the viewport before compositing UI.

Both modes use a single provider selected with `Renderer3D::set_ray_denoiser`. Choose `ReconstructionMode::Raw`, `Nrd` or `Dlss(RayPreset::Auto)`. Each camera owns its history. On the raw path a static view accumulates up to 32 HDR samples and then blends each new sample at 1/32. Moving the camera restarts this average. A separate device and sample budget serve still export.

Live paths send depth, motion, normals and roughness from the primary intersection to the selected provider. NRD REBLUR filters diffuse and specular transport separately before fog. Direct lighting, emission, sky and the analytic solar reflection bypass this filter. RR reconstructs the full HDR result after fog and takes the place of the viewport upscaler. Noise can remain on waves and moving silhouettes can lose fine detail. Check a moving sequence as well as the static image.

Successive random fields must remain independent after accumulation saturates. Advancing the seed by a single pixel reused the neighbouring sequence and created horizontal bands. The path counter now advances by an odd Weyl increment before hashing. Fog uses the primary intersection distance carried in HDR alpha, so an underwater mesh cannot set the fog endpoint for a water pixel.

## Device selection and scene ownership

Use `NativeContext::supports_ray_queries` to check the active logical device. `pbr::trace::Traversal::Auto` selects inline queries on capable devices and GPU compute traversal otherwise. An explicit hardware request returns an error when unavailable. Direct3D uses DXR 1.1 and Shader Model 6.5. Vulkan uses acceleration structures and KHR ray queries. Imported devices without known feature enablement use the compute fallback. Metal uses the Metal intersector API and requires validation on Apple hardware.

Build one `trace::Mesh` per unique triangle source and one `trace::Instance` per placement, then pass a `trace::Scene` and `trace::RayEffects` to `Renderer3D::set_ray_effects` before rendering. Camera and light changes reuse immutable geometry. Native structures are rebuilt for changed placements. Compute traversal uses a stackless two-level hierarchy with escape links. The CPU prepares geometry and descriptors. GPU shaders evaluate intersections and radiance. Submissions retain the resources until the queue retires them.

## Realtime estimation

- **Main light** samples a disk around the light direction and traces a visibility ray. The angular radius controls penumbra growth. Point and spot lights test visibility only as far as the light.
- **Reflection** samples the visible GGX distribution using a stretched incident direction and a spherical cap. **Indirect** uses a cosine-weighted hemisphere. Both evaluate one surface bounce with emission and a shadow-tested main light. Misses retain the existing environment contribution.
- The renderer sends linear depth, world normals, perceptual roughness, motion, shadow penumbra and radiance with hit distances to a separate reconstruction pass. Geometry, lighting changes and camera cuts reset the per-view history.
- The depth prepass keeps its RGB24 convention. On ray and contact-shadow frames it uses covered alpha codes for a reciprocal-depth correction. Unprojection from camera-relative rays and clip W avoids high-frequency self-shadowing with narrow near planes.
- Secondary hits use rigid geometry and constant material factors. Alpha tests use the factor, without per-texel holes. Blended and transmissive instances are excluded from this opaque approximation. Skinned or morphed geometry can differ from the raster pose.

## Realtime reconstruction

Without a compatible provider the renderer can show **Raw rays**. At one path per pixel, individual moving frames can look very noisy.

- The [NRD v4.18.0](https://github.com/NVIDIA-RTX/NRD/tree/v4.18.0) bridge runs SIGMA for the main light and REBLUR for selected diffuse and specular signals. Tileink supplies a packed 10:10:10:2 normal guide, penumbra radius, and YCoCg radiance with normalized hit distances. Distant hits blend back toward environment lighting as the normalization range is reached. Native view attachments cost 92 bytes per pixel including the stacked material inputs, plus a 4-byte normals attachment when needed. SDK history and scratch allocations are additional.
- The optional [DLSS RR integration](https://github.com/NVIDIA/DLSS/blob/9981c6350dc58c0ce21f024fd65e31e851c31689/include/nvsdk_ngx_defs_dlssd.h) uses NGX on a compatible Windows device. Check `NativeContext::supports_dlss_ray_reconstruction()`. A result from the driver for this logical device gates the Studio controls. Request `ReconstructionMode::Dlss(RayPreset::Auto)` or choose D, E or F. These are **model hints**. The driver can override the requested preset. F is the SDK's RR2 default. With Super Resolution off, RR uses native resolution. With both enabled, a single DLSSD evaluation reconstructs the higher-resolution image. Neither mode generates frames.
- RR takes noisy HDR after environment and ocean shading and before bloom, lens effects, display mapping, particles and UI. It bypasses NRD and post AA, applies its own jitter, and restores the original coverage because the reconstructed RGB has no reliable canvas alpha. In Hybrid RT the normal prepass writes diffuse and specular guides into two additional FP16 targets in the same draw. Transparent surfaces, procedural water and fast deformation have less precise motion and guides than rigid opaque surfaces. Screen-space motion uses camera reprojection, with a history reset on rigid scene changes.
- Give each moving rigid instance a stable nonzero `trace::Instance::with_motion_id`. The Bevy adapter uses the same key as the raster surface. The camera path kernel transforms the first world hit into the previous pose before projecting it into the previous view. A BVH rebuild or gradual change in sun direction can then retain wall history. Duplicate IDs, changes to untracked poses, mesh or material changes, and abrupt lighting changes discard history. Use `Renderer3D::reset_history` for an explicit camera cut. This rigid transform does not track individual deforming vertices or water waves.
- Inspect `Renderer3D::ray_reconstruction()` after rendering. A saved DLSS request on an unsupported device selects NRD when available. Studio and games use the shared `Settings::denoiser` and `Settings::rr_model`. Bevy games can read `ReconstructionSupport` after device creation. Cloudstep exposes these preferences in the pause menu and saves them with the player profile.

### Super Resolution

Select native FSR, DLAA or the FSR and DLSS Quality, Balanced and Performance modes under **Render → Output → Sampling…**. Each viewport has one active reconstruction. Configure `Settings.upscale` or call `Renderer3D::set_super_resolution`. The FSR installer in `scripts/ps1/install_fsr.ps1` verifies the pinned AMD runtime and builds the Vulkan backend with the luma history storage declaration matching its half-float image. Set `TILEINK_FSR_DIR` to the install directory.

`Renderer3D::render_resolution(output)` returns the driver-selected input extent. Lit PBR renders at that extent using the display aspect ratio. Active SR replaces post AA and spatial supersampling. Input motion uses current-to-previous UVs and object transforms with optional pose deltas. The bridge converts UV deltas to input pixels. SR uses inverted hardware depth in FP16. NRD still filters secondary lighting first when selected. Linear HDR, atmosphere and ocean feed reconstruction before display-resolution bloom, camera effects, particles, curves and UI. Canvas alpha is reconstructed at the display resolution from the jittered lit input. At partially covered silhouettes, covered source samples bound the straight RGB before premultiplication to suppress dark and bright halos. Fully opaque neighborhoods keep the network output. Subpixel wires, motion in procedural waves and disocclusions can still lose detail. See [measurements and geometry limits](geometry-performance.md).

### Install locally on Windows x64

Read the separate [NRD license](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/LICENSE.txt) and [DLSS license](https://github.com/NVIDIA/DLSS/blob/9981c6350dc58c0ce21f024fd65e31e851c31689/LICENSE.txt). The repository contains the bridge and build instructions only. Use the flags below only for SDKs whose terms you accept. Omit `-AcceptDlssLicense` to build NRD alone. Install Visual Studio 2022 C++ tools, Windows SDK, CMake and Git first.

```powershell
./scripts/ps1/build_reconstruction.ps1 -AcceptNrdLicense -AcceptDlssLicense -InstallDir viewer/target/release
cargo run --release --manifest-path viewer/Cargo.toml --bin tileink_viewer
```

Restart an already running host. The bridge is loaded next to the executable or from absolute paths in `TILEINK_NRD` and `TILEINK_DLSS_RR`. Keep the signed `nvngx_dlssd.dll` for RR and `nvngx_dlss.dll` for SR next to `tileink_rr.dll`. Rebuild older bridges for ABI 3. The script sets those variables for its PowerShell process. No changes to system drivers or the global DLL search path are required. Check distribution terms separately before shipping a game.

Tileink enables optional Vulkan 1.3 synchronization and descriptor features for NRD and the NGX import extensions for RR on compatible devices. Imported Vulkan devices with unknown feature enablement cannot assume these features. Metal has no integrated version of these denoisers. Force SDK checks in the release tests with `TILEINK_REQUIRE_NRD=1`, `TILEINK_REQUIRE_RR=1` and `TILEINK_REQUIRE_SR=1`. Run `cargo test --release --lib --test core_materials -- interrupted_geometry reconstruction_resolves dlss_super_resolution a_lit_plane --test-threads=1`.

### Projection and device contracts

The sampling offset measures the sample position relative to a pixel center. NGX takes the displacement of the projected image in pixel coordinates, which has the opposite sign. Using the sampling offset for both causes a stationary wire to spread across several pixels. Tileink negates the offset at the NGX boundary and retains unjittered motion vectors. A GPU regression checks the contrast of diagonal wires on both axes across two complete sample cycles.

The standalone Bevy host requests lighting capabilities when creating its presentation device. Studio passes `DeviceFeatures` through `gfx_ui::app::WindowConfig.device_features` for its main window. An unset field inherits the application's `RenderConfig` defaults. Utility windows can opt out with `Some(DeviceFeatures::default())`. The host passes queue count, required swapchain retirement support and optional lighting requests to `native_interop::vulkan::create_presentation_device`. The returned token proves which features were enabled when calling `PresentationFeatures::import`. An arbitrary imported Vulkan device without this token keeps compute traversal and raw rays. Both DX12 and Vulkan expose reconstruction controls after driver and runtime checks.

## Camera path export

Use `Mesh::build_shaded`, `Instance::optical` and `Scene::path_trace_with_atlas` when shading textured surfaces. The camera integrator traces primary visibility, samples Lambertian and visible GGX lobes, evaluates punctual lights directly, and combines explicit uniform environment sampling with BSDF sampling using a power heuristic. It handles smooth dielectric reflection and refraction and Beer absorption in a single active medium. Russian roulette limits long paths. Bounded GPU batches progressively accumulate linear float radiance. Studio snapshots the scene and camera before starting the worker. PNG applies exposure, a filmic curve and sRGB encoding. OpenEXR preserves linear HDR.

The export freezes the Scene camera, visible meshes in resident pages, material overrides, active vertex colors, tangents, four UV sets and the current GPU skin and morph pose. A one-time readback of posed geometry supplies the acceleration builder. A shared immutable HDR panorama or a fresh GPU atmosphere supplies directional radiance for escapes and environment sampling. When enabled, the spectral ocean uses the captured simulation time. Camera and continuation rays intersect the displaced water surface, sample dielectric reflection and refraction, and integrate absorption with an approximate single-scattering source. The sea intersection uses iterative height refinement, with reduced displacement at grazing angles. It cannot model overturning waves.

A ray scattered from a dark surface can hit the water and reflect toward the small solar disk. Counting that rare event at full disk radiance creates isolated white pixels in short renders. At the water crossing the integrator tests solar visibility and evaluates a normalized angular lobe using the projected footprint. The continuation ray still follows reflected geometry and the sky, with the disk accounted for only once. This filters unresolved wave slopes without clamping the final HDR image. It is an approximation for the sea, and unrelated high-variance light paths can still require more samples.

The export excludes editor overlays, particles, blended layers, custom shader graph evaluation and viewport post effects. Layered raster extensions and nested dielectric media remain approximate. Atlas images may be downsampled to fit the device. More samples reduce Monte Carlo noise. The realtime denoiser is independent of camera integration.

See [Tidewatch](../../examples/tidewatch/README.md) for a reproducible textured scene and command-line exports.

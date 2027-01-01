# Optional NVIDIA neural radiance cache

Tileink can use the [RTXGI NRC SDK](https://github.com/NVIDIA-RTX/RTXGI/blob/main/Docs/NrcGuide.md) for indirect path termination on Windows x64. It defaults off. The normal Rust build, shaders and runtime work without the SDK. The NRC network trains online. Enabling it can change both image quality and frame time. See the [Bistro measurements](experiments/bistro-nrc.md).

## Local build

Use a local checkout of RTXGI with its NRC submodule and the real library files. This integration was validated with [RTXGI 2.9](https://github.com/NVIDIA-RTX/RTXGI/tree/04372d7f91bb3a0444f9fd95d3f34381ea4e3b39), NRC submodule `7de30e4eb2a1a27118eb9a6acf5f715d757240c0`, DLL version 0.16.0. Check the SDK terms in the submodule's `License.md`. The SDK headers, NVIDIA libraries, CUDA dependencies and compiled adapter including generated shaders stay outside version control. Review redistribution rights separately before shipping any of these files. Tileink provides its own adapter and selects its own training and termination paths.

Use a Visual Studio x64 C++ toolchain, CMake 3.24 or newer and the Vulkan SDK with DXC. From the Tileink root run the following in PowerShell.

```powershell
./scripts/ps1/build_nrc.ps1 -NrcSdk C:/SDK/RTXGI
$env:TILEINK_NRC = (Resolve-Path target/nrc/Release/tileink_nrc.dll).Path
```

The script also accepts `-Cmake`, `-Dxc`, `-VulkanHeaders` and `-VulkanLoader`. Keep the generated DLL and its companion runtime DLLs together. Set the absolute path before starting the application. With no override the loader checks the executable directory. Restart after installing or replacing the adapter. DLSS RR has its own installation and switch.

## Controls and fallback

- Use **F12 → Radiance cache → NVIDIA NRC** in the sibling Demo, or `--nrc` and `--no-nrc`. Compare `settings.nrc` and `nrc_active` in headless benchmark JSON. Interactive fallback turns the switch off and shows a notice.
- Use **NVIDIA NRC** in Blender. The exported flag is `nrc`, and each worker response includes `nrc_active`.
- Set `RaySettings.nrc` or call `GpuTransport::set_nrc`. Read `Renderer3D::nrc_active()` or `GpuTransport::nrc_active()` after submission. Use stratified Path at 1 SPP with full lighting and at least two bounces. Reference, split signals, guiding, photon and split caustic paths bypass NRC. Run it separately from ORCA and SHaRC. Existing seed passes take priority.
- In the [hybrid renderer](hybrid-rendering.md), set `settings.nrc = Some(hybrid::NrcGi::default())` and inspect `Report::nrc`. This selects the NVIDIA SDK for the diffuse indirect stage, before diffuse REBLUR. The bridge is shared with Path. The hybrid renderer sends the SDK color and the trace prefix's first-hit distance directly to diffuse packing. Beauty omits the unused GTAO scalar, and the Ambient Occlusion view still evaluates it. Hybrid starts with complete training paths and skips diffuse indirect lighting if it cannot create the SDK session.

An application with a borrowed Vulkan queue can use `NativeContext::from_vulkan_with_nrc`. Declare the instance and device extensions that the host enabled, together with its enabled shader and storage features. The import also checks the existing ray-query, reconstruction and half-precision contracts. The KHR properties entry points require the instance extension to be enabled. See NVIDIA RTX's [NRC Integration Guide, RTXGI 2.9](https://github.com/NVIDIA-RTX/RTXGI/blob/04372d7f91bb3a0444f9fd95d3f34381ea4e3b39/Docs/NrcGuide.md#step-22-vulkan-only---features-and-extensions) and Khronos's [Vulkan specification on command function pointers](https://docs.vulkan.org/spec/latest/chapters/initialization.html#initialization-functionpointers). Tileink independently integrates the SDK requirements into its queue import.

Hybrid reuses its trained network for related geometry revisions contained in the current training bounds. Increase `hybrid::Settings::generation` when replacing the world or rebasing its coordinates so the cache starts with a fresh network. A change of training bounds or render extent also restarts training.

Streaming hybrid hosts can supply `hybrid::Settings::nrc_streaming_bounds` as finite minimum and maximum corners in the current scene coordinates. Supply the full region that can be loaded within the current generation, including geometry padding around the camera's travel area. Tileink includes the live geometry bounds and retains its feature scale when reserving this region. Ordinary chunk loads and unloads within it reuse the configured network and keep training. See [RTXGI configuration guidance](https://github.com/NVIDIA-RTX/RTXGI/blob/04372d7f91bb3a0444f9fd95d3f34381ea4e3b39/Docs/NrcGuide.md#step-3-reconfiguration-on-a-per-need-basis).
- Missing or incompatible libraries, unavailable Vulkan device features, rejected devices or drivers and cache initialization failures keep the ordinary tracer. Tileink negotiates Vulkan features when it creates the device. A bare imported device cannot assume those features. An error while recording or submitting an active frame is reported because that frame may already contain shortened paths.
- A Vulkan presentation host that owns its instance must also enable the instance extensions returned by the NRC SDK. The 0.16.0 SDK requests `VK_KHR_get_physical_device_properties2`. Tileink's native window host enables it when supported, including on Vulkan 1.3. [NVIDIA NRC Vulkan setup](https://github.com/NVIDIA-RTX/RTXGI/blob/main/Docs/NrcGuide.md#step-22-vulkan-only---features-and-extensions)

## Path integration

One jittered pixel per 8 × 8 tile can train the network. Eligible hits on these paths keep tracing using the normal path budget and roulette. The training value is the remaining path radiance divided by the throughput at the recorded hit. No separate camera rays or shadow probes are launched. For other paths Tileink may terminate at an indirect diffuse receiver before direct lighting. A delta arrival, active medium, transmissive or coated surface, thin backlighting, very low throughput or roughness below 0.25 prevents reuse there. The current hit's emission remains in the path prefix.

The adapter supplies the receiver and measured suffix through the SDK shader API, trains one batch per frame with irradiance learning and includes direct lighting at the receiver. The SDK resolves its throughput-weighted prediction onto the scene-linear path prefix before any RR call. The network and its scene bounds belong to the view. A new scene, a resized view or leaving the padded training domain creates a new session. The queue keeps resources alive until commands retire. On Vulkan a device-local counter collects query reservations and one compute invocation publishes the final count to the SDK.

## Verification

Run the `nrc` release test filter in each backend and the matching panel tests in the Demo. Set `TILEINK_BLENDER_DX12` and `TILEINK_BLENDER_VULKAN` to the two release reference workers. Run `scripts/blender/test_lighting_rate.py` in Blender for export behavior. Run `scripts/blender/test_nrc.py` for missing-library fallback and repeat with `-- --active` on a supported installation. Both cover an odd image size and switching the cache back off.

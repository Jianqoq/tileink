# Nearby mesh lights at secondary hits

The `bounce` snapshot has a two-sided emissive panel at y=1.38 and a matte ceiling at y=1.40. The screenshot's right image matches the DX12 PNG rendered with the diffuse probe footprint filter. The left matches the allocation-only DX12 PNG. The entire fixture uses matte surfaces with specular set to zero, so the footprint filter changes no lobe in this scene. Repeated captures reproduced the green tongue with both shaders.

In the lower right wall region x=1570–1669 and y=560–625, the direct light readback is zero. In one replay the probe signal rose to 0.1697 from its typical 0.004–0.0066 before composition. Tagging secondary rays located visible ceiling hits at y=1.40, with a mesh sample only 0.12653 away in the strongest recorded lower-half sample. That sample returned 4.53356 green. Other high samples hit illuminated wall farther from the panel. The output pattern depends on which rays share a probe. The original diagnostic binary did not support separate channel reads. Rebuilding only its test harness enabled the tagged capture.

The rebuild had dropped the secondary mesh proposal previously implemented in `9374659a` and verified in [D86](../snapshot-review.md). Uniform triangle area converts to a directional density of distance squared over projected area. A sample close to the hit point can therefore have a very large inverse density. In a CPU comparison at a representative ceiling point 0.02 from a triangle of the same dimensions, a million samples gave mean 4.658 and peak 3628.811 with area draws. The corresponding uniform solid-angle means and peak were 4.674 and 9.000. Both estimated the same diffuse integral. These values are a synthetic demonstration and are not measurements of a game frame.

Restore Tileink's independent Arvo spherical-triangle draw for fresh secondary mesh samples. van Oosterom and Strackee's solid angle formula classifies the proposal before reading either sample coordinate. The stable angular interval and the area fallback are the same as the earlier Tileink implementation. The sampled barycentrics evaluate the texture and identify the finite shadow endpoint. Reflection MIS uses the identical geometry-dependent density from the previous shading point. Primary ReSTIR reservoirs continue using their canonical emitter coordinates. No intensity clamp, exposure shift, time accumulation, or visibility approximation was introduced. [Research credits H29](../research-credits.md).

## Measurements

RTX 4090, driver 621.47. Matched 1920 × 1080 static camera, default hybrid settings with NRD and DLAA, six optical events. Discard the first 30 frames and read the next 64. Diagnostic DX12 loaded 616. The table uses peak linear luma over the lower green wall region above. These are quality comparisons only.

| Signal | DX12 area → solid angle | Vulkan area → solid angle |
| --- | ---: | ---: |
| Direct light, largest observed value | 0 → 0 | 0 → 0 |
| Probe P95 | 0.020148 → 0.009491 | 0.028280 → 0.010025 |
| Probe maximum | 0.312910 → 0.009809 | 0.115621 → 0.010882 |
| Final P95 | 0.009265 → 0.004255 | 0.013119 → 0.004401 |
| Final maximum | 0.147947 → 0.004416 | 0.055050 → 0.004939 |
| Final median frame peak | 0.001936 → 0.003375 | 0.002065 → 0.003459 |

Unlike the outlier maximum, the median peak is higher with the restored estimator. The local indirect light is present more consistently. Confidence-weighted probe interpolation was considered following H13, H14 and H26. The sampling-only comparison isolates the main artifact without changing probe interpolation.


As a regression control after applying the mesh sampler, repeat 96 frames of the three previously affected daylight/HDR scenes. Horizon ground maxima were 1.0955 DX12 and 1.1024 Vulkan. Day P95 peaks were 1.4090 on both APIs. The HDR floor standard deviations were 0.00056 and 0.00051. The same diffuse probe footprint filter remains active and the camera-facing sphere highlights remain visible.

## Production tests

The original `hybrid_near_mesh_connection_preserves_projected_solid_angle` failed in the initial rebuilt pipeline at software mean 0.109257 and maximum 214.46523. The restored proposal passes that test on both APIs and both query modes. Its original mean range 0.46–0.52 and maximum 1.001 remain the same. The independent sky and finite-mesh white furnace test also passes on both APIs. This verifies that the new sampling reduces the large weights without discarding energy and that the complementary glossy proposal agrees with it.

Three pre-existing failures remain in the focused runs. They are `hybrid_diffuse_probe_resolves_a_light_in_a_mirror`, `hybrid_front_probe_samples_a_mirror_light_once`, and `hybrid_mirror_resolves_a_nearby_mesh_light`. The third still has excess reflection sample RMS, about 0.07225 against an original ceiling of 0.04201. Blocking still reduces its signal to zero. All three failed in the initial DX12 baseline. Their assertions and all other legacy limits were retained.

The normal native 1080p snapshot loops completed 11 affected cases on both APIs. DX12 used Agility 620. The references are the existing Cycles 8192 SPP denoised images. The local comparison uses x=1550–1729 and y=510–629 in the submitted screenshot's wall region. The deepest green shadow is still darker than Cycles. The direct-light variance fix does not change the cascade's bounce depth. The finite-mesh furnace PNG has slightly higher display-space error on DX12 while the raw furnace integral remains within its original tolerance.

| 1080p scene | DX12 RGB MAE | Vulkan RGB MAE |
| --- | ---: | ---: |
| bounce | 5.8973 → 5.3260 | 5.8880 → 5.3933 |
| room | 11.2290 → 11.0832 | 11.3283 → 11.0776 |
| textured_mesh_light | 1.4913 → 1.5057 | 1.4943 → 1.4990 |
| mirrored_uv_normal | 2.3819 → 2.3752 | 2.3789 → 2.3761 |
| furnace_mesh | 0.4190 → 0.5971 | 0.4190 → 0.5971 |
| mirror_shell | 4.0508 → 4.0470 | 4.0509 → 4.0471 |
| atmosphere_day | 1.7735 → 1.7692 | 1.7775 → 1.7678 |
| atmosphere_horizon | 1.0013 → 1.0041 | 1.0036 → 1.0037 |
| hdr_spot | 1.5686 → 1.5675 | 1.5639 → 1.5650 |
| glass_caustic | 0.8427 → 0.8244 | 0.8360 → 0.8263 |
| glass_dispersion_caustic | 4.4797 → 4.4049 | 4.5091 → 4.5972 |
| bounce ROI | 8.1318 → 4.0754 | 4.0764 → 3.3162 |

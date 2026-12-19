# Hybrid primary visibility and denoising

A narrow object can lie between every pixel center. Replaying more lighting paths from the same G-buffer hit improves lighting convergence but leaves the silhouette unchanged. Hybrid now samples visibility as well as lighting in the native viewport and Blender render engine.

## Sampling contract

- With the native integrator (Blender **Radiance cache → Off**) and more than one sample, `RayPlan::subpixel_visibility` selects per-frame visibility sampling. The first sample reuses the raster receiver. Further primary rays test the same acceleration structure at subpixel locations. The total path budget and bounce limit stay unchanged. Each additional visibility test has a cost.
- Set `RaySettings::single_frame` for independent images such as Blender F12. The renderer resets history and samples within one image. In continuous rendering the native multi-sample Hybrid path integrates the same footprint, with history retained. A jittered single hit would assign the coverage of a whole pixel to one surface. Applying that hit’s offset to a resolved pixel would misregister its radiance. The multi-sample RR guide is at the unshifted pixel center and NGX receives zero jitter.
- For unfiltered 2 and 4 SPP, the raster projection places the first sample on the pattern. The shader compensates that shift for the other rays. For example, the 4 SPP locations in eighths of a pixel are (3,1), (7,3), (1,5), (5,7). Other sample counts and filtered rendering retain the selected path sampler for subsequent positions. At 1 SPP RR keeps its projection jitter.
- Reservoir reuse belongs to the first receiver. Caustic suffixes share their primary sample. Deferred lighting evaluates each distinct receiver. A newly visible surface cannot inherit the center cluster's normal or depth exclusions.
- At 1 SPP there is one visibility sample per frame. No additional temporal AA pass is enabled. NRC and SHaRC can use Deferred with raster visibility. They retain a separate training plane and share one primary hit across samples. Low-level externally supplied G-buffers and the Path integrator retain their previous sampling rules.

## Filter boundary

The first sample defines one guide with its depth, normal, motion, roughness and material. A matching hit on that primitive or a coplanar face of the same object contributes to its lobes. A seventh plane in each split atlas stores the other surfaces' premultiplied linear radiance and the fraction of samples on the guide. The coverage is renderer state. The native RR bridge now requires ABI 4. Its inputs are surface motion (RG16F), normal and roughness, depth (R32F), diffuse and specular albedos, specular hit distance (R32F), HDR, diffuse hit distance (R32F) and reflected motion (RG16F), followed by output. All unmarked planes use RGBA16F. The SDK boundary takes 60 bytes per pixel compared with 72 previously. The Vulkan views follow the image handles in the same order. NRD uses its existing nine images.

Surface motion is always sourced from primary visibility. Reflected motion comes directly from the optical atlas XY, even when refraction in ZW dominates. Each vector is converted from previous minus current projected pixels to unjittered UV motion exactly once. Invalid reflection history maps outside the image in its own input. Hit distance only describes geometry. It cannot establish a valid reprojection.

**RR** accepts combined HDR. Resolve all visible contributions before reconstruction. A mixed pixel containing any scattered light always uses the reconstructed RGB. The raw alpha still indicates the fraction of valid paths. An intermediate implementation added unfiltered secondary surfaces after reconstruction. This reintroduced bright outliers even when RR itself returned a clean result.

The coverage magnitude is the guide fraction. A negative sign records that every valid path returned only its primary emission, unlit color or directly visible sky. The accumulator clears that flag permanently for this pixel on the first nonzero scattering contribution, including across chunks and compact queues. For a mixed pixel containing only directly visible radiance, preserve the measured color. A single guide can otherwise suppress an emissive strip seen by only part of the pixel. No luminance threshold or material-name test is involved.

**NRD** uses diffuse and specular radiance accumulated on the guide surface and normalized by its sample weight. Let `B` be the other surfaces' contribution and `a` the guide fraction. Composition returns `a * filtered + B` when the guide has spatial support. A mixed pixel with no usable depth or no matching neighbor on one of the two axes keeps the raw color. This avoids drawing a neighboring wall over a one-pixel bevel. It also preserves sampling noise. This remaining limitation affects REBLUR and RELAX.

With Local, fixed sample counts, one caustic branch and no path guiding or cache, exactly one invocation completes each pixel per sample. [Filtered Deferred](hybrid-filtered.md) uses one RGBA32F atlas with six planes at 1 SPP or seven with subpixel coverage. Integrated with subpixel coverage and optical guides can also use a single atlas. Sample zero writes the immutable guides before suspension. Only 64 bytes of signal state cross the continuation queue instead of 112. Other split schedules alternate two atlases. Compact adaptive tails store 16 extra bytes per queued pair. Unfiltered output has no coverage atlas.

## Reproduction

Run `cargo test --release --no-default-features --features vulkan --test sampling_query coverage:: -- --test-threads=1` and repeat with `dx12`. Set `TILEINK_REQUIRE_RAY_QUERY=1` to require a device. With `TILEINK_NRD` and `TILEINK_DLSS_RR` set to working runtime bridges, the test also checks the final SDK output. The fixture moves a 0.4-pixel emitter across a sample center. At 4 SPP the rotated pattern captures two hits. At 64 SPP the expected red fraction approaches 0.4. The [Blender test](../../scripts/blender/test_tileink.py) with `--sdk` also switches sample counts and moves the camera without re-uploading static geometry.

In the Blender atrium, use the same 768 × 432 perspective camera, 6 bounces and a Cycles 512 SPP reference. Measure mean absolute error in linear luminance (Rec. 709 coefficients), x = 530..687, y = 98..200, inclusive. The region contains both dark panel seams and bright openings. These measurements apply to the still image. They do not describe the entire scene library or temporal stability.

| Mode | DX12 before | DX12 after | Vulkan before | Vulkan after |
| --- | ---: | ---: | ---: | ---: |
| Raw 1 SPP | 0.052311 | 0.052311 | 0.052306 | 0.052306 |
| Raw 4 SPP | 0.029609 | 0.027753 | 0.029607 | 0.027754 |
| Raw 64 SPP | 0.010891 | 0.007830 | 0.010891 | 0.007830 |
| Raw 512 SPP | 0.007900 | 0.004762 | 0.007900 | 0.004762 |
| RR 64 SPP | 0.006319 | 0.005363 | 0.006298 | 0.005322 |
| REBLUR 64 SPP | 0.007084 | 0.004472 | 0.007082 | 0.004470 |
| RELAX 64 SPP | 0.007286 | 0.004378 | 0.007284 | 0.004376 |

Individual strips can move in the opposite direction. In the Vulkan RR still, x = 531..534 and y = 101..195 rose from 0.00496 to 0.00596. The strip at x = 591..594 improved from 0.06539 to 0.03793. Some seams are softer than in the intermediate version.

## RR highlight regression

For the same still, also check x = 226..519 and y = 105..249. Count a pixel when its linear luminance exceeds both the four-neighbor maximum and the reference by more than 0.04. This is a diagnostic for isolated outliers in this image. The renderer has no such cutoff.

Save the reference, original release and candidate as scene-linear RGB NumPy arrays, with the top row first. In Blender, the raw worker pixels are bottom-up RGBA. Use `np.save(path, pixels[::-1, :, :3])` before the display transform. The [regression check](../../scripts/blender/test_highlights.py) rejects increases in either the isolated count or regional MAE.

```sh
python scripts/blender/test_highlights.py cycles-512.npy baseline-rr-64.npy candidate-rr-64.npy --region 226 105 294 145 --threshold 0.04
```

| Backend | Original | Intermediate with raw edges | Combined HDR input |
| --- | ---: | ---: | ---: |
| Vulkan | 4 | 115 | 3 |
| DX12 | 5 | 114 | 2 |

The Vulkan intermediate at (453, 164) had RR luminance 0.114, but the other surface contributed 1.772 to the final 1.836. Replaying the composition with the recorded coverage and signals reproduced the entire output exactly. The final algorithm gives 0.104 at this location against Cycles 0.122. Whole-image luminance MAE dropped from 0.011715 to 0.010743 on Vulkan and from 0.011728 to 0.010749 on DX12.

## Historical continuous RR check before the separate motion inputs

The native 1080p atrium run used Hybrid Local, full motion, roulette off, 12 prefix frames and 120 measured frames. A separate replay captured frames 0, 30, 60 and 90. Running the single-image estimator in continuous RR raised frame-zero MAE from 0.010101 to 0.012314 on DX12 and from 0.010109 to 0.012314 on Vulkan at 4 SPP. Keeping the jittered frame sequence for continuous RR restored byte-identical linear RGB in all four captures on each backend. The 1 SPP unfiltered captures also matched. Unfiltered 4 SPP improved frame-zero MAE from 0.053494 to 0.052966 on DX12 and from 0.053493 to 0.052968 on Vulkan.

| 4 SPP RR run | GPU median ms, original → final | GPU P99 ms | Peak MiB |
| --- | ---: | ---: | ---: |
| DX12, original first | 23.569 → 23.618 | 24.577 → 26.424 | 2002 → 2002 |
| DX12, final first | 23.696 → 23.735 | 25.455 → 25.272 | 2002 → 2002 |
| Vulkan, original first | 23.400 → 23.437 | 25.063 → 25.219 | 2005 → 2219 |
| Vulkan, final first | 23.813 → 23.812 | 26.148 → 26.155 | 2219 → 2005 |

The 214 MiB Vulkan peak difference followed execution order in these pairs. The 7.5% DX12 P99 increase did not repeat. These short tests establish neither the cause of the variability nor a performance improvement. They cover only the 1080p atrium workload.

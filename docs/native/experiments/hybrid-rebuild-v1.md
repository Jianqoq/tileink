# Hybrid rebuild · first complete image sweep

## Scope

This is a preservation point on `codex/hybrid-rebuild`. The empty boundary is `ba9c9a6e`. The comparison images come from `5f6dc376`. The reason to repeat the 3D sweep was a complete replacement of the hybrid stages and an explicit request for all the images before corrections. The earlier [receiver and shadow checks](../snapshot-review.md), [lighting trials](hybrid-direct-light.md) and [optical trials](bistro-hybrid-transport.md) describe the old pipeline. For the new data flow and research attribution see [the design](../hybrid-rebuild.md) and [H1–H20](../research-credits.md).

The 68 in-tree scenes use their recorded cameras, materials, light lists, animation and LOD sequences. No Cycles, path-traced, standalone atmosphere or 2D reference changed. A single release-mode Rust capture test drives each group. Runs were batched by scene list. The scene list and comparison PNGs are in [transport_quality](../../../tests/transport_quality/README.md).

- RTX 4090, driver 621.47, DX12 and Vulkan, 1920 × 1080, hardware queries, native DLAA, up to six optical events. The capture asks for NRD and passes its fixed 16 ms frame interval. A missing signal can disable an individual filter.
- Default four candidate draws per eligible primary receiver, up to four neighbors and eight current-frame equivalents from earlier proposals. One selected stochastic visibility connection, separate explicit light connections when applicable. A blocked connection can also query the blocker distance. The hierarchy launches one direction per eligible pixel, four distance levels and 32 base direction bins. Secondary lighting and optical continuations can add queries. These counts do not describe full path samples.
- The first DX12 run used system SDK 616. Five opacity cases were repeated under Agility 620 to test hardware micromaps. Those images replace the fallback captures. Both APIs reported 32 mapped triangles per case. The additional alpha comparisons are included in the totals.
- Release shader compilation checks for both targets passed. Initial launch and binding diagnostics used reloadable copies of the same shader text. The committed renderer embeds the text in the executable. This was a correctness sweep, with no performance comparison.

## Observations

For each output take the mean absolute difference across the displayed 8-bit RGB channels against its existing denoised 8192 SPP Cycles image. Then average the 75 outputs per API with equal weight. This is descriptive and does not change the snapshot tests or create a new tolerance.

| API | Integrated images | First rebuild | Images |
| --- | ---: | ---: | ---: |
| DX12 | 1.081 | 4.249 | 75 |
| Vulkan | 1.081 | 4.266 | 75 |

All 150 hybrid PNGs were produced and inspected. The 68 Cycles references were held fixed. The two additional LOD frames and five alpha controls per backend account for the difference between the group and scene counts. The hashes of all new captures and Cycles files match the local review set [H19].

This revision fails visual acceptance. Examples include missing in-scattering in fog, dark receivers behind glass, unstable indirect highlights and a stepped terminator on smooth geometry. The DX12 transport checks also reveal unresolved failures including compact light shadows, camera-inside-medium transport, reflected motion and screen-hit fallback. Test expectations have been kept. Preserve the branch for comparison. It is not ready to replace the integrated renderer.

## Check triage at eb84a5a9

A separate DX12 release run of the [transport checks](../../../tests/sampling_query/hybrid.rs) selected `hybrid_` with one test thread, SDK 616 and required NRD controls. **39 passed and 28 failed.** This count covers that run only. Several functions stop at their first software-traversal assertion. The failures do not describe 28 independent causes or equivalent Vulkan results. Generating all 150 PNGs does not certify the checks.

Two tests reached assumptions about the previous implementation.

- `hybrid_surface_layout_follows_the_evaluated_palette` passed the roughness readback up to the failure. It then expected 1,642,556 bytes and observed 1,411,004. The difference equals its hard-coded `2 × 3 × 16 × 67 × 36`. [SurfaceLayout::extent](../../../src/native/scene3d/sampling/scene/hybrid/frame.rs) now gives Constant and Tagged the same extent. The separate release unit test `hybrid_surface_layout_never_truncates_or_aliases_planes` passed. Keep coverage of palette changes, actual layout bounds and history validity.
- `hybrid_rear_direct_light_crosses_each_thin_sheet` stopped at the NRD requirement before comparing any tint. Its two point lights fit the [explicit per-light budget](../../../src/native/scene3d/sampling/scene/hybrid/uniforms.rs). With no sampled remainder, [filter selection](../../../src/native/scene3d/sampling/scene/hybrid/denoise.rs) disables diffuse filtering. Test crossing, tint and blocking independently of filter activation. Exercise the required NRD route with an actual sampled signal. This first run did not verify the optical result. See [the follow-up](#two-checks-after-the-rebuild).

The other 26 first failures concern observed behavior. Keep the expectations visible while diagnosing each. Grouping by the first failed assertion gives the following counts.

| Observation | Checks | Example from the run |
| --- | ---: | --- |
| Glass, dispersion, internal events and layer limits | 8 | A diffuse surface inside glass received zero. A one-layer and a two-layer view both returned 0.776 where the first should be dark. |
| In-scattering | 2 | Measured zero between interfaces where the analytic channel value was 0.0736. |
| Compact emitter shadow and nearby mesh lighting | 3 | Blocked 0.0457, adjacent 0.0528, open 0.1323. |
| Mirror and probe light transport, including glossy outliers | 6 | A single-count mirror connection measured 0.00632 against 0.00319. A different reflected mesh light measured zero against 0.173. |
| Motion, history, screen fallback, sampling density and spatial reconstruction | 6 | A moving reflection stayed on the left. Another check found three escape labels in a 2 × 2 group expecting at most one. |
| Dynamic opacity and depth | 1 | The first failure was a linear depth readback. Hardware queries were on but no micromaps were active in this SDK 616 run. |

## Daylight diagnosis

This is a read-only investigation of [atmosphere_day](../../../tests/transport_quality/scenes.rs) at the first renderable checkpoint. The scene has a matte floor, a metal sphere of roughness 0.11 and a matte sphere. The captured test image matches the supplied 1920 × 1080 image. The spheres sit 0.16 scene units above the floor by construction.

We inspected separate DX12 hardware-query replays on the same GPU, with raster primary visibility, the original camera and native DLAA. A diagnostic copy recorded linear values and source IDs. Source-tagged passes replace the probe RGB with contributions grouped by origin, so they are for attribution only. They never replace the recorded images. Coordinates below start at the upper left.

### White sphere

The sun is part of the [daylight map](../../../src/native/scene3d/sampling/scene/environment/daylight.rs) in this scene. There is no separately designated directional light. The report shows SIGMA off, RELAX and REBLUR on. Contact visibility for the key light is inactive. The discontinuity already exists in the selected light's raw [visibility query](../../../src/shaders/hybrid/direct/connection.hlsli).

For x in [1140, 1250) and y in [510, 776), count selected bright sky samples with positive shading cosine. A diagnostic sky luminance cutoff of 100 separated the observed groups below 75 and above 5,600 on frame 30. It is used only in this analysis.

| Frame index | Triangle faces away | Blocked by the sphere | Both normals face the light | Blocked in that group |
| --- | ---: | ---: | ---: | ---: |
| 28 | 723 | 722 | 12,812 | 0 |
| 29 | 718 | 716 | 12,762 | 0 |
| 30 | 711 | 708 | 12,747 | 0 |

A second frame-30 readback compared the starting and blocking primitive IDs. All 708 blocked rays hit a different triangle on the same sphere. The smooth normal admits the lighting direction, but the [query starts on the triangle](../../../src/shaders/hybrid/frame/surface.hlsli). Rejecting just the departing primitive leaves other facets in the way. This explains the stepped terminator before filtering [A8, D85, H10, H20].

The passing `hybrid_visibility_follows_convex_smooth_normals_at_the_terminator` check samples the center of a flat quad with varying normals, a constant-normal control and an independent occluder. It has no curved neighboring geometry. A complementary check would need an actual tessellated convex surface, grazing illumination and a true external blocker. The [previous findings](../snapshot-review.md#the-shadow-terminator-on-smooth-meshes) distinguish this from a precision offset. The integrated [5f6dc376 shadow connection](https://github.com/Jianqoq/tileink/blob/5f6dc3767a33ba4513e7696dc31df8be1c0e21c6/src/shaders/hybrid/lighting.hlsli#L137-L193) estimated displacement from the posed vertex tangent planes and preserved the light endpoint. The rebuild admits the smooth normal but omits that displacement. Recheck concave geometry, flat normal maps, thin sheets and close occluders before accepting any correction [A8, D85].

### Ground highlights

- In one unmodified-signal capture at (715, 1012), the linear luminance was 1.16316 from the base without indirect diffuse and 1.32316 from indirect diffuse. The sum was 2.48632 both before and after optical composition, then 2.48317 after DLAA. Over all rows from 880 down the visibility buffer stayed at one. An independent capture with indirect diffuse disabled peaked at 1.16869 in that area.
- In a tagged replay the largest ground probe lookup at (410, 936) received 98.88% of its luminance from direct light sampling after a metal hit. In another replay, 95.62% at (729, 910) came from the metal sampling the bright solar region. A separate point at (1399, 883) received 95.58% from the white sphere sampling that region. These are different locations and captures. None of the percentages describes the entire floor.
- [Secondary lighting](../../../src/shaders/hybrid/optical/transport.hlsli) can produce very large individual samples. The [interval deposit](../../../src/shaders/hybrid/split/deposit.hlsli) and [probe lookup](../../../src/shaders/hybrid/split/integrate.hlsli) spread their energy over the probe interpolation footprint. The result enters the base composite separately from NRD [H1, H7, H9, H13, H14]. Filtering the final shadow mask would leave this source untouched.
- Repeating the same frame index twice with identical source tags produced identical first-hit selected-light diagnostics and direct buffers. The recorded probe rays differed at 11.06% of pixels and the interpolated values at 43.72%. The [atomic allocation](../../../src/shaders/hybrid/split/allocation.hlsli) assigns ranks used for the [R2 sequence](../../../src/shaders/hybrid/split/layout.hlsli). The common frame shift alone cannot guarantee identical per-pixel directions. These measurements do not isolate all causes of replay differences.

Two issues need separate verification before changing sampling. A small sun reflected by a glossy surface can give a rare, physically valid large contribution. Also, a secondary hit can sample the environment explicitly and continue a reflected ray to the same environment. Check their overlapping path weights [H11, H17, D112]. The measurements establish the source of the localized peaks, not a universal doubling of energy. No clamp, test tolerance change or renderer correction was applied.

The bracketed references point to [research credits](../research-credits.md). The measurements above are local to Tileink. See the [pipeline diagrams](../../../src/native/scene3d/README.md) for the signal paths.

## Two checks after the rebuild

The original Vulkan run repeated both failures seen on DX12. Only the two functions below in [the low-level transport checks](../../../tests/sampling_query/hybrid.rs) changed. All 26 other failing test bodies, including their thresholds, match eb84a5a9. The full group was not rerun. No renderer, shader or reference PNG changed.

- **Evaluated palette.** A 67 × 53 target still exercises the incomplete final row of the packed layout. Compare nonzero surface allocations within each traversal mode across the constant → mapped → constant sequence. Both compact formats occupy the same extent. Continue checking the 0.75 and 0.25 roughness readings to within 0.00001 and the validity of history on every frame.
- **Light crossing thin sheets.** Two identical half-power point lights allow the same optical test under two different sampling budgets [H20]. A budget of two connects both directly, leaving no diffuse signal to filter stochastically. With one candidate the estimator samples a light with probability correction. The strict run requires REBLUR in both cases and RELAX only in the sampled case. NRD's split-screen setting stays at one for the input comparison [H7, H12]. This tests signal selection and transmitted energy, not final denoising quality.
- With either budget, read the unoccluded green panel, then one tinted sheet, two sheets and an opaque blocker. The camera and shadow segments cross each sheet [H11]. Retain the single-sheet ratio of 0.17 to 0.25, the two-sheet tolerance of 0.006 about the squared ratio, the uncovered floor of 0.05 and the blocked ceiling of 3% of uncovered. No optional-library skip can bypass these pixel checks.

Release verification used one test thread, `quality-hybrid`, DX12 system SDK 616 and Vulkan. With `TILEINK_REQUIRE_NRD_CONTROLS=1` and the NRD bridge present both checks passed on both backends.

An additional run with the optional NRD bridge absent passed the optical checks on DX12. On Vulkan hardware traversal the first budget failed twice. The unoccluded, one-sheet and two-sheet green readings were 0.14281213, 0 and 0.030413946 respectively. A repeat with the bridge passed. The failure is still visible, with the original optical bounds in force.

## Smooth shadow terminators

Baseline `9b40ab4d` has the renderer and images from `eb84a5a9`. This repeats the [daylight diagnosis](#daylight-diagnosis) to test one visibility change and to distinguish its effect from variation in the ground lighting. The two old tests already adapted above keep their bounds. The other 26 failures at the checkpoint retain their original assertions.

On a coarse convex mesh a ray can leave the shading surface and immediately enter the next flat triangle. [Direct visibility](../../../src/shaders/hybrid/direct/connection.hlsli) now estimates the missing height at the actual receiver using barycentric projections onto its three posed vertex tangent planes. On a short circular arc the tangent extrapolation is twice the height to leading order. Tileink uses half the weighted displacement. The projection is evaluated in relative world coordinates. Only grazing, outward-lit, smooth, opaque receivers with a positive lift beyond the local round-off tolerance qualify. A normal map alone cannot create that lift. This local approximation does not reconstruct a general displaced surface.

Only the visibility segment changes. A finite light keeps its sampled endpoint. The [blocker query](../../../src/shaders/hybrid/direct/connection.hlsli) uses the same segment. Material response, selected sample, reservoir probability, geometry, camera, filter settings and ray count are unchanged. This uses the existing hit barycentrics without a new image. The implementation adapts Tileink's [earlier tangent projection](../snapshot-review.md#the-shadow-terminator-on-smooth-meshes) to the rebuilt visibility path. See [H22, D85 and A8](../research-credits.md) for origin correction, its limitations and the alternative of changing attenuation. No third-party shader code was used.

### Visibility checks

- A [two-facet regression](../../../tests/sampling_query/hybrid.rs) observed zero instead of 0.14121354 before the change. The new test distinguishes the neighboring facet from a separate blocker in the same mesh. A low wall intercepts a finite point connection but clears a parallel directional ray. A wall beyond the point blocks only the directional ray. The test exercises both directional light routes plus the local light, with software and hardware traversal.
- DX12 system SDK 616, fixed camera and bright-sky diagnostic as above. The pre-filter captures have identical selected sky radiance and both cosines in the measured region. Of 2,152 positive smooth and negative geometric cosine samples across frames 28–30, the number blocked went from 722, 716 and 708 to 0, 0 and 0. The other 38,321 samples facing the light under both normals remained unblocked. These counts describe the selected directions at the white sphere. They are not a whole-image error measure.
- In a paired frame-30 DX12 diagnostic using the same probe directions, absolute changes in probe lookup luminance peaked at 0.000007 in the terminator region and 0.004302 below row 874. The latter region reached 7.36 in both runs. Independent captures can move bright ground patches even without changing any code.

### Snapshot comparison

Both release builds passed the same seven focused GPU checks and the seven-scene capture loop (nine images per backend). Tests used one thread and required hardware traversal and NRD. The final DX12 snapshot host selected Agility 620, while the original daylight image and paired visibility measurements used 616. All shots use the settings in [Scope](#scope). There was no performance trial. Only hybrid PNGs were replaced. The original 26 outstanding checks were not rerun as a group.

The following values are mean absolute differences to the unchanged Cycles 8192 SPP PNG across the three display channels, in 8-bit values. Each entry compares the prior checked-in shot with the final capture. An earlier capture before making the nonpositive ray length return explicit measured 2.0163 on DX12 and 1.7541 on Vulkan for the day frame. Variation in the probe highlights limits what can be inferred from a single whole-frame change.

| Region or scene | DX12 | Vulkan |
| --- | ---: | ---: |
| Day frame | 1.7955 → 1.7438 | 2.7939 → 1.7662 |
| Day white sphere bounds, [1016, 1417) × [444, 841) | 1.5688 → 1.5590 | 1.5664 → 1.6155 |
| Day terminator region from the diagnosis | 2.3923 → 2.4659 | 2.3960 → 2.4974 |
| Haze | 1.3072 → 1.2115 | 1.2399 → 1.1887 |
| Horizon | 1.4645 → 1.4587 | 1.8964 → 1.5305 |
| LOD before | 1.5437 → 1.5469 | 1.5431 → 1.5435 |
| LOD switch | 1.8370 → 1.8179 | 1.8336 → 1.8124 |
| LOD after | 1.8291 → 1.8062 | 1.8271 → 1.8057 |
| Skinned mirror shadow | 2.5660 → 2.5779 | 2.5603 → 2.5719 |
| Submerged | 2.0963 → 2.0105 | 2.0900 → 2.0071 |
| Backlit leaf | 0.4422 → 0.4405 | 0.4419 → 0.4409 |

To measure the steps separately, take each day-image row in [510, 776), columns [1100, 1330). Use the mean luminance of the first and last eight pixels as endpoints, then interpolate the first crossing of each contrast level between adjacent pixel centers. The table gives the largest horizontal jump between adjacent rows, in pixels. This diagnostic does not set a new pass threshold.

| Level | DX12 | Vulkan | Cycles |
| --- | ---: | ---: | ---: |
| 10% | 3.62 → 0.89 | 3.63 → 0.95 | 0.44 |
| 20% | 3.21 → 0.59 | 3.09 → 0.60 | 0.50 |
| 35% | 2.60 → 0.74 | 2.89 → 0.71 | 0.51 |
| 50% | 1.35 → 0.99 | 1.25 → 0.94 | 0.85 |
| 65% | 1.04 → 1.00 | 1.03 → 0.99 | 0.99 |
| 80% | 2.15 → 2.49 | 2.37 → 1.25 | 1.90 |
| 90% | 5.04 → 5.02 | 5.05 → 6.02 | 5.01 |

The large steps at the shadow-side edge disappear on both backends. The bright shoulder still differs from Cycles and the narrow-region color error rises slightly. The coarse LOD and submerged object also have smoother transitions. The low-horizon and ground highlights still vary across captures. The correction is retained for the verified visibility behavior. No texture or reference was retouched.

### Separate finding on ground highlights

The ground detail in the follow-up screenshot matches the first DX12 capture after the visibility correction. The cause was traced using a separate tagged replay. Its sparse samples need not land on the same pixels as the screenshot.

1. [Split RC tracing](../../../src/shaders/hybrid/split/trace.hlsli) launches a ray from the floor. The [optical transport loop](../../../src/shaders/hybrid/optical/transport.hlsli) also serves [camera reflections](../../../src/shaders/hybrid/optical/reflections.hlsli). This loop excludes direct escapes from the initial probe ray. The next hit can be a rough metal.
2. At that hit, [secondary light sampling](../../../src/shaders/hybrid/direct/connection.hlsli) includes glossy reflection of a sampled sky direction. The loop also samples the reflective lobe and, if the ray escapes, adds the sky through the continuation throughput. Both techniques estimate an overlapping non-delta sky contribution with no complementary weights. This can bias energy upward. They need not choose the same direction. It does not imply a factor of two for the total floor brightness [H11, H22].
3. In one replay of the ground crop, 3,591 rays had both tagged terms above zero. At the strongest explicit-light probe lookup (689, 909), the three luminances were 258.780, 0.273 and 0.250 for metal light sampling, metal escape and other paths respectively. Conversely, before deposit a ray at (660, 930) had escape luminance about 415,446 against 0.0044 from explicit light sampling. Large outliers can arise on either route before any interval merge. There are also paths via the matte sphere.
4. The probe interpolation footprint spreads such values across neighboring pixels [H1, H13]. These observations identify a problem in shared secondary lighting and a source of high variance. They do not establish a fault in the Split RC merging equation or show how much a weighting correction alone would remove. No change to these sampling weights, cascade parameters or filtering is included in this visibility fix.

## Spatial transmission after the rebuild

The extra no-bridge run in [Two checks after the rebuild](#two-checks-after-the-rebuild) exposed a repeatable issue in Vulkan's split optical path. This is independent of the smooth-surface fix. A separate release build at the same optical revision as `9b40ab4d` read the reflected, transmitted and resolved images in addition to the composited HDR green channel on RTX 4090, driver 621.47. The diagnostic used the existing 96 × 64 fixture, hardware tracing, both direct-light budgets, a fresh history and the spatial filter. The transparent panes were followed by a blocker. With no reflected signal at the sampled point, the transmitted and composited results should agree [H11, H23].

In three traversals of each sequence per budget, 12 of 18 covered observations differed. The transmitted image carried the expected 0.030414, 0.006477 and 0 through one sheet, two sheets and a blocker. Composition could instead read 0, 0.030414 and 0.006477. Logging the graph reproduced the same 12 mismatches. Widening the stages or access masks of existing waits separately also left 12. Forcing an extra synchronization before the independent compute dispatch eliminated all 12, as did an unconditional broad synchronization in the diagnostic. Neither forced wait was adopted. The trace did not use secondary command-buffer replay. Validation-layer startup reported `ERROR_LAYER_NOT_PRESENT`, so these observations cannot identify a driver defect or prove a Vulkan specification violation [H23].

The split reflection launch wrote an unused zero second image into the future resolve target. Optical continuation declared a read from reflection even though its shader never read it. The recorded graph waited between the two ray launches, then issued spatial resolve without a wait at the ray-to-compute transition. Giving each split launch only its true output and removing the unused input put the dependency at the first consumer of reflection. The identical diagnostic then had zero mismatches out of 18. The unified launch still produces both outputs. No extra ray or filter was added.

The production test at `38848e22` requested the spatial route explicitly and reproduced the Vulkan failure with the library installed. After the change five reflection and glass checks passed on each backend in the strict release run. The thin-sheet check also passed with a nonexistent NRD library on both. All prior optical bounds remain in place. DX12 and Vulkan captured `pane`, `layers` and `mirror` in the image loop. All six native images were byte-identical to their checked-in versions with NRD active. These comparisons cover correctness only.

## Grazing and white furnace snapshots

Four new scenes extend the 68 groups in the first capture. They share the existing [one-test snapshot loop](../../../tests/transport_quality.rs) and [scene list](../../../tests/transport_quality/scenes.rs). Each folder has seven native 1920 × 1080 PNGs including one fixed Cycles 8192 SPP reference denoised with OIDN, plus hybrid and full path at 1 and 4 SPP on each API. The pictures are for review. Separate linear-radiance checks test the transport itself.

* `lighting` includes `grazing_sun` and `grazing_point`. The two adjacent triangles reproduce the smooth convex arc in the H22 visibility check. An independent triangular fin in the same instance casts a real shadow. The center can be dark while the parts above and below it receive grazing light. Both backends show the lit strip and the fin in hybrid. In the original full-path outputs most of the left triangle remains black at both sample counts. That difference is recorded and remains open.
* `mirrors` includes `furnace_sky` and `furnace_mesh`. A mirror visible only to the camera shows two white conductors side by side. Its visibility flags keep the mirror itself out of the incident field on both renderers [H24]. The left plate is ideal, the right one has perceptual roughness 0.35. The mesh fixture replaces the constant environment with a finite 160 m square emitter. The two cases distinguish sky and triangle sampling.
* Before correcting transport, both hybrid backends at `ce7078d8` produced mean display red 211.52 on the right plate with the sky and 192.55 with the panel. The left plate was 187.00 and 187.02 respectively. Cycles showed 187 on both. These numbers use 320 × 280 windows centered at (515,540) and (1405,540) in the PNG, not linear radiance. The stronger test of overlapping estimators uses the separate GGX integral [H11]. The measurements and fixtures are original to Tileink. See [the secondary-lighting follow-up](hybrid-probe-lighting.md#overlapping-estimators) for the independent integral, correction and remaining ground artifacts.

References and limitations are in [H11, H22 and H24](../research-credits.md). The lighting and ray visibility rules are implemented independently. The material and sampling settings for existing references are unchanged.

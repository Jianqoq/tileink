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

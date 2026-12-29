# RR F detail regressions

[The runner](../test_rr_quality.py) exports generated Blender scenes to the Tileink workers and compares linear HDR pixels against the [saved Cycles references](reference/manifest.json). It renders the test inputs live. The bundled references are independent of Tileink. Automotive glass uses an optional local scene and reference. The six small-light cases use generated geometry and local references.

## Run a check

Run `--case automotive --backend dx12 vulkan --check` to compare single-path glass with the accepted multibranch image limits at 1 and 4 SPP. The thresholds remain fixed even where the current renderer exceeds them. The [experiment log](../../../docs/native/experiments/rr-layers.md) reports the differences.

Build the [Blender workers and RR runtime](../README.md#build-and-run) for the code being tested. Use a supported RTX device and the RR bridge with separate surface and reflection motion. In PowerShell from a writable repository root, select only the cases and backends affected by the change.

```powershell
$env:TILEINK_BLENDER_DX12 = (Resolve-Path target/blender/tileink/bin/dx12.exe).Path
$env:TILEINK_BLENDER_VULKAN = (Resolve-Path target/blender/tileink/bin/vulkan.exe).Path
$env:TILEINK_DLSS_RR = (Resolve-Path target/rr/Release/tileink_rr.dll).Path
$env:TILEINK_REQUIRE_RAY_QUERY = '1'
$env:PATH = "$(Resolve-Path target/rr/Release);$env:PATH"
& 'F:/Blender/blender.exe' -b --factory-startup --disable-autoexec --python-exit-code 1 -P scripts/blender/test_rr_quality.py -- --case grove thicket --backend dx12 --check
```

Omit the two selection flags only for changes affecting the whole matrix. Each selected backend and case always runs both budgets. Use `--check` for a read-only comparison. Without it, a passing run tightens improved entries in [best.csv](best.csv). Review and commit the change with the renderer improvement. An increase fails the run and leaves all source limits unchanged. Never edit a number upward to admit a regression.

Each run creates a fresh directory under `target/rr-quality`. Use `--output <new-directory>` to choose a different one. The run stores the settings and SHA-256 digests of the workers, explicitly configured RR bridge, reference manifest and limits in `inputs.json`, measurements in `measured.csv`, the per-entry minima in `best.csv` and any regressions in `failures.json`. The optional `--save-images` writes the measured RR frames as linear half-float EXR files. Scoring uses the worker's float output before the file conversion. The comparison needs no extra image history in the renderer. The test process retains the previous error image to score changes between frames.

## Rigid streaming through a mirror

`rigid_stream` uses the native scene API because the usual fixed-layout worker cannot exercise membership edits. A static mirror reflects a panel with fine ribs and a sloping edge. Between frames 8 and 25 the test repeatedly inserts and removes off-camera geometry ahead of the existing instances. The optimal image never changes. A global RR reset fails the Rust test even if the affected edges happen to be clear on a scored frame.

Use the RR environment above. Supply the separate local [Cycles reference](rigid_stream.py) or reproduce it once with `--bake` on a compatible installation. This stores the 1920 × 1080, 4096 SPP linear EXR outside the source tree. The digest checks decoded pixels, independent of file metadata. Do not overwrite the reference or regenerate limits to admit a regression.

```powershell
$judge = 'scripts/blender/rr_quality/rigid_stream.py'
$reference = 'target/rr-quality-references/rigid_stream-4096.exr'
if (!(Test-Path -LiteralPath $reference)) {
    & 'F:/Blender/blender.exe' -b --factory-startup --disable-autoexec --python-exit-code 1 -P $judge -- $reference --bake
    if ($LASTEXITCODE) { throw 'Reference bake failed' }
}
$env:TILEINK_STREAM_CAPTURES = (New-Item -ItemType Directory -Path ('target/rr-stream-' + [Guid]::NewGuid())).FullName
foreach ($api in @('dx12', 'vulkan')) {
    cargo test --release --no-default-features --features $api --test sampling_query capture_streamed_reflection -- --test-threads=1
    if ($LASTEXITCODE) { throw 'Rigid streaming failed' }
}
& 'F:/Blender/blender.exe' -b --factory-startup --disable-autoexec --python-exit-code 1 -P $judge -- $reference --check $env:TILEINK_STREAM_CAPTURES
Remove-Item Env:TILEINK_STREAM_CAPTURES
```

Both sample budgets render all 30 frames independently. [Limits](rigid_stream.csv) cover the full frame, ribs and diagonal on frames 1, 8, 24, 25 and 30. The temporal metric compares errors between consecutive scored frames. Only 24 to 25 is a direct adjacent-frame measurement here. The separate `streamed_rr_tracks_survivors_only_across_membership_edits` test checks the default opt-out and replacement of the entire scene.

## Coverage

Native 1920 × 1080, full Path, six bounces, RR F, 1 and 4 SPP, DX12 and Vulkan. Use the original geometry and a standard TLAS. Roulette, radiance caching and upscaling are off. Each configuration starts with fresh RR history and renders 30 consecutive frames. A reset, a material fallback, unexpected settings, invalid pixels, missing keys or an altered reference fails the run. See [frame mapping and pixel rectangles](cases.py).

| Case | Features checked | Scored frames | Cycles poses |
|---|---|---|---|
| wires | Sloping 0.35, 0.65, 1.25 and 2.5 pixel lines against wall and sky | 1, 8, 24, 30 | 24 |
| grove | Layered translucent leaves, tracking and reveal as the foreground moves | 1, 8, 24, 25, 26, 30 | 24, 25, 26 |
| courtyard | Pan to rest, gold ribs, reflected edges, gaps, contact shadows, beam | 23, 24, 30 | 23, 24 |
| studio | Glass, polished metal, satin, thin rails and two area lights | 8, 24, 30 | 24 |
| thicket | 60 trees, 231,840 geometric leaves, 620 alpha-tested ferns and shaded ground | 8, 24, 30 | 24 |
| sign | Small emissive lamps, light on paint, falloff and an adjacent control patch | 8, 24, 30 | 24 |
| relight | Emission steps against a static sign and fine railings. Check lighting response, distant detail and history continuity. | 10, 11, 12, 18, 22, 23, 24, 30 | 11, 24 |
| covered | Same sign under closed glass covers, including the glass edge | 8, 24, 30 | 24 |
| housing | Light cast by a small emitter past an opaque fixture, its shadow edge and lit and occluded control regions | 8, 24, 30 | 24 |
| fixture_side | Oblique view of a dark housing and metal support next to a bright panel, with a side light behind both surfaces | 8, 24, 30 | 24 |
| fixture_normal | Same oblique fixture with fine tangent-space ridges on the glossy housing and metal support | 8, 24, 30 | 24 |
| glazing | Clear single and double panes, reflected sky and rails, and interior trim | 8, 24, 30 | 24 |
| window_pan | Moving view of a flat pane, transmitted pleats, a reflected grille, the layer boundary and a frame edge | 23, 24, 30 | 23, 24 |
| window_drift | Same window at one quarter of the pan speed to expose subpixel parallax | 23, 24, 30 | 23, 24 |
| glass_gallery | Three rough thin sheets, reflected mullions, bright lights and transmitted ceramics at 7.4 m | 23, 24, 30 | 23, 24 |
| glass_distance | Same gallery at 38.8 m with matched projected frame velocity | 23, 24, 30 | 23, 24 |
| mirror_pan | Lateral motion past a polished mirror, reflected bars at two distances, fixed marks and frame edge | 23, 24, 30 | 23, 24 |
| mirror_ink | The same move with an emissive texture on the mirror itself, including black gaps and single-channel color | 23, 24, 30 | 23, 24 |
| glossy_pair | Fixed camera, two softboxes reflected by a gold sphere into a glossy ring, adjacent finish and direct highlights | 8, 24, 29, 30 | 24 |
| glossy_arc | Close view of the inside of the ring, faint reflected highlight, adjacent darker finish and bright edge | 8, 24, 29, 30 | 24 |
| point_pair | Same two-reflection path as glossy_pair under finite-radius point lights | 8, 24, 29, 30 | 24 |
| point_arc | Upper arc under the same two spherical emitters | 8, 24, 29, 30 | 24 |
| automotive | Front and rear glass, reflected wall joints, neighboring flat glass, side window and mirror housing | 24, 30 | 24 |

Run `--case point_arc point_pair glossy_arc glossy_pair --backend dx12 vulkan --check` for the two cameras and both emitter types. The point cases use radii of 0.65 and 0.43 scene units. Keep the four 4096 SPP Cycles images and their limits separate. A rectangular softbox and a sphere illuminate the same subject differently. See the [continuous Demo measurements](../../../docs/native/experiments/jade-scatter.md) for the full temporal comparison.

The `point_arc` case includes `streak_falloff` on the dim side of the inner reflection. It measures the dark contour that can appear when a sampling proposal turns on abruptly. A lower frame difference in the bright center can coincide with a worse gradient here. Use the same Cycles reference for both regions. See the [cross-section measurements](../../../docs/native/experiments/jade-pulse.md).

### Window motion

For smooth thin sheets, compare the fabric and reflected geometry separately.
In the [environment reflection check](../../../docs/native/experiments/bistro-curtain.md),
the upper pane reflects the sky directly while the lower pane reflects a building.
Compare the curtain RGB and gradient errors with reflection contrast at the same
pose. A low error averaged across the window can hide loss of detail in either layer.
Keep the 4 SPP replay as a control for the single-sample path.

Run `--case window_pan window_drift glass_gallery glass_distance glazing automotive --backend dx12 vulkan --check` for changes to reflection and transmission motion. In `window_pan` the camera moves 9 mm per frame until frame 24, then holds. In `window_drift` it moves 2.25 mm per frame. Both finish at the same pose. The grille and luminous panel are behind the camera. The pleats are visible through the pane. Check both sides of the transition, including the frame edge after the camera stops.

The gallery uses perceptual roughness 0.025, 0.055 and 0.105 from left to right. Both cameras pan by 1/320 of their distance to the panes per frame. Measure the grille on its own and with the bright fixtures. Also check the silhouettes behind the glass. Bake the two local 4096 SPP references per case. Frame 30 reuses pose 24 to separate motion error from recovery. See [moving glass](../../../docs/native/experiments/rough-glass.md) for the comparisons.

The optional Bistro replay checks the original distant window with its non-emissive reflected building. The procedural pleat fixture alone does not reproduce this motion failure. Use the same worker environment variables and run the following with a Python interpreter that has NumPy.

```powershell
python scripts/blender/rr_quality/bistro_drift.py target/scene-player/Bistro-Glass/scene.json target/nee-at/cyfull.rgba
```

This requires the two local inputs with the recorded SHA-256 values and a filesystem supporting hard links. The test links the input buffers into a separate scratch directory beside the scene. The 8196 SPP linear Cycles image is the common endpoint for the last moving frame (48) and a held frame (60). The separate `bistro_drift.csv` gate covers the two panes, curtains and surrounding frame at both sample counts. It measures the endpoints independently without inferring motion from nonconsecutive images.

The five trajectories include a lateral translation of 11.25 mm per frame and axial translations at 12 and 80 mm per frame in each direction. Each sequence starts with fresh RR history in a new worker and takes 16 steps to the same camera pose. Use `--motion bistro_fast_approach bistro_fast_retreat` for [fast motion](../../../docs/native/experiments/bistro-fast-window.md), `--motion bistro_approach bistro_retreat` for [slow motion](../../../docs/native/experiments/bistro-dolly.md), or `--motion bistro_drift` for lateral motion. The full gate tracks 600 separate limits across both backends and sample counts.

The 220 window limits retain the lower error for each entry from the original and revised guides. Neither run passes all entries. See [the motion experiment](../../../docs/native/experiments/bistro-window-motion.md) for the per-region tradeoffs and the separate car check.

### Mirror motion

Run `--case glossy_pair --backend dx12 vulkan --check` for stationary curved reflections. Bake the local `glossy_pair-24.exr` at 4096 SPP with the reference command below, then verify its digest. The pose stays fixed. Inspect frames 29 and 30 together for short-term fluctuation. The 240 limits keep the lowest error per measurement across the 8-position, 32-position and revised reflection sampling runs. No version meets all of them. The [Jade Studio comparison](../../../docs/native/experiments/jade-glints.md) also measures continuous windows at the original resolution.

Run `--case mirror_pan --backend dx12 vulkan --check`. The camera moves 35 mm per frame through frame 24, then stops. Only the reflection shows the rails behind the camera. The mirror uses the Surface and AutoLow guide settings. Check motion between frames 23 and 24 separately from the settled result at frame 30. The foreground marks are opaque geometry. The [Bistro diagnosis](../../../docs/native/experiments/bistro-mirror-motion.md) also checks emissive ink sharing a material with a reflection.

Keep both Cycles 4096 SPP references locally. To rebuild them run the reference command below with `--case mirror_pan` and a fresh directory. Verify both digests before installing `mirror_pan-23.exr` and `mirror_pan-24.exr`. The 60 rows and 220 limits capture the current renderer, including its known motion error.

For primary surface replacement or emission changes, select `--case mirror_pan mirror_ink`. Bake the two additional local references with `--case mirror_ink`. The two EXRs cover movement and the last camera pose, which is also used after stopping. The luminous arcs and the underlying reflected rails have different motion at the same pixel. Check the error in their overlap as well as the frame edge and opaque marks. Both tests run at 1 and 4 SPP with one RR evaluation. The reference hashes and limits are versioned. The local EXRs are ignored.

### Clear windows

Run `--case glazing --backend dx12 vulkan --check` to check the diagonal pattern seen on the windows in Bistro. The panes face a dark room. The rails behind the camera are visible only in reflection. The case checks both layers against the same 4096 SPP Cycles pose at frames 8, 24 and 30. Its 60 rows add 220 fixed limits. Keep `reference/glazing-24.exr` local. See the [Bistro measurements](../../../docs/native/experiments/bistro-transport.md) for the effect on clear and rough glass.

### Small mesh lights

Run `--case relight --backend dx12 vulkan --check` for switches of a mesh light. The lamps turn on at frame 11 and off at frame 23. The camera, surface parameters and rail geometry stay fixed. Compare against the lit and unlit states separately. Both the RR and NEE-AT history indices must advance once per submitted frame, including the switch frames. Keep both Cycles 4096 SPP images (`reference/relight-11.exr` and `reference/relight-24.exr`) locally. A partial pair fails validation.

Run `--case sign covered --backend dx12 vulkan --check` to measure five tessellated lamps competing with bright windows with and without closed glass covers. Both 1 and 4 SPP use NEE-AT and check that feedback advances once per frame. Historical limits include the earlier 4 SPP distribution. The visible emitter and its projected light are scored separately. The initial 1 SPP limits keep the lower errors from the original and revised samplers. The latter exceeded 90 of 242 metrics against these fixed limits. See the [Bistro diagnosis](../../../docs/native/experiments/rr-small-lights.md) for the full scene.

Use `--case housing` for the cast shadow and `--case fixture_side` for the housing and its support. Use `--case fixture_normal` to detect aliasing of subpixel normal maps. Keep `reference/sign-24.exr`, `reference/covered-24.exr`, `reference/housing-24.exr`, `reference/fixture_side-24.exr` and `reference/fixture_normal-24.exr` local. The default run reports missing optional cases. Explicit runs require the selected references and verify their SHA-256 digests. To bake them, use the command in “Add an artifact” below with `--case sign covered housing fixture_side fixture_normal` and a new output directory. Verify the digests against the manifest before installing them.

### Automotive glass

The automotive limits in `best.csv` start from the accepted RTXPT-style RR F render with Fresnel splitting and one lighting draw per camera sample. The one-time change used all 280 measurements from that render. Compared with the [previous limits at 7ae41091](https://github.com/Jianqoq/tileink/blob/7ae41091f00dff14ce1e9f8bbf3e7f3cf9810b04/scripts/blender/rr_quality/best.csv), 216 limits decreased, 62 increased and two stayed the same. The [windshield comparison](../../../docs/native/experiments/rr-layers.md) records differences against the previous limits. The Cycles reference, other cases and scoring rules are unchanged. Subsequent runs can only tighten the accepted limits.

Keep `automotive.blend` and `reference/automotive-24.exr` locally in this directory. Both files are ignored by Git. The default run includes this case if both are installed and reports its omission if neither is present. A partial installation fails the default run. An explicit `--case automotive --backend dx12 vulkan --check` requires both files. The manifest and score limits remain versioned. The camera orbits 0.15° per frame to the original 55 mm view. Frame 24 checks the arrival and frame 30 checks the settled image. Both use the same Cycles 8192 SPP reference, seed 42, 32-bit linear RGBA. The other cases keep their original 4096 SPP references. The case adds 80 keys and 280 independent limits. The seat viewed through the glass and the upper windshield highlight have separate error limits. Compare the narrow wall reflections alongside the flat glass to catch invented streaks. Only the painted back of the side mirror faces the camera.

The car geometry comes from [CarConcept](https://github.com/KhronosGroup/glTF-Sample-Assets/tree/main/Models/CarConcept), © 2024 Darmstadt Graphics Group GmbH, [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). The test scales, rotates and grounds it, closes the glass surfaces and assigns constant materials without logo textures. The packed [Courtyard](https://polyhaven.com/a/courtyard) environment by Greg Zaal, Poly Haven, is CC0. The test uses the Blender distribution of this environment. These assets retain their own licenses.

An unchanged pose shares one Cycles file. Every distinct scored view and the preceding poses needed for motion checks have a reference. The fixtures isolate visual symptoms with portable geometry. The [original Riverbend valley comparison](../../../docs/native/experiments/riverbend.md) is a separate full-scene measurement. The target of reducing the canopy detail error by 50% is tracked there independently of these regression limits.

## Bistro exterior menus and shadows

The [static Bistro comparison](../../../docs/native/experiments/bistro-path-reference.md) fixes the Outside pose and lighting state with digests for the scene and its input buffers. Keep `target/rr-quality-references/bistro-static-4096.rgb` locally. It contains the 1012×570 scene-linear RGB32F crop of the Cycles 4096 SPP Noisy Image pass, in top-left row order. The OIDN preview in the same EXR is for inspection.

The gate reads the last frame of each 60-frame session at native 1080p with full path tracing, six bounces and RR F. It checks the two wall menus, paving, restaurant entry, back door, and the bollard and menu leg shadow regions on DX12 and Vulkan at 1 and 4 SPP. Set `TILEINK_BLENDER_DX12` and `TILEINK_BLENDER_VULKAN` to the current workers, and use the local scene and buffers recorded for this pose.

```powershell
$b = "target/mc-dev/lf-p0/cold/compare-filter/bistro-lanes"
python scripts/blender/rr_quality/bistro_static.py target/rr-quality-references/bistro-static-4096.rgb target/rr-quality/bistro-static --replay "$b/bistro.json" "$b/input"
```

Omit `--replay` to check existing `dx12-1-59.rgba`, `dx12-4-59.rgba`, `vulkan-1-59.rgba` and `vulkan-4-59.rgba` captures. `bistro_static.csv` stores the error upper bounds for each measurement. Use the original capture configuration when tightening them.

## Limits and units

The first reproducible run used Blender 5.3.1, RTX 4090 and driver 621.47. The original five cases contain 444 keys and 1,656 scalar limits. With automotive glass, small mesh lights and clear windows the table has 896 keys and 3,300 scalar limits. The table records the verified 128-position RR F run while the 50% valley target remains open. The [paired results for the original eight positions](../../../docs/native/experiments/rr-gates.csv) include the losses as well as the gains. Do not treat the first passing run against this table as a comparison to the old renderer. Report changes in the driver, RR runtime or hardware when investigating a failure. Keep the scored frame, backend, SPP and region in every comparison. All limits are absolute linear HDR errors rounded to six decimals. No cross-region averaging or percentage tolerance is applied. Luminance uses Rec. 709 coefficients.

- `rgb_mae` measures mean absolute channel error.
- `gradient_mae` measures mean absolute error of horizontal and vertical signed luminance differences within the rectangle. It penalizes both blurred and invented edges.
- `luma_p99` measures the 99th percentile of absolute luminance error.
- `delta_mae` measures the absolute change in luminance error from the preceding rendered frame. It uses both matching references, so intended motion cancels. Only the first scored frame of each sequence has a blank entry.

The separate valley metric uses the cosine similarity of gradients. It has different units. A passing suite protects its recorded limits and does not certify a particular percentage improvement in Riverbend.

## Add an artifact

1. Reproduce the reported issue with a small deterministic scene or a new rectangle. Add the builder to [scenes.py](scenes.py) and define score frames, pose mapping and upper-left, half-open regions in [cases.py](cases.py). Preserve all existing regions. Ensure mesh and light order are reproducible. For example, the studio fixes UV sphere ordering before Blender computes smooth normals.
2. Reuse a matching pose when possible. For a new pose, generate the required reference in a new directory. The command below shows how to regenerate just the thicket for inspection.

```powershell
& 'F:/Blender/blender.exe' -b --factory-startup --disable-autoexec --python-exit-code 1 -P scripts/blender/rr_quality/bake.py -- target/rr-quality/new-cycles --case thicket
```

3. Inspect new EXRs and their settings. Use Cycles OptiX, a box pixel filter, six bounces, no adaptive termination, clamping, denoising, compositing or motion blur. The defaults are seed 17 and 4096 SPP. Record any higher-sample fixtures in `REFERENCE_OVERRIDES` and the manifest. Keep the reference files locally and version their SHA-256 digests. Do not upload models or images. Preserve the existing reference set. Changes to a previously scored view require a distinct case.
4. Render affected cases on both backends with `--check --save-images`. Missing keys intentionally fail after writing the measurements. Confirm that the original issue is detected and the fix reproduces in a fresh process. Add only the new keys from the accepted, reproducible measurements. Run the same check again and inspect the diff.
5. For scoring or metadata changes, run `python -B -m unittest discover -s scripts/blender/rr_quality -p test_metrics.py` with NumPy installed.

## Local Riverbend foliage

Use the two original local scene bundles and their separate linear Cycles 4096 SPP captures. The runner checks SHA-256 for every bundle and reference. It needs Python 3.11 or newer with NumPy, hard-link support in the scene directory and the native workers in `TILEINK_BLENDER_DX12` and `TILEINK_BLENDER_VULKAN`. Set `TILEINK_DLSS_RR` to the RR bridge and place its runtime dependencies on the search path.

```sh
python scripts/blender/rr_quality/riverbend.py artifacts/Tileink-Riverbend-Report/scenes artifacts/Tileink-RR-Quality --output target/riverbend-run.csv
```

The check uses a fixed 1080p camera, full-resolution RR F, 1 and 4 SPP, six bounces, roulette at 0.25, original geometry, and no radiance cache. Frames 30 and 61 are separate checkpoints. There is no adjacent-frame score. The 96 rows cover two scenes, both backends and six regions at each checkpoint and sample count. Every measured RGB, gradient and 99th-percentile luminance error must satisfy [the saved minimum](riverbend.csv). A failure returns a nonzero status. For isolation use `--scene Classic` or `--backend vulkan`. Keep raw scene data and references local. See [the acquisition notes and current exceptions](../../../docs/native/experiments/riverbend-recovery.md).

The static material exporter produces different input textures and a different scene digest. Keep the frozen-bundle check above and additionally check the converted bundles against [their own minima](riverbend_converted.csv). Both checks use the same per-scene Cycles files and the same poses, regions, sample counts and scoring code. The converted limits cannot substitute for the frozen limits.

```sh
python scripts/blender/rr_quality/riverbend.py artifacts/Tileink-Riverbend-Report/converted artifacts/Tileink-RR-Quality --converted --output target/riverbend-converted-check.csv
```

The local bundles are static, with no wind or water simulation. Keep output paths distinct and use a new file for each measurement.

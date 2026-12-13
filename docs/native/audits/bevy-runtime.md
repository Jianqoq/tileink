# Bevy integration review

Scope covers the working tree after `50c8ab3d`, including the new Studio modules, renderer changes and tests. Line numbers refer to the pre-refactor tree. The [earlier integration review](studio-integration.md) covers the preceding 19,887 lines. The two sections overlap where a bug violates both a coding rule and the application contract.

## Standards

Three P1 issues, one P2 and a scheduling concern. The highest risk is losing saved work.

- P1. `viewer/src/panel.rs:88–97` installed a document decoded before the save prompt. A successful save followed by replacement could silently revert the open buffer. Compare the read start with the last committed revision of the same canonical path.
- P1. `panel.rs:66–102` and `editor/gizmo.rs:188–225` let a background result change the target of a live gesture. Commit the preview before dispatch and identify the originating Bevy world as well as the persistent node ID.
- P1. `gpu.rs:271–278` scaled fill intensity by squared scene radius. `pbr/rig.rs:91` applied the output format limit to the unattenuated f32 light table. Keep the limit on final radiance and allow inverse-square falloff in scene units.
- P2. `studio.rs:152–157` could replace a document with one requesting unavailable sample counts. Resolve the actual filter on the drawing device and report the fallback while preserving the document.
- Design. `panel.rs:151` and `studio.rs:265` both ticked Bevy during frame preparation. Run propagation only for edited state. The simulation clock owns game updates.

## Spec

Three P1 and two P2 issues. Cross-document gesture corruption is the highest risk.

- P1. Studio's single undo operation per gesture also applies when asset import completes before release. Covered by the world identity and history tests.
- P1. The documented Fill control failed for a scene of radius 300 at strength 1. The regression exercises 90,000 units and invalid numeric inputs.
- P1. The unsupported MSAA rule must also hold on initial opening and device replacement. Tests cover every AA request with and without device support.
- P2. `properties.rs:351–369` treated nonempty maps as fixed structs. Consult reflected field types so that inserting and removing keys remains possible via whole-value JSON.
- P2. Studio disabled native pixel alignment. At 1440 × 914, using identical fonts, the ratio of summed squared to absolute horizontal and vertical green-channel differences in the first position field rose from 62.93 to 117.30. The menu shortcut region rose from 65.90 to 92.15. This measures edge contrast on this capture only. Keep the native text policy under regression coverage and retain a separate 3D sampling policy.

## Verification

All Rust test binaries ran in Release with one test thread. The renderer library and selected integration and native host suites passed 993 tests on DX12 and 992 on Vulkan. Explicitly ignored device suites are excluded. The three additional workspaces passed 39 and 40 tests respectively. Both image runs matched all 15 example baselines and 1,712 SVG fixtures. The independent Bevy application requested minimize, modified its model, restored, resized and presented ten frames on both Windows backends. The standalone document runner also presented eight frames on each backend.

The Studio automation covers settings search, remap conflicts, save state transitions and cancellation. It checks Play, Pause, Step, Resume and Stop, selection, undo, resize and all available AA modes. Five settings captures were byte-identical across backends. The one-pixel separator at y=821 is continuous from x=270 through x=1439 on the 1440-wide capture. Metal hardware validation remains deferred.

## Workload comparison

The same 640 × 400 porcelain camera and object animation ran through the pre-extraction and final DX12 binaries. A first pair showed substantially higher times for both builds. The following comparison uses three additional alternating pairs, with 32 timed frames per mode per process. The table reports the median of those three per-run GPU medians. Static RMSE, temporal residual RMSE and attachment bytes were identical for every mode across all six runs. The timings cover 3D rendering only. They do not measure UI layout or the additional memory of an open preview.

| Mode | Before (ms) | After (ms) |
| --- | ---: | ---: |
| Off | 0.312320 | 0.312288 |
| FXAA | 0.319360 | 0.319488 |
| SMAA | 0.329728 | 0.330752 |
| MSAA 2× | 0.352864 | 0.353184 |
| MSAA 4× | 0.391040 | 0.391136 |
| MSAA 8× | 0.416768 | 0.417792 |
| TAA | 0.395136 | 0.393120 |

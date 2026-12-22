# ReSTIR PT Enhanced in Tileink

Tileink implements joint direct and indirect path reuse in its DX12 and Vulkan integrator. This is an independent implementation of techniques in [Lin, Kettunen and Wyman, ReSTIR PT Enhanced](https://research.nvidia.com/labs/rtr/publication/lin2026restirptenhanced/). [Falcor 9.0](https://github.com/NVIDIAGameWorks/Falcor/tree/9.0/Source/Modules/ReSTIRPathTracing) provides a separate reference implementation. Tileink needs no Falcor runtime or extra NVIDIA library for resampling.

## Enable it for a view

```rust
use tileink::scene3d::pbr::{RaySettings, RestirPtEnhanced};

let settings = RaySettings {
    restir_pt: Some(RestirPtEnhanced::default()),
    ..RaySettings::default()
};
```

Use Path, one stratified camera sample, joint MIS and either Local or Megakernel. Turn off radiance caching, path guiding, caustic splitting, vertex merging and photon estimation. The low-level entry point uses `GpuTransport::restir_pt` and requires `PathSampling::Stratified`. The renderer validates combinations before dispatch. Russian roulette and the choice of ray filter remain independent. Leave reuse off for high-sample reference work.

| Setting | Effect |
| --- | --- |
| `None` | Default independent estimator. No reservoir bank or exchange. |
| `Some(RestirPtEnhanced::default())` | One reciprocal spatial neighbor and temporal reuse with history confidence capped at 1. |
| `max_history = 0` | Spatial reuse only. Releases both temporal banks. |
| `max_history = 1..=255` | Upper bound on reprojected confidence relative to a new draw. A path can survive multiple frames with a cap of 1. |
| `spatial_reuse = false` | Temporal reuse only. Requires positive history confidence. |

In [Blender](../../scripts/blender/README.md), set **Path**, **Samples 1**, **Radiance cache Off**, then enable **ReSTIR PT Enhanced**. A still render starts with fresh history. Render a sequence to evaluate temporal reuse. The Blender worker reports active settings and history in `restir_pt`. The filter has a separate counter.

In the live `reference_trace` example, set `TRACE_MODE=path`, `TRACE_RESTIR_PT=1`, `TRACE_RESTIR_SPATIAL=1` and `TRACE_RESTIR_HISTORY=1` for a single sample. The Bevy ray options expose `restir_pt: Option<PathReuse>` with the same two fields. Existing configurations without the field keep their previous behavior.

## What the kernel does

1. The ordinary path integrator still samples emitters and scatters using the BSDF. Each visible direct connection and complementary BSDF endpoint can enter a common reservoir. An endpoint can include a sky escape, analytic panel and emissive mesh contribution. The camera's own emission, separately resolved sheet sunlight and unshiftable medium suffixes remain local.
2. Weighted selection uses luminance. Initial sampling compensates surviving paths once. The replay target removes that compensation and reconstructs only the selected event from its source pixel and frame. Replaying roulette would reject valid paths a second time.
3. A path can reconnect at the first eligible surface after a replayed prefix of any supported length. Both the forward and inverse footprints must cover the primary footprint scaled by the tolerance. The comparison uses the PDF of the actual outgoing event, so NEE and continuation at one hit can choose different pivots. The shift must choose the same pivot on the receiver. The triangle chart and its area Jacobian follow deformation.
4. When no earlier pivot qualifies, an NEE endpoint keeps the chosen light. Finite lights replay the source sample within that emitter, while the environment preserves its direction. The destination recomputes the selection probability, BSDF, MIS and visibility. An eligible BSDF escape also keeps its direction. The shift never uses last frame's visibility. A changed light set invalidates history.
5. Temporal reuse projects the sampled surface at its previous pose. If the previous receiver was in front, the other motion vector follows that occluder forward to estimate where the revealed background was. The shader validates both tangent planes there. These calculations leave the filter's surface and reflection guides unchanged. Different triangles can correspond to the same patch, especially with subpixel triangles. Stable correspondence and a valid previous pose are still required for moving geometry.
6. A frame-dependent offset moves the 8 × 8 group boundaries. A nonzero XOR pairs reciprocal neighbors within each group. Pairs spanning opposite edges of the image are rejected. Each lane supplies the reverse evaluation to its partner. Both spatial and temporal proposals compete against the same fresh draw with pairwise MIS. A valid dark reservoir counts toward the normalization even though it has no path to trace. The shader combines RGB weights before making a separate scalar selection for future frames.
7. A per-lane work mask drops empty replays and schedules deep paths first. On compute devices with 32-lane ballot and shuffle support, busy lanes can lend their inverse temporal evaluation to other lanes. Only a scalar returns to its owner. This avoids a full-screen queue, additional dispatches and a global counter. Other devices keep the same work local to the pixel. All lanes participate in the group barriers, including partial edge tiles.

8. With a confidence limit above 1, a separate pass counts other copies of each source pixel and frame within a 17 × 17 window, including neighboring groups. It reduces the next frame's confidence for repeated draws in place. The source identifiers stay immutable throughout the pass. No additional image is allocated. With the default cap of 1, the renderer skips this pass.

Tileink uses one spatial partner per pass. Falcor supports multiple neighbors and separate replay passes. Tileink re-evaluates a suffix after a surface pivot instead of caching its incident radiance. Moving geometry, finite history and correlated samples can still introduce error. Compare the unfiltered signal, the filtered output and frame-to-frame variation.

## History and costs

Two 64-byte records per pixel occupy 253.125 MiB at 1920 × 1080 and 1012.5 MiB at 3840 × 2160. The allocation must fit the device's individual storage buffer limit. Spatial exchange uses workgroup memory. A successful submission publishes the new bank. Changing pairing or confidence reuses storage after invalidating its contents. Changing reuse settings preserves acceleration structures.

Camera cuts, discontinuous frame numbers, changed materials, lights or path settings invalidate previous history. The shader checks chart bounds, position and orientation for each reprojection. RAW views with changing geometry also retain the previous pose when temporal reuse needs it. Pose storage is separate from the two reservoir banks. The `Renderer3D::restir_history_index()` counter measures consecutive submissions with a valid history stream. It does not count accepted pixels. Use `ray_transport_output()` and `ray_output()` to inspect the same frame before and after filtering.

## Focused checks

Run on a machine with ray queries. Set `TILEINK_REQUIRE_RAY_QUERY=1` to fail when unsupported. To include the thin-sheet RR F check, configure the local RR plugin as described in the Blender guide. Substitute `vulkan` for `dx12` to run the other backend.

```powershell
cargo test --release --no-default-features --features dx12 --lib restir_pt_ -- --test-threads=1
cargo test --release --no-default-features --features dx12 --test sampling_query restir_pt -- --test-threads=1
blender --background --factory-startup --python-exit-code 1 --python scripts/blender/test_restir_pt.py -- --rr
```

Use identical scene, camera, pose, source sampling, seed and filter history for comparisons. Time the entire frame as well as path transport. Compare a sequence against per-pose references. Lower error before a temporal filter may produce a much smaller improvement or a regression after filtering.

# Studio and native 3D integration review

Reviewed `93529ce4..50c8ab3d`, 169 files with 19,887 insertions and 90 deletions. Locations below refer to the reviewed tree. The review covered GPU ownership, submission failure, retained damage, scene import and the 1.0 renderer contract. It excludes 1.x algorithm selection.

## Standards

Four correctness findings and one design concern. The most severe issue is device destruction before releasing Vulkan resources.

- **P0** — `src/native/scene3d.rs:127–133`. Rust drops fields in declaration order. A renderer holding the final context can release its device before the PBR surface destroys raw handles. This occurs even with no AA, shadow or transparency textures.
- **P1** — `src/native/scene3d/aa.rs:87–89`. Dropping the SMAA upload receipt loses the only path to retire the lookup staging allocation. Completion of a later ticket does not reclaim earlier tickets.
- **P1** — `src/native/scene3d/lighting.rs:322–345,399`. A rejected graph can leave the object ID pass pending. PBR and Viewer upload paths also abandon work after intermediate errors.
- **P2** — `src/native/scene3d/scene.rs:82`. A PBR vertex stream can replace a valid basic mesh before draw-time validation fails.
- **Design concern** — `src/native/scene3d/pbr.rs:231–260`, `src/native/runtime/metal/graphics.rs:53`. Reconstructing size-dependent resources recompiles immutable GPU state. Keep pipeline lifetimes independent of attachments.

## Spec

Four P1 and two P2 findings. The most severe affect safe queue retirement and texture feedback.

- **P1** — ROADMAP line 81 requires safe retirement. Repeated SMAA resize or mode changes retain staging work.
- **P1** — NATIVE_API_CONTRACT line 15 requires waiting for the accepted prefix. The TAA prepass, PBR passes and Studio uploads can fail after partial submission.
- **P1** — NATIVE_API_CONTRACT line 13 forbids sampling the output. `renderer/submission.rs:83` and `inputs.rs:157` check the intermediate image but miss a transient or offset copy destination, including cached viewport inputs.
- **P1** — ROADMAP line 129 requires updating every visible reference. `renderer/output.rs:73` snapshots tracked inputs before producers update them. With two retained leaves, a red value of 31 persisted after a write of 149.
- **P2** — `viewer/src/studio.rs:134–182` stores the original bounds. Transform edits invalidate the shadow volume and contact radius documented in the Viewer controls.
- **P2** — `viewer/src/asset.rs:103–105` appends an unused default material even when 16,383 explicit rows fill the table. The panel replaces the scene before GPU asset preparation succeeds.

## Corrections and regression coverage

The renderer now drops raw resources before its device, reuses the SMAA atlas on resize and retires failed prefixes. Studio drains all popped receipts even if timing fails. Scene insertion rejects incompatible geometry before changing the revision. See `scene3d/lifetime_tests.rs`.

The viewport checks both output allocations and snapshots binding versions after callbacks. See `tests/native_viewport.rs`. Studio recomputes full-scene bounds when model matrices change. It reserves an implicit material only on demand and stages replacement assets on an existing device before swapping models. See `viewer/tests/assets.rs` and the Studio bounds test. A successful upload does not guarantee a subsequent frame can allocate every render target.

## Graphics performance

A context and its clones share pipelines keyed by sample count, target format, blending and shader layout. Vulkan sets the viewport and scissor dynamically. Metal keeps one library for each shader family. Dispatch leases hold immutable state, attachments and instance data through completion. DX12 reuses shader-visible descriptor heaps only after release of the last frame reference.

Contiguous instances sharing a texture and mesh now use indexed instancing. The 16 KiB uniform window contains 128 draw records. Texture and geometry boundaries preserve input order. Tests cover 126, 127, 128, 255 and 256 repeated instances, changes of texture within a window, and unlit pass selection. Unlit or debug passes skip shadow, contact and background work. TAA and transparency still request camera depth independently.

### Reproduction

On an RTX 4090, run the Release `scene_scale` example with `--gpu` at 1280 × 720. The workload has 528 instances, 8 warm-up pairs and 48 measured pairs. Each pair renders both full resolution geometry and an error-bounded LOD. The table records medians from one run per version. The four corresponding PNGs matched byte for byte.

| Backend and geometry | GPU ms before → after | CPU ms before → after | Wall ms before → after |
|---|---|---|---|
| Vulkan full | 0.914 → 0.751 | 0.158 → 0.133 | 1.033 → 0.852 |
| Vulkan LOD | 0.334 → 0.342 | 0.157 → 0.149 | 0.461 → 0.459 |
| DX12 full | 0.934 → 0.793 | 1.242 → 1.193 | 1.627 → 1.592 |
| DX12 LOD | 0.335 → 0.337 | 1.238 → 1.182 | 1.636 → 1.569 |

GPU time with LOD rose by 0.008 ms on Vulkan and 0.002 ms on DX12. End-to-end medians held or improved. A rejected vertex-attribute implementation took 1.317 ms on Vulkan and 1.359 ms on DX12 for full geometry. These measurements cover the combined changes, including frustum rejection per projection and constant environment sampling. They cannot isolate the benefit of instancing.

For Vulkan, point `VK_LAYER_PATH` to the directory containing the Khronos layer manifest and library, set `VK_LAYER_VALIDATE_SYNC=1` and `TILEINK_TEST_VALIDATION=1`, and use `cargo test --release --no-default-features --features vulkan --test scene_scale --test native_viewport --test surface_materials --test core_materials --test physical_lighting --test render_graph --test texture_input --test viewport -- --test-threads=1`. The Windows check used validation layer 1.4.363. Metal device validation remains deferred.

# Resource, synchronization and lifetime review

Baseline `git diff ce750a33...0717c038`. File locations refer to the reviewed revision. The two review passes applied the repository engineering rules and the published product behavior independently.

## Standards

Four findings and one design concern. The highest impact issue was an obsolete pose surviving a live asset replacement.

| Priority | Location | Finding and resolution |
| --- | --- | --- |
| P1 | tileink_runtime/src/animation.rs 111–155 | A replacement clip with a different set of target channels could leave sampled transforms behind. Compare the Bevy target and evaluator sets before replacing clips. Changing the binding contract requires reopening. |
| P1 | tileink_runtime/src/editor/scene.rs 41–70 | Two instances could claim the same source joint and placement. Check persisted identities and reserve placement numbers even after the original root is gone. |
| P2 | src/native/scene3d/pbr/indirect.rs 75 | A 100,000-candidate pass uploaded 14,814,208 bytes of zeros. Use private GPU storage. Every segment writes all five argument words and every instance within its reported count. Skipped slots are unreachable. |
| P2 | bevy_tileink/src/asset.rs 90–97 | Decoding embedded content required a real directory. Resolve the containment boundary only for an external read. |
| Design | indirect.rs 55–75, runtime/graphics.rs 87–88, visibility.hlsl | Duplicated window, stride and argument offsets could diverge. Derive the layouts from the Rust instance type and pass the same constants to the kernel and draw encoders. |

## Specification

Four findings. The highest impact issue was publication of a broken rig. No scope expansion was identified.

| Priority | Contract | Finding and resolution |
| --- | --- | --- |
| P1 | viewer/README.md 39 | bevy_tileink/src/asset/animation.rs 116–158 accepted inconsistent morph widths and positive-weight joints outside the bound skin. Validate each primitive before publication so deform.rs 170–172 cannot fail for those reasons on the next frame. |
| P1 | bevy_tileink/README.md 7 | viewer/src/commands.rs 164–182 and editor/prefab.rs 188–206 loaded prefabs synchronously and bypassed request ordering. Decode on project workers. Commit only the current request and ignore reloads of unlinked instances. |
| P2 | ROADMAP.md 28, 34 | tileink_runtime/src/library.rs 174–204 filtered by extension. Watch the actual files, including extensionless buffers, and publish a new dependency set only with a successful reload. |
| P2 | bevy_tileink/README.md 11 | indirect.rs 12–13, 55–76 did not account for vulkan/limits.rs 150–153. Bound the padded input and output by the device storage range and dispatch limit before selecting GPU culling. |

## Ownership and regression checks

Model jobs own their input paths and share immutable results through reference-counted handles. The watcher snapshots a small list of dependencies under a mutex. File reads, decoding and world mutation happen outside the lock. The event loop owns the world and rejects stale source sets. The prepared prefab test removes the referenced model before commit. Animation, reload and compression tests cover corrupt bindings, saved identities, channel replacement, sidecar replacement and embedded data.

The graphics submission owns the storage lease through fence retirement. DX12 starts reused scratch storage in COMMON, skips the copy and transitions for compute and indirect reads. Vulkan skips the transfer while retaining the compute-to-graphics dependency. The scene scale tests compare early, boundary and late instances against direct rendering, check offscreen shadows, and sample memory while a submission is still in flight.

## Shadowed scene measurement

Run `cargo run --release --example scene_stress -- 100000` with a pinned adapter. For Vulkan add `--no-default-features --features vulkan` before the example option. On the Windows RTX 4090, the test submits 100,000 indexed triangles at 1280 × 720, warms up four frames and reports the median of 15 serialized frames. Times are milliseconds. GPU timestamps include pass transfers. Queueing overlaps submission so the columns cannot be added.

| Backend and build | Submit | GPU | Wall | Driver usage delta MiB |
| --- | ---: | ---: | ---: | ---: |
| DX12 baseline | 33.928 | 11.417 | 40.895 | 81 |
| DX12 scratch | 29.613 | 1.650 | 32.166 | 81 |
| Vulkan baseline | 31.355 | 11.084 | 38.008 | 82 |
| Vulkan scratch | 35.811 | 1.759 | 39.301 | 82 |
| Vulkan scratch repeat | 33.391 | 1.739 | 36.623 | 82 |

The first baseline did not record the GPU power state, so this pair alone cannot attribute the GPU time change to scratch allocation. Four repeat measurements of the new path gave 1.644–1.660 ms GPU and 32.587–39.612 ms wall on DX12, 1.721–1.749 ms GPU and 27.850–31.875 ms wall on Vulkan. CPU and memory savings are not established by these readings. The table sampled driver usage after completion and excludes transient peaks. The [scene stress suite](scene-stress.md) samples with work in flight. Metal continues to use direct draws and awaits hardware testing.

# Studio production review

Baseline `0717c038..a4601096` covers block textures, visibility and stress scenes, Studio authoring, runtime systems, Cloudstep and the associated documentation. The review followed ownership across upload, extraction, view recording, playback, refresh, undo and teardown. Line numbers refer to the baseline. Reproduction tests live with their owners.

## Standards

| Finding | Repair and regression coverage |
| --- | --- |
| Reload could change the number of dependencies while the detached import still held old offsets (`editor/reload.rs` 144–155, `editor/assets.rs` 130, 321–326). Undo could panic on an out-of-range split. | Rebase both dependency and warning offsets when reattaching. Reload tests replace an external buffer by a data URI and cycle the detached import through history. |
| Reload accepted a node losing its last primitive even when material overrides needed a mesh (`editor/reload.rs` 127–138). The resulting document failed its own save validation. | Validate the current world and both history directions before publication. Rejection leaves the previous asset available. |
| Removing and reinserting a physics body in one tick queued deletion of its new controller (`physics.rs` 107–148). | Reconcile against current presence and preserve controller intent. The physics regression covers same-tick replacement. |

Lifecycle and maintainability findings included duplicate body cleanup, multiple scene snapshots and ID scans per batch operation, and thumbnail draws evicting live pose streams (`views.rs` 119, `gpu/skin.rs` 167). Only observers of the same simulation now share mutable pose streams. Other views share immutable uploads. The GPU regression exercises a static thumbnail between animated frames. The review found no evidence of a permanently leaked allocation. Live cache eviction and allocation churn are separate from a leak. Metal hardware validation remains outstanding.

**Standards total** — 3 correctness violations and 3 design concerns. Highest impact was the undo panic after reload.

## Spec

| Contract | Failure and repair |
| --- | --- |
| ROADMAP, independent effects per view | Partial. Scene styling overrode Game. Both settings now persist and have separate Inspector targets, with save, play and stop tests. |
| Bevy input and Canvas interaction | Press and release could use the final cursor position for both events. Desktop and embedded input now preserve ordered event positions, including leave and blur. |
| Runtime character control | Same-tick replacement lost the motor. Covered by the physics regression above. |
| Studio reversible gestures | Changing selection during a drag could leave an unrecorded transform. Finish on the original entity with generation and world checks. Ignore selection shortcuts during the drag. |
| Studio shortcut validation | Reserve the built-in duplication and select-all chords during preferences validation. |
| Runtime timeline | Interpolating mirrored scales could yield a singular transform. Validate incompatible transitions and protect the rest-pose fallback. |
| Cloudstep objectives | Hidden gems could block completion and reappear on restart. Remove their objective markers in the disposable game world. |

**Spec total** — 1 partial requirement and 6 incorrect behaviors. Highest impact was the untracked edit after a selection change. No material scope expansion was found in the reviewed commits.

## Measurements

Windows, RTX 4090, 1280 × 720, release builds at baseline and after the visibility and animation changes. Run `scene_stress` with 50,000 crowd instances and 64 phases first, then the four rows below. Each figure is the median of 15 frames after 4 warm-ups. Times are in milliseconds. Wall time includes waiting for completion. Driver-reported memory is an in-flight process delta in MiB sampled after submission at the end of warm-up.

| API | Instances and workload | CPU submit before → after | GPU before → after | Wall before → after | MiB before → after |
| --- | --- | --- | --- | --- | --- |
| DX12 | 100k basic | 30.24 → 8.05 | 1.63 → 0.44 | 32.95 → 8.54 | 81 → 66 |
| DX12 | 100k layered | 29.76 → 8.22 | 2.30 → 1.10 | 32.49 → 8.87 | 81 → 66 |
| DX12 | 100k runners, 64 poses | 41.62 → 9.36 | 27.98 → 27.42 | 66.31 → 35.32 | 128 → 91 |
| DX12 | 10k runners, 256 poses | 55.03 → 4.20 | 21.74 → 20.11 | 77.46 → 22.82 | 88 → 60 |
| Vulkan | 100k basic | 27.16 → 7.14 | 1.71 → 0.51 | 29.71 → 7.71 | 82 → 68 |
| Vulkan | 100k layered | 27.22 → 7.23 | 2.41 → 1.20 | 29.88 → 8.04 | 82 → 69 |
| Vulkan | 100k runners, 64 poses | 25.83 → 8.32 | 23.11 → 22.09 | 45.83 → 29.94 | 166 → 92 |
| Vulkan | 10k runners, 256 poses | 8.81 → 2.30 | 12.07 → 11.88 | 18.80 → 12.98 | 114 → 59 |

The workload shares a mesh among runners and evaluates all independent phases every frame. It isolates retention and batching. It does not measure temporal decimation, Hi-Z rejection rates or arbitrary models. Animation-only GPU time on the 256-pose workload changed from 1.699 to 0.906 ms on DX12 and from 1.909 to 1.150 ms on Vulkan.

## Material pipeline memory

The first graph implementation reserved a dynamically indexed array of 25 RGB registers per fragment, even on ordinary materials. On the same 100k basic workload the process memory delta rose to 168 MiB on DX12 and 190 MiB on Vulkan. Separate fixed and programmable pipelines for both regular and compressed textures bring that down to 66 and 68 MiB. The table above reports the final runs. A material table containing a graph still opts into the programmable pipeline for that view. These measurements do not imply the same savings while editing a graph.

## Streaming and lighting review

Re-placing imported scenes previously reconstructed raw model nodes and dropped component edits. Library placement now duplicates a live subtree and reports a missing root after the last copy is deleted. Cell paths follow the owning scene across additive imports and saves. Export checks the reachable leaf documents and embedded model recipes. Extraction, streaming and presentation tolerate a temporarily detached window scene. Streaming still rebuilds the combined model on residency changes. It does not persist dynamic cell state.

Static captures and live views now share the light budget and ordering, including fill and rim. A document revision and the source model guard worker commits. Regression coverage includes stale captures, undo, save, reload, independent diffuse and reflection weights, point and spot shadows, and emission under GTAO. The [lighting guide](https://github.com/Jianqoq/tileink/blob/0a055ce01454643c79a48ec3616212f798aa0d37/viewer/README.md#baked-lighting) lists the remaining capture approximations.

## GPU execution

DX12 and Vulkan use a persistent model-space stream for at least 1,024 opaque instances within dispatch and buffer limits. The first accepted submission uploads the complete stream. Later submissions reuse the queue-ordered allocation, patch dirty records or republish on structural changes. An abandoned recording invalidates the delta base. One binding segment occupies at most a 16 KiB constant window. The GPU computes clip coordinates for each pass and emits indexed arguments, including zero-instance commands. LOD selection uses the stricter visible camera or light error with the union of mesh bounds. Additional LOD candidates increase storage and command count. `SceneStats.triangles` on this path is an upper bound before GPU rejection. No readback is required in the frame loop.

Opaque single-sample shading with camera depth reduces the current frame into 4 × 4 and 16 × 16 far-depth cells. Uncovered samples and uncertain bounds remain visible. MSAA skips the occlusion test. Posed vertices bypass static bounds. Small scenes, Metal, cascades, blended layers, transmission and over-budget buffers use ordered direct selection. [Odd-size scene tests](../../../tests/scene_scale.rs) compare direct and indirect output. A separate device test inspects the generated argument count with and without a single uncovered pixel.

Bevy supplies joint globals, inverse bind transforms and the inverse mesh transform. The GPU constructs palettes for a batch, then morphs and skins each output. Pose streams are published after successful submission and recycled only when no previous view still owns them. Nonzero Studio LOD error also enables temporal sampling for small animated assets. Projected diameters below 48 and 12 pixels update every second or fourth extraction respectively. This deliberately approximates distant motion. Full-rate Bevy systems, input and root transform updates continue.

## Release verification

The Windows matrix used the same RTX 4090 with one Rust test thread. Vulkan runs used the local validation layer and synchronization checks. The root integration counts exclude the ordinary library suite and separately enabled GPU library tests. Child test processes are counted only by the parent harness.

| Suite | DX12 | Vulkan |
| --- | ---: | ---: |
| Renderer library | 982 | 980 |
| Additional device library tests | 206 | 201 |
| Root integration tests enabled by default | 159 | 171 |
| Additional GPU and pinned compiler integration tests | 29 | 30 |
| Bevy adapter and shared runtime | 95 | 96 |
| Studio | 48 | 48 |
| Cloudstep | 11 | 11 |
| **Total Rust test cases** | **1,530** | **1,537** |
| SVG comparisons, no changes | 1,712 | 1,712 |
| Example comparisons, no changes | 15 | 15 |

All five crates passed release Clippy with warnings denied and formatting checks. Both languages of the documentation site built successfully. The standalone game presented eight smoke frames on each API. The playback tests drive keyboard input through both courses, pause, close and reopen a temporary checkpoint, and reach the final gate. A fixed pool of fragments shares the original prism mesh. A dash returns to ordinary movement speed at the end of the impulse so steering works near narrow platforms.

The first automated switch to the programmable material exceeded the five-second idle deadline on both APIs. The DX12 action trace stopped immediately after selecting Checker. Two subsequent runs on each API passed without changing that deadline. This is consistent with pipeline creation on first use, but the driver cost was not isolated. The final four graph frames and seven lighting frames per API matched the human-reviewed frames pixel for pixel outside the live status bar. The comparison is within each API. DX12 and Vulkan do still differ near some silhouettes. The two game recordings are time-dependent.

A temporarily removed window configuration used to discard the residency ledger. Restoring the same handle then left the cell model with no entities. Suspension now keeps the current residents. Replacing the handle releases them and discards pending jobs. The partition test detaches, restores, crosses the preload margin and verifies that surviving meshes and the base model remain valid.

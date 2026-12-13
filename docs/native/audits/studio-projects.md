# Studio projects review

Scope is `git diff b5f80bf0...21e84bb5`. The two reviews independently examined the same change. Line numbers in this report refer to that revision.

## Standards

- **P1** `tileink_runtime/src/editor/reload.rs` lines 57–68 inferred material override intent from value equality. A matching intermediate source revision erased the override. Each editable channel now retains its own override bit through reload and history.
- **P1** `tileink_runtime/src/library.rs` lines 19–28 wrote to whichever asset the game selected, even on an HDR-only reload. Track the originating handle and resource identities so unrelated edits survive.
- **P1** `tileink_runtime/src/views.rs` lines 47–80 used cached bounds and square output for automatic framing. Resolve automatic cameras against current bounds and each output's aspect.
- **P2** `tileink_runtime/src/editor/reload.rs` lines 119–125 checked only the current vertex color channel. Validate channels referenced by earlier document revisions before replacement.
- **Design** Two renderers independently uploaded the same asset set. Each additional view now shares immutable geometry, texture and environment objects on the same device. Each retains its own renderer, pending submissions, target and temporal history.

## Spec

- **P1** Material overrides should survive source changes, including a temporary match with the user's custom value. The reload test saves during the match and verifies both live and reopened documents.
- **P1** Undo should remain valid after reload. The regression removes an inactive color set referenced by undo and checks that the replacement is rejected.
- **P1** Automatic framing should cover current content in Edit, Play and standalone. Only an authored pose now produces a fixed Orbit component.
- **P1** Pausing and focus changes must release held controls. Neutralize processed gamepads during suspended capture. Record pointer coordinates on the first press, including a stationary click after resume.
- **P2** Unchanged GPU assets should survive preview refresh. The secondary renderer rebinds the shared assets without discarding its pipeline cache.

## Verification

The DX12 measurement used the WaterBottle GLB after one editor render, then created six fresh Play sessions, drew Scene and Game at 720 × 640 and completed both readbacks. Median wall time fell from 560.36 ms to 10.38 ms on this host. This includes session creation and GPU setup. It is not a frame rate measurement. The temporary probe was removed.

Standards found four correctness issues and one design issue. Spec found five issues. The most severe on each axis involved the loss of authored material values.

## GPU deformation

The original implementation rebuilt deformed vertex arrays on the CPU. This made the per-frame cost grow with the number of vertices even when the only changing inputs were joint transforms and morph weights. Bind data now stays on the device. The adapter produces mesh-local joint matrices and weights. A compute dispatch applies morph targets before skinning and writes one position, normal and tangent stream per changed primitive and instance. Shadow and color passes read the same stream. Reuse of stream storage waits until no viewport needs its previous pose. For TAA a moving surface also supplies its previous vertex position. The simulation and animation graph remain with Bevy.

On Windows DX12, the playback probe used 12,513 vertices, two joints and one morph target. Over 18 timed frames at 720 × 640 the median elapsed time from animation update through image readback fell from 11.83 ms to 3.51 ms. This measures the application path including CPU work and readback. The conservative GPU path can frame the animated mesh more loosely. A separate fixed-camera comparison against CPU-evaluated geometry matched all 460,800 RGBA pixels. In the moving TAA sequence DX12 and Vulkan differed at 335 pixels, with mean absolute channel error 0.0615 and maximum 227 on the 0–255 scale. This workload does not establish a budget for large crowds. The timing probe was removed. A [permanent readback test](../../../src/native/scene3d/lifetime_tests.rs) covers nonuniform transforms, morphs, skinning and stream reuse.

## Project integration

- On Windows a running Cargo artifact prevented the next editor build from replacing its binary. An independent copy in a reusable slot keeps that artifact replaceable. A generated project completed two successive source changes and session handoffs. The old process waits for the new document to load and its watcher to start before accepting the handoff.
- The Windows PTY requests the cursor position before dispatching input. The terminal now responds across packet boundaries. Input is cleared after dispatch, avoiding a second borrow of the text value. The window test waits for the command's output.
- A first root mesh starts at the origin. Additional root meshes are placed beyond existing geometry and reframed, so a new object cannot disappear inside the existing one. Children keep their local origin.
- A generated release game rendered eight frames both at the initial destination and after moving the distribution to another folder. Packaging tests reject overwrites, recursive destinations and external document paths.
- DX12 and Vulkan each passed the 15 example and 1,712 SVG image comparisons with zero changed PNGs. Studio, runtime and adapter tests ran in release mode with a single test thread. Metal device validation remains deferred.

# Studio game readiness review

Reviewed `git diff 21e84bb5...ce750a33`, covering 95 files. The checklist uses AGENTS.md, CONTRIBUTING.md and the native API contract. The feature requirements come from the [Studio workflow](../studio-projects.zh-CN.md), runtime README and roadmap. Locations refer to the reviewed revision.

## Standards

- **P1** `bevy_tileink/src/gpu/skin.rs` lines 79–90 called `mem::replace` before a fallible dispatch. A bad pose could leave the last good identity associated with an uninitialized texture. Publish only after successful submission. Regression covers A → invalid B → A.
- **P1** `tileink_runtime/src/animation.rs` lines 20–66 matched the nth mesh to the nth joint. Deleting one joint could bind an unrelated character. Persist placement IDs across save, history and duplication.
- **P1** `tileink_runtime/src/editor/reload.rs` lines 121–134 swapped geometry without checking animation layout. Validate the binding contract before publication and refresh compatible animation assets in place.
- **P2** `bevy_tileink/src/native.rs` lines 350–385 reversed only the newly appended ID range. High authored IDs could cause a draw failure. Restore total order when ranges overlap.
- **P2** `bevy_tileink/src/gpu/skin.rs` lines 89 and 95 retired each compute dispatch separately. This understated measured GPU duration and imposed an artificial frame limit on characters. Compute and graphics receipts now retire together.
- **Design judgment, duplicated code** Native and glTF triangle strip conversion repeated the alternating winding rule. Both now use one triangulation function.

## Spec

- **P1** Runtime README, “Pausing runs no game schedules”. Seeking called a full tick in `playback.rs` lines 101–123. Evaluate animations, propagate transforms and extract without advancing gameplay. Test a user Update counter.
- **P1** Runtime README, “each imported animation placement gets a Bevy player and graph”. `animation.rs` lines 20–65 could assign another placement's joints. The test deletes the first of two instances' joints.
- **P1** Roadmap, asset reload. `library.rs` lines 35–61 retained obsolete clips and inverse binds. Update their handles, resample paused views and reject incompatible joint layouts, target defaults or clip counts before swapping. Reopen such assets explicitly.
- **P1** Studio workflow, preserve overridden fields. `editor/prefab.rs` lines 89–101 handled a missing component table as a replacement. Always serialize the map so independent component additions survive the three-way merge.
- **P2** Studio workflow, verify the outgoing document before closing. `iteration.rs` lines 117–125 omitted the save destination and split mode. Include both in the handoff check.

No clear scope expansion found. Standards identified five correctness or measurement issues and one design concern, led by publishing a bad GPU stream. Spec identified five issues, led by cross-character joint binding.

## Dependency inventory

GitHub's open Dependabot inventory at review time contained 78 alerts on the default branch. All referenced `website/package-lock.json`. The five critical alerts spanned four npm packages. The review does not close alerts or upgrade the website toolchain. Track those upgrades separately from Rust renderer changes.

## Follow-up and measurements

The runtime now binds animated instances by placement, validates reload layouts before publishing, keeps animation scrubbing separate from game updates and retains all GPU receipts for a frame. The project handoff verifies the save destination and split mode. Floating panels and the File popup have ambient and contact shadows.

[Cloudstep](https://github.com/Jianqoq/tileink/blob/0a055ce01454643c79a48ec3616212f798aa0d37/games/cloudstep/README.md) exercises the editor, input, standalone export and Canvas composition. A regression reproduces the missing game font database in a fresh renderer. The game emits outlines from the font database that performed shaping.

### Cloudstep replay on DX12

The replay used an RTX 4090, a 1440 × 796 Game view and 180 fixed steps. Each 60-step loop held W, jumped at step 22 and restarted at step 59. Exclude the first 30 steps. The same runner called `Playback::advance` and `Playback::draw` before and after the renderer change, in A B B A A B order. The following numbers are the medians of three run medians. The viewport measurements exclude window presentation and the 2D HUD.

| Time in ms | Before | After |
| --- | ---: | ---: |
| CPU render submission | 2.53 | 2.53 |
| GPU pass receipts | 1.48 | 1.42 |
| Simulation and draw call on host | 2.620 | 2.619 |

The game uses the direct path. It benefits from per-pass frustum tests, caster grouping and reusing the normal basis. This measurement does not predict speedups for other scenes. The [large-batch regression](../../../tests/scene_scale.rs) checks a different path, where a compute pass compacts visible draws inside each 128-instance window and generates GPU draw arguments. It compares the pixels from 1,051 candidates with a three-object reference. Candidates outside the camera can still cast shadows. Deformed draws bypass rest-pose culling.

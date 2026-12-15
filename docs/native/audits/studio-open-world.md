# Studio scale review

> Historical results from before 3D lighting was removed. For the current rendering behavior and tests, see [surface materials](../surface-materials.md).

Reviewed `a4601096..44e319c2` (127 files, 8,227 insertions, 1,138 deletions). References below refer to the reviewed revisions. The standards and feature contract reviews ran independently. Follow-up checks traced model handles through Bevy's asset tracker and command leases through the native submission queues.

## Standards

| Finding | Evidence and resolution |
| --- | --- |
| P0 · Ownership | `tileink_runtime/src/editor/partition.rs` 119–140, 251–273 and `bevy_tileink/src/lib.rs` 54–55. Replacing the combined model dropped handles without installing asset tracking. The unload test found five stored assets with only one in use. Register SharedModel after AssetPlugin and before the first game handle. The regression retains an external handle, then releases it and checks repeated unloads. |
| P1 · Save semantics | `editor/project.rs` 245–250, 278–284. Save As rewrote the file but changed the live scene's base directory underneath relative WorldCell values. Bind relative references to the original home, including both history directions and prefab baselines. Test immediate play, undo, redo and resave. |
| P1 · Capacity | `src/native/scene3d/pbr/probes.rs` 32–40, `editor/project.rs` 98–104 and `partition/resident.rs` 32–41. Material and probe rows share 16,384 lines including the header. Expose one capacity calculation and use it at validation, capture publication, residency and rendering. Disabled probes require no rows. Tests cover exact fit, overrun and disabled probe contributions. |
| Design judgement · Duplicate code | `editor/layer.rs` 152–163 and `editor/partition/resident.rs` 49–59 independently rebased and applied material overrides. Share that operation, keeping the default-value ledger with the editable layer. |

The first three items violate the correctness and edge-case requirements in AGENTS.md. The last item is a maintenance concern. Review of the indirect draw loop found that CPU visibility selection is bypassed while GPU compaction is active, preserving correspondence between candidates and draws. Pending receipts own their mesh, texture and pipeline leases until queue completion. The leak above was in CPU asset storage.

## Spec

| Contract | Finding and resolution |
| --- | --- |
| Studio README 142, last 120 completed frames | Partial. `bevy_tileink/src/gpu.rs` 267–281 overwrote earlier completions when several receipts retired together. Retain the last 120 in order and let Studio deduplicate by submission time. Exercise 125 completions. |
| Studio README 53, depth 32 and 400,000 expanded nodes | Partial. `editor/prefab.rs` 225–252, 442–448 published before validating nested expansion. Run the same expansion used on read before persisting. Test the 33rd level and loss of a child on update, checking file contents. |
| Production review 64, 48 and 12 pixel animation thresholds | Partial. `bevy_tileink/src/gpu/skin.rs` 127–145, 185 used undeformed boxes. Use the same morph and joint envelope for framing and sampling. Both signs of a large morph restore full-rate sampling. |
| Production review 54, portable cell references | Incorrect. Changing the document path redirected live anchors to the wrong directory. Reproduced and repaired in the Save As test above. |
| Cloudstep README 34, continue from an island | Incorrect. `games/cloudstep/src/course.rs` 71–75 treated hidden islands as valid destinations while collision skipped them. Restore the safe start when the saved island is hidden. Covered by a disposable Bevy world with a hidden checkpoint. |

No scope expansion identified.

## Dependencies

RustSec advisory database `9af89d8dc`, cargo-audit 0.23.0. The root lock had four advisories and two warnings. Updated only crossbeam-epoch, serde_json, memmap2 and rustix to versions already used by Studio. Rechecking six Cargo locks including the new Windglass project returned zero vulnerability entries. Informational warnings remain for paste, fxhash and heapless 0.8 through rstar → parry3d → avian3d. These warnings remain visible in audit output. No blanket advisory exceptions were added.

GitHub reported 78 open alerts for website/package-lock.json on default branch main at 93529ce4. The reviewed branch already has a different lock. Local npm audit of the website lock returned zero. This review does not change main or close its alerts.

**Review totals** — Standards 3 defects and 1 design concern, highest impact retained model assets. Spec 3 partial and 2 incorrect behaviors, highest impact incorrect live scene references after Save As.

## Material compilation and residency measurements

On an RTX 4090, Windows automation selects Material and creates Checker from a responsive editor. With an empty application cache, interaction completed in 385 ms on DX12 and 344 ms on Vulkan with validation. Exact shading arrived at 5.918 s and 7.113 s respectively. With a populated cache, exact shading took 359 and 341 ms. The driver cache was left intact. The previous executable with warm driver state measured 394 and 383 ms, so these runs do not quantify an absolute cold compiler speedup. Moving compilation off the interactive path preserves the five-second input deadline even when compilation exceeds it. All 16 settled graph images (four states, two backends, cold and warm) matched the corresponding approved reference outside the live status bar.

Each device owns a worker and joins it before native teardown. Prewarming a referenced graph requests the same variant used for rendering. The editor temporarily draws the base material, wakes up on completion and invalidates temporal history. Game and offline draws wait for exact output. Cache entries include device and shader identities. This measurement covers graph edits, excluding startup, and leaves Metal hardware validation outstanding.

For world streaming, a 960 × 540 DX12 Bevy application alternated the observer across a Garden.glb cell boundary with WaterBottle.glb in the base scene. After two warm-up crossings the median host draw submission over eight crossings fell from 10.09 ms to 8.73 ms, with 8.83 ms on repeat. Process GPU memory was 143 MiB in both configurations. The temporary measurement harness was removed. Tests check resource identity for survivors, release after eviction, local texture indices and shared depth. Only the material directory and changed segment bindings must be republished on membership changes.

## Application checks

Windglass exercises authored transform tracks, IK, terrain, particles and a navigation trace in the same game. Three follow-up regressions exposed real interaction issues.

- A translated terrain produced an out-of-range sample during baking due to a world-to-local round trip. The bake and map now read integer grid samples. A test at a non-integral origin visits all 256 quads.
- During a sprint the companion approached along the camera axis. The game now queries both shoulders for a clear path before falling back to the player. The input replay checks lateral separation and reset.
- A large caster volume detached cascade shadows from nearby objects. With unchanged camera and geometry, increasing the radius to 100 produced red 220 at both the lit and occluded samples. Fitting the depth offset to each cascade's XY texel footprint restores the shadow without clipping distant casters. See lighting.

The standalone renderer consumes plain scene data and has no dependency on Bevy. The game uses an articulated character and a terrain-based controller. Navigation is limited to a single height per location per surface. Hardware tests cover Windows. Physical monitor migration and native Metal execution remain outstanding.

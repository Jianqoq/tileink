# Windglass

A third-person exploration project for Tileink Studio. A courier arrives at the wayhouse in a mountain pass. Talk to Mira, carry the windglass to three bell towers in any order, then return to Mira. The floating guide uses the navigation mesh and prefers the side of the camera with room to move.

## Run

From the repository root on Windows with the DX12 backend, choose one command.

```powershell
cargo run --release --manifest-path games/windglass/Cargo.toml --features editor --bin editor
cargo run --release --manifest-path games/windglass/Cargo.toml --features desktop --bin game
```

For Vulkan add `--no-default-features --features vulkan`. The editor and game install the same [Bevy plugin](src/lib.rs). Inside Studio choose Play and click the Game pane. Split view maximizes Game.

| Control | Effect |
| --- | --- |
| WASD, Shift, Space | Walk relative to the camera, run, jump |
| Right drag, wheel, C | Orbit, zoom, face north |
| E | Accept the quest, ring a nearby bell or finish the delivery |
| R | Reset the courier, companion, bell effects and quest |

The map rotates with the camera. White marks Mira. Gold marks unlit bells. Mint marks completed bells. The HUD, map, sky and text outlines use Tileink Canvas with [Noto Sans](assets/Noto-LICENSE-OFL.txt). The three-dimensional scenery and particle trails run in the game viewport.

## Edit

Open [the scene](scenes/valley.tkscene) with the project editor. Select **Courier** to tune speed. Select **Leg R → Animator** for synchronized stride blending and footfall markers. **Lantern arm → TwoBoneIk → Skeleton** previews the hand target and pole. **Wisp → Walker** controls movement. In Play the AI strip reports the active behavior branch. Select **Bell 1 → ParticleEmitter** and turn on Emit to preview its curves before playing. The quest system controls emission in Play.

The sample is one continuous 112 m square terrain with a single quest, three landmarks and no persistent save. It uses an articulated hierarchy, a height-field character controller and authored circular blockers. Painted forest is scenery. This project does not test streaming across multiple levels. See the [separate cell tests](../../tileink_runtime/tests/partition.rs) for that workload.

## Reproduce

The checked-in scene and GLB require no generation step. The original meshes come from [landscape.py](tools/landscape.py), using only the Python standard library. Running it replaces the generated Valley.glb. [author.rs](src/bin/author.rs) imports the model, sculpts the mountain rim, paints roads, scatters trees and adds reflected components through Studio APIs. Supply a new output filename to protect edited levels. The checked-in JSON uses portable path separators and groups the height and mask arrays by row.

```powershell
python games/windglass/tools/landscape.py
cargo run --release --manifest-path games/windglass/Cargo.toml --bin author -- games/windglass/scenes/rebuilt.tkscene
cargo test --release --manifest-path games/windglass/Cargo.toml --features editor,desktop --all-targets -- --test-threads=1
cargo run --release --manifest-path games/windglass/Cargo.toml --features editor --bin editor -- --smoke --play-test --wind-test
```

[Input replay](tests/quest.rs) completes the east, west and north bells in that order. It also tries early and repeated interactions, pauses a jump and checks companion clearance. The window run drives the hierarchy, IK preview, Play and a sprint to the north bell.

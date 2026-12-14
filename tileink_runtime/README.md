# Shared Bevy scene runtime

[Studio](../viewer/README.md) and the [standalone host](examples/scene.rs) enter the same game through `Studio::game_app`. The game owns its ECS world, camera, lighting and material settings. A Bevy asset handle references shared decoded data with copy-on-write isolation. Studio keeps its selection, hierarchy, uncommitted state, undo and redo records. Runtime GPU history belongs to the game session.

```powershell
cargo run --release --manifest-path tileink_runtime/Cargo.toml --example scene
cargo run --release --manifest-path tileink_runtime/Cargo.toml --example scene -- "C:\models\demo.tkscene"
cargo run --release --manifest-path tileink_runtime/Cargo.toml --no-default-features --features desktop,vulkan --example scene -- --smoke
```

The [project template](src/project/plugin.rs.in) implements `GameProject` on a Bevy plugin. `Project::load` registers its schema before reading scene data. Each `Studio::game_app` installs a fresh plugin instance after restoring authored entities, before Startup. This keeps game systems out of the editor World. The built-in `Spin` component demonstrates a reflected angular speed and a Bevy `FixedUpdate` system.

The preview is initialized with zero elapsed time. Bevy advances the fixed 60 Hz simulation independently of the presentation cap. Pausing runs no game schedules. A step supplies exactly one fixed interval. The preview bounds elapsed wall time to 100 ms per update and discards paused time. Stop drops the preview. There is no automatic writeback to the document. Game code may still perform external I/O. The world boundary does not sandbox arbitrary plugins.

## Authoring and deployment

`Studio::blank` starts with an empty root. Use `create` to add entities, `reparent` to preserve world transforms and `create_prefab` to link a subtree to a file. Prefab refresh merges values against a saved base and requires matching topology. Undo applies to scene changes. Publishing a prefab writes an external file.

In Play, each imported animation placement gets a Bevy player and graph. The first clip loops. Pause to seek or cycle clips. The GPU handles vertex deformation. The editor and game share immutable resources on the same device, with separate camera histories. [Architecture review and measurements](../docs/native/audits/studio-projects.md)

`Project::package` stages the game executable, manifest, startup scene and assets in a fresh directory. Generated games call `Project::runtime` to resolve a manifest next to the executable. Projects created before export support must update their [game entry point](src/project/template.rs) to use this call before distribution.

## Physics

Use **Add component → Add PhysicsBody** in the Inspector. Choose a box (full side lengths), sphere (radius) or Y capsule (radius and total height). The entity's scale applies to its local collider. Static bodies make platforms, dynamic bodies respond to forces and contacts, and kinematic bodies accept scripted velocity. Character mode adds a swept, sliding kinematic controller. Keep simulated bodies on their own entities, with animated visuals on children.

Both hosts run Avian at the shared fixed timestep. Only the reflected settings go into the scene. Solver state, velocity and contacts are discarded on Stop. For game systems, use `tileink_runtime::avian3d::prelude` for native physics types. The physics dependency enables 3D collision without Bevy's rendering and debug drawing plugins.

```rust
use tileink_runtime::physics::Motor;
use bevy_ecs::prelude::*;
use glam::Vec2;

fn walk(mut players: Query<&mut Motor>) {
    for mut motor in &mut players {
        motor.direction = Vec2::new(1., 0.); // world X, Z
        motor.jump |= motor.grounded; // repeated hops while this system runs
    }
}
```

Register input in `FixedUpdate`. The controller consumes a jump once per tick. It samples gravity on Y and sweeps against other colliders, excluding itself. It does not automatically climb steps or attach itself to moving platforms. The [physics tests](tests/physics.rs) use the actual solver and play session.

Call `studio.game_app()` to drive a ready game manually with `App::update`. To add host plugins before Bevy completes initialization use `studio.game_app_with(|app| { /* configure */ })`. Both return before the first startup tick. The desktop window uses its own runner for plugin finalization.

## Local animation

The [timeline](src/timeline.rs) stores an entity's local transforms in an `Animator`. Translation and scale use linear interpolation and rotation uses spherical interpolation. The first and last keys clamp outside the recorded interval. An empty state yields the original pose. Durations are in seconds. Inserting at an existing time replaces that key.

The runtime creates a `Player` for each animator. Call `player.trigger("jump")` to follow a matching transition at the next fixed update. A matching trigger takes precedence over an automatic edge. The blend moves from the outgoing pose to the new state's moving pose with smoothstep. Its clock survives loop boundaries. Interrupting a transition captures the current pose. The clock, triggers and pending blend disappear with the play world.

Drive a one-dimensional blend tree with `Player::set_blend`. Zero samples the current state's keys. Positive thresholds select neighboring child tracks at the same normalized phase. Inputs are strictly increasing through one, with a maximum depth of twelve and no cycles. The active state emits `AnimationEvent` messages at marker crossings. Time zero fires on entry and loop wrap. Blend inputs contribute poses. Their markers do not start separate event streams.

For a three-joint chain, `timeline::ik::TwoBoneIk` solves a target and pole after animation and before propagation. It requires positive uniform scales and nonzero bone lengths. Inaccessible goals clamp to the reachable ray. The runtime restores the prior input pose before sampling again so a fractional weight stays stable.

Use child transforms to animate visual parts independently of a physics root. Imported skeletal and morph clips keep their Bevy animation path. The [timeline tests](tests/timeline.rs) cover editing, persistence, playback and blending.

## Scene composition

Use `PreparedLayer::start` with the project component catalog, then commit its result on the editor thread with `Studio::add_layer`. This materializes editable data with fresh identities. Use `editor::partition::WorldCell` for temporary gameplay content instead. The runtime publishes `CellState` on the anchor and a `CellMember` component on each streamed entity. A failed read leaves the base intact. Move outside the preload range and back in to retry. Cell scenes must be leaves. Place them and all referenced assets under the project asset directory for export. See the [streaming tests](tests/partition.rs).

`Studio::prepare_bake` extracts a shared model, instances and lights. Call `integrate(side)` on a worker and `commit_bake` on the owner thread. Saving stores the probe grid with the scene. Preview and the standalone host share the field. See [capture limits](../viewer/README.md#baked-lighting).

## Navigation

A `WalkSurface` on an unrotated, unscaled terrain bakes at game startup. The mesh retains pairs of triangles whose two slopes pass the limit. Clearance conservatively erodes the edges. There is one ground height per XZ position. Changing the terrain requires another bake. Bridges above walkable ground, arbitrary imported triangle soups and navigation links are unsupported.

`NavMesh::path` runs A* over shared edges then checks shortcuts against all touched cells. Dynamic obstacle discs are expanded by the surface clearance. A root `Walker` uses the first containing surface for id zero, or the requested scene id. It replans when the target or surface changes or its next segment becomes blocked. Each fixed step writes a reactive selector and sequence trace to `TraceLog`. Agents do not implicitly avoid one another. See [the moving obstacle test](tests/navigation.rs).

## Input

Both hosts install Bevy's `InputPlugin` and `GilrsPlugin`. Read `ButtonInput<KeyCode>`, `ButtonInput<MouseButton>`, `AccumulatedMouseMotion`, `AccumulatedMouseScroll` and query `Gamepad` in game systems. `GamePointer` contains a normalized cursor position relative to the game viewport or primary window. Winit supplies standalone events. In Studio, click Game to give keyboard focus to the preview. Losing focus or pausing discards pending motion and releases held controls at the next simulation update. Studio supplies a synthetic input entity. Systems that specifically query an OS Window still need a desktop host.

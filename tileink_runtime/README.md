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

## Input

Both hosts install Bevy's `InputPlugin` and `GilrsPlugin`. Read `ButtonInput<KeyCode>`, `ButtonInput<MouseButton>`, `AccumulatedMouseMotion`, `AccumulatedMouseScroll` and query `Gamepad` in game systems. `GamePointer` contains a normalized cursor position relative to the game viewport or primary window. Winit supplies standalone events. In Studio, click Game to give keyboard focus to the preview. Losing focus or pausing discards pending motion and releases held controls at the next simulation update. Studio supplies a synthetic input entity. Systems that specifically query an OS Window still need a desktop host.

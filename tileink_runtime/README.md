# Shared Bevy scene runtime

[Studio](../viewer/README.md) and the [standalone host](examples/scene.rs) enter the same game through `Studio::game_app`. The game owns its ECS world, camera, lighting and material settings. A Bevy asset handle references shared decoded data with copy-on-write isolation. Studio keeps its selection, hierarchy, uncommitted state, undo and redo records. Runtime GPU history belongs to the game session.

```powershell
cargo run --release --manifest-path tileink_runtime/Cargo.toml --example scene
cargo run --release --manifest-path tileink_runtime/Cargo.toml --example scene -- "C:\models\demo.tkscene"
cargo run --release --manifest-path tileink_runtime/Cargo.toml --no-default-features --features desktop,vulkan --example scene -- --smoke
```

Use `Loaded::open_with` with an application catalog for custom component types. Register project-specific systems in the same function for both hosts. For example, extend `Studio::game_app` or supply the same configuration callback to `Playback::play_with` and the standalone app before its first update. The built-in `Spin` component demonstrates a reflected angular speed and a Bevy `FixedUpdate` system.

The preview is initialized with zero elapsed time. Bevy advances the fixed 60 Hz simulation independently of the presentation cap. Pausing runs no game schedules. A step supplies exactly one fixed interval. The preview bounds elapsed wall time to 100 ms per update and discards paused time. Stop drops the preview. There is no automatic writeback to the document. Game code may still perform external I/O. The world boundary does not sandbox arbitrary plugins.

The host accepts a single camera and uses [bevy_tileink](../bevy_tileink/README.md) for rendering. The standalone example receives Winit input. Preview does not inject OS window events or emulate a complete Winit application. Third-party systems that require Winit windows need a host-specific input bridge.

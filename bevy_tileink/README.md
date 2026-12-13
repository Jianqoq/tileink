# bevy_tileink

Use Bevy 0.20.1 for the application and ECS. Tileink takes ownership of the 3D passes, antialiasing, Canvas composition and presentation. Neither this crate nor the shared scene runtime depends on the editor UI or Bevy's default renderer.

## Standalone application

From the repository root, run the [minimal game](examples/game.rs).

```powershell
cargo run --release --manifest-path bevy_tileink/Cargo.toml --features desktop --example game
cargo run --release --manifest-path bevy_tileink/Cargo.toml --no-default-features --features desktop,vulkan --example game -- --smoke
```

`DesktopPlugin` sets up Bevy time, input, accessibility, Winit, the primary window and Tileink. If an application already owns the Bevy window, install `TileinkWindowPlugin` with the `window` feature and avoid other plugins that acquire its swapchain. Select one backend per build. Windows supports DX12 or Vulkan. Metal needs macOS hardware and is pending validation.

1. Add a `SharedModel` to Bevy's `Assets<SharedModel>` and put its handle into `WindowScene`. A single model table can combine multiple source files. `SceneObject.source` addresses a node in the table.
2. Spawn `SceneObject` with a unique nonzero ID, a local `Transform` and optional `ChildOf`. Hierarchy visibility includes non-rendering parents. Use `PointEmitter` on an entity with a transform. One `Orbit` component selects the camera. Without a unique camera the view automatically fits the bounds.
3. Game systems can move and spawn entities. Extraction runs in `PostUpdate` after transform propagation. Motion keys change when a persistent ID is reused by a different Bevy entity or the source changes. Optional `Overlay` draws a Canvas HUD.
4. The main-thread system acquires the primary window image in `Last`. The surface retains the native window through the last submitted work. Minimized zero-sized targets skip acquisition. The native example and the game share [surface implementations](src/surface).

For embedding, install only `TileinkPlugin` and use `GameRenderer` with `GameInput::from_world`. A host owns presentation and can place the resulting texture in its Canvas. The [shared scene runtime](../tileink_runtime) builds a game from Studio documents and supplies this path to editor playback.

## Native meshes and animation

See the [native component tests](tests/native.rs) for a minimal setup. Spawn `Mesh3d` with a Bevy mesh handle, `Transform` and optionally `Surface3d` with a handle to a Tileink `SurfaceMaterial`. Store linear material factors and texture references in `surface` and the corresponding RGBA images in `images`. The renderer also extracts hierarchical visibility, point, spot and directional lights. The active perspective `Camera3d` with the highest order takes precedence over an authored `Lens`. Orthographic projection is outside this path.

The game supplies joint transforms, `SkinnedMesh` and morph weights. The adapter extracts mesh-local joint matrices and weights. Tileink computes morph deltas, then skinning on the GPU. Shadow and surface passes consume the same stream. Each view retains its own previous pose for TAA. The glTF loader supports four joint influences per vertex and up to 256 morph targets.

## Boundaries

The desktop host currently presents one primary view. Each game renderer owns its own temporal history. A changed Bevy asset collection refreshes GPU assets on the next draw, including after suspension. The shared runtime owns file watching, animation playback and the two Studio views. Game materials use Tileink's asset type directly. The smoke example requests minimize and restore, changes a material and resizes the window, then exits after verifying presentation at the new extent.

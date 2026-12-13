# bevy_tileink

Use Bevy 0.20.1 for the application and ECS. Tileink takes ownership of the 3D passes, antialiasing, Canvas composition and presentation. Neither this crate nor the shared scene runtime depends on the editor UI or Bevy's default renderer.

## Model loading and visibility

`asset::ModelCache::new(bytes)` creates a bounded loader with a dedicated worker. Poll the receiver from `request(path)` with `try_recv`. Studio and the game use `SharedModel::load` on project workers or during startup. Cache hits share an immutable model. The first edit clones it. A hit requires a matching content hash for every recorded input, including sidecar buffers, MTLs and textures. The 256 MiB default budget estimates source bytes and the main decoded arrays. It excludes GPU memory and live handles.

The importer expands Draco and EXT or KHR Meshopt streams before ordinary glTF accessor checks. MaterialImage accepts PNG, JPEG, single-face Basis and KTX2 textures. KTX2 stores authored RGBA8, BC1–BC7 (including BC6H), ETC2, EAC and 2D ASTC LDR. All levels are checked before publication, including independent Zstd and zlib streams. Basis keeps its original payload for device-specific transcoding. A worker can call `for_target` with a snapshot of supported formats.

The renderer packs each supported format into a sampled GPU page, with mips addressed in block units. Hardware decodes the selected blocks. Slot-specific transfer, wrapping, anisotropy and trilinear filtering stay shared. Incomplete block chains clamp to the last supplied mip. RGBA chains generate missing tails. The current pipeline supports seven distinct block formats per atlas within the device's image extent. Additional or unsupported formats use RGBA8, which clamps negative and HDR values. A GPU supporting BC6H preserves its range on the direct path. The editor and game use the same upload plan. The [Vulkan feature rules](https://docs.vulkan.org/spec/latest/chapters/features.html) allow a per-format image query for devices created by a host.

The backend can generate up to three simplified levels from the original static mesh. A zero error budget keeps full detail. Posed geometry keeps the original topology. On DX12 and Vulkan, shadowed PBR scenes with at least 1,024 candidate draws and a padded instance stream within the device dispatch and storage limits can compact instance lists and generate indexed draw arguments on the GPU. Mesh binding and LOD selection stay on the CPU. Small scenes, individual shadow atlas splits and Metal use direct draws. See the [original measurements](../docs/native/audits/studio-game.md) and [resource review](../docs/native/audits/studio-resources.md).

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

## Game UI

Spawn `bevy_tileink::ui::UiNode` entities and use Bevy's `ChildOf` for containment. Set `children` to `Flow::Row`, `Column` or `Overlay` on the parent. Children inherit clipping. Use `UiNode::label("Score")` for passive text, `progress` in 0–1 for a bar and a nonempty `action` for a button. The shared runtime publishes `UiClick { entity, action }` for a press and release on the same enabled action. Read it with a Bevy `MessageReader<UiClick>` in Update. Custom hosts should feed normalized game viewport positions to `UiFrame::hover`, forward edges to `button` and cancel capture on focus loss.

Each window lays out against its own dimensions. `UiFrame::paint` records the game hit regions and `preview` only draws. The canvas uses shaped outlines so glyph IDs never leak across font databases. Register font bytes with `UiFrame.fonts.add` and set `UiNode.font` to the family name. Noto Sans is bundled. For a camera-facing world label, set `world_space`, position its Transform and choose `pixels_per_unit`. Labels outside the camera depth range disappear. Labels in front of the camera overlay geometry without a depth test.

## Boundaries

The desktop host currently presents one primary view. Each game renderer owns its own temporal history. A changed Bevy asset collection refreshes GPU assets on the next draw, including after suspension. The shared runtime owns file watching, animation playback and the two Studio views. Game materials use Tileink's asset type directly. The smoke example requests minimize and restore, changes a material and resizes the window, then exits after verifying presentation at the new extent.

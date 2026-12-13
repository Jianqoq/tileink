---
title: Bevy scene editor
---

# Tileink Studio

## Play Cloudstep

From the repository root, use the first command to edit the game or the second to play it directly.

```powershell
cargo run --release --manifest-path games/cloudstep/Cargo.toml --features editor --bin editor
cargo run --release --manifest-path games/cloudstep/Cargo.toml --features desktop --bin game
```

Click Play and focus Game. Move with WASD, jump with Space, drag with the right mouse button to orbit and use the wheel to zoom. C resets the camera and R restarts the run. Collect five prisms and reach the summit gate. Stop to edit the Pilot component on Pip and tune speed and jump velocity.

Tileink draws the world and character in 3D. Canvas draws the sky and HUD. The game shapes Noto Sans and exports vector outlines from the same font database so both hosts display the same text.

## Assets and viewport

The glTF and GLB importer decodes Draco, Meshopt, Basis Universal and uncompressed RGBA8 KTX2. The material atlas receives RGBA8 texels and generates mips according to each slot. The asynchronous model cache checks external file contents. A broken reload leaves the active scene intact.

The File menu and floating panels cast soft shadows. Docking removes panel shadows. Static meshes can have up to three coarser levels. A zero pixel tolerance retains original geometry. Large shadowed scenes on DX12 and Vulkan can generate visible instance lists and indirect draw arguments on the GPU.

## Start the editor

Tileink Studio hosts Shadcn controls in a native gfx_ui window. Bevy ECS holds the hierarchy and transforms. Tileink draws the viewport, composites the UI and presents each frame. Cargo fetches the pinned dependencies on the first build. Run the following from the repository root. Windows defaults to DX12. Select one backend per build.

```powershell
cargo run --release --manifest-path viewer/Cargo.toml
cargo run --release --manifest-path viewer/Cargo.toml -- "C:\models\scene.glb"
cargo run --release --manifest-path viewer/Cargo.toml -- "C:\models\scene.tkscene"
cargo run --release --manifest-path viewer/Cargo.toml --no-default-features --features vulkan
```

## Projects and distribution

**File → New project** creates a Rust package. **Open project** reads data only. Use **Build and open** only for trusted projects, since it compiles and runs their code. The project editor watches Rust files under `src` and the root `Cargo.toml`. After Play stops, a successful rebuild restores unsaved scene values, selection, camera and split mode in a new process. Undo history stays in the old process. Use **Build → First error** for diagnostics.

**Hierarchy → Add** creates a blank scene, primitives, empty nodes, cameras and point lights. Drag rows to reparent or panel headers to dock or float within the window. **Create prefab** writes a subtree to a `.tkprefab` file. **Insert prefab** adds an instance. **Apply to prefab** updates properties on instances with the same structure and retains local overrides.

**File → Console and terminal** provides build logs, tracing output and a line-oriented terminal. Selecting Terminal starts the shell. **Export game** compiles a standalone game for the current platform into a new directory. Keep assets in the project asset tree, save the startup scene specified by `game.tkproject` and distribute the entire directory.

## Preview and settings

**Play** launches the current document, including unsaved edits, in a separate Bevy world. **Pause** freezes time. **Step** advances one 60 Hz interval. **Resume** continues playback and **Stop** returns to the original workspace. The sample uses an editable **Spin** component.

Select **Settings** beside **File**. The sidebar searches appearance, viewport, playback and shortcut preferences. In **Shortcuts** press Ctrl and a letter, optionally with Shift, in a shortcut field. **Save** becomes available when values change. **Cancel** or Escape discards pending changes. Opening settings during playback pauses the preview.

The standalone game shares the editor's scene loader and Bevy schedule.

```powershell
cargo run --release --manifest-path tileink_runtime/Cargo.toml --example scene -- "C:\models\scene.tkscene"
```

## Selection and editing

Use **File → Open** for glTF, GLB, OBJ with MTL or STL files. Drag to orbit and scroll to zoom. Select **Pan** to translate the camera. Click a mesh in the viewport or an entity in the hierarchy. **Focus** fits the selected subtree.

- The **Inspector** follows the selection. **Transform** edits local XYZ translation, rotation in degrees and per-axis scale. Press Enter to apply. **Material** edits the first primitive's shared material and displays the number of affected entities.
- **Duplicate** creates an independently transformable subtree with its own visibility and shared geometry and materials. **Delete** removes a subtree. **Undo** and **Redo** restore edits.
- Select **Move**, **Rotate** or **Scale** and drag the local handles. Each drag creates a single undo step. The grid is an editor overlay.
- **Add component** lists registered Bevy components. Edit text, numbers, booleans and nested fields. Use JSON for collections. See the [registration example](https://github.com/Jianqoq/tileink/blob/main/viewer/README.md#component-inspector).
- **File → Import model** adds an asset to the current scene. Find an existing instance in **Project assets** or use **+** to place another copy.
- **Save** and **Save as** write an editor-specific `.tkscene` file with the hierarchy, transforms, material edits, lighting and output settings. Each document can reference multiple source models and a panorama. Move the model, textures and panorama with the document.
- Opening an HDR or EXR panorama replaces the environment light. **Render** controls the whole viewport. **Fill and rim** adjusts two additional lights. **Shadows** cycles through one map, four cascades and off.

## Animation

During glTF or GLB playback, Bevy evaluates the animation graph and joint transforms. Tileink performs morphing followed by skinning on the GPU. The loader supports four joint influences per vertex and up to 256 morph targets. The first clip loops automatically. Pause to select **Next clip** or seek in 0.1 s increments.

## Antialiasing for each view

Use a separate `Renderer3D` per view. Both can share a `NativeContext`. Select the filter before `render_lit` or `Scene3D::render`. Composite the filtered result with `Canvas::push_viewport`. Text and controls render separately.

```rust
let mut left = Renderer3D::new(&context);
let mut right = Renderer3D::new(&context);
left.set_anti_aliasing(AntiAliasing::Fxaa);
right.set_anti_aliasing(AntiAliasing::Off);
```

In **Render**, click **AA** to cycle FXAA, SMAA 1x High, supported MSAA counts (2×, 4×, 8×), TAA and Off. The editor defaults to FXAA. The library defaults to Off. SMAA uses orthogonal and diagonal searches, lookup tables and corner handling. Query `context.supports_msaa(Msaa::X4)` before setting `pbr::Scene::msaa`.

TAA tracks camera and rigid object motion with stable `motion_id` values. Depth and object checks reject disocclusions. Neighborhood bounds limit trails. Keep history during ordinary transforms and call `reset_history()` after cuts, asset replacements or abrupt material and lighting changes. Blended pixels use current color. Each view retains previous vertex positions for skinning and morph reprojection. See [quality and performance measurements](https://github.com/Jianqoq/tileink/blob/main/docs/native/aa-comparison.md).

## Materials and variants

The importer supports base color, metallic and roughness, normal, occlusion and emissive maps with independent UVs and transforms. It handles opaque, masked and blended surfaces. Click **Variant** in **Material** to cycle named assignments when available.

Use **Material → Vertex colors** to switch between sets when available. The default is `COLOR_0`. The importer generates missing tangents with MikkTSpace when needed. Textures support mipmaps. The default trilinear filter takes up to eight samples along the major axis at oblique angles. Metallic highlights use a lookup table to compensate for microfacet multiple scattering.

**Render → Contact radius** controls dynamic contact occlusion. Its default range is 8% of the scene radius. Only visible opaque depth contributes. Set it to zero to keep texture occlusion alone.

Per-pixel depth peeling composites the nearest eight transparent layers in linear HDR before the display transform. Deeper layers are dropped. Equal depths cannot be separated. Glass refracts a screen image of the opaque scene and falls back to the environment outside the image. It cannot trace multiple interfaces. Direct FBX loading remains unsupported. See [material algorithms and limits](https://github.com/Jianqoq/tileink/blob/main/docs/native/surface-materials.md).

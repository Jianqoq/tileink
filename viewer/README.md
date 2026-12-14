# Tileink Studio · Bevy scene editor

Studio prewarms referenced material graphs on a device worker on DX12 and Vulkan. You can edit during compilation. The base surface appears until the graph is ready. Game output waits for the actual shader. See the [review and measurements](../docs/native/audits/studio-open-world.md).

Streamed cells keep independent mesh, LOD and texture allocations. Set the Bevy resource `StreamBudget.limit_bytes` to control the estimated streamed payload (default 512 MiB). Nearer cells have priority and `WaitingForBudget` cells retry when space is available. This estimate excludes the persistent scene, render targets, driver overhead and in-flight work.

Try [Cloudstep](../games/cloudstep/README.md), a complete third-person platform course with editable scene components and a standalone game. Studio and the game use the same model cache, 3D passes and Canvas overlays. Floating windows and the File menu use separate soft ambient and contact shadows. Docking removes the shadow.

Open a model directly or edit a scene in the existing `tileink_viewer` application. The native gfx_ui window hosts Shadcn controls and a live Tileink viewport. A Bevy 0.20.1 App stores scene entities, names, visibility, local transforms and parent relationships. Bevy's TransformPlugin propagates world transforms before drawing or picking. Tileink owns GPU resources, 3D rendering, UI composition and presentation on one device.

The editor owns the native UI event loop. [bevy_tileink](../bevy_tileink/README.md) provides the renderer plugin and primary window presenter. [tileink_runtime](../tileink_runtime/README.md) supplies the same document loader and Bevy simulation for the embedded preview and standalone game. Neither crate depends on the editor UI.

## Run from the Tileink checkout

Cargo fetches the pinned `gfx_ui_shadcn` revision `1bfe6736` and its matching `gfx_ui` revision `bd68c421`. The workspace patches their Tileink dependency to this checkout. A clean checkout needs access to the Git dependencies on the first build. No sibling source directories are required.

```powershell
cargo build --release --locked --manifest-path viewer/Cargo.toml --all-targets
cargo run --release --manifest-path viewer/Cargo.toml
cargo run --release --manifest-path viewer/Cargo.toml -- "C:\models\scene.glb"
cargo run --release --manifest-path viewer/Cargo.toml -- "C:\models\scene.tkscene" "--import=C:\models\lamp.glb"
cargo run --release --manifest-path viewer/Cargo.toml --no-default-features --features vulkan
```

The default backend is DX12 on Windows. Choose a single backend per build. Metal needs macOS and Xcode and has not been verified on this Windows host.

## Game projects

Choose **File → New project** and name a new folder. Studio creates `game.tkproject`, `assets/`, `scenes/main.tkscene` and a Cargo package. The manifest holds the name, startup scene and asset directory. **Open project** reads data only. Use **Build and open** with a trusted manifest to compile the project and launch a separate editor with the project's reflected types. Cargo build scripts and project plugins can run arbitrary code. The build panel shows recent diagnostics and copies the full buffered log. A failed build leaves the current editor open.

Edit `src/lib.rs` in the generated project. Register authorable components in `GameProject::register`, and install systems in the normal Bevy `Plugin::build`. Add the example Hover component in the Inspector and press Play. The project editor watches Rust files in `src` and the root `Cargo.toml`. When editing is idle it runs Cargo incrementally and hands off the current document to a fresh editor process. Unsaved values, selection, camera and split mode survive. Undo history is local to the old process. Stop Play to let a queued build start. Use **First error** to open the diagnostic in VS Code or copy its location. The project links to the local SDK. Update the path dependencies and patch in Cargo.toml if moving the SDK separately. The standalone binary excludes Studio.

```powershell
cargo run --release --manifest-path viewer/Cargo.toml -- --new-project MyGame
cargo run --release --manifest-path MyGame/Cargo.toml --features editor --bin editor
cargo run --release --manifest-path MyGame/Cargo.toml --features desktop --bin game
```

## Asset browser and hot reload

Inside a project, **Assets → Files** lists models and HDR environments under the asset directory, including subfolders. Click a file or drag it onto Scene. Use **In scene** to select an instance or place another copy. Imports from outside the project keep their original paths.

Studio and the standalone scene runner watch source folders with native file notifications. A 160 ms quiet period coalesces writes. Reload decodes a candidate on a worker and validates the original hierarchy and material layout before applying it. A broken file leaves the previous version active. With a compatible layout, authored transforms, material overrides, component values, selection, simulation time and undo history survive replacement. The current loader re-decodes the combined source set when geometry or related files change. Unchanged GPU meshes and the pipeline cache survive. A changed image rebuilds the shared texture atlas. HDR updates are separate.

**File → Console and terminal** opens the build log, tracing output and a line-oriented PTY. A shell starts only when selecting Terminal. **File → Export game** compiles trusted project code for the current platform and stages a movable release directory. Put all referenced files inside the project's assets directory and save the launch scene specified by `game.tkproject`. Older projects need the new [game entry point](../tileink_runtime/src/project/template.rs). From a checkout run `cargo run --release --manifest-path viewer/Cargo.toml -- --export-game MyGame MyGame-Release`.

## Documents

Start with the porcelain scene or choose **Open** to replace it with a model or a `.tkscene` file. **Save** and **Save as** write a versioned JSON document. It stores the entity hierarchy and IDs, selection, local transforms, visibility, shared material edits, variants, vertex color set, lighting and output settings. Camera navigation and the diagnostic shading mode are temporary. Undo history lasts for the current session. The dot in the title marks unsaved changes. Opening another scene or closing prompts to save changes.

A version 2 document references the initial model or built-in sample plus an ordered list of imported models. Existing version 1 scenes open with an empty import list. The next save writes version 2. It can also reference an HDR panorama. Keep assets with the document when moving it. Paths use the project directory where possible. The editor checks the original node names, parent indices and material names on reopen. A changed layout requires reopening the source model. Saving replaces the scene file via a temporary file and leaves original model data untouched. Use `tileink_runtime::editor::Loaded` to read the same file in a game.

## Additive scenes and world partition

Choose **File → Import model…** and select a `.tkscene` file. A worker decodes its assets and document. The editor commits a new parent with editable descendants and remaps IDs, placements, materials, components and prefab links as one undoable operation. The main document keeps its own view, lighting and environment. Reopening it requires the referenced source assets, but the child scene document can be removed. Import twice for independent material tables. The library **+** clones the first remaining edited subtree and shares its materials. Import the scene again if no root remains.

Create a prefab around complete child instances to nest them. The child files retain their own overrides. Cycles, partial overlaps, more than 32 levels or more than 400,000 expanded nodes are rejected. Keep nested files under project assets when exporting.

Add **WorldCell** to an empty anchor and enter a scene path relative to the saved scene. Set positive world-space half extents, a preload distance and a release margin. Play streams leaf scenes around the camera. A game can insert `StreamOrigin` to follow the player instead. Contents follow the anchor transform. The runtime decodes at most two cells at once and publishes active meshes on the owner thread. Crossing boundaries can incur a combined model rebuild and GPU upload. Unloading discards transient cell state. Store persistent gameplay progress separately.

## Game preview

Use **Split view** beside Play to compare Scene and Game side by side while editing. Both render the same document with independent cameras, render scales and AA history. Each pane's header cycles its own AA and resolution. The camera icon copies the current Scene pose into Game. The reset icon restores automatic framing. These changes are undoable and saved in the scene. Game preview in Edit does not run project systems.

Click **Play** in the viewport toolbar. Studio starts a separate Bevy world including unsaved edits. **Pause** freezes the game. **Step** advances one 60 Hz interval. **Resume** continues without counting paused wall time. **Stop** returns to the unchanged editor, including its selection, camera, undo and redo stacks. In the sample scene the porcelain has a **Spin** component. Add it to an imported object to set a rotation speed in degrees per second. Play opens both views by default. Scene observes the running world with editor camera controls. Click Game to direct keyboard input there. Use **Split view** to maximize Game. The views share one simulation clock. Output changes in Play are temporary. Stop restores the authoring camera and layout. The status bar shows the tool or play state and optional frame statistics from Game when visible.

Run a saved scene without Studio using `cargo run --release --manifest-path tileink_runtime/Cargo.toml --example scene -- "C:\models\scene.tkscene"`. Register custom systems in the shared game entry point. The document contains component values, and the compiled game supplies the systems that consume them.

## Settings

Select **Settings** beside **File**. Search for a setting, command or chord. **Appearance** controls the accent, hierarchy row density and frame statistics. **Viewport** controls guides, camera speed and zoom direction. **Playback** chooses the presentation cap independently of the simulation. In **Shortcuts**, select a command and press Ctrl with a letter and optional Shift. Use Command on macOS. Duplicate chords are rejected.

Changes across pages form one draft. **Save** is enabled only while values differ from the active preferences. Saving keeps the page open. **Cancel**, Escape or toggling Settings discards pending changes. Opening Settings pauses a running preview. Preferences are stored under the user's local configuration directory, outside the scene. The native window aligns text to physical pixels independently of the viewport's rendering scale and AA.

## Editing a scene

Use **Hierarchy → Add → New scene** for an empty scene, or add a primitive, empty node, camera or point light. Drag a row onto a parent, or onto the hierarchy header to return it to the root. A move that would create a cycle or require shear is rejected. Drag a Hierarchy, Assets or Inspector title. The highlighted area previews the result. Drop at any edge of a panel or the viewport to split, in another panel to group tabs, or inside the viewport to float. Click a sibling tab icon to switch. Drag the corner grip to resize. The arrow at the right opens an independent native window. Move it between displays, then close it or choose **Dock panel** to restore the original group. Layout and floating positions persist locally. Windows also restores native window placement when that display is available. For precise scalar edits, type a number beside a slider and press Enter. Expand and collapse tree branches with the arrows. Right-click a row to focus, duplicate, change visibility or delete. **File → Reset layout** restores the default.

**Add → Create prefab** saves a linked subtree. **Insert prefab** creates another instance. **Apply to prefab** publishes values to instances with the same structure. Locally overridden fields survive refresh. Save prefabs in the project asset folder for export.

In Play, glTF clips use Bevy animation graphs. Pause to seek in 0.1 s increments or switch clips with **Next clip**. Morph and skinning run on the GPU before shadow and surface passes.

Use **File → Open** (Ctrl+O) to replace the scene. **Import model** (Ctrl+I) adds a GLB, glTF, OBJ or STL to the scene. A new root groups its nodes and places the model beside the current scene in its original units. You can also repeat `--import=path` at startup. In **Project assets**, select a filename to find an instance or use **+** to place another copy. Repeated placements share source geometry, textures and materials. Removing the last instance keeps that asset in the project library. Undoing the original import removes its library entry. A new source rebuilds the shared atlas and GPU geometry. Very large imports may pause the UI during upload.

**Save** (Ctrl+S) and **Save as** (Ctrl+Shift+S) preserve external asset references. **Undo** (Ctrl+Z) and **Redo** (Ctrl+Shift+Z) are available in the hierarchy header. Text controls keep their own undo behavior. Use Command in place of Ctrl on macOS.

## Selecting objects and assigning materials

Search the Hierarchy by part of a name or by `#ID`. Shift selects a range in the current results. Ctrl (Command on macOS) toggles individual rows. Ctrl+A selects all hits, Ctrl+D duplicates the selection and Delete removes it. Text inputs retain their own shortcuts. Visibility, duplicate, delete and material edits each create one undo step. The Inspector and gizmo still edit the primary entity.

**In scene** renders model previews with a separate camera and shared geometry and textures. **Files** lists project files before import. Drag a swatch from **Materials** to a mesh row. Dropping on a selected row applies the same material to the selected meshes. Drop on another mesh to change only that object. **Restore asset material** clears the override. A mixed selection containing an empty node is rejected as a unit.

## Animation and physics

Add **Animator** to an entity. Set its local pose and choose **Record key** at the desired time. Drag the ruler to preview between keys. Edit a key's position, rotation and scale directly. Select a state, choose **Link here** on its destination, then set an end-of-clip transition or a named trigger and a fade in seconds. Play starts a separate game clock. See [runtime behavior](../tileink_runtime/README.md#local-animation).

Drag between state nodes to create a transition. Choose **Add event at playhead** to name a marker. **Blend with** adds a phase-synchronized child at a positive threshold. Use **Preview** for the blend value. For bone chains, enable **Skeleton** on a skinned model or attach **TwoBoneIk** to the chain root. Middle and tip select child ordinals starting at zero. Target and pole are measured in the root parent's local space. The orange preview is transient. Editing or saving does not overwrite the authored joint transforms.

Add **Physics body** for collision shapes and rigid body modes. The character controller takes direction and jump requests from game code. See [the movement example](../tileink_runtime/README.md#physics).

Run the Studio smoke harness with `--smoke --workspace-test`, `--smoke --timeline-test` or `--smoke --physics-test` for these workflows.

## Game UI

Use Add → UI element. Select the element on the Scene canvas, drag to move, or drag with Scale to resize. Escape cancels a drag. The Game UI inspector edits text, action, layout, appearance and world anchoring. Each completed drag is one undo operation. Play uses the same component data and lays it out for the Game viewport. Only the Game viewport dispatches clicks.

The Interface tab groups content, layout, appearance and typography in one scrolling inspector. Choose **On click** to disable interaction, send a click, hide the element or toggle its immediate UI children. The latter two actions run only in the game World. **Send click event** emits the existing `activate` message. A game can call `catalog.register_ui_action("resume_game", "Resume game")?` in `GameProject::register` to list its event by name. Handle the key in a `MessageReader<UiClick>`. **Custom event…** accepts other project keys. The `tileink.` prefix belongs to runtime commands.

Select a swatch to edit its hue, saturation, brightness, opacity or hexadecimal value. Apply commits one change. Dismissing the popover discards its draft. UI colors use sRGB bytes. The material and point light inspectors convert display values back to linear RGB, preserving the original precision of untouched channels.

## Component Inspector

**Transform → Add component** lists available types for the selection. Choose an attached component to edit or remove it. Enter commits a typed field. Toggle a boolean directly. Nested structs expand into fields. Collections use JSON. The built-in `Annotation` stores notes and a review flag, and `PointEmitter` adds a light at the entity's world position. The 16 extra light slots include fill and rim. Visible enabled emitters fill the remaining slots in hierarchy order.

Register custom Rust data types in [Components::editor](../tileink_runtime/src/editor/components.rs) for the desktop build, or pass a catalog to `Loaded::open_with` for an embedded scene. No per-component UI implementation or Serde derive is required.

```rust
use bevy_ecs::prelude::Component;
use bevy_reflect::Reflect;
use tileink_runtime::editor::{Components, Loaded};

#[derive(Component, Reflect, Default)]
struct Health {
    current: u16,
    limits: [i32; 2],
    invulnerable: bool,
    player: String,
}

fn open_game_scene(path: &std::path::Path) -> anyhow::Result<()> {
    let mut components = Components::editor();
    components.register::<Health>()?;
    let _scene = Loaded::open_with(path, components)?.activate();
    Ok(())
}
```

Use data types with a JSON-compatible Bevy reflection representation and a stable type path. The loader rejects unavailable types and invalid values before replacing the scene. Type registration happens at compile time. Runtime entity handles, game systems, arbitrary plugins and binary component layouts are outside this document format.

## Material graph

Select a mesh, open **Material** and start with **Checker**, **Bands** or **New graph**. The shelf shows node dependencies and four output sockets. Drag a node onto an output, or onto the upper, middle or lower part of an operation to change an input. The Inspector also lists every available connection. **Add node** creates a multiply operation fed by the selection. Choose another operation to change its type. Constant nodes have a color picker and separate linear values for HDR and non-color data. The selected material is shared by its users. Undo, save, reload, Play and a standalone game all consume the same graph.

The **Shader source** field accepts a bounded fragment expression language. Press Enter to compile. For example, `mask=checker(mul(uv,8));color=mix(base,rgb(1,0.2,0.04),mask);rough=mask`. Scalar literals are broadcast to RGB. Inputs are `base` (including maps and vertex color), `uv` (UV0), `world` and `normal`. Functions include `add sub mul div dot mix sin fract checker abs saturate x y z smoothstep`. Division by zero yields zero. Each assignment has a unique name. Outputs are `color metal rough emission`. Missing channels retain their original PBR values. Metalness applies to the metallic workflow, emission to lit materials. This language has no loops or external resource access. Up to 24 instructions run in the fragment pass. Source is saved in canonical form with numbered registers. Invalid programs never replace the last valid material.

## Profiler

Use the waveform button next to Split view. Select Scene or Game and click a column in the history strip to inspect one of the last 120 completed frames. Freeze holds the capture while simulation continues. Live resumes sampling. Next passes cycles through groups of six. Blue spans show CPU recording offsets and teal spans show cumulative GPU submission durations, each on its own clock. The chart excludes queue idle gaps. A dash indicates missing timestamps. Post effects and AA each report one aggregate submission. Draws count indexed commands including zero-instance indirect draws. Targets are logical viewport attachments. Heap is a process-wide driver sample when the frame is collected. See the [measurement protocol and limitations](../docs/native/audits/studio-production.md).

Switch to Resources to inspect the inputs, outputs and last writers for each pass. GPU max highlights the longest measured pass. The scratch and upload bars describe logical binding sizes, which can include reused memory. They cannot be summed into physical VRAM usage. GPU durations can overlap when asynchronous sky integration is enabled. See [large scene measurements](../docs/native/large-scene-performance.md).

Scene effects and Game effects have separate Inspector controls and saved values. The Game view uses its own settings in Play. Set LOD error to zero for full-rate pose updates at every distance.

## Controls

- Drag the title area around the filename to move the window. Double-click uses native maximize and restore behavior. The buttons request minimize, maximize or restore, and close.
- **Open** also accepts equirectangular Radiance HDR and OpenEXR panoramas. Choosing one replaces only the lighting. Parsing and environment integration run on a worker. The latest request wins. A parse failure leaves the current scene visible.
- Select an entity in the hierarchy or click a triangle in the viewport. The ray test uses the base mesh and visibility of the entire parent chain. It ignores alpha holes and visual effects. **Duplicate** copies the selected subtree with independent IDs and shared meshes. **Delete** keeps at least one root. **Undo** and **Redo** restore scene edits. Continuous slider changes on one field are grouped.
- **Move**, **Rotate** and **Scale** use local X, Y and Z handles. Drag an arrow, ring or square. Release to commit a single history entry. Grid and handles are editor overlays drawn at logical resolution. The grid is a visual guide and does not receive shadows or take part in picking.
- Drag outside the handles to orbit. **Pan** changes dragging to translation. Use the wheel to zoom. **Frame all** fits the scene and **Focus** fits the selected subtree.
- The inspector follows the selected entity. Hide or show a node with its descendants. **Transform** edits local XYZ translation, XYZ Euler angles in degrees and independent XYZ scale. Press Enter to commit. **Reset transform** restores the imported local transform. **Material** shows how many entities reference the first primitive's material and edits its shared color, metallic and roughness factors. **Variant** cycles the model's named material assignments and the default. Primitives without a mapping retain their defaults.
- **Material → Vertex colors** cycles the model's vertex color sets when multiple sets exist. The default is `COLOR_0`. Primitives without the selected set keep the default.
- **Render** controls the viewport. **Fill and rim** adds a cool point light and a warm directional light. **Shadows** cycles through a single map, four cascades and off. Other settings include exposure, directional and environment light, resolution, LOD pixel error and debug views. **Contact radius** adds contact occlusion from visible surfaces within a fraction of the scene radius. It defaults to 0.08 and accepts 0 to 0.25. Zero disables it. Zero LOD error always uses original geometry. Meshoptimizer can generate up to three coarser levels for sufficiently large static primitives. Its position error is an estimate.
- The status bar shows redraw cadence, CPU submission time, the last retired GPU interval when supported, submitted triangle count before repeated passes, estimated active attachment storage and physical render extent. It does not report total process VRAM.

## Antialiasing

In **Render**, **AA** cycles through FXAA, SMAA 1x High, supported hardware MSAA counts (2×, 4×, 8×), TAA and Off. Unsupported counts are skipped. A document requesting unsupported MSAA renders with FXAA, reports the fallback and retains its saved choice. Studio defaults to FXAA. The library defaults to Off. Each mode uses the same layered PBR path. TAA tracks the camera and independent rigid objects, with up to eight samples on demand. It resets after discontinuous lighting, material and visibility changes. [Implementation and limitations](../docs/native/physical-lighting.md).

Use one `Renderer3D` per independent view. A window may composite both of these with `Canvas::push_viewport` and still render its UI independently.

```rust
let mut left = Renderer3D::new(&context);
let mut right = Renderer3D::new(&context);
left.set_anti_aliasing(AntiAliasing::Fxaa);
right.set_anti_aliasing(AntiAliasing::Off);
```

Measure [quality, GPU time and memory](../docs/native/aa-comparison.md) with `cargo run --release --manifest-path viewer/Cargo.toml --example aa_compare`. Append `-- path/to/model.glb` for a custom asset. Use `--no-default-features --features vulkan` before the argument separator for Vulkan.

## Asset coverage

| Format | Supported | Limits |
| --- | --- | --- |
| glTF 2.0, GLB | Default or first scene, transforms, instances, triangles, strips and fans, PNG, JPEG, Basis Universal and RGBA8 KTX2, Draco and Meshopt geometry, local and data URIs, multiple vertex color sets, MikkTSpace tangent generation, four UV sets, mipmaps, up to 8× anisotropic filtering and [layered materials](../docs/native/surface-materials.md) | Linear HDR blending keeps the nearest eight transparent depths per pixel. Refraction samples the opaque scene. Unsupported required extensions are rejected. Skinning supports four influences per vertex and up to 256 morph targets. The viewer supplies its own lighting. |
| OBJ and MTL | Groups, indexed faces, UVs, normals, diffuse color, opacity, diffuse textures and a roughness estimate from Ns | Triangulation is intended for convex faces. Material libraries and textures must stay inside the selected directory. |
| STL | Binary and ASCII, including missing facet normals | Flat geometry in file coordinates. STL supplies no standardized units or PBR materials. |
| FBX | No direct import | Export the static scene as GLB first. |

## Viewport effects

Use **Render → Effects**. Each view owns its own coefficients and history. The default is off. The focus distance alone does not enable defocus. Native hosts call `Renderer3D::set_effects`; Bevy projects store `Settings::effects` in the scene. Changing the coefficients resets temporal history. Debug views bypass the effect chain.

The PBR pass resolves linear HDR color, including transparent layers. Optional normal/roughness and object motion passes use the same camera and pose. Lighting, highlights and lens sampling run before the display transform, AA and Canvas composition, keeping UI text sharp. The six controls have different units.

| Control | Calculation and limits |
| --- | --- |
| GTAO radius | Six screen-space slices with cosine integration attenuate ambient illumination, preserving direct lighting and emission. A positive radius replaces the cheaper contact approximation. Off-screen geometry is unavailable. |
| SSR | Trace the visible depth buffer and refine hits by bisection. Grazing angle and smoothness increase the contribution. Misses retain the original shading. Occluded and off-screen surfaces are unavailable. |
| Bloom | Two 21-tap Gaussian passes spread highlights above exposed white. Gain controls the strength. |
| Defocus and focus depth | 24 disk samples with radius proportional to relative focus error, capped at 32 px. A depth test reduces near-edge bleeding. A single visible layer cannot reveal hidden detail. |
| Motion blur | Shutter fraction of one frame, limited to 32 px. The previous camera, instance ID and optional vertex pose are shared with TAA or tracked independently. Reset history after camera cuts. |
| Fog density | Twelve steps of single scattering in exponential height fog along the ray to opaque depth. Uses the main light without shadowed shafts. Empty pixels and Canvas sky are unaffected. |

Use `--smoke --effects-test` to exercise every strength slider in a real window. The GPU tests in [core_materials](../tests/core_materials.rs) check motion including depth changes, history resets, occlusion, reflection hits, focus, transparency and static output.

## Baked lighting

In **Render → Lighting**, enable **Local shadows** for point and spot lights, including the optional fill. Six faces per local light share the directional atlas. Increasing the number of lights or cascades reduces the resolution per tile. Switching shadows off also disables local shadows.

**Bake lighting** captures a 4 × 4 × 4 grid on a worker. The CPU builds a triangle BVH and traces 384 directions per probe, including visibility rays toward the primary and additional lights. Each probe stores an 8 × 8 radiance map per face and six cosine-integrated diffuse lobes. The shader interpolates probes in space, corrects reflections against the capture box and keeps the sky for missing samples. **Baked diffuse** and **Probe specular** independently control the two contributions. **Clear bake**, undo, save and game preview use the same field. A result arriving after a document edit is discarded.

This is a low-resolution, one-bounce capture of visible static geometry with constant material factors. It omits texture detail, custom fragment programs, transmission, blended surfaces and animated deformation. Thin walls may leak light. Rebake after changing geometry, materials or lights. The worker accepts up to four million triangles and the runtime accepts two to eight probes per axis within the material table budget. Use `--smoke --bake-test` to exercise the controls.

## Verification

```powershell
cargo test --release --manifest-path viewer/Cargo.toml -- --test-threads=1
cargo test --release --test native_viewport --test physical_lighting --test surface_materials --test core_materials -- --test-threads=1
cargo run --release --manifest-path viewer/Cargo.toml -- --smoke
```

The smoke test drives the actual window and saves screenshots to `viewer/target/studio-*.png`. Screenshot readback is limited to automation. The ordinary viewport passes the same-device texture to Canvas. The test checks the File menu, hierarchy and viewport selection, reflected fields, all three gizmos, asset placement, keyboard history, subtree duplication and deletion, undo and redo, camera gestures, resizing and supported AA modes. Native window move loops are excluded from synthetic input by gfx_ui.

The [review report](../docs/native/viewer-review.md) covers the renderer before integration. Native allocation identities now detect duplicate host wrappers and feedback across graph frames, with indexed lookups for large binding lists. Material-count changes retain scratch storage. In a 960 × 640 DX12 workload with 255 and 256 alternating materials on an RTX 4090, four 90-frame measured runs after ten warm-up frames each gave median frame times of 4.36–4.98 ms before these changes and 2.02–2.15 ms after. These numbers include GPU completion and apply to that specific workload.

## Particles and navigation

Add **ParticleEmitter** to an entity. Choose its color and launch velocity, drag the four handles on each curve, set the trail duration and edit Preview (s) to sample another instant. Play advances a fixed-step clock. The underlying `Renderer3D::set_emitters` also accepts plain native emitter data. Each view supports 32 emitters with up to 128 particles per emitter. The GPU evaluates ballistic motion from the clock and seed, bins the footprints into 16 px tiles and depth tests additive light before AA. These local-space effects follow their emitter. Trails connect two points. Smoke scattering, persistent world-space debris and particle collisions are outside this model.

On a terrain at unit scale with translation only, choose **Bake navigation**. Edit slope and clearance, then click the route map twice to set the start and destination. Add **Walker** to a root entity and set the XZ target. Use **Obstacle** on other root entities for circular blockers. During Play the toolbar reports the visited behavior nodes and remaining waypoints. **AI** selects the next agent. The [Windglass](../games/windglass/README.md) wisp demonstrates replanning while following the courier. The [runtime guide](../tileink_runtime/README.md#navigation) describes the surface and route constraints.

## Terrain

Use **Add → Terrain**, then choose Raise, Lower or Smooth under Transform. A click applies a dab. Drag to preview a path and release to commit one undoable stroke. Radius uses local metres. Strength controls vertical displacement or paint opacity. Paint Meadow, Sand and Stone to blend the base color and roughness, then scatter or erase trees. Finish returns to normal selection. **Load heightmap** resamples a grayscale PNG or JPEG to the active grid, mapping white to one quarter of its span. The scene embeds centimetre heights and layer masks. Duplicate placements share the terrain asset, including brush edits.

The default is 65 × 65 samples over 32 m. The runtime accepts 16–256 cells per side in powers of two. Each 16-cell patch uses the renderer's screen-error LOD with locked boundaries and full-resolution border normals. Render → LOD error controls the threshold. A stroke rebuilds the terrain recipe on the CPU and refreshes changed mesh buffers. Painted textures use the scene atlas. Scatter is seeded, static geometry. Use `Terrain::elevation` for gameplay height queries in local coordinates.

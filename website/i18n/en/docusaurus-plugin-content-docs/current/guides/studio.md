---
title: Edit and run a Bevy game in Studio
---

# Edit and run a Bevy game in Studio

Cloudstep shares one project manifest, scene and Bevy plugin between its editor and desktop builds. Bevy owns entities, input, assets and animation. Tileink renders 3D, composites the Canvas UI and presents the frame. Studio uses gfx_ui and shadcn for desktop controls.

Run the first command from the repository root to edit the game, or the second to play it directly.

```powershell
cargo run --release --manifest-path games/cloudstep/Cargo.toml --features editor --bin editor
cargo run --release --manifest-path games/cloudstep/Cargo.toml --features desktop --bin game
```

The Windows build defaults to DX12. For Vulkan replace `--features editor` with `--no-default-features --features editor,vulkan`. Use `desktop,vulkan` for the standalone game.

## Play your edits

1. Search the Hierarchy for Pip. Select the root and adjust speed or jump velocity in the Pilot component.
2. Click Play, then Start journey in the Game viewport. Move with WASD, jump with Space and pulse with E. Collect five prisms and clear three guardians before reaching the summit.
3. Press P to pause the game. Studio also provides pause and single-step controls. Stop discards simulation state. Save the scene to share changes with the desktop game.

## Explore the project

- Shift selects a range. Ctrl or Command toggles individual rows. Drag a Materials swatch to a selected mesh row to update all selected meshes. Undo restores the group.
- Search for Fin. Open Animator to preview local keyframes on a guardian wing. Scrubbing preserves the rest pose. State transitions can run at clip end or respond to a named game trigger.
- Select Cloud guardian to inspect its Avian kinematic sphere. Physics queries handle damage. A separate controller handles landings on one-way platforms.
- Adjust antialiasing and effects in Render for each viewport. Screen-space reflections see only visible geometry. Defocus and fog start disabled.
- Game UI buttons expose project actions. Call `Components::register_ui_action` in `GameProject::register` and read `UiClick` in a gameplay system. The compositor draws screen UI after depth of field.

## Streaming, materials and performance

Drag the hierarchy, inspector and asset panels to a dock or leave them floating. Open the waveform control above the viewport and freeze a Scene or Game frame in Profiler to compare CPU recording, GPU execution, draw counts and attachment memory.

Use **File → Import model…** to add a `.tkscene`, or add **WorldCell** to an empty anchor for distance-based streaming. Keep leaf scenes and their dependencies under project assets. Unloading discards transient state.

Add **CellLod** to the same anchor to switch detail by distance. Set `scene` to a distant proxy scene or leave it empty for texture-only streaming. `range` is measured from the cell bounds. `texture_limit` caps the longest texture edge for the far tier. A background worker decodes the new tier before replacing the old one. Keep persistent gameplay state on the anchor.

Use **Material** to connect nodes or edit a bounded fragment expression with up to 24 instructions.

Use **Render → Lighting** to adjust the sun, physical sky and local lights. **Shadows** controls map resolution, cascade transitions, angular radius and contact shadows. **Water** enables a spectral ocean.

- Enable **Dynamic GI** for GPU updates to indirect diffuse lighting and local reflections. By default each sweep traces 10,368 primary rays on a 3 × 3 × 3 grid. Updates stop after three bounces in a stationary scene. Set `probe_quality` to choose the grid side, bounce limit and iterations per frame.
- Disable **Dynamic GI** and choose **Bake lighting** for a 4 × 4 × 4 grid and four bounces on a separate GPU queue. Save the scene when the bake completes. Rebake after moving a light or an object. Live probes temporarily take precedence over an existing bake.
- Both paths use compute shaders. The CPU builds spatial indices. The GPU traces rays, evaluates visibility and integrates lighting. Dynamic probes read back deformed vertices for CPU updates to the bounding volume hierarchy. Offline bakes snapshot the current pose. Both use material factors. Per-texel shading and transmission are outside the capture. Device failures are reported to the host.

Open **Render → Lighting → Ray tracing…** to toggle main-light shadows, specular reflections and diffuse indirect light independently. Both views share these lighting settings. Rasterization supplies the first visible surface. Secondary rays use hardware queries when enabled on the device, with a GPU compute fallback. With NRD installed, SIGMA handles sun shadows and REBLUR filters reflections and indirect light. The panel reports Raw rays if no compatible library is installed. Control planar reflection separately under **Water**. The ocean uses the finest shadow projection that covers its nine-tap filter and blends at the usable map boundary. Water retains raster shadows even when main-light ray tracing is enabled. Set the glTF material property `extras.tileinkRayVisible` to `false` to exclude a surface from the ray scene without changing raster visibility.

**DLSS Ray Reconstruction** appears only when the installed NGX runtime confirms support on the current device. Used alone, it reconstructs the HDR image at native resolution, skipping NRD and post-process AA. Choose **Auto**, **D**, **E** or **F** to request a model. The driver can override this hint. Switching resets that viewport's history. A saved request falls back to NRD on unsupported devices when available. Cloudstep offers the same preference in its pause menu. See `docs/native/ray-lighting.md` in the source tree for local installation.

The same panel checks **DLSS Super Resolution** independently. Quality, Balanced and Perf. work even with all ray effects disabled. Off is the default. The driver chooses the input size. Reconstruction replaces post AA and spatial supersampling. RR and SR together use a single evaluation. UI keeps its display resolution. Very thin lines may lose contrast.

On DX12 and Vulkan, compare **LOD error (px)** at 0 and 1 to try hierarchical meshlets on large opaque static meshes. Each level regroups meshlets across shared edges. Simplification considers normals, tangents, vertex color and four UV sets. The threshold estimates detail loss and cannot bound individual pixel colors. Coarser pieces stay visible until shared refinements are ready. A fast camera turn may briefly reveal coarser silhouettes. All levels share the original vertex stream. Only page indices need additional uploads. Shadows and ray queries retain original geometry. Compare candidate meshlets (`meshlets`) with indirect arguments per pass (`meshlet_commands`) in `SceneStats`.

To test GPU traversal, launch Studio with `cargo run --release --manifest-path viewer/Cargo.toml --features streamed-geometry`. On DX12 or Vulkan, open a rigid opaque primitive with at least 8,192 triangles, disable MSAA and choose a positive **LOD error (px)**. TAA works with this mode. Check `SceneStats.streamed_instances` to confirm activation. Compute shaders traverse the hierarchy, determine the visible triangle at each pixel and defer the material lookup until shading. The camera can render without permanently resident source vertices and indices. Each mesh may reserve up to 160 MiB of child pages, plus roots, visibility storage and temporary exact geometry. Shadows, planar reflections, transparency, deformation and MSAA can still require original geometry. This mode is opt-in. Its performance depends on the camera, hardware and scene.

The renderer can spill exact geometry and refinement pages to disk using `Mesh::streamed_on_disk`. Resident parents cover asynchronous child reads. Passes requiring exact geometry may block on the first read. Each viewport can retain up to 256 MiB of frequently used exact meshes outside the child budget.

Profiler rows such as `Visibility + depth` include geometry visibility and the next camera pass in a single submission. Add the two corresponding rows when comparing older recordings. Instances of the same mesh share a page request bitset while selecting detail independently. Meshes with room only for roots or with every page resident need no request readback.

Choose **Export image…** to freeze the Scene camera, visible resident models, skin and morph poses, four UV sets, active vertex colors, sky or HDR panorama, and the ocean at its current simulation time. Raise samples per pixel to reduce grain and the maximum surface hits to follow longer paths. PNG applies the scene exposure. EXR preserves linear HDR. Water uses a height field and approximate single scattering. The export omits editor overlays, particles, alpha-blended layers, custom shader graphs and viewport post-processing.

Under **Render → Output → Sampling…**, select Scene or Game to adjust each camera independently. New views start with **TAA**, **Thin geometry** and **Specular AA**. Static wires accumulate up to 16 samples over successive frames. Rapid camera motion can still miss subpixel triangles. **Curve min px** affects explicit curve segments only. Manual **TAA + SSAA 2×2** runs temporal reconstruction at twice the width and height before downsampling. The extra coverage samples cost GPU time and memory.

TAA checks depth and motion on both sides of an edge, even within one draw. **Thin geometry** tracks fractional coverage and alternating luminance. Fast motion and visibility changes release stale history. Each 1080p TAA view reserves about 15.8 MiB for this additional history. Details missed by every sample can still disappear. Rigid assets with prefiltered meshes can also use **LOD error (px)**. Zero keeps the original geometry.

Existing scenes keep their saved settings. The Windglass valley uses **FXAA** in both views. If you see shimmering along tree crowns or rooflines while walking, try **MSAA 4x** in Game and keep Scene as a reference. FXAA filters the current frame, MSAA adds geometry coverage samples, and TAA uses motion vectors to reproject previous colors. Keep the render scale fixed when comparing modes.

Press **1** or **2** at the Cloudstep title to select a route. Jump and press **Shift** to dash between islands in Moonrise. Press **E** to send a pulse. Continue from the last saved island on the next launch.

## Author a valley in Windglass

Run either command from the repository root. The first opens Studio with the project plugin. The second runs the standalone game.

```powershell
cargo run --release --manifest-path games/windglass/Cargo.toml --features editor --bin editor
cargo run --release --manifest-path games/windglass/Cargo.toml --features desktop --bin game
```

Choose **Play** and click Game. Press **E** to speak to Mira, follow the sandy paths to the three bells, press **E** at each one and return to camp. Move with **WASD**, run with **Shift**, jump with Space and orbit with the right mouse button. Scroll to zoom and press **R** to restart.

- Drop a panel title on the center of another to group tabs, or on an edge to split. The arrow opens a separate window. DX12 and Vulkan prewarm material graphs in the background. Studio shows the base surface during compilation.
- Use **Add → Terrain** and import a grayscale heightmap or sculpt, paint and scatter trees under Transform. Releasing the pointer commits one undoable stroke. Streamed cells retain separate meshes and textures. The default 512 MiB budget estimates streamed payload only.
- Select a leg and open **Animator**. Connect states by dragging between them, insert events at the playhead and set one-dimensional blend thresholds. Choose **Lantern arm → TwoBoneIk → Skeleton** to inspect the target and bend direction.
- Adjust launch velocity, trails, tint, size and opacity curves in each bell's **ParticleEmitter**. Interacting with the bell enables it in the game. A view supports 32 emitters with up to 128 particles each.
- Select an unrotated terrain at unit scale and choose **Bake navigation**. Click the map to choose start and destination. A **Walker** can route around **Obstacle** components. Choose **AI** during Play to cycle through behavior traces. The navigation surface supports a single walkable height per location.

## Pilot a launch in Breakwater

```powershell
cargo run --locked --release --manifest-path games/breakwater/Cargo.toml --features editor --bin editor
cargo run --locked --release --manifest-path games/breakwater/Cargo.toml --features desktop --bin game
```

Press Play in Studio and focus Game. Use W and S to move ahead or reverse, A and D to steer. Six ferries travel between 49 islands. Select Launch and edit its Pilot component to change speed. Pausing freezes the boats and the weather clock together. Circular shallows limit docking and the boats use procedural motion.

Press **E** by a pier to go ashore. Use W and S to walk, A and D to turn. Press E by the tower to light the beacon, then return to the pier and press E to board. T skips twelve hours. B changes the weather. G opens Graphics. Use the arrow keys to adjust settings, Enter to apply and Esc to cancel. Reconstruction options depend on the device. The 128–1024 MiB budget applies to streamed cells only.

Freeze a frame in Profiler and select **Resources** to see pass bindings and their last writers. **GPU max** marks the longest timed pass. Scratch and upload figures use logical binding sizes. They can include reused memory more than once, so summing them overstates physical allocation.

The scene's `weather` stores time, day length, cloud coverage, wind and fog. One day lasts 12 minutes in the sample. The optional `async_sky` setting lets capable devices schedule sky and shadow work on separate queues. Compare wall time because these passes can overlap. The default is off.

Breakwater offers Off, Low, Medium, High and Ultra shadows. The four enabled presets request 512, 1024, 2048 and 4096 texels with atlas limits of 1024, 2048, 4096 and 8192. High and Ultra enable virtual pages. Physical resolution depends on the atlas layout and device limits. Set `shadow_quality.focus_distance` in world units to keep a follow target in the first cascade when possible. It can use up to half the next interval. Zero selects automatic placement. This setting has no effect with cascades disabled.

The scene file supports two additional options in `shadow_quality`. Both default to zero.

- `clipmap_radius` requests the inner radius of four nested directional projections in world units. Set it above zero with cascades enabled. The renderer rounds the scale to fit the light volume and ignores `focus_distance` in this mode.
- `smrt_rays` selects 1–16 rays across the solar disk for raster shadows on surfaces and water. A zero angular radius keeps the contact filter. The rays march through one shadow depth layer without hardware ray tracing. They cannot see a second caster behind the first, and more rays cost GPU time.

## Headless tests

Use `studio.game_app()` for manual calls to `App::update` or `studio.game_app_with` for additional plugin setup before initialization finishes. Both include unsaved edits and defer Startup until the first update. The desktop runner handles its own plugin initialization.

## Temporal reconstruction and Headland

Choose a reconstruction mode per viewport under sampling. **TSR** shades at viewport resolution and keeps a 2 × 2 grid of luminance samples per input pixel. Color and alpha history stay at input resolution. A reactive mask limits history on changing surfaces. Display sharpening stays outside feedback. At 1920 × 1080 this adds about 23.7 MiB in logical attachments over TAA with the same thin geometry settings. TAA remains the default.

**TSR 2×** halves both input dimensions and reconstructs at viewport resolution. A 1920 × 1080 viewport shades at 960 × 540. This reduces GPU work and can lose distant lines and water highlights.

With virtual shadow pages enabled, set `shadow_quality.fine_pages` to `true` to request an 8 × 8 directory per projection. Larger physical page budgets revert to 4 × 4 when the compact directory cannot encode all slots. Finer pages increase scheduling work and can expose a lower-resolution parent while moving.

Open `games/headland/game.tkproject` with the Headland Studio build. Use W and S to walk, A and D to turn, Left Shift to run, and E to activate each of the three beacons. T shifts time by twelve hours and B changes the weather. Forest and coastline cells stream around the player.

Adjust **Fog density** under **Scene effects** or **Game effects**. The weather system uses the higher of the viewport and weather densities. Headland supplies 0.006 to 0.027 through weather, so setting the viewport slider to zero can leave visible fog.

**Fog quality** controls the number of sun shadow samples along the view ray. Low, Medium, High and Ultra use 8, 16, 32 and 64 samples respectively. The default is High. In the game, press G, choose an overall preset, then adjust this row independently and press Enter to apply. Changing the overall preset sets the fog tier again. Changing the fog tier preserves density and weather. The renderer skips these samples when fog or the sun shadow map is absent.

Fog strength sets extinction per metre at world height zero. Haze accumulates over distance and thins with altitude. Sky lighting and the main light determine its color. Water and the background sky share the same layer. Disabling the background preserves transparent pixels. The height model does not simulate drifting pockets of fog.

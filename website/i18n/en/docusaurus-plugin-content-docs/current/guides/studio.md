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

Select a lighting mode in **Render → Lighting → Ray tracing…**. Scene and Game share the mode and keep separate sampling settings and histories.

- **Hybrid RT** rasterizes primary surfaces. Ray shadows default to on. Reflections and diffuse GI have independent switches. Turning off shadows leaves the scene without a shadow map fallback. Adjust the sun radius in **Render → Shadows**.
- **Path tracing** traces one camera path per pixel per frame with up to three surface hits.

Both modes prefer hardware ray queries and support GPU compute traversal. Under **Denoiser**, select Off, NRD or DLSS RR according to device support. NRD filters diffuse and specular signals separately. DLSS RR also handles image reconstruction. With denoising off, live paths accumulate in a static view but can look grainy in motion.

**DLSS Ray Reconstruction** appears only when the installed NGX runtime confirms support on the current device. Used alone, it reconstructs the HDR image at native resolution, skipping NRD and post-process AA. Choose **Auto**, **D**, **E** or **F** to request a model. The driver can override this hint. Switching resets that viewport's history. A saved request falls back to NRD on unsupported devices when available. Cloudstep offers the same preference in its pause menu. See `docs/native/ray-lighting.md` in the source tree for local installation.


On DX12 and Vulkan, compare **LOD error (px)** at 0 and 1 to try hierarchical meshlets on large opaque static meshes. Each level regroups meshlets across shared edges. Simplification considers normals, tangents, vertex color and four UV sets. The threshold estimates detail loss and cannot bound individual pixel colors. Coarser pieces stay visible until shared refinements are ready. A fast camera turn may briefly reveal coarser silhouettes. All levels share the original vertex stream. Only page indices need additional uploads. Shadows and ray queries retain original geometry. Compare candidate meshlets (`meshlets`) with indirect arguments per pass (`meshlet_commands`) in `SceneStats`.

To test GPU traversal, launch Studio with `cargo run --release --manifest-path viewer/Cargo.toml --features streamed-geometry`. On DX12 or Vulkan, open a rigid opaque primitive with at least 8,192 triangles, disable MSAA and choose a positive **LOD error (px)**. Check `SceneStats.streamed_instances` to confirm activation. Compute shaders traverse the hierarchy, determine the visible triangle at each pixel and defer the material lookup until shading. The camera can render without permanently resident source vertices and indices. Each mesh may reserve up to 160 MiB of child pages, plus roots, visibility storage and temporary exact geometry. Shadows, planar reflections, transparency, deformation and MSAA can still require original geometry. This mode is opt-in. Its performance depends on the camera, hardware and scene.

The renderer can spill exact geometry and refinement pages to disk using `Mesh::streamed_on_disk`. Resident parents cover asynchronous child reads. Passes requiring exact geometry may block on the first read. Each viewport can retain up to 256 MiB of frequently used exact meshes outside the child budget.

Profiler rows such as `Visibility + depth` include geometry visibility and the next camera pass in a single submission. Add the two corresponding rows when comparing older recordings. Instances of the same mesh share a page request bitset while selecting detail independently. Meshes with room only for roots or with every page resident need no request readback.

Choose **Export image…** to freeze the Scene camera, visible resident models, skin and morph poses, four UV sets, active vertex colors, sky or HDR panorama, and the ocean at its current simulation time. Raise samples per pixel to reduce grain and the maximum surface hits to follow longer paths. PNG applies the scene exposure. EXR preserves linear HDR. Water uses a height field and approximate single scattering. The export omits editor overlays, particles, alpha-blended layers, custom shader graphs and viewport post-processing.

Open **Render → Output → Sampling…** and choose Scene or Game. **Custom** offers native FSR, DLAA, MSAA, SSAA and Off according to the device and installed providers. Native FSR and DLAA reconstruct at output resolution.

To lower shading resolution, select Quality, Balanced or Perf. under FSR or DLSS. Upscaling takes precedence over native AA. DLSS RR can combine ray and resolution reconstruction in Hybrid RT. Switching modes resets the viewport history. UI stays at native resolution.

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

The scene's `weather` stores time, day length, cloud coverage, wind and fog. One day lasts 12 minutes in the sample. The optional `async_sky` setting lets capable devices schedule sky and graphics work on separate queues. Compare wall time because these passes can overlap. The default is off.

## Headless tests

Use `studio.game_app()` for manual calls to `App::update` or `studio.game_app_with` for additional plugin setup before initialization finishes. Both include unsaved edits and defer Startup until the first update. The desktop runner handles its own plugin initialization.

## Temporal reconstruction and Headland

On Windows run `./scripts/ps1/install_fsr.ps1 -InstallDir target` from the repository root and point `TILEINK_FSR_DIR` to that directory. FSR and DLSS are detected independently. For NRD and DLSS installation see `docs/native/ray-lighting.md`.

Open `games/headland/game.tkproject` with the Headland Studio build. Use W and S to walk, A and D to turn, Left Shift to run, and E to activate each of the three beacons. T shifts time by twelve hours and B changes the weather. Forest and coastline cells stream around the player.

Adjust **Fog density** under **Scene effects** or **Game effects**. The weather system uses the higher of the viewport and weather densities. Headland supplies 0.006 to 0.027 through weather, so setting the viewport slider to zero can leave visible fog.

**Fog quality** controls the number of sun shadow samples along the view ray. Low, Medium, High and Ultra use 8, 16, 32 and 64 samples respectively. The default is High. In the game, press G, choose an overall preset, then adjust this row independently and press Enter to apply. Changing the overall preset sets the fog tier again. Changing the fog tier preserves density and weather. The renderer skips these samples when fog or the sun shadow map is absent.

Set the viewport's `effects.volume_range` in metres to enable a froxel grid with local fog and multiple scattering light sources. Zero selects analytical height fog. Camera paths stop the fog integral at the first hit, including procedural water.

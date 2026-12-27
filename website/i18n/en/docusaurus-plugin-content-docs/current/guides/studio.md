---
title: Edit and run a Bevy game in Studio
---

# Edit and run a Bevy game in Studio

Place the private [bevy_tileink](https://github.com/Jianqoq/bevy_tileink), [tileink_runtime](https://github.com/Jianqoq/tileink_runtime) and [tileink_viewer](https://github.com/Jianqoq/tileink_viewer) checkouts next to `tileink`. Keep game assets local. Run the commands below from the `tileink` root.

Cloudstep shares one project manifest, scene and Bevy plugin between its editor and desktop builds. Bevy owns entities, input, assets and animation. Tileink renders 3D, composites the Canvas UI and presents the frame. Studio uses gfx_ui and shadcn for desktop controls.

Run the first command from the repository root to edit the game, or the second to play it directly.

```powershell
cargo run --release --manifest-path ../tileink_runtime/games/cloudstep/Cargo.toml --features editor --bin editor
cargo run --release --manifest-path ../tileink_runtime/games/cloudstep/Cargo.toml --features desktop --bin game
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
- Adjust antialiasing and effects in Render for each viewport. Sky and Water have independent controls. Defocus and fog start disabled.
- Game UI buttons expose project actions. Call `Components::register_ui_action` in `GameProject::register` and read `UiClick` in a gameplay system. The compositor draws screen UI after depth of field.

## Streaming, materials and performance

Drag the hierarchy, inspector and asset panels to a dock or leave them floating. Open the waveform control above the viewport and freeze a Scene or Game frame in Profiler to compare CPU recording, GPU execution, draw counts and attachment memory.

Use **File → Import model…** to add a `.tkscene`, or add **WorldCell** to an empty anchor for distance-based streaming. Keep leaf scenes and their dependencies under project assets. Unloading discards transient state.

Add **CellLod** to the same anchor to switch detail by distance. Set `scene` to a distant proxy scene or leave it empty for texture-only streaming. `range` is measured from the cell bounds. `texture_limit` caps the longest texture edge for the far tier. A background worker decodes the new tier before replacing the old one. Keep persistent gameplay state on the anchor.

Use **Material** to connect nodes or edit a bounded fragment expression with up to 24 instructions.

Meshes use unlit base color. **Render → Sky** controls the sky background. **Render → Water** controls waves, foam and absorption. Sky and water can be toggled independently.

On DX12 and Vulkan, compare **LOD error (px)** at 0 and 1 to try hierarchical meshlets on large opaque static meshes. Each level regroups meshlets across shared edges. Simplification considers normals, tangents, vertex color and four UV sets. The threshold estimates detail loss and cannot bound individual pixel colors. Coarser pieces stay visible until shared refinements are ready. A fast camera turn may briefly reveal coarser silhouettes. All levels share the original vertex stream. Only page indices need additional uploads. Compare candidate meshlets (`meshlets`) with indirect arguments per pass (`meshlet_commands`) in `SceneStats`.

To test GPU traversal, launch Studio with `cargo run --release --manifest-path ../tileink_viewer/Cargo.toml --features streamed-geometry`. On DX12 or Vulkan, open a rigid opaque primitive with at least 8,192 triangles, disable MSAA and choose a positive **LOD error (px)**. Check `SceneStats.streamed_instances` to confirm activation. Compute shaders traverse the hierarchy, determine the visible triangle at each pixel and defer the material lookup until shading. The camera can render without permanently resident source vertices and indices. Each mesh may reserve up to 160 MiB of child pages, plus roots, visibility storage and temporary exact geometry. Transparency, deformation and MSAA can still require original geometry. This mode is opt-in. Its performance depends on the camera, hardware and scene.

The renderer can spill exact geometry and refinement pages to disk using `Mesh::streamed_on_disk`. Resident parents cover asynchronous child reads. Passes requiring exact geometry may block on the first read. Each viewport can retain up to 256 MiB of frequently used exact meshes outside the child budget.

Profiler rows such as `Visibility + depth` include geometry visibility and the next camera pass in a single submission. Add the two corresponding rows when comparing older recordings. Instances of the same mesh share a page request bitset while selecting detail independently. Meshes with room only for roots or with every page resident need no request readback.

Open **Render → Output → Sampling…** and choose Scene or Game. **Custom** offers native FSR, DLAA, MSAA, SSAA and Off according to the device and installed providers. Native FSR and DLAA reconstruct at output resolution.

Choose native antialiasing or FSR / DLSS upscaling in **Render → Output → Sampling…**. Availability depends on the device and installed runtime.

Press **1** or **2** at the Cloudstep title to select a route. Jump and press **Shift** to dash between islands in Moonrise. Press **E** to send a pulse. Continue from the last saved island on the next launch.

## Author a valley in Windglass

Run either command from the repository root. The first opens Studio with the project plugin. The second runs the standalone game.

```powershell
cargo run --release --manifest-path ../tileink_runtime/games/windglass/Cargo.toml --features editor --bin editor
cargo run --release --manifest-path ../tileink_runtime/games/windglass/Cargo.toml --features desktop --bin game
```

Choose **Play** and click Game. Press **E** to speak to Mira, follow the sandy paths to the three bells, press **E** at each one and return to camp. Move with **WASD**, run with **Shift**, jump with Space and orbit with the right mouse button. Scroll to zoom and press **R** to restart.

- Drop a panel title on the center of another to group tabs, or on an edge to split. The arrow opens a separate window. DX12 and Vulkan prewarm material graphs in the background. Studio shows the base surface during compilation.
- Use **Add → Terrain** and import a grayscale heightmap or sculpt, paint and scatter trees under Transform. Releasing the pointer commits one undoable stroke. Streamed cells retain separate meshes and textures. The default 512 MiB budget estimates streamed payload only.
- Select a leg and open **Animator**. Connect states by dragging between them, insert events at the playhead and set one-dimensional blend thresholds. Choose **Lantern arm → TwoBoneIk → Skeleton** to inspect the target and bend direction.
- Adjust launch velocity, trails, tint, size and opacity curves in each bell's **ParticleEmitter**. Interacting with the bell enables it in the game. A view supports 32 emitters with up to 128 particles each.
- Select an unrotated terrain at unit scale and choose **Bake navigation**. Click the map to choose start and destination. A **Walker** can route around **Obstacle** components. Choose **AI** during Play to cycle through behavior traces. The navigation surface supports a single walkable height per location.

## Pilot a launch in Breakwater

```powershell
cargo run --locked --release --manifest-path ../tileink_runtime/games/breakwater/Cargo.toml --features editor --bin editor
cargo run --locked --release --manifest-path ../tileink_runtime/games/breakwater/Cargo.toml --features desktop --bin game
```

Press Play in Studio and focus Game. Use W and S to move ahead or reverse, A and D to steer. Six ferries travel between 49 islands. Select Launch and edit its Pilot component to change speed. Pausing freezes the boats and the weather clock together. Circular shallows limit docking and the boats use procedural motion.

Press **E** by a pier to go ashore. Use W and S to walk, A and D to turn. Press E by the tower to light the beacon, then return to the pier and press E to board. T skips twelve hours. B changes the weather. G opens Graphics. Use the arrow keys to adjust settings, Enter to apply and Esc to cancel. Reconstruction options depend on the device. The 128–1024 MiB budget applies to streamed cells only.

Freeze a frame in Profiler and select **Resources** to see pass bindings and their last writers. **GPU max** marks the longest timed pass. Scratch and upload figures use logical binding sizes. They can include reused memory more than once, so summing them overstates physical allocation.

Scene weather controls time of day, clouds, wind and fog. The optional asynchronous sky update can overlap the ocean simulation.

## Explore a Blender scene in a Rust window

On Windows, use **F12 → Rendering → Scene → Open scene** in the Demo to open a trusted local `.blend` or `scene.json`. Use **Add folder** to list projects. Selecting a Blender file starts a background Blender process with automatic script execution disabled. The saved frame uses render visibility and final modifiers. Save a centered perspective camera and bake simulations first. You can move the camera while geometry and fluids stay at the imported pose.

Enable **Progressive** under **F12 → Rendering → Reference** in the Demo. Hold the camera still, drag a rectangle with **Select region**, then slide the **Wipe** divider or switch to **Error heatmap**. Check **Noise heatmap** or **Confidence**, then use **Pixel Inspector** to inspect and export one pixel. See [interactive reference rendering](../architecture/sampling.md#interactive-reference-rendering).

The Demo checks the Windows file association and common install locations. You can also set `TILEINK_BLENDER` to the absolute path of `blender.exe` and `TILEINK_BLENDER_EXPORTER` to the absolute path of `scripts/blender/export_player.py`. Large projects can require several GiB of temporary space. Only supported material nodes transfer. Worlds using a separate camera sky use the lighting sky for the background.

For local static snapshots, the exporter can bake procedural base colors on regular quad grids without UVs and retain the unique UV color texture under some unsupported tint operations. Blender evaluates the color during import. Additional textures can increase load time and VRAM. Previously exported bundles need a fresh export. To use the previous material conversion, add `--no-static-materials` to the export command.

For repeat launches, export the current frame into an empty folder. Keep the meshes and textures beside `scene.json`. Package playback runs without Blender.

```powershell
& "F:/Blender/blender.exe" -b --factory-startup --disable-autoexec "D:/Scenes/Demo.blend" --python-exit-code 1 -P scripts/blender/export_player.py -- target/scene-player/Demo --render-graph
cargo run --release --manifest-path ../tileink_demo/Cargo.toml -- target/scene-player/Demo
```

Check out the private [tileink_demo](https://github.com/Jianqoq/tileink_demo) repository beside Tileink. With no path, click the empty viewport to choose a local file or press F12 to add a folder. The default uses DX12, Path, 1 SPP and six bounces. For Vulkan add `--no-default-features --features vulkan` before `--manifest-path`. With a local RR bridge configured, append `--rr` after the scene path for RR F. Hold the right mouse button to look around, use WASD to move and Q/E to change height. Home restores the starting view.

In the standalone player press **F12** to open or close the settings panel. **Rendering** controls reconstruction, samples per pixel, bounces, lighting percentage, roulette, caches, Reflex and queue ahead. **Save PNG** captures the scene without the panel. Blender’s own F12 render command is unchanged.

**3D GPU** converts mean scene GPU time over recent samples to FPS. It includes reconstruction and display conversion and excludes the overlay and presentation. **Presented** measures intervals between presents, including UI work and waits. **Tuning & timing** shows the stage breakdown and GPU P95 alongside exposure and cache controls. Set **Sample interval** in **Tuning & timing**. Pin either counter to keep it visible when the panel closes. **Run benchmark** times 30 consecutive frames after 30 warmup frames. Opening or closing the panel preserves RR history.

Use `--reflex` or `--reflex-boost` to enable pacing at launch. Reflex defaults to off and stays off on unsupported drivers. Boost may increase power consumption.

For a Blender scene preserving imported glTF UVs and names, append `--rtxpt-scene "D:/Assets/demo.scene.json"` to the export command. Set `RTXPTModel` on each material and supply its original `RTXPTMaterial` name if renamed. The exporter checks scene overrides before the adjacent `Materials` library. Matched materials use the original BC7 mip chains and front-facing emission. Unmatched materials retain their Blender inputs. Matching SampleGame collections preserve their initial pose, light states, emitter radii and spot falloff. The player loops stepped emission keys while props and analytic controllers remain at their initial state.

Realtime Path + RR with NEE-AT keeps camera history across mesh emission color and strength changes. When lights switch on or off, surviving lights retain their sampling feedback by instance and triangle. Camera cuts and changes to the surface material still reset history.

The player and Blender worker choose the closest mip level for each tangent-space normal map using the ray footprint. Each level uses bilinear filtering. Close views retain full resolution. Lighting and RR guides use the same filtered normal, including in existing scene exports.

## Render in Blender

Connect the Color output of an Image Texture directly to the Emission Color input on Principled BSDF or the Color input on an Emission shader. Use default UVs, flat projection and repeat addressing. Strength scales the linear color. Textured emitters participate in direct-light sampling. Both direct samples and ray hits read the emission color at the corresponding UVs.

From the repository root on Windows, run `./scripts/ps1/build_blender.ps1 -Blender "F:/Blender/blender.exe"` with your local Blender path. Install `target/blender/tileink-windows-x64.zip` from disk in Preferences and select Tileink as the render engine. Choose DX12 or Vulkan, then use Rendered shading in a perspective viewport or press F12. Final renders support centered perspective cameras, square pixels and a subset of Principled BSDF inputs.

Blender runs generators, modifiers and simulations. Tileink reads evaluated meshes and instances from the dependency graph, including geometry from Geometry Nodes, Ocean, cloth and rigid bodies. Collection instances can share the same mesh. Studio runs its own ocean and hull physics.

Tileink uploads large animated meshes in batches of up to 1,398,101 triangles per material slot. Each batch preserves complete triangles, corner normals and UVs. Fixed and custom clusters stay together. Stable vertex correspondence lets the bridge reuse each batch's pose identity on the following frame. Total memory still depends on the entire scene.

For foliage, connect an image's Color to Principled Base Color and route its Alpha through Math → Round to Alpha for a 0.5 cutout. Enabling Thin Wall maps Subsurface Weight to thin diffuse transmission. The two controls work independently. A direct Alpha link uses the ray tracer's closest-hit cutoff (default 0.5) and continuous attenuation on shadow rays. Camera rays do not composite a stack of partially transparent surfaces. Shadows, reflections, refraction and indirect lighting still use ray tracing.

In Studio, turn on Path for the scene or game camera. Under **Ray geometry**, choose Tileink (the default) or RTX Mega Geometry. The Blender extension exposes the same setting from 0.1.5. RTX mode requires an NVIDIA device and driver with cluster acceleration structure support. Performance depends on the scene. Changing modes rebuilds ray geometry and starts a fresh denoising history.

Choose **Top level** independently in Studio or Blender 0.1.7 and later. **TLAS** is the default. Try **PTLAS** on supported devices when a large instance set changes in only a few regions per frame. An unsupported selection reports an error. Switching rebuilds the view and starts a new history. Both modes use the same geometry and animation. PTLAS never merges branch motion or freezes distant plants.

Use **Geometry detail** with either ray geometry option in Studio or Blender 0.1.6 and later. **Original (no LOD)** is the default and preserves all input triangles for camera rays, reflections, shadows and indirect light. Choose it for reference renders. **Continuous LOD** estimates detail from projected error. Set **LOD error (px)** to zero for full detail. New scenes in Blender extension 0.1.8 use a 1 px tolerance for continuous LOD. **Idle LOD cache (MiB)** defaults to 64 and limits inactive geometry pages together with their static acceleration structures. Zero releases idle pages.

In Blender extension 0.1.8 open **Render Properties → Tileink** and enable RTX or continuous LOD to see **Tileink Mega Geometry**. The controls follow the selected mode. Automatic clusters default to at most 128 triangles and 128 vertices. Continuous LOD targets 32 clusters per group with a traversal width of 8. **CLAS pool** and **Geometry pool** each default to 2048 MiB and grow on demand. Reducing a budget evicts idle allocations first. Active resources may exceed a target. Resizing preserves RR history.

In Blender, **Cluster source** in RTX mode reads the evaluated mesh’s integer face attribute `tileink_cluster` by default. Equal nonnegative IDs in one material slot form a cluster. Meshes without the attribute use spatial groups. Select **Automatic** to ignore attributes or **Fixed size** to group consecutive triangles. Grouping preserves the original triangles, including distant geometry.

Native DLSS RR requires a local runtime. Off sends raw radiance to display. Viewport timing includes scene export and readback.

In Blender, select **1 sample**, **2 or more bounces** and **100% lighting**. The **ORCA** and **SHaRC** experimental switches are independent and default to off. **ORCA seed pixels** is a manual percentage. **ORCA cell size** sets the finest cell edge in scene units and defaults to 0.0625.

At 1920 × 1080 the default 6.25% selects 129,600 seed pixels. Each pixel traces its own camera ray. Eligible diffuse secondary hits can reuse indirect light within the frame. A cache miss continues tracing. Sharing can soften indirect detail. SHaRC can reuse world-space indirect light across frames. Enabling both uses one set of seed paths. A 100% ORCA budget bypasses only ORCA. Disable both for independent paths. RR keeps its own history.

### RTXPT guidance

In Blender under **Render Properties → Tileink → Ray filter**, select **RR · RTXPT** or **RR · RTXPT (F)**. Re-select the filter when upgrading and update the workers and ABI 5 `tileink_rr.dll` together.

Tileink still traces the scene. Tileink combines surface, reflection and transmission guides for one RR evaluation using the [RTXPT input layout](https://github.com/NVIDIA-RTX/RTXPT/blob/303b408ab81790a5051abd7573830b7a4112eb8e/Rtxpt/Sample.cpp#L3712-L3776). Hit distances stay in the shader. There is no residual adjustment or separate sunlight resolve. Path uses one jittered guide position even at multiple SPP.

Path with RR follows one lighting path per camera sample through glass. RR can still trace reflection and transmission separately to locate surfaces and read their materials. The material split option affects only the guides. Dark interiors and reflections can show noise or color bleed at 1 SPP. Increase SPP when you need more stable details.

## Headless tests

Use `studio.game_app()` for manual calls to `App::update` or `studio.game_app_with` for additional plugin setup before initialization finishes. Both include unsaved edits and defer Startup until the first update. The desktop runner handles its own plugin initialization.

## Temporal reconstruction and Headland

Windows builds can install FSR with `./scripts/ps1/install_fsr.ps1 -InstallDir target`. For DLSS SR, review the DLSS SDK license and use `./scripts/ps1/build_reconstruction.ps1 -AcceptDlssLicense -InstallDir target` with Vulkan headers.

Open `../tileink_runtime/games/headland/game.tkproject` with the Headland Studio build. Use W and S to walk, A and D to turn, Left Shift to run, and E to activate each of the three beacons. T shifts time by twelve hours and B changes the weather. Forest and coastline cells stream around the player.

Adjust **Fog density** under **Scene effects** or **Game effects**. The weather system uses the higher of the viewport and weather densities. Headland supplies 0.006 to 0.027 through weather, so setting the viewport slider to zero can leave visible fog.

**Fog quality** sets the resolution of the optional fog volume. Set `effects.volume_range` above zero to enable the grid. Analytic fog works without it.

## Ocean and shoreline interaction

Enable **Ocean surface** under **Render → Water**. The default uses FFT waves. **Wave trains (experimental)** combines local waves and gives a different surface even with the same wind and time. **Contact spray** controls airborne droplets. Turning it off keeps foam and hull pressure active.

In Breakwater, hold W to reach the pier. Press E to moor, then Space to wade. Walk with W or S and press Space to return to the pier. Fit the contacts and wake origin when changing the hull. Supply bathymetry for new shores. The model importer cannot infer draft and water depth.

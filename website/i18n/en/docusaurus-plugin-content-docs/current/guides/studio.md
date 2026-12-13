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

Use **Material** to connect nodes or edit a bounded fragment expression with up to 24 instructions. In **Render → Lighting**, enable shadows for point and spot lights or bake indirect diffuse and local reflections. Probes capture static mesh positions and material constants. Rebake after moving a light.

Press **1** or **2** at the Cloudstep title to select a route. Jump and press **Shift** to dash between islands in Moonrise. Press **E** to send a pulse. Continue from the last saved island on the next launch.

## Headless tests

Use `studio.game_app()` for manual calls to `App::update` or `studio.game_app_with` for additional plugin setup before initialization finishes. Both include unsaved edits and defer Startup until the first update. The desktop runner handles its own plugin initialization.

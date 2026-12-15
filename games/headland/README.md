# Headland

A third-person coastal survey for Tileink Studio. Walk from the southern hut to the last lighthouse. Activate all three beacons in any order. The amber HUD lists the nearest inactive station, range and relative heading. Restarting the mission leaves the ranger in place.

From the repository root, use the following commands.

```powershell
cargo run --release --manifest-path games/headland/Cargo.toml --features desktop --bin game
cargo run --release --manifest-path games/headland/Cargo.toml --features editor --bin editor
cargo test --release --manifest-path games/headland/Cargo.toml --lib -- --test-threads=1
```

Append `-- --station` to the game or editor command for the night terminal. The original trail remains the default. Walk from the covered waiting area to the open coast. The moving fixtures are animated meshes. The station also exercises character movement and streamed terrain.

The default backend is DX12. Use `--no-default-features --features desktop,vulkan` for Vulkan. For Studio, use `editor,vulkan`.

| Control | Action |
| --- | --- |
| W / S | Walk forward or back |
| A / D | Turn |
| Left Shift | Run |
| E | Activate a beacon within 4.5 m |
| R | Reset the three stations |
| T | Advance half a day |
| B | Invert the incoming weather front |

The project opens from `game.tkproject`. All paths in the scene and cell layers are relative. `author` imports the source GLBs using Studio and attaches the game components. Pass a new scene path to avoid overwriting an edited scene. The checked-in project is ready to run without reimporting.

## Scene construction

- A 1,440 × 1,536 m forest uses 240 rotated 96 m cells. A shared tree mesh contains 9,620 triangles, revisited by 24,000 placed instances. The 230,880,000 triangle figure counts instances at full detail. The source topology is shared. Near cells carry trunk collision. Distant cells have a lower-cost crown and trunk representation.
- Each of 12 shore anchors switches between a 679,936-triangle scan and a 34,882-triangle proxy. The renderer keeps the old layer while a replacement decodes. The scene uses authored layers with the additional per-mesh screen error disabled. This avoids a second cut on the ranger and a more expensive mesh path on this scene.
- The mission and collision for the towers and buildings stay resident. Walking advances limb phase by distance. The camera follows the unbobbled root. One day lasts eight minutes. Fog and cloud cover interpolate over seven seconds. The menu pauses the virtual clock.
- This is a playable rendering workload. The plateau is flat, pine placement repeats in rotated blocks, the ranger uses articulated body parts, and the houses and character remain stylized. The tracked scans and maps provide real surface detail. It does not simulate interiors, climbing or fully articulated skinning.

## Sources

[Poly Haven publishes these resources under CC0](https://polyhaven.com/license). This project embeds the [coast scan](https://polyhaven.com/a/coast_rocks_01), the [pine bark](https://polyhaven.com/a/pine_tree_01), [forest ground](https://polyhaven.com/a/forest_ground_04), [rocky terrain](https://polyhaven.com/a/rocky_terrain) and [weathered wood](https://polyhaven.com/a/weathered_planks) maps. Needles, grass, huts, towers, ranger and gear are original procedural geometry. The four detailed pines near the beacons use trunk and branch geometry from the same pine asset. The smaller tree instances share a lighter mesh. The ranger walks with separate knee and forearm joints.

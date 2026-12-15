# Breakwater

Pilot a launch between 49 islands in a 1.7 km square. Six ferries cross the channels. Moor at a pier, walk through the village and light the island beacon. Progress lasts for the current play session.

## Run

From the repository root, run the editor or the standalone game.

```powershell
cargo run --locked --release --manifest-path games/breakwater/Cargo.toml --features editor --bin editor
cargo run --locked --release --manifest-path games/breakwater/Cargo.toml --features desktop --bin game
```

For Vulkan use `--no-default-features --features vulkan,editor` or `--no-default-features --features vulkan,desktop`. In Studio click Play and focus Game.

| Key | Action |
| --- | --- |
| W / S | Throttle or walk forward and backward |
| A / D | Turn the boat or the keeper |
| E | Moor at the pier, light a nearby beacon or board the launch |
| Space | Step off the pier into shallow water or return to the pier |
| T | Advance twelve hours |
| B | Override the weather for a minute |
| G | Open or close Graphics |
| Arrows, Enter, Esc | Adjust a draft, apply or cancel |

Try holding W until the launch reaches the first pier. Press E and continue straight through the lane between houses. At the tower press E. Walk back along the same route to board. The camera shortens its follow distance near walls. The scene clock runs a day in twelve minutes. Cloud cover and haze change gradually. Weather controls preserve the wind vector to keep cloud advection continuous.

To try wading, press Space just after mooring. Walk a few steps with W or S and press Space again before boarding. Movement stays on a narrow shelf alongside the pier. In Studio, **Render → Water** offers **Contact spray** and the experimental **Wave trains**. The default ocean uses FFT waves.

## Edit

Open [game.tkproject](game.tkproject) through the project's editor to register Pilot, Ferry, Shore and Arm. Select Launch or a ferry to edit speed. The launch, keeper and articulated sleeves animate on Bevy's fixed clock. Circular shallows constrain the hull. Walking collision covers the pier, shore edge, houses and tower. Trees are decorative. Boat motion is procedural and ferries do not collide with the launch.

The launch samples water at the bow, stern and two sides. [Water interaction](src/water.rs) uses the latest completed GPU samples to damp vertical motion, pitch and roll. When replacing the launch, adjust those offsets, draft, contact radii and stern wake origin to fit the new hull. For different islands, update the bank radius and slope with the shoreline mesh. See [water transport measurements](../../docs/native/audits/ocean-transport.md).

Home port and the 48 shore anchors live in the root scene. Each anchor owns the persistent pier transform and collision. `WorldCell` streams a village from the assets directory. `CellLod` uses one of four shared skyline meshes beyond the preload distance. Its 2,400 m range covers the long diagonal from the sailing boundary. Each version shares the detailed model's random layout, seven gables, lighthouse, pier and bounds. The distant mesh simplifies trees, window geometry and the dock and omits shoreline pebbles. Changing tiers keeps the old drawable until the next tier is ready. Keep persistent gameplay state on the anchor because the two tiers have different entities. Graphics budgets reserve room per placement, even when immutable proxy data is shared. They do not limit total driver memory.

The ocean simulation, sky and fog are independent of mesh shading. Lighting a beacon records quest progress without spawning a light.

## Rebuild assets

`python -B games/breakwater/tools/islands.py --layers` regenerates the layered GLBs using the Windglass mesh writer. This replaces generated **models**. Without `--layers` it regenerates the original single-model Harbor. The authoring tool creates missing scenes and refuses to overwrite the entry scene. Use a fresh destination for an alternate single-model import.

```powershell
cargo run --locked --release --manifest-path games/breakwater/Cargo.toml --bin author -- --layers games/breakwater/scenes/alternate-layers.tkscene
python -B -m unittest discover -s games/breakwater/tools
cargo run --locked --release --manifest-path games/breakwater/Cargo.toml --bin author -- games/breakwater/scenes/alternate.tkscene
cargo test --locked --release --manifest-path games/breakwater/Cargo.toml -- --test-threads=1
```

The [voyage tests](tests/voyage.rs) exercise the same [game plugin](src/lib.rs) as Studio and the standalone host. See the [rendering measurements](../../docs/native/harbor-performance.md) for the costs of streaming and gameplay.

The [temporal stability report](../../docs/native/temporal-stability.md) explains how to supply prefiltered meshes through glTF primitive extras. The layered exporter preserves physical plank gaps in the source mesh. Its alternate deck integrates these gaps into vertex colors for distant views. Set the viewport LOD error to zero to see the full mesh.

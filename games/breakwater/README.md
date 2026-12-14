# Breakwater

Pilot a launch between 49 islands across a 1.7 km square. Six ferries cross the channels. The launch, keeper and articulated sleeves move on Bevy's fixed clock. One day lasts 12 minutes of simulation time.

## Run

From the repository root, run either the editor or the standalone game.

```powershell
cargo run --locked --release --manifest-path games/breakwater/Cargo.toml --features editor --bin editor
cargo run --locked --release --manifest-path games/breakwater/Cargo.toml --features desktop --bin game
```

For Vulkan add `--no-default-features --features vulkan`. In Studio click Play and focus Game. Use W and S for ahead and reverse, A and D for steering. Release the throttle to coast to a stop. The camera follows the launch.

## Edit

Open [game.tkproject](game.tkproject) through the project's editor to register Pilot, Ferry, Shore and Arm. Set the launch or ferry speed in the Inspector. The circular Shore components keep the launch in open water. They approximate the islands, including their shallow water. Boat motion is procedural. There is no rigid-body collision with ferries or simulation of buoyancy.

The scene reuses four village meshes for its piers, houses, beacons and trees. Run `python -B games/breakwater/tools/islands.py` to regenerate the bundled GLB from the deterministic source using the Windglass mesh writer. This replaces the GLB. To import into a **new** scene with the Studio authoring API, run the following command. The importer refuses to overwrite a scene.

```powershell
cargo run --locked --release --manifest-path games/breakwater/Cargo.toml --bin author -- games/breakwater/scenes/alternate.tkscene
cargo test --locked --release --manifest-path games/breakwater/Cargo.toml -- --test-threads=1
```

The [voyage test](tests/voyage.rs) opens the bundled project, drives to the pier, steers and pauses. The same [game plugin](src/lib.rs) drives Studio and the standalone host.

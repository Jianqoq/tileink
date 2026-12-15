# Unlit surface materials

The renderer evaluates mesh color independently of the background. This is the baseline for rebuilding 3D lighting in isolated steps.

## Color and alpha

`scene3d::pbr::Scene` uses the selected vertex color set, base-color factor and sampled texture in linear space. A material graph may edit the result. Opaque geometry writes depth, mask mode discards pixels below the authored threshold, and blend mode composites premultiplied layers in linear space. Depth peeling is bounded by `max_transparent_layers`. Additional layers cannot contribute.

Normals, roughness and metallic channels remain asset data for inspection. They produce no highlights or shadows. Optical extension metadata does not imply that its light transport is rendered. Model files stay intact.

## Background and water

`Scenery::atmosphere` controls the visible background. The water simulation may use an internal sky panorama even with a transparent background. Its waves, foam, absorption and refraction do not require scene lights. Fog and camera effects operate on the composed image. Enable a positive volume range for the volume grid.

Use `cargo test --release --test surface_materials --test core_materials -- --test-threads=1` to exercise isolation, transparency, animation, water and fog.

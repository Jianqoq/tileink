# Tileink wind

This optional Rust crate maps a smooth, fixed-topology mesh to compact Tileink pose streams. It implements the Z-up bending and leaf rotation used by [the tree authoring scripts](../../scripts/blender/wind_trees/README.md). The renderer accepts arbitrary GPU pose producers. There is no wind-specific branch in the renderer.

## Bind once

1. Create a `Point` for each rest vertex in local meters. For wood use zero arm and axis. For a blade use `position - attachment` as its arm and supply a nonzero rotation axis. Set `pendant` to the authored nonnegative flex weight.
2. Supply consistently wound triangle indices in source point order. Each binding map contains one source index per renderer vertex, in stream order. A split UV or material boundary may reference the same point several times. Split the source point itself at a hard normal seam.
3. Create compact outputs with `Stream::from_evaluated_vertices`. Build a `Rig::new(&context, &points, &triangles, &[&map])` on the same device. Rebuild the rig if the topology, bind pose or map changes. Keep both the rig and streams resident.

## Animate

```rust
use tileink_wind::{Binding, Wind, evaluate};

let wind = Wind {
    cycles: seconds * frequency + phase,
    direction_degrees: 20.0,
    strength: 1.0,
    flex: 0.8,
    flutter: 0.5,
};
let animation = evaluate(&[Binding { rig: &rig, wind, outputs: &[&stream] }])?;
```

Submit the draw on the same context after `evaluate`. The draw sees the new pose in submission order. Each rig receives 32 bytes of control parameters per update. Multiple instances of one stream share the same pose. Bind additional streams for independent motion. Include only changed rigs in the batch.

The plugin uses `deform::evaluate_gpu_resident`. Each output starts as a texture. When a ray scene has supplied a resident vertex buffer, the surface shader can write the same position and normal directly to that buffer. A raster read can materialize the texture and request texture output on the next update. The caller keeps the same rig, wind parameters and stream. Neither layout changes the wind model or the index levels.

All maps in a rig use the fused kernel when a row of 256 outputs and their complete one-rings fit within a span of 288 source points, each point has at most six incident faces and every neighbor offset lies in −8 through +7. The offsets and fan sizes are packed without quantization of positions or normals. Otherwise the GPU evaluates positions first and then uses the full adjacency table. Both paths accumulate angle-weighted normals in authored order.

## Continuous detail

Build one `lod::Model` per shared animation from its `lod::Source` rigs. Pass the maximum wind amplitudes and each material's triangle indices and vertex-to-point map. Use separate models for different shapes or independently driven motion. Supply opaque or thin diffuse materials. The plugin measures each packet's displacement, stretch and simplification error separately. Supply separate surfaces for a trunk, branches and blades when you want independent bounds. They can still belong to a single rig. A material name or species label has no effect on this process.

At bind time the plugin follows triangle fans to find isolated strips with a common pivot. It can fit a narrow strip to an area-matched triangle or preserve a folded blade with its root, tip and three intermediate cross-sections. Attachments, seams, incompatible motion or a poor fit prevent this substitution. Fitted points have their own normal fans. A coarser spatial approximation can group subpixel details. The tiers share projected sizes across packets, but each packet subtracts its own motion and previous approximation costs before grouping. Changes in coverage can affect reflections and shadows.

Call `model.prepare(&views, &placements)` before binding. Pass every placement including offscreen casters. Each `PoseView::new(view, size, pixels)` provides a projection and a pixel error budget. For a box outside the view, a one-pixel camera cone at the box's nearest distance estimates secondary visibility. The scale bound includes shears and reflections. The closest required level controls which vertices and normal neighborhoods stay resident. Each placement still selects its own index level. Bind the returned rigs and packet streams and submit the matching meshes to the renderer. Call `prepare` again before zooming in or changing tolerance. Include a zero-error view to restore the original geometry and normals without fitted points. Use this for close-ups and high-magnification reflections. The pixel tolerance is a geometric budget and cannot guarantee a given lighting error. Call `model.evict()` to release the model's GPU references when leaving the region. The CPU source remains available.

The Rust crate owns this residency policy. Blender pose providers can opt into the renderer's shared index levels independently through `GpuPose.lod_scale`.

## Animated layered sheets

Use `Model::layered` to opt into the coverage fit. The input pairs each rig with one optional thin-diffuse weight per surface, in source order. For example, a rig containing a trunk and a sheet packet uses the following setup.

```rust
let mut model = Model::layered(&ctx, vec![(source, vec![None, Some(transmission)])])?;
let projection = PoseView::new(view, size, pixels)?;
let live = model.prepare(&[projection], &placements)?;
let rig = &live[0];
let outputs = rig.packets.iter().map(|p| &p.stream).collect::<Vec<_>>();
let work = evaluate(&[Binding { rig: &rig.rig, wind, outputs: &outputs }])?;
```

Use the same `pixels` for `Scene::max_error_pixels`. Bind each packet's mesh and stream as described above. For film renders, set both tolerances to zero and call `prepare` before submitting the scene. A stock `Rig::new` is still the simplest choice for a session that always needs full detail. Check `can_render_ray_poses` on a camera move. A new residency window or a cut requiring a different compound BLAS needs a full scene submission. The renderer can reuse a mixed compound when the selected cuts stay unchanged.

By default, `Model::layered` uses `PoseSource::upload_bounded`. Each packet retains its finest required cut, then consecutive coarser cuts while their combined index count fits the original mesh. This limits triangles, not driver memory in bytes. If a near placement requires the full mesh, all copies of that packet share it. The window stays resident until a finer cut is required or you call `evict()`. Evict at a streaming boundary or after a film pass to reclaim detail no longer needed. Call `model.set_bounded_residency(false)` before `prepare` if full and coarse levels must coexist. This may add BLAS memory and update work. Changing the policy invalidates the resident window. Existing `Model::new` users retain their previous residency policy.

The fit estimates coverage and diffuse throughput in 13 directions, jointly for spatially adjacent strips. It preserves the original point IDs, UVs and normal fans on retained rows. No triangle joins two blades. The shared motion envelope bounds displacement. The visibility estimate assumes independent layers and is approximate when leaves overlap or rotate. Pass `None` for every packet that must stay exact, including masked, emissive, refractive and custom surfaces. Rebuild the model if transmission or bind data change. The [moving valley comparison](../../docs/native/experiments/foliage-wind.md) reports timing separately from asset preparation.

## Verify

Run the affected backend from this directory.

```sh
cargo test --release --no-default-features --features dx12 -- --test-threads=1
cargo test --release --no-default-features --features vulkan -- --test-threads=1
```

The tests compare the fused and general paths after a vertex permutation and check shared pivots, split packets, row boundaries, padding and overflow of the packed fan.

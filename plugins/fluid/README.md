# Tileink Fluid

Tileink Fluid is a Blender extension and a set of GPU programs. It uses the public [pose provider](../../scripts/blender/tileink/poses.py) contract of Tileink Renderer 0.1.11. All fluid equations, maps and shader sources live here. The renderer schedules an opaque pipeline and consumes its streams and texture layers.

## Use

Build an extension zip with `blender --command extension build --source-dir plugins/fluid`. Install Tileink Renderer and Tileink Fluid. Select a single-valued Z-up water mesh in local metres, use **Physics → Tileink Fluid** and choose a solver. Apply object scale for metre-based settings. Disable other deformation modifiers on the same water surface. Set the bind revision again after editing the mesh or its attributes. Off restores the original evaluated material and geometry.

The mesh supplies its initial free surface. Optional Blender point attributes are `water_depth` in metres, `stream_velocity` as an XYZ vector in m/s (horizontal components used), `turbulence` and `whitewater` in [0,1]. Missing depth and velocity use the panel values. Missing whitewater and turbulence start at zero. The wet footprint is fixed at bind. Each solver assumes an open channel with reservoir ends along local Y and reflecting banks. Choose a cell smaller than the narrowest passage.

Use the source checkout without installing the UI from a trusted Blender Python session.

```python
import fluid
detach = fluid.attach(tileink, river, fluid.Settings(mode="SWE_PBF", cell=.65))
# Render a contiguous animation. Then call detach() to release the provider.
```

For the supplied valley, [riverbend_fluid.py](../../scripts/blender/riverbend_fluid.py) creates a new project from Riverbend.blend. It retains the original river mesh and field data, removes the previous flow modifier and legacy FLIP objects from the copy, and selects the riffle camera and a constant sky. The original project and unrelated ocean facilities are untouched.

## Simulation

* Both modes rasterize bind triangles once and evolve a hydrostatically reconstructed shallow-water grid with local Lax–Friedrichs fluxes and CFL-based substeps. Authored currents drive the horizontal momentum. Each wet column has a compact index. Only active columns allocate particle states.
* **SWE + PBF** predicts surface markers and projects compressive density constraints with poly6 density and spiky gradients. The iteration count controls the number of multiplier and correction pairs.
* **Narrow band FLIP / APIC** simulates a surface-following band over the SWE interior. A quadratic B-spline deposits marker velocity and affine terms. A pressure projection uses Jacobi iterations. One gather recovers PIC velocity, FLIP increments and the diagonal-moment approximation to the APIC affine fit. The FLIP fraction controls the grid delta mix. Smaller cells and a deeper band cost more memory and time.
* Foam coverage uses semi-Lagrangian transport, decay, authored aeration, turbulence, supercritical flow and upward particle motion. A fixed nonuniform UV mapping favors densely tessellated, aerated areas. Its inverse maps each material texel back to simulation space. For the fine pattern, two overlapping time windows trace the local velocity backwards at the midpoint. Shear shortens the trace and height participates in the noise field on sloping runs. The material layers carry color, roughness, transmission and capillary normals. The mesh pass also reads the aeration layer and raises the surface by up to 4 cm. This remains a single surface. Coarse triangles, steep cascades and undersampled material maps can still smear details.
* An oriented open interface refracts at the surface with the configured IOR. Faces must point outward. Rays hitting the underside see the reverse transition. This mesh encloses no volume and needs no reverse containment ray when the scene has no closed media.
* Position, velocity, flow fields and APIC rows stay on the device. Each step writes all destination texels. A repeated step reuses its outputs. Skipping frames, reversing or reopening starts from the bind state. A still directly at frame 100 does not reproduce 100 integrated steps. Render a contiguous sequence to preserve the simulation.

## Limits

The particle stencils use one marker per active stratum and reseed escaping markers. SWE controls the interior volume. The surface is a fixed-topology displacement with no overturning, detached droplets, enclosed bubbles, moving dry fronts or arbitrary colliders. The film option is a narrow-band prototype, with no claim of parity with a full volumetric offline FLIP bake. A separate procedural material program replaces the authored shader on claimed slots. Strong absorption through a closed volume requires a closed mesh. Native Blender shader graphs and third-party fluid caches have separate support limits.

Run the focused GPU checks with `blender --background --factory-startup --python-exit-code 1 -P plugins/fluid/tests/blender.py` after setting the two worker paths as described in the [bridge instructions](../../scripts/blender/README.md).

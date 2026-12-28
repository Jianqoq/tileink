//! Native indexed depth/visibility pass for the Hybrid primary receiver.
//! The compact G-buffer is RGBA8 (four exact ID bytes). The surface and
//! its depth attachment are per viewport, independent of camera movement.
use super::PrimaryCamera;
use super::{Result, TraceScene, graphics, invalid};
use crate::native::runtime::compute::ComputeBatch;
use crate::{NativeContext, NativeError, NativeSubmission, NativeTexture};
use std::rc::Rc;

pub(super) struct Raster {
    surface: Rc<graphics::Surface>,
    program: graphics::Program,
    ids: NativeTexture,
    // Unused texture slots still need valid descriptors.
    placeholder: NativeTexture,
}

// Zero is the cleared background. Instance indices are physical TLAS
// slots, not ordinals in the (potentially reordered) host draw list.
fn primitive_bits(instances: usize, triangles: u32) -> Option<u32> {
    let bits = triangles.checked_sub(1)?.bit_width();
    (instances > 0 && bits < 32 && instances <= (u32::MAX >> bits) as usize).then_some(bits)
}

impl Raster {
    pub(super) fn prepare(
        cache: &mut Option<Self>,
        ctx: &NativeContext,
        scene: &dyn TraceScene,
        size: [u32; 2],
    ) -> Result<Option<u32>> {
        let Some(first) = scene.meshes().first() else {
            return Ok(None);
        };
        let stride = first.stride;
        let mut triangles = 0;
        let mut vertex_ids = true;
        // A raster pass must see the same topology and coverage as the AS.
        // GPU-authored instance transforms have no matching CPU draw list.
        // Posed vertices, however, share a stream with the BLAS builder.
        if !ctx.adapter.raster_primitive_id()
            || scene.has_gpu_transforms()
            || scene.meshes().iter().any(|input| {
                triangles = triangles.max(input.indices / 3);
                vertex_ids &= input.primitive_id != graphics::PrimitiveId::Hardware;
                input.stride != stride
            })
        {
            *cache = None;
            return Ok(None);
        }
        let Some(bits) = primitive_bits(scene.instances().len(), triangles) else {
            *cache = None;
            return Ok(None);
        };
        let plain =
            scene.opacity().rows.is_empty() && scene.meshes().iter().all(|m| m.pose.is_none());
        let program = match (stride == 88, plain) {
            (false, true) => graphics::Program::Visibility,
            (true, true) => graphics::Program::VisibilityExtended,
            // Every draw must be able to export the primitive number.
            // Seven bits select the draw in the 128-entry instance window.
            (false, false) if vertex_ids && bits <= 25 => graphics::Program::CutoutSequential,
            (false, false) => graphics::Program::Cutout,
            (true, false) => graphics::Program::CutoutExtended,
        };
        if cache
            .as_ref()
            .is_none_or(|r| r.program != program || r.ids.size != size)
        {
            let surface = ctx
                .adapter
                .graphics_surface(
                    graphics::SurfaceKey {
                        size,
                        blend: false,
                        samples: 1,
                        program,
                        hdr: false,
                    },
                    &ctx.pipelines,
                )
                .map_err(NativeError::Recording)?;
            *cache = Some(Self {
                surface: Rc::new(surface),
                program,
                ids: ctx.create_texture(size[0], size[1])?,
                placeholder: ctx.create_texture(1, 1)?,
            });
        }
        Ok(Some(bits))
    }

    pub(super) fn draw(
        &self,
        scene: &dyn TraceScene,
        camera: PrimaryCamera,
        bits: u32,
        solid_rows: &[bool],
    ) -> Result<(NativeSubmission, usize)> {
        use super::super::super::visibility::Bounds;
        let mut batch = ComputeBatch::new();
        let target = batch
            .import_texture_inner(&self.ids, false)
            .map_err(NativeError::Recording)?;
        let placeholder = batch
            .import_texture(&self.placeholder)
            .map_err(NativeError::Recording)?;
        let taps = scene.opacity().prepare_taps()?;
        let regular = scene.opacity().repeat_bilinear();
        let mut draws = Vec::with_capacity(scene.instances().len());
        for (slot, key) in scene.instances().iter().enumerate() {
            if key.policy.mask & camera.mask == 0 {
                continue;
            }
            let mesh = &scene.meshes()[key.slot];
            let clip = camera.view_projection * key.model;
            if !clip.is_finite() {
                return Err(invalid("invalid raster transform"));
            }
            // The posed bounds follow the current stream, not the bind mesh.
            // Only omit primary draws. Offscreen geometry stays in the TLAS.
            if mesh
                .pose
                .as_ref()
                .and_then(|p| p.bounds.get())
                .is_some_and(|b| Bounds::from_extents(b).outside(clip))
            {
                continue;
            }
            let mut constants = [[0.; 4]; 8];
            constants[..4].copy_from_slice(&clip.to_cols_array_2d());
            // Closed solids need the exact hardware hit for the reverse
            // boundary walk. Mark only the frontmost such pixels.
            let solid = *solid_rows
                .get(key.material)
                .ok_or_else(|| invalid("missing raster material"))?;
            let mut texture = placeholder;
            let mut stream = None;
            if matches!(
                self.program,
                graphics::Program::Visibility | graphics::Program::VisibilityExtended
            ) {
                constants[7] = [(slot + 1) as f32, bits as f32, f32::from(solid), 0.];
            } else {
                let base = if solid {
                    u32::MAX
                } else {
                    ((slot + 1) as u32) << bits
                };
                constants[7][0] = f32::from_bits(base);
                if key.alpha != 0 {
                    // The query table is one-based. Both cutout and blend use
                    // binary closest hits. Only segments use continuous alpha.
                    let i = key.alpha as usize - 1;
                    let rows = &scene.opacity().rows[i..i + 5];
                    let [factor, cutoff, page, _] = rows[0];
                    constants[7][1] = factor;
                    constants[7][2] = cutoff;
                    if page > 0. {
                        texture = batch
                            .import_texture(
                                taps.unwrap_or_else(|| &scene.opacity().images[page as usize - 1]),
                            )
                            .map_err(NativeError::Recording)?;
                        constants[4..7].copy_from_slice(&rows[1..4]);
                        // The 128-byte instance ABI leaves one scalar for
                        // compressed block footprint and page pitch. A negative
                        // value selects the shared power-of-two repeat sampler.
                        if regular {
                            constants[7][3] = if taps.is_some() { -2. } else { -1. };
                        } else if rows[1][0] >= 16384. {
                            let [w, h, pitch, _] = rows[4];
                            constants[7][3] = w + 16. * h + 256. * pitch;
                        }
                    }
                }
                if mesh.primitive_id == graphics::PrimitiveId::Leading {
                    // Low bits select the UV set and pose layout.
                    constants[6][2] += 16.;
                }
                stream = Some(if let Some(pose) = &mesh.pose {
                    constants[6][2] += if pose.stride() == 32 { 8. } else { 4. };
                    batch
                        .import_texture(&pose.source.texture(&self.ids.context)?)
                        .map_err(NativeError::Recording)?
                } else {
                    placeholder
                });
            }
            draws.push(graphics::Draw {
                geometry: Rc::clone(&mesh.geometry),
                count: mesh.indices,
                texture,
                stream,
                prior: None,
                meshlets: None,
                candidates: None,
                constants,
            });
        }
        let count = draws.len();
        batch.graphics = Some(Rc::new(graphics::Pass {
            surface: Rc::clone(&self.surface),
            surface_inputs: None,
            indirect: None,
            meshlet_args: None,
            draws,
            target,
        }));
        Ok((self.ids.context.submit_compute(&batch)?, count))
    }

    pub(super) const fn ids(&self) -> &NativeTexture {
        &self.ids
    }
}

#[test]
fn packed_visibility_reserves_background_without_truncation() {
    assert_eq!(primitive_bits(1, 0), None);
    assert_eq!(primitive_bits(42, 1), Some(0));
    assert_eq!(primitive_bits(255, 1 << 24), Some(24));
    assert_eq!(primitive_bits(256, 1 << 24), None);
    assert_eq!(primitive_bits(256, 1 << 23), Some(23));
}

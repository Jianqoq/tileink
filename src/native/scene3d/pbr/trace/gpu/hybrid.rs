//! The primary depth and normals come from rasterization. Secondary
//! visibility, reflection and irradiance share one traced field, with
//! per-view reconstruction performed by the installed native SDK.
use super::*;
use crate::scene3d::Renderer3D;
mod pipeline;
#[cfg(test)]
mod reuse_tests;
use crate::native::runtime::{
    compute::TextureCopy,
    reconstruction::{Camera, Frame, Pass, Session},
};
use std::rc::Rc;

/// DLSS Ray Reconstruction model hints. Drivers may override a hint.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum RayPreset {
    #[default]
    Auto = 0,
    D = 4,
    E = 5,
    F = 6,
}
/// Per-view ray denoising preference, also returned after resolving device support.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReconstructionMode {
    Raw,
    Nrd,
    Dlss(RayPreset),
}
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct RayEffects {
    pub shadows: bool,
    pub reflections: bool,
    pub indirect: bool,
    pub traversal: Traversal,
}
impl ReconstructionMode {
    pub(in crate::native::scene3d) fn session(
        self,
        ctx: &NativeContext,
        plan: crate::native::scene3d::resolution::Plan,
        mask: u32,
    ) -> Option<Rc<Session>> {
        let preset = match self {
            Self::Raw => return None,
            Self::Nrd => None,
            Self::Dlss(p) => Some(p),
        };
        Session::new(ctx, plan.input, mask, preset, plan.output, plan.mode.ngx())
    }
}
impl RayEffects {
    fn mask(self) -> u32 {
        u32::from(self.shadows) + 2 * u32::from(self.reflections) + 4 * u32::from(self.indirect)
    }
}
mod targets;
use targets::Maps;
/// Limits for secondary lighting, in world units and perceptual roughness.
///
/// Misses retain the environment contribution. The defaults preserve full
/// traversal, including a direct-light visibility query on every lit bounce.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RayBudget {
    pub max_distance: f32,
    pub max_reflection_roughness: f32,
    pub secondary_sun: bool,
}
impl Default for RayBudget {
    fn default() -> Self {
        Self {
            max_distance: 1.0e30,
            max_reflection_roughness: 1.,
            secondary_sun: true,
        }
    }
}
enum Upload {
    Pending(Box<(NativeShaderBatch, [NativeShaderResource; 2])>),
    Submitted,
    Failed,
}
pub(in crate::native::scene3d) struct Hybrid {
    hardware: bool,
    budget: RayBudget,
    effects: RayEffects,
    placements: Vec<(u64, Mat4)>,
    surfaces: Vec<Surface>,
    pool: Geometry,
    upload: Upload,
    data: Vec<Word>,
    offset: usize,
    maps: Option<Maps>,
    previous: Camera,
    sunlight: [Word; 2],
    iteration: u32,
}
impl Hybrid {
    pub(in crate::native::scene3d) fn visibility(&self) -> Option<NativeTexture> {
        self.maps
            .as_ref()
            .filter(|_| self.effects.shadows)
            .map(|m| m.guides[3].clone())
    }
    pub(in crate::native::scene3d) const fn casts_shadows(&self) -> bool {
        self.effects.shadows
    }
}
impl Renderer3D {
    /// Set a per-view hybrid trace budget. Leave primary sun shadows and
    /// offline exports independent of the bounce range.
    /// # Errors
    /// Requires a finite distance greater than the native query's 1e-8
    /// origin cutoff, and perceptual roughness within 0..=1.
    pub fn set_ray_budget(&mut self, budget: RayBudget) -> Result<(), NativeError> {
        if !budget.max_distance.is_finite()
            || budget.max_distance <= 1.0e-8
            || !(0.0..=1.0).contains(&budget.max_reflection_roughness)
        {
            return Err(invalid("invalid secondary ray budget"));
        }
        if self.ray_budget != budget {
            self.ray_budget = budget;
            if let Some(trace) = &mut self.rays {
                trace.budget = budget;
                trace.reset();
                self.resolution.index = 0;
            }
        }
        Ok(())
    }
    #[must_use]
    pub const fn ray_budget(&self) -> RayBudget {
        self.ray_budget
    }

    /// Choose one denoiser for both interactive lighting modes. Raw bypasses
    /// all denoising SDKs. A change cannot reuse another provider's history.
    pub fn set_ray_denoiser(&mut self, mode: ReconstructionMode) {
        if self.ray_denoiser != mode {
            self.ray_denoiser = mode;
            self.reset_history();
        }
    }

    /// Reports the last configured reconstruction pass. A DLSS preset is a hint.
    #[must_use]
    pub fn ray_reconstruction(&self) -> Option<ReconstructionMode> {
        if let Some(paths) = &self.paths {
            return paths.mode();
        }
        let trace = self.rays.as_ref()?;
        let maps = trace.maps.as_ref()?;
        Some(if maps.rr.is_some() {
            maps.requested
        } else if maps.nrd.is_some() {
            ReconstructionMode::Nrd
        } else {
            ReconstructionMode::Raw
        })
    }
    /// Refresh the visible rigid scene before drawing. The accelerator is
    /// retained across camera and light changes. Disabling every effect
    /// releases the scene and all history images.
    /// # Errors
    /// Returns allocation errors or an unsupported forced hardware mode.
    pub fn set_ray_effects(
        &mut self,
        scene: &Scene<'_>,
        effects: RayEffects,
    ) -> Result<(), NativeError> {
        if effects.mask() == 0 || scene.0.items.is_empty() {
            if self.rays.take().is_some() {
                self.reset_history();
            }
            return Ok(());
        }
        let hardware = effects.traversal.resolve(&self.context)?;
        let placements = scene
            .0
            .items
            .iter()
            .map(|i| (i.mesh.1, i.inverse))
            .collect::<Vec<_>>();
        let mut meshes = scene.0.items.iter().map(|s| s.mesh).collect::<Vec<_>>();
        meshes.sort_unstable_by_key(|m| m.1);
        meshes.dedup_by_key(|m| m.1);
        let offset = scene.0.nodes.len() * 2;
        if let Some(trace) = &mut self.rays
            && trace.hardware == hardware
            && !matches!(trace.upload, Upload::Failed)
            && (!hardware
                || trace.placements == placements
                || (cfg!(any(feature = "vulkan", feature = "dx12"))
                    && matches!(&trace.pool.nodes,Index::Native(old) if old.built.get())))
            && trace
                .pool
                .ids
                .iter()
                .copied()
                .eq(meshes.iter().map(|m| m.1))
        {
            let data = trace.pool.descriptors(scene, &[], Transport::Diffuse)?;
            if trace.placements != placements
                && let Index::Native(previous) = &trace.pool.nodes
            {
                // A new top level can be recorded while an older view is in
                // flight. Reuse the bottom levels and the resident face table.
                let next = acceleration::build_with(
                    &self.context,
                    &meshes,
                    scene,
                    Some(previous.clone()),
                    &[],
                )?;
                trace.pool.nodes = Index::Native(next);
            }
            if bytemuck::cast_slice::<_, u8>(&data) != bytemuck::cast_slice::<_, u8>(&trace.data)
                || trace.placements != placements
                || effects != trace.effects
            {
                // Rigid movement is tracked by the camera's object table.
                // Resetting that table here repeats the first reconstruction sample
                // every moving frame. Ray history still requires its own reset.
                let surfaces = signature(scene, &data, offset);
                if effects != trace.effects || trace.surfaces != surfaces {
                    self.resolution.index = 0;
                }
                trace.surfaces = surfaces;
                trace.data = data;
                trace.placements = placements;
                trace.effects = effects;
                trace.offset = offset;
                trace.reset();
            }
            return Ok(());
        }
        let mut batch = NativeShaderBatch::new(&self.context);
        let (pool, bindings) = Geometry::upload(
            &self.context,
            &mut batch,
            &meshes,
            scene,
            hardware,
            self.rays
                .as_ref()
                .filter(|r| matches!(r.upload, Upload::Submitted))
                .map(|r| &r.pool),
        )?;
        let data = pool.descriptors(scene, &[], Transport::Diffuse)?;
        // Moving a rigid instance changes the native hierarchy. Render
        // targets and kernels depend only on resolution and traversal.
        let maps = self
            .rays
            .as_mut()
            .filter(|r| r.hardware == hardware)
            .and_then(|r| r.maps.take());
        // A new posed BLAS invalidates secondary-ray history but preserves
        // the primary temporal sequence. Motion comes from the previous pose.
        let surfaces = signature(scene, &data, offset);
        let continuous = self.rays.as_ref().is_some_and(|r| {
            r.hardware == hardware && r.effects == effects && r.surfaces == surfaces
        });
        self.rays = Some(Hybrid {
            surfaces,
            budget: self.ray_budget,
            hardware,
            effects,
            placements,
            pool,
            upload: Upload::Pending(Box::new((batch, bindings))),
            data,
            offset,
            maps,
            previous: Camera::default(),
            sunlight: [[0.; 4]; 2],
            iteration: 0,
        });
        if !continuous {
            self.resolution.index = 0;
        }
        Ok(())
    }
}
// A stable multiset keeps duplicate instances, while ignoring the order
// of BVH leaves, inverse transforms and per-upload BLAS addresses.
type Surface = (u64, [u32; 6]);
fn signature(scene: &Scene<'_>, data: &[Word], offset: usize) -> Vec<Surface> {
    let mut surfaces: Vec<_> = scene
        .0
        .items
        .iter()
        .zip(data[offset..].as_chunks::<5>().0)
        .map(|(item, words)| {
            (
                item.mesh.3,
                std::array::from_fn(|i| words[3 + i / 3][i % 3].to_bits()),
            )
        })
        .collect();
    surfaces.sort_unstable();
    surfaces
}
impl Hybrid {
    pub(in crate::native::scene3d) const fn reset(&mut self) {
        self.iteration = 0;
    }
    pub(in crate::native::scene3d) fn prepare(
        &mut self,
        ctx: &NativeContext,
        own: bool,
    ) -> Result<Option<NativeTexture>, NativeError> {
        let maps = self
            .maps
            .as_mut()
            .ok_or_else(|| invalid("missing ray targets"))?;
        if !own {
            maps.normals = None;
        } else if maps.normals.is_none() {
            maps.normals = Some(ctx.create_texture(maps.size[0], maps.size[1])?);
        }
        Ok(maps.normals.clone())
    }
    pub(in crate::native::scene3d) fn trace(
        &mut self,
        ctx: &NativeContext,
        header: &mut [Word],
        (depth, normals, sea): (&NativeTexture, &NativeTexture, Option<&NativeTexture>),
        current: Camera,
        proxy_error: f32,
    ) -> Result<(NativeTexture, NativeSubmission), NativeError> {
        let start = std::time::Instant::now();
        let sunlight = [header[13], header[14]];
        if sunlight != self.sunlight {
            self.reset();
        }
        let maps = self
            .maps
            .as_mut()
            .ok_or_else(|| invalid("missing ray targets"))?;
        // A failed first submission must never leave an uninitialized
        // triangle buffer eligible for reuse. The next scene refresh retries.
        let (mut batch, geo) = match std::mem::replace(&mut self.upload, Upload::Failed) {
            Upload::Pending(upload) => *upload,
            Upload::Submitted => {
                let mut b = NativeShaderBatch::new(ctx);
                let g = self.pool.bind(&mut b)?;
                (b, g)
            }
            Upload::Failed => return Err(invalid("refresh the ray scene after a failed upload")),
        };
        // Reuse the otherwise empty channels of the raw sun guide. YZ
        // hold two exact 8-bit local-light masks. W is a compact fog grid.
        let mut cfg = [[0.; 4]; 31];
        cfg[13][0] = header[16][2];
        cfg[14] = header[5];
        for i in 0..header[16][2] as usize {
            cfg[15 + i] = header[35 + 3 * i];
        }
        cfg[0] = header[12];
        cfg[0][3] = self.offset as f32;
        cfg[1] = [
            maps.size[0] as f32,
            maps.size[1] as f32,
            self.iteration as f32,
            (maps.mask | (u32::from(maps.nrd.is_some()) << 3)) as f32,
        ];
        cfg[2] = sunlight[0];
        cfg[2][3] = header[94][3];
        cfg[3] = sunlight[1];
        cfg[3][3] = proxy_error;
        cfg[4..8].copy_from_slice(&header[98..102]);
        // Camera basis vectors occupy xyz. Keep the fourth lanes in the
        // shared compute / inline ray-query ABI for secondary budgets.
        cfg[4][3] = self.budget.max_distance;
        cfg[5][3] = self.budget.max_reflection_roughness;
        cfg[6][3] = f32::from(self.budget.secondary_sun);
        cfg[7][2..].copy_from_slice(&current.jitter);
        let previous = if self.iteration == 0 {
            current
        } else {
            self.previous
        };
        let prev =
            Mat4::from_cols_array(&previous.projection) * Mat4::from_cols_array(&previous.view);
        cfg[12] = header[95];
        cfg[8..12].copy_from_slice(&prev.to_cols_array_2d());
        let mut args = vec![
            batch.buffer(bytemuck::cast_slice(&cfg).to_vec())?,
            batch.buffer(bytemuck::cast_slice(&self.data).to_vec())?,
            geo[0],
            geo[1],
            batch.import_texture(depth)?,
            batch.import_texture(normals)?,
        ];
        for g in &maps.guides {
            args.push(batch.overwrite_texture(g)?);
        }
        if let Some(rr) = &maps.rr {
            for tex in &rr.hits {
                args.push(batch.overwrite_texture(tex)?);
            }
        }
        // Compile the wave receiver variant on demand. Dry scenes never
        // import a dummy FFT field or execute a surface intersection.
        let kernel = if let Some(waves) = sea {
            args.push(batch.import_texture(waves)?);
            if let Some(kernel) = &maps.water_kernel {
                kernel
            } else {
                maps.water_kernel.insert(
                    pipeline::build(
                        maps.size,
                        self.hardware,
                        maps.nrd.is_some(),
                        maps.rr.is_some(),
                        true,
                    )
                    .map_err(|e| invalid(&e.to_string()))?,
                )
            }
        } else {
            &maps.kernel
        };
        batch.record(kernel, &args)?;
        let mut sources = [args[9], args[10], args[11]];
        if let (Some(session), Some(outputs)) = (&maps.nrd, &maps.outputs) {
            for (dst, texture) in sources.iter_mut().zip(outputs) {
                *dst = if self.iteration == 0 {
                    batch.overwrite_texture(texture)?
                } else {
                    batch.import_texture(texture)?
                };
            }
            let frame = Frame {
                current,
                previous,
                sun: [cfg[2][0], cfg[2][1], cfg[2][2]],
                index: self.iteration,
            };
            batch
                .batch
                .reconstruct(Pass {
                    session: Rc::clone(session),
                    frame,
                    images: std::array::from_fn(|i| {
                        if i < 6 {
                            args[6 + i].0
                        } else {
                            sources[i - 6].0
                        }
                    }),
                })
                .map_err(NativeError::Recording)?;
        }
        // Sample a single reconstructed signal directly. Otherwise pack
        // only enabled rows, in diffuse, specular, shadow order.
        let lighting = if let Some(combined) = &maps.combined {
            let destination = batch.overwrite_texture(combined)?.0;
            let [w, h] = maps.size;
            let mut y = 0;
            for (effect, source) in [(4, sources[1]), (2, sources[2]), (1, sources[0])] {
                if maps.mask & effect == 0 {
                    continue;
                }
                batch
                    .batch
                    .copy_texture(TextureCopy {
                        source: source.0,
                        destination,
                        source_origin: [0; 3],
                        destination_origin: [0, y, 0],
                        extent: [w, h, 1],
                    })
                    .map_err(NativeError::Recording)?;
                y += h;
            }
            combined
        } else {
            let slot = match maps.mask {
                1 => 0,
                4 => 1,
                2 => 2,
                _ => return Err(invalid("invalid ray signal layout")),
            };
            maps.outputs
                .as_ref()
                .map_or(&maps.guides[slot + 3], |outputs| &outputs[slot])
        };
        let label = if maps.nrd.is_some() {
            "Ray queries + NRD"
        } else if self.hardware {
            "Hardware ray queries"
        } else {
            "Compute ray queries"
        };
        let ticket = batch.submit()?.measured(label, start, 0);
        self.upload = Upload::Submitted;
        self.iteration = (self.iteration + 1).min(16_777_215);
        if let Some(rr) = &mut maps.rr {
            rr.frame = Some(Frame {
                current,
                previous,
                index: self.iteration - 1,
                sun: [0.; 3],
            });
        }
        self.previous = current;
        self.sunlight = sunlight;
        header[97][2] = self.effects.mask() as f32;
        header[97][3] = u32::from(maps.nrd.is_some()) as f32;
        Ok((lighting.clone(), ticket))
    }
}

#[test]
fn interrupted_geometry_upload_retries_without_reallocating_targets() -> Result<(), NativeError> {
    let ctx = crate::native::scene3d::lifetime_tests::context()?;
    let mut renderer = Renderer3D::new(&ctx);
    let mesh = super::super::tests::quad();
    let mat = Material::default();
    let scene = Scene::new(vec![Instance::new(&mesh, Mat4::IDENTITY, &mat).unwrap()]);
    let effects = RayEffects {
        shadows: true,
        ..Default::default()
    };
    renderer.set_ray_effects(&scene, effects)?;
    let hybrid = renderer.rays.as_mut().unwrap();
    hybrid.configure(
        &ctx,
        crate::native::scene3d::resolution::Plan::native([8, 8]),
        ReconstructionMode::Nrd,
    )?;
    let normals = hybrid.prepare(&ctx, true)?.unwrap();
    if std::env::var_os("TILEINK_REQUIRE_NRD").is_some() {
        assert_eq!(hybrid.maps.as_ref().unwrap().nrd.as_ref().unwrap().mask, 1);
    }
    let foreign = crate::native::scene3d::lifetime_tests::context()?;
    let depth = foreign.create_texture(8, 8)?;
    assert!(
        hybrid
            .trace(
                &ctx,
                &mut [[0.; 4]; 102],
                (&depth, &normals, None),
                Camera::default(),
                0.
            )
            .is_err()
    );
    assert!(matches!(hybrid.upload, Upload::Failed));
    renderer.set_ray_effects(&scene, effects)?;
    let retry = renderer.rays.as_mut().unwrap();
    assert!(matches!(retry.upload, Upload::Pending(_)));
    retry.configure(
        &ctx,
        crate::native::scene3d::resolution::Plan::native([8, 8]),
        ReconstructionMode::Nrd,
    )?;
    let reused = retry.prepare(&ctx, true)?.unwrap();
    assert!(std::rc::Rc::ptr_eq(&normals.state, &reused.state));
    Ok(())
}

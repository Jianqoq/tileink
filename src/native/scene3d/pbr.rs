//! Forward, layered PBR for assets with independent maps, transparency and
//! transmission.
//!
//! Light depth, opaque radiance and TAA depth are demand-driven.
//! The simple forward and deferred paths retain their compact vertex layout.
use super::{
    AddressMode, AntiAliasing, ComputeBatch, Lighting, LodChain, Mat4, Mesh, NativeContext,
    NativeError, NativeSubmission, NativeTexture, Renderer3D, SceneFrame, SceneStats, Vertex, View,
    graphics, invalid, lighting::shading,
};
use crate::{NativeShaderBatch, ShaderTextureFormat};
use std::rc::Rc;
/// The first material-table row is reserved for scene uniforms.
pub const MAX_MATERIALS: usize = 16_383;

mod atlas;
mod effects;
pub use effects::Effects;
mod blocks;
mod page;
pub use blocks::BlockFormat;
mod environment;
pub(super) mod indirect;
mod probes;
pub use probes::{PROBE_TEXELS, ProbeGrid};
mod rig;
pub use environment::{Environment, EnvironmentMap};
pub use rig::{Illumination, Light};
mod energy;
mod geometry;
pub mod graph;
mod material;
mod transparency;
pub use atlas::{Atlas, AtlasImage};
pub const MAX_BLOCK_PAGES: usize = graphics::BLOCK_SLOTS;
pub use geometry::Attributes;
pub(super) use geometry::pack_vertices;
pub use material::{Map, Material, Minification, Slot, Workflow};
use material::{Row, WIDTH};

pub struct Instance<'a> {
    /// Unique and stable within this viewport across frames. Used for TAA and motion blur.
    pub motion_id: u64,
    pub geometry: &'a LodChain<'a>,
    pub model: Mat4,
    pub material: usize,
}
pub struct Scene<'a> {
    pub atlas: &'a Atlas,
    pub materials: &'a [Material],
    pub instances: &'a [Instance<'a>],
    pub msaa: super::Msaa,
    pub max_error_pixels: f32,
    /// World-space radius for dynamic screen-space contact occlusion. Zero disables the depth pass.
    pub contact_radius: f32,
    /// Nearest alpha layers retained per pixel. Opaque depth is independent.
    pub max_transparent_layers: u8,
}
pub(super) struct Targets {
    program: graphics::Program,
    size: [u32; 2],
    single: Rc<graphics::Surface>,
    warp: Option<(Rc<graphics::Surface>, NativeTexture)>,
    multisample: Option<(u32, Rc<graphics::Surface>)>,
    shadow: Option<NativeTexture>,
    background: Option<NativeTexture>,
    depth: Option<NativeTexture>,
    transparent: Option<transparency::Layers>,
    effects: Option<effects::Filters>,
}
fn surface(
    ctx: &NativeContext,
    size: [u32; 2],
    samples: u32,
    program: graphics::Program,
) -> Result<Rc<graphics::Surface>, NativeError> {
    ctx.adapter
        .graphics_surface(
            graphics::SurfaceKey {
                size,
                blend: false,
                hdr: false,
                samples,
                program,
            },
            &ctx.pipelines,
        )
        .map(Rc::new)
        .map_err(NativeError::Recording)
}
impl Targets {
    pub(super) fn reset_motion(&mut self) {
        if let Some(e) = &mut self.effects {
            e.motion = super::aa::Motion::default();
        }
    }
    fn new(
        ctx: &NativeContext,
        size: [u32; 2],
        program: graphics::Program,
    ) -> Result<Self, NativeError> {
        Ok(Self {
            size,
            warp: None,
            program,
            single: surface(ctx, size, 1, program)?,
            multisample: None,
            depth: None,
            background: None,
            shadow: None,
            transparent: None,
            effects: None,
        })
    }
    fn prepare(
        &mut self,
        ctx: &NativeContext,
        needs: [bool; 3],
        samples: u32,
    ) -> Result<(), NativeError> {
        for (slot, needed) in [&mut self.shadow, &mut self.background, &mut self.depth]
            .into_iter()
            .zip(needs)
        {
            if !needed {
                *slot = None;
            } else if slot.is_none() {
                *slot = Some(ctx.create_texture(self.size[0], self.size[1])?);
            }
        }
        if samples == 1 {
            self.multisample = None;
        } else if self.multisample.as_ref().is_none_or(|(n, _)| *n != samples) {
            self.multisample = Some((samples, surface(ctx, self.size, samples, self.program)?));
        }
        Ok(())
    }
}
struct Draw<'a> {
    motion_id: u64,
    mesh: &'a Mesh,
    stream: Option<&'a NativeTexture>,
    previous: Option<&'a NativeTexture>,
    model: Mat4,
    basis: [[f32; 4]; 3],
    sign: f32,
    index: usize,
}
#[derive(Clone, Copy, PartialEq)]
enum Stage {
    Color,
    Shadow,
    Depth,
    Normals,
    Object,
    Warp,
    Background,
    Opaque,
    Layer(u8),
    LayerDepth(u8),
}
struct Frame<'a> {
    ctx: &'a NativeContext,
    plan: Option<indirect::Plan<'a>>,
    table: Vec<Row>,
    draws: Vec<Draw<'a>>,
    sky: &'a NativeTexture,
    camera: Mat4,
    shadow: Mat4,
    cascades: Option<rig::ShadowAtlas>,
    targets: &'a Targets,
}
impl Scene<'_> {
    /// Submit a view. Reuse the renderer and atlas until resize or asset change.
    /// # Errors
    /// Rejects incompatible meshes, invalid parameters and texture feedback.
    pub fn render<'a>(
        &self,
        renderer: &mut Renderer3D,
        target: &NativeTexture,
        size: [u32; 2],
        view: View,
        lighting: impl Into<Illumination<'a>>,
    ) -> Result<SceneFrame, NativeError> {
        let mut stats = SceneStats::default();
        if size.contains(&0) {
            let submissions = Vec::new();
            return Ok(SceneFrame { submissions, stats });
        }
        let ctx = &renderer.context;
        let rig = lighting.into();
        let lighting = rig.primary;
        let sky = rig.environment.map_or(lighting.environment, |map| &map.0);
        if target.size != size
            || !ctx.shares_device(&sky.context)
            || sky.array
            || (rig.environment.is_none() && sky.format != ShaderTextureFormat::Rgba8Unorm)
            || [target, &self.atlas.image].iter().any(|t| {
                !ctx.shares_device(&t.context)
                    || t.array
                    || t.format != ShaderTextureFormat::Rgba8Unorm
            })
            || target.aliases(sky)
            || !self.contact_radius.is_finite()
            || self.contact_radius < 0.
            || self.max_transparent_layers == 0
            || self.materials.len() > MAX_MATERIALS
            || !self.max_error_pixels.is_finite()
            || self.max_error_pixels < 0.
        {
            return Err(invalid(
                "incompatible surface resources, count or LOD tolerance",
            ));
        }
        let (projection, light) = view.matrices(size)?;
        let camera = renderer.post.begin(ctx, size, projection)?;
        let uniforms = shading::uniforms(camera, view, light, lighting, size)?;
        let shadow = Mat4::from_cols_array_2d(&uniforms.shadow);
        let mut header = [[0.; 4]; WIDTH];
        header[..4].copy_from_slice(&uniforms.inverse);
        header[4..8].copy_from_slice(&uniforms.shadow);
        header[8..12].copy_from_slice(&camera.to_cols_array_2d());
        header[12] = uniforms.eye_exposure;
        header[13] = uniforms.direction_bias;
        header[14] = uniforms.intensity;
        header[15] = [
            size[0] as f32,
            size[1] as f32,
            lighting.samples as f32,
            renderer.debug as u32 as f32,
        ];
        header[16] = [self.contact_radius, 0., 0., 0.];
        header[83][1] = renderer.effects.gtao;
        let cascades = rig.encode(&mut header, view, size, shadow)?;
        let mut table = Vec::with_capacity(1 + self.materials.len());
        table.push(header);
        for m in self.materials {
            table.push(m.encode(self.atlas)?);
        }
        if let Some(probes) = rig.probes {
            probes.append(&mut table)?;
        }
        let limits = ctx.adapter.limits();
        let capacity =
            indirect::capacity(self, limits.storage_buffer_bytes, limits.dispatch_dimension);
        // Layer peeling and cascades may require different command ordering and
        // projections. Retain exact ordered CPU selection for those passes.
        let capacity = capacity.filter(|_| {
            cascades.is_none()
                && self
                    .materials
                    .iter()
                    .all(|m| !m.blend && m.transmission == 0.)
        });
        let mut background = false;
        let mut alpha_triangles = 0u64;
        let mut all_unlit = true;
        let mut draws = Vec::with_capacity(self.instances.len());
        for i in self.instances {
            let Some(m) = self.materials.get(i.material) else {
                return Err(invalid("surface material index out of range"));
            };
            let normal = i.model.inverse().transpose();
            if !i.geometry.original.extended
                || !ctx.shares_device(&i.geometry.original.context)
                || !normal.is_finite()
                || !(camera * i.model).is_finite()
                || !(shadow * i.model).is_finite()
            {
                return Err(invalid("invalid surface mesh or transform"));
            }
            let Some(mesh) = (if capacity.is_some() {
                Some(i.geometry.original)
            } else {
                i.geometry.select(
                    i.model,
                    camera,
                    lighting.shadow.map(|_| shadow),
                    size,
                    self.max_error_pixels,
                )
            }) else {
                stats.culled += 1;
                continue;
            };
            background |= m.transmission > 0.;
            stats.triangles += u64::from(mesh.count / 3);
            stats.simplified += usize::from(!std::ptr::eq(mesh, i.geometry.original));
            if m.blend {
                alpha_triangles += u64::from(mesh.count / 3);
            }
            all_unlit &= m.workflow == Workflow::Unlit;
            draws.push(Draw {
                motion_id: i.motion_id,
                mesh,
                stream: i.geometry.stream.map(|s| &s.image),
                previous: i.geometry.previous.map(|s| &s.image),
                model: i.model,
                sign: i.model.determinant().signum(),
                basis: std::array::from_fn(|k| {
                    normal
                        .col(k)
                        .truncate()
                        .extend(i.model.col(k).truncate().length())
                        .to_array()
                }),
                index: i.material,
            });
        }
        let layers = alpha_triangles.min(u64::from(self.max_transparent_layers)) as u8;
        let transparent = layers != 0 && renderer.debug == super::DebugView::Lit;
        // A dynamically indexed register array reserves per-thread scratch
        // even when the shader branch is never taken. Specialize per table.
        let graph = self.materials.iter().any(|m| m.shader.is_some());
        let program = match (graph, self.atlas.pages.is_empty()) {
            (false, true) => graphics::Program::Surface,
            (false, false) => graphics::Program::Blocks,
            (true, true) => graphics::Program::Graph,
            (true, false) => graphics::Program::GraphBlocks,
        };
        if renderer
            .pbr
            .as_ref()
            .is_none_or(|s| s.size != size || s.program != program)
        {
            renderer.pbr = Some(Targets::new(ctx, size, program)?);
        }
        let targets = renderer
            .pbr
            .as_mut()
            .ok_or_else(|| invalid("missing surface targets"))?;
        let aa = renderer.post.mode();
        let fx = if renderer.debug == super::DebugView::Lit {
            renderer.effects
        } else {
            Effects::default()
        };
        let motion = aa == AntiAliasing::Taa || fx.shutter > 0.;
        let mut ids = renderer
            .post
            .prepare_motion(draws.iter().map(|d| (d.motion_id, d.model)))?;
        // Unlit and debug fragments exit before consulting any light maps.
        // Camera depth is still needed for reprojection and alpha peeling.
        let shading = !all_unlit && renderer.debug == super::DebugView::Lit;
        stats.shadows = shading && lighting.shadow.is_some();
        let needs = [
            stats.shadows,
            shading && background,
            fx.enabled()
                || aa == AntiAliasing::Taa
                || (shading && (self.contact_radius > 0. || fx.gtao > 0.))
                || transparent,
        ];
        let samples = self.msaa.samples();
        let animated = motion && draws.iter().any(|d| d.previous.is_some());
        if animated && targets.warp.is_none() {
            let surface = ctx
                .adapter
                .graphics_surface(
                    graphics::SurfaceKey {
                        size,
                        blend: false,
                        hdr: true,
                        samples: 1,
                        program,
                    },
                    &ctx.pipelines,
                )
                .map_err(NativeError::Recording)?;
            targets.warp = Some((
                Rc::new(surface),
                ctx.create_texture_format(size, 1, false, ShaderTextureFormat::Rgba16Float)?,
            ));
        }
        if !animated {
            targets.warp = None;
        }
        let warp = targets
            .warp
            .as_ref()
            .filter(|_| animated)
            .map(|(_, texture)| texture.clone());
        renderer.post.set_warp(warp.clone())?;
        let coverage = if transparent || fx.enabled() {
            1
        } else {
            samples
        };
        if fx.enabled() {
            let key =
                effects::Key::new(fx, samples, aa == AntiAliasing::Taa, animated, transparent);
            if targets.effects.as_ref().is_none_or(|s| s.key != key) {
                let mut filters = effects::Filters::new(ctx, size, key, program)?;
                // A first valid pose pair or a transparent draw changes the attachments,
                // but the previous frame still defines motion for surviving object IDs.
                if let Some(old) = &mut targets.effects
                    && filters.objects.is_some()
                {
                    filters.motion = std::mem::take(&mut old.motion);
                }
                targets.effects = Some(filters);
            }
            if let Some(e) = &mut targets.effects
                && let Some(objects) = &e.objects
            {
                e.motion
                    .prepare(projection, draws.iter().map(|d| (d.motion_id, d.model)))?;
                ids = Some(objects.clone());
            }
        } else {
            targets.effects = None;
        }
        targets.prepare(ctx, needs, coverage)?;
        if transparent {
            if targets
                .transparent
                .as_ref()
                .is_none_or(|p| p.samples != samples)
            {
                targets.transparent = Some(transparency::Layers::new(ctx, size, samples, program)?);
            }
        } else {
            targets.transparent = None;
        }
        stats.surface_bytes = u64::from(size[0])
            * u64::from(size[1])
            * (8 + u64::from(targets.warp.is_some()) * 8
                + if coverage > 1 {
                    8 * u64::from(coverage)
                } else {
                    0
                }
                + targets
                    .transparent
                    .as_ref()
                    .map_or(0, transparency::Layers::bytes_per_pixel)
                + needs.into_iter().map(u64::from).sum::<u64>() * 4
                + targets.effects.as_ref().map_or(0, effects::Filters::bytes)
                + aa.bytes_per_pixel())
            + aa.lookup_bytes();
        let plan = if let Some(n) = capacity {
            stats.gpu_visibility = true;
            stats.hierarchical_z = needs[2] && samples == 1;
            Some(
                renderer
                    .visibility
                    .prepare(ctx, self, &draws, n, &mut stats)
                    .map_err(NativeError::Recording)?,
            )
        } else {
            renderer.visibility = indirect::Cache::default();
            None
        };
        let frame = Frame {
            ctx,
            plan,
            table,
            draws,
            sky,
            camera,
            shadow,
            cascades,
            targets,
        };
        let submissions = super::record_passes(|submissions| {
            for (stage, output) in [
                (Stage::Shadow, &targets.shadow),
                (Stage::Depth, &targets.depth),
                (Stage::Object, &ids),
                (Stage::Warp, &warp),
                (Stage::Background, &targets.background),
            ] {
                if let Some(output) = output {
                    submissions.push(self.pass(&frame, stage, output)?);
                }
            }
            let output = renderer.post.destination(target);
            let chain = targets.effects.as_ref();
            let color = chain.map_or(output, |t| &t.hdr);
            if let Some(normals) = chain.and_then(|e| e.normals.as_ref()) {
                submissions.push(self.pass(&frame, Stage::Normals, normals)?);
            }
            if let Some(buffers) = &targets.transparent {
                let params = transparency::Resolve {
                    layers,
                    exposure: lighting.exposure,
                    all_unlit,
                };
                buffers.render(self, &frame, color, params, submissions)?;
            } else {
                let stage = if chain.is_some() {
                    Stage::Opaque
                } else {
                    Stage::Color
                };
                submissions.push(self.pass(&frame, stage, color)?);
            }
            if let Some(filters) = chain {
                let start = std::time::Instant::now();
                let mut batch = NativeShaderBatch::new(ctx);
                filters.record(
                    &mut batch,
                    &frame,
                    effects::Settings {
                        effects: fx,
                        all_unlit,
                        ids: ids.as_ref(),
                        post: &renderer.post,
                    },
                    output,
                )?;
                submissions.push(batch.submit()?.measured("Post effects", start, 0));
            }
            if aa != AntiAliasing::Off {
                let start = std::time::Instant::now();
                let mut batch = NativeShaderBatch::new(ctx);
                let input = batch.import_texture(output)?;
                let depth = batch.import_texture(targets.depth.as_ref().unwrap_or(color))?;
                renderer.post.record(&mut batch, input, depth, target)?;
                submissions.push(batch.submit()?.measured("Anti-aliasing", start, 0));
                renderer.post.accepted();
            }
            Ok(())
        })?;
        if let Some(fx) = &mut targets.effects
            && fx.objects.is_some()
        {
            fx.motion.commit();
        }
        Ok(SceneFrame { submissions, stats })
    }

    fn pass(
        &self,
        f: &Frame<'_>,
        stage: Stage,
        out: &NativeTexture,
    ) -> Result<NativeSubmission, NativeError> {
        let start = std::time::Instant::now();
        let mut batch = ComputeBatch::new();
        // The render pass clears the full attachment, including uncovered
        // pixels. Float targets have no implicit RGBA8 initialization pass.
        let target = batch
            .import_texture_inner(out, false)
            .map_err(NativeError::Recording)?;
        let mut import = |t| batch.import_texture(t).map_err(NativeError::Recording);
        let texture = import(&self.atlas.image)?;
        let mut pages = [texture; graphics::BLOCK_SLOTS];
        for (slot, page) in pages.iter_mut().zip(&self.atlas.pages) {
            *slot = import(page)?;
        }
        let sky = import(f.sky)?;
        let shading = matches!(
            stage,
            Stage::Color | Stage::Opaque | Stage::Background | Stage::Layer(_)
        );
        let shadow = if shading {
            import(f.targets.shadow.as_ref().unwrap_or(f.sky))?
        } else {
            sky
        };
        let background = if shading && stage != Stage::Background {
            import(f.targets.background.as_ref().unwrap_or(f.sky))?
        } else {
            sky
        };
        let z = if shading || matches!(stage, Stage::LayerDepth(_)) {
            import(f.targets.depth.as_ref().unwrap_or(f.sky))?
        } else {
            sky
        };
        let layer = match stage {
            Stage::Layer(i) | Stage::LayerDepth(i) => i,
            _ => 0,
        };
        let prior = if layer == 0 {
            sky
        } else {
            let peel = f
                .targets
                .transparent
                .as_ref()
                .ok_or_else(|| invalid("missing layer depth"))?;
            import(&peel.z[usize::from((layer - 1) % 2)])?
        };
        // Only radiance passes sample the baked field.
        let rows = if shading {
            f.table.as_slice()
        } else {
            &f.table[..=self.materials.len()]
        };
        let table = batch
            .float_table(
                [WIDTH as u32, rows.len() as u32],
                bytemuck::cast_slice(rows).to_vec(),
            )
            .map_err(NativeError::Recording)?;
        let mut draws = Vec::new();
        if f.plan.is_none() {
            draws.reserve(f.draws.len());
            for (slot, d) in f.draws.iter().enumerate() {
                let m = &self.materials[d.index];
                let skip = match stage {
                    Stage::Shadow | Stage::Background => m.blend || m.transmission > 0.,
                    Stage::Depth | Stage::Normals | Stage::Opaque => m.blend,
                    Stage::Layer(_) | Stage::LayerDepth(_) => !m.blend,
                    Stage::Color | Stage::Object | Stage::Warp => false,
                };
                if skip {
                    continue;
                }
                let stream = d
                    .stream
                    .map(|s| batch.import_texture(s).map_err(NativeError::Recording))
                    .transpose()?;
                let prior = d
                    .previous
                    .filter(|_| stage == Stage::Warp)
                    .map(|p| batch.import_texture(p).map_err(NativeError::Recording))
                    .transpose()?;
                let projections: &[Mat4] = if stage == Stage::Shadow {
                    f.cascades
                        .as_ref()
                        .map_or_else(|| std::slice::from_ref(&f.shadow), |m| m.atlas.as_slice())
                } else {
                    std::slice::from_ref(&f.camera)
                };
                for (split, projection) in projections.iter().enumerate() {
                    let clip = *projection * d.model;
                    if !clip.is_finite() {
                        return Err(invalid("cascade projection overflow"));
                    }
                    // The atlas transform moves a split into one quadrant. Cull
                    // against its original projection before that remapping.
                    if d.stream.is_none() {
                        let cull = match (stage, &f.cascades) {
                            (Stage::Shadow, Some(cascades)) => cascades.clip[split] * d.model,
                            _ => clip,
                        };
                        if d.mesh.bounds.outside(cull) {
                            continue;
                        }
                    }
                    let [a, b, c, e] = clip.to_cols_array_2d();
                    let mode = match stage {
                        Stage::Shadow | Stage::Depth => 1.,
                        Stage::Background => 2.,
                        Stage::Color => 0.,
                        Stage::Opaque => 3.,
                        Stage::Layer(_) => 4.,
                        Stage::LayerDepth(_) => 5.,
                        Stage::Object => 6.,
                        Stage::Warp => 7.,
                        Stage::Normals => 8.,
                    };
                    let constants = [
                        a,
                        b,
                        c,
                        e,
                        d.basis[0],
                        d.basis[1],
                        d.basis[2],
                        [
                            (d.index + 1) as f32,
                            mode,
                            if stream.is_some() {
                                2. * d.sign
                            } else {
                                d.sign
                            },
                            if stage == Stage::Shadow && f.cascades.is_some() {
                                (split + 1) as f32
                            } else if stage == Stage::Object {
                                (slot + 1) as f32
                            } else {
                                f32::from(layer)
                            },
                        ],
                    ];
                    draws.push(graphics::Draw {
                        candidates: None,
                        geometry: Rc::clone(&d.mesh.geometry),
                        count: d.mesh.count,
                        texture,
                        stream,
                        prior,
                        constants,
                    });
                }
            }
            // Depth-only caster ties write identical depth. Keep the authored
            // order for colour, transparency, picking and motion IDs.
            if stage == Stage::Shadow {
                draws.sort_unstable_by_key(|d| Rc::as_ptr(&d.geometry));
            }
        }
        let surface = match stage {
            Stage::Opaque | Stage::Layer(_) => f
                .targets
                .transparent
                .as_ref()
                .map(|t| &t.surface)
                .or_else(|| f.targets.effects.as_ref()?.surface.as_ref())
                .ok_or_else(|| invalid("missing HDR target"))?,
            Stage::Color => f
                .targets
                .multisample
                .as_ref()
                .map_or(&f.targets.single, |(_, s)| s),
            Stage::Warp => {
                &f.targets
                    .warp
                    .as_ref()
                    .ok_or_else(|| invalid("missing warp attachment"))?
                    .0
            }
            _ => &f.targets.single,
        };
        let mut pass = graphics::Pass {
            indirect: None,
            surface: Rc::clone(surface),
            lighting: Some(graphics::Lighting {
                inputs: [table, sky, shadow, background, z, prior],
                pages: (!self.atlas.pages.is_empty()).then_some(pages),
            }),
            draws,
            target,
        };
        if let Some(plan) = &f.plan {
            plan.record(&mut batch, &mut pass, f, stage, texture, z)
                .map_err(NativeError::Recording)?;
        }
        // Use the same window/mesh boundaries as all three command encoders.
        let commands = pass.runs().map(|r| r.meshes().count()).sum();
        batch.graphics = Some(Rc::new(pass));
        let label = match stage {
            Stage::Shadow => "Shadow atlas",
            Stage::Depth => "Depth",
            Stage::Object => "Motion IDs",
            Stage::Warp => "Deformation motion",
            Stage::Background => "Refraction source",
            Stage::Color => "Lighting",
            Stage::Opaque => "Opaque HDR",
            Stage::Layer(_) => "Transparent layer",
            Stage::LayerDepth(_) => "Peel depth",
            Stage::Normals => "Normals",
        };
        Ok(f.ctx
            .submit_compute(&batch)?
            .measured(label, start, commands))
    }
}

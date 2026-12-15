//! Optional deferred shading. Only lit views allocate the material, normal,
//! depth, shadow and linear HDR surfaces. The forward renderer remains usable
//! independently and retains its original premultiplied color contract.
use super::{
    Instance, Mat4, Mesh, NativeError, NativeSubmission, NativeTexture, Renderer3D, Vec3, View,
    invalid,
};
use crate::{GraphPass, GraphResource, GraphStage, RenderGraph, ShaderPipeline};
use std::rc::Rc;

pub(super) mod shading;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[repr(u32)]
pub enum DebugView {
    #[default]
    Lit,
    Albedo,
    Normals,
    Roughness,
    Metallic,
    Depth,
    /// Indirect lighting and environment, excluding direct light.
    IndirectLight,
    /// Stable pseudocolor of the winning resident triangle cluster.
    Meshlets,
    /// Distance in refinement levels from the finest streamed geometry.
    GeometryLod,
    /// Pinned coarse pages versus replaceable streamed pages.
    Residency,
    /// Rasterized triangle samples before the streamed depth test.
    Overdraw,
    /// Relative material work estimate, not a GPU clock counter.
    MaterialCost,
}
impl DebugView {
    #[must_use]
    pub const fn geometry(self) -> bool {
        matches!(
            self,
            Self::Meshlets | Self::GeometryLod | Self::Residency | Self::Overdraw
        )
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[repr(u8)]
pub enum AddressMode {
    #[default]
    Clamp,
    Repeat,
    Mirror,
}

/// Opaque or alpha-tested metallic/roughness material. The albedo texture
/// contains premultiplied sRGB. Base color multiplies its straight sRGB value.
#[derive(Clone, Copy)]
pub struct Material<'a> {
    pub albedo: &'a NativeTexture,
    /// Optional linear G=roughness, B=metallic, A=coverage texture. Coverage
    /// must agree with the albedo cutout for all deferred passes.
    pub metallic_roughness: Option<&'a NativeTexture>,
    pub address: [AddressMode; 2],
    pub base_color: [f32; 3],
    pub roughness: f32,
    pub metallic: f32,
    /// Discard fragments below this alpha in both camera and shadow views.
    /// An alpha of zero is always discarded.
    pub alpha_cutoff: f32,
}

impl<'a> Material<'a> {
    #[must_use]
    pub const fn new(albedo: &'a NativeTexture) -> Self {
        Self {
            albedo,
            metallic_roughness: None,
            address: [AddressMode::Clamp; 2],
            base_color: [1.; 3],
            roughness: 0.5,
            metallic: 0.,
            alpha_cutoff: 0.,
        }
    }

    pub(super) fn validate(self) -> Result<(), NativeError> {
        if self.albedo.array
            || self.metallic_roughness.is_some_and(|t| {
                t.array
                    || t.format != crate::ShaderTextureFormat::Rgba8Unorm
                    || !t.context.adapter.same_device(&self.albedo.context.adapter)
            })
            || self.albedo.format != crate::ShaderTextureFormat::Rgba8Unorm
            || ![self.roughness, self.metallic, self.alpha_cutoff]
                .into_iter()
                .chain(self.base_color)
                .all(|v| (0.0..=1.).contains(&v))
        {
            return Err(invalid(
                "expected RGBA8 albedo and material components in [0,1]",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub struct LitInstance<'a> {
    /// Unique and stable within this viewport across frames. Used for rigid reconstruction motion.
    pub motion_id: u64,
    pub mesh: &'a Mesh,
    pub model: Mat4,
    pub material: Material<'a>,
}

/// The environment is an opaque equirectangular sRGB image. Scale converts
/// its decoded linear colors to scene radiance. Irradiance is directional RGB.
#[derive(Clone, Copy)]
pub struct Lighting<'a> {
    pub environment: &'a NativeTexture,
    pub environment_scale: f32,
    pub irradiance: Vec3,
    pub exposure: f32,
    /// Deterministic importance samples per lobe, from 1 through 64.
    pub samples: u32,
}
impl<'a> Lighting<'a> {
    #[must_use]
    pub const fn new(environment: &'a NativeTexture) -> Self {
        Self {
            environment,
            environment_scale: 1.,
            irradiance: Vec3::splat(3.),
            exposure: 1.,
            samples: 16,
        }
    }
}

// Values in [-1,1] are reserved for the original forward light vector.
// The selector is uniform over a draw and fits in the existing 128-byte ABI.
const BASE_COLOR: f32 = 2.;
const NORMAL_MATERIAL: f32 = 3.;
const DEPTH: f32 = 4.;
const MAPPED_MATERIAL: f32 = 5.;

#[cfg(test)]
#[test]
fn changing_material_count_keeps_hdr_storage() -> Result<(), NativeError> {
    use crate::{NativeBackend, NativeContext, NativeContextOptions};
    let backend = if cfg!(feature = "dx12") {
        NativeBackend::Dx12
    } else if cfg!(feature = "vulkan") {
        NativeBackend::Vulkan
    } else {
        NativeBackend::Metal
    };
    let ctx = NativeContext::new(backend, &NativeContextOptions::default())?;
    let mut renderer = Renderer3D::new(&ctx);
    let old = Plan::new(&renderer, [8, 8], 2)?;
    let hdr = old.hdr.clone();
    renderer.lighting = Some(old);
    let target = ctx.create_texture(8, 8)?;
    let env = ctx.create_texture(1, 1)?;
    env.upload_rgba8(vec![255; 4])?.wait()?;
    for receipt in
        renderer.render_lit(&target, [8, 8], View::default(), &[], Lighting::new(&env))?
    {
        receipt.wait()?;
    }
    assert!(
        renderer
            .lighting
            .as_ref()
            .is_some_and(|p| p.hdr.aliases(&hdr))
    );
    Ok(())
}

pub(super) struct Plan {
    graph: RenderGraph,
    pipeline: ShaderPipeline,
    hdr: NativeTexture,
    size: [u32; 2],
    textures: usize,
}
impl Plan {
    fn layout(textures: usize) -> (Vec<GraphResource>, Vec<GraphPass>) {
        use GraphResource::{Imported, Temporary};
        let mut resources = vec![Imported; textures];
        let mut passes = Vec::new();
        let mut attachments = Vec::new();
        for _ in 0..3 {
            let output = resources.len();
            resources.push(Temporary);
            attachments.push(output);
            passes.push(GraphPass {
                stage: GraphStage::Graphics,
                reads: (0..textures).collect(),
                output,
            });
        }
        attachments.push(0); // The environment always occupies import zero.
        passes.push(GraphPass {
            stage: GraphStage::Compute,
            reads: attachments,
            output: resources.len(),
        });
        resources.push(Imported);
        (resources, passes)
    }

    fn new(renderer: &Renderer3D, size: [u32; 2], textures: usize) -> Result<Self, NativeError> {
        let (resources, passes) = Self::layout(textures);
        Ok(Self {
            graph: RenderGraph::new(&renderer.context, &resources, passes)?,
            pipeline: shading::pipeline(size).map_err(|e| invalid(&e.to_string()))?,
            hdr: renderer.context.create_texture_format(
                size,
                1,
                false,
                crate::ShaderTextureFormat::Rgba16Float,
            )?,
            size,
            textures,
        })
    }
}

impl Renderer3D {
    /// Inspect a G-buffer channel before tone mapping without recompiling the plan.
    pub fn set_debug_view(&mut self, view: DebugView) {
        if self.debug != view {
            self.reset_history();
        }
        self.debug = view;
    }
    /// Rasterize visibility and material attributes, integrate directional
    /// and image-based lighting in linear HDR, then tone map into the target.
    /// Wait all returned receipts. Zero size yields an empty list.
    /// # Errors
    /// Returns invalid parameter, resource, recording and submission errors.
    pub fn render_lit(
        &mut self,
        target: &NativeTexture,
        size: [u32; 2],
        view: View,
        instances: &[LitInstance<'_>],
        lighting: Lighting<'_>,
    ) -> Result<Vec<NativeSubmission>, NativeError> {
        if size.contains(&0) {
            return Ok(Vec::new());
        }
        let (camera, light) = view.matrices(size)?;
        let mut uniforms = shading::uniforms(camera, view, light, lighting, size)?;
        uniforms.dimensions[3] = self.debug as u32;
        let mut imports = vec![lighting.environment];
        let mut ids = rustc_hash::FxHashMap::default();
        ids.insert(Rc::as_ptr(&lighting.environment.state), 0);
        let mut draws = Vec::with_capacity(instances.len());
        for instance in instances {
            let m = instance.material;
            m.validate()?;
            let mut bind = |t| {
                let t: &NativeTexture = t;
                *ids.entry(Rc::as_ptr(&t.state)).or_insert_with(|| {
                    imports.push(t);
                    imports.len() - 1
                })
            };
            let id = bind(m.albedo);
            draws.push((instance, id, m.metallic_roughness.map(bind)));
        }
        // Use the identical clip and coverage test as the depth pass. Object
        // slots remain independent of texture indices and material sharing.
        let key = super::graphics::SurfaceKey {
            guides: false,
            size,
            blend: false,
            program: super::graphics::Program::Basic,
            hdr: false,
            samples: 1,
        };
        let textures = imports.len();
        let mut plan = match self.lighting.take() {
            Some(mut p) if p.size == size => {
                if p.textures != textures {
                    let (resources, passes) = Plan::layout(textures);
                    p.graph.rebind_transient_passes(&resources, passes)?;
                    p.textures = textures;
                }
                p
            }
            _ => Plan::new(self, size, textures)?,
        };
        imports.push(target);
        let result = super::record_passes(|submissions| {
            let passes = plan.graph.execute(size, &imports, |pass| {
                if pass.stage == GraphStage::Compute {
                    return shading::submit(
                        &self.context,
                        &plan.pipeline,
                        pass.inputs,
                        &plan.hdr,
                        pass.output,
                        &uniforms,
                    );
                }
                let mode = [BASE_COLOR, NORMAL_MATERIAL, DEPTH][pass.index];
                let projection = camera;
                let instances = draws.iter().map(|&(i, id, surface)| {
                    let material = i.material;
                    let (id, mode) = match (mode, surface) {
                        (NORMAL_MATERIAL, Some(id)) => (id, MAPPED_MATERIAL),
                        _ => (id, mode),
                    };
                    // Modes fit into the low three bits of an exact integer float.
                    let [u, v] = material.address.map(|a| a as u8);
                    let mode = mode + f32::from((u + 3 * v) * 8);
                    let [r, g, b] = material.base_color;
                    let draw = Instance {
                        mesh: i.mesh,
                        model: i.model,
                        albedo: pass.inputs[id],
                        tint: [r, g, b, material.alpha_cutoff],
                    };
                    (draw, [mode, material.roughness, material.metallic])
                });
                self.rasterize(pass.output, key, projection, instances)
            })?;
            submissions.extend(passes);
            Ok(())
        });
        self.lighting = Some(plan);
        result
    }
}

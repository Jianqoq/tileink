//! Camera paths are integrated directly in linear radiance. Split work
//! into bounded submissions so a high sample count never becomes a single
//! watchdog-sized dispatch. Only the completed image is read back.
use super::*;
use crate::scene3d::View;
use crate::scene3d::pbr::{Atlas, Slot};
mod history;
mod live;
mod reconstruction;
use crate::scene3d::pbr::trace::ReconstructionMode as Mode;
mod world;
use crate::{
    ShaderBinding, ShaderBindingKind as B, ShaderDispatch, ShaderKernel, ShaderPass,
    ShaderResource, ShaderResourceKind as R, ShaderSources,
};
pub(in crate::native::scene3d) use live::Live;
pub use world::PathWorld;

#[derive(Clone, Copy)]
pub struct PathOptions {
    pub size: [u32; 2],
    pub view: View,
    /// Uniform incident environment radiance in linear RGB.
    pub sky: Vec3,
    pub samples: u32,
    /// Maximum number of surface vertices including the camera-visible one.
    pub bounces: u32,
    pub seed: u32,
    pub traversal: Traversal,
}
impl Default for PathOptions {
    fn default() -> Self {
        Self {
            size: [640, 360],
            view: View::default(),
            sky: Vec3::splat(0.2),
            samples: 32,
            bounces: 6,
            seed: 0,
            traversal: Traversal::Auto,
        }
    }
}
pub(super) fn append_material(
    data: &mut Vec<Word>,
    m: &Material,
    atlas: Option<&Atlas>,
    extended: bool,
) -> Result<(), NativeError> {
    data.extend(optics(m)?);
    let flags = match m.workflow {
        Workflow::Unlit => 1.,
        Workflow::SpecularGlossiness => 2.,
        Workflow::MetallicRoughness => 0.,
    };
    data.push([m.metallic, m.roughness, m.normal_scale, flags]);
    data.push(Vec3::from(m.specular_color).extend(m.specular).to_array());
    data.push([
        m.cutoff.unwrap_or(-1.),
        m.color[3],
        m.transmission,
        f32::from(extended),
    ]);
    if let Some(atlas) = atlas {
        let encoded = m.encode(atlas)?;
        for slot in [Slot::Base, Slot::Surface, Slot::Normal, Slot::Emissive] {
            let at = 16 + 4 * slot as usize;
            if !extended && encoded[at + 2][2] != 0. {
                return Err(invalid("ray texture requires TEXCOORD_0"));
            }
            data.extend_from_slice(&encoded[at..at + 3]);
        }
    } else {
        data.extend([[0.; 4]; 12]);
    }
    Ok(())
}
fn optics(m: &Material) -> Result<[Word; 3], NativeError> {
    let tint = Vec3::from_slice(&m.color);
    let f = ((m.ior - 1.) / (m.ior + 1.)).powi(2);
    let f0 = if m.workflow == Workflow::Unlit {
        Vec3::ZERO
    } else {
        let spec = Vec3::from(m.specular_color) * m.specular;
        if m.workflow == Workflow::SpecularGlossiness {
            spec
        } else {
            (spec * f).min(Vec3::ONE).lerp(tint, m.metallic)
        }
    };
    let extinction = if m.attenuation_distance.is_infinite() {
        Vec3::ZERO
    } else {
        Vec3::from(
            m.attenuation_color
                .map(|v| -v.max(1e-8).ln() / m.attenuation_distance),
        )
    };
    let rows = [
        tint.extend(m.ior).to_array(),
        f0.extend(if m.roughness == 0. {
            0.
        } else {
            m.roughness.powi(2).max(0.001)
        })
        .to_array(),
        extinction
            .extend(m.transmission * (1. - m.metallic))
            .to_array(),
    ];
    if m.ior < 1. || rows.iter().flatten().any(|x| !x.is_finite() || *x < 0.) {
        return Err(invalid("invalid dielectric or optical material"));
    }
    Ok(rows)
}

fn pipeline(
    [w, h]: [u32; 2],
    hardware: bool,
    live: bool,
    mode: Mode,
) -> Result<ShaderPipeline, crate::ShaderError> {
    let filtered = mode != Mode::Raw;
    let rr = matches!(mode, Mode::Dlss(_));
    let src = |input: &str| {
        let code=input
        .replace("/* CONFIG */", "#define INSTANCE_ROWS 23u\n#define OPTICAL_PATH 1\nstruct CameraPath{float4 lo,hi,info,sky,extent,cx,cy,cw,sea,absorption,sun,solar;};")
        .replace("/* TRANSPORT */",concat!(
            include_str!("../../../../../shaders/query.hlsli"),"\n",
            include_str!("../../../../../shaders/path_bsdf.hlsli"),"\n",
            include_str!("../../../../../shaders/path_surface.hlsli"),"\n",
            include_str!("../../../../../shaders/environment_lookup.hlsli"),"\n",
            include_str!("../../../../../shaders/wave_sampling.hlsli"),"\n",
            include_str!("../../../../../shaders/path_world.hlsli"),"\n",
            include_str!("../../../../../shaders/path_transport.hlsli")))
        .replace("/* CAMERA */", include_str!("../../../../../shaders/path_camera.hlsli"));
        let code = if filtered {
            let code = code
                .replace("sun,solar;", "sun,solar,px,py,pz,pw,forward,offset;")
                .replace(
                    "/* GUIDES */",
                    include_str!("../../../../../shaders/path_guides.hlsli"),
                )
                .replace(
                    "/* PACK */",
                    include_str!("../../../../../shaders/ray_pack.hlsli"),
                );
            let provider = if rr { "#define PATH_RR 1" } else { "" };
            format!("#define FILTER_PATH 1\n{provider}\n{code}")
        } else {
            code
        };
        let code = if live {
            code.replace("rgba32f", "rgba16f")
        } else {
            code
        };
        if hardware {
            format!("#define INLINE_RAYS 1\n{code}")
        } else {
            code
        }
    };
    let code = ShaderSources {
        hlsl: Some(src(include_str!("../../../../../shaders/path.hlsl"))),
        metal: (!filtered).then(|| src(include_str!("../../../../../shaders/path.metal"))),
    };
    let tex = R::Texture(F::Rgba32Float);
    let color = if live { F::Rgba16Float } else { F::Rgba32Float };
    let mut args = vec![
        ("cfg", B::Uniform(if filtered { 288 } else { 192 })),
        ("objects", B::ReadBuffer),
        (
            "nodes",
            if hardware {
                B::Acceleration
            } else {
                B::ReadBuffer
            },
        ),
        ("faces", B::ReadBuffer),
        if filtered {
            ("base_color", B::WriteTexture(color))
        } else {
            ("history", B::Texture)
        },
        ("results", B::WriteTexture(color)),
        ("attrs", B::ReadBuffer),
        ("atlas", B::Texture),
        ("environment_map", B::Texture),
        ("wave_map", B::Texture),
    ];
    let normal = if rr { color } else { F::Rgb10a2Unorm };
    if filtered {
        args.extend([
            ("motion", B::WriteTexture(color)),
            ("guide", B::WriteTexture(normal)),
            ("view_z", B::WriteTexture(color)),
            ("diffuse", B::WriteTexture(color)),
            ("specular", B::WriteTexture(color)),
        ]);
        if rr {
            args.push(("diff_hit", B::WriteTexture(color)));
        }
    }
    let slots = args.len();
    let kernel = ShaderKernel::new(
        code,
        "camera_paths",
        [8, 8, 1],
        args.into_iter()
            .enumerate()
            .map(|(slot, (name, kind))| ShaderBinding {
                slot: slot as u32,
                name: name.into(),
                kind,
            })
            .collect(),
    )?;
    let mut images = vec![
        R::Buffer,
        R::Buffer,
        if hardware { R::Acceleration } else { R::Buffer },
        R::Buffer,
        R::Texture(color),
        R::Texture(color),
        R::Buffer,
        R::Texture(F::Rgba8Unorm),
        tex,
        tex,
    ];
    if filtered {
        images.extend([
            R::Texture(color),
            R::Texture(normal),
            R::Texture(color),
            R::Texture(color),
            R::Texture(color),
        ]);
        if rr {
            images.push(R::Texture(color));
        }
    }
    ShaderPipeline::new(
        images
            .into_iter()
            .enumerate()
            .map(|(index, kind)| ShaderResource::External { index, kind })
            .collect(),
        vec![ShaderPass {
            kernel,
            bindings: (0..slots).map(|i| (i as u32, i)).collect(),
            dispatch: ShaderDispatch::Groups([w.div_ceil(8), h.div_ceil(8), 1]),
        }],
    )
}
impl Scene<'_> {
    /// Offline unidirectional path tracing with visible GGX sampling, explicit
    /// lights, environment MIS and smooth dielectric interfaces. Returns
    /// row-major linear HDR pixels without display conversion or denoising.
    /// # Errors
    /// Rejects invalid perspective, dimensions, light or sample budgets.
    pub fn path_trace(
        &self,
        ctx: &NativeContext,
        lights: &[Light],
        cfg: PathOptions,
    ) -> Result<Vec<Word>, NativeError> {
        self.path_trace_with_atlas(ctx, lights, cfg, None)
    }
    /// Use the same linear-packed RGBA atlas as the raster pass, with
    /// interpolated normals and base, roughness, normal and emission maps.
    /// # Errors
    /// Requires shaded meshes and a single unpacked atlas on the same device.
    pub fn path_trace_with_atlas(
        &self,
        ctx: &NativeContext,
        lights: &[Light],
        cfg: PathOptions,
        atlas: Option<&Atlas>,
    ) -> Result<Vec<Word>, NativeError> {
        self.path_trace_world(ctx, lights, cfg, atlas, PathWorld::default())
    }

    /// Trace a frozen scene. The sky and ocean are evaluated on the private
    /// GPU queue once and reused across every progressive sample batch.
    /// # Errors
    /// Fails on invalid world, path or material settings and GPU errors.
    pub fn path_trace_world(
        &self,
        ctx: &NativeContext,
        lights: &[Light],
        cfg: PathOptions,
        atlas: Option<&Atlas>,
        world: PathWorld<'_>,
    ) -> Result<Vec<Word>, NativeError> {
        let [w, h] = cfg.size;
        if w == 0
            || h == 0
            || !(1..=65536).contains(&cfg.samples)
            || !(1..=64).contains(&cfg.bounces)
            || !cfg.sky.is_finite()
            || cfg.sky.min_element() < 0.
            || lights.len() > 17
        {
            return Err(invalid("invalid camera path settings"));
        }
        let (projection, toward) = cfg.view.matrices(cfg.size)?;
        let (panorama, waves) = world.prepare(ctx, toward)?;
        let ocean = world.ocean;
        let inv = projection.inverse();
        let eye = cfg.view.camera.inverse().transform_point3(Vec3::ZERO);
        let eps = self
            .bounds()
            .map_or(1e-6, |(a, b)| (b - a).max_element() * 1e-7)
            .max(1e-7);
        let map = || ctx.create_texture_format(cfg.size, 1, false, F::Rgba32Float);
        let pair = [map()?, map()?];
        let hardware = cfg.traversal.resolve(ctx)? && !self.0.items.is_empty();
        let kernel =
            pipeline(cfg.size, hardware, false, Mode::Raw).map_err(|e| invalid(&e.to_string()))?;
        let mut meshes: Vec<_> = self.0.items.iter().map(|s| s.mesh).collect();
        meshes.sort_unstable_by_key(|m| m.1);
        meshes.dedup_by_key(|m| m.1);
        let mut batch = NativeShaderBatch::new(ctx);
        let (pool, mut geo) = Geometry::upload(ctx, &mut batch, &meshes, self, hardware, None)?;
        let data = pool.descriptors(self, lights, Transport::Optical(atlas))?;
        let (width, map, attributes) = if let Some(atlas) = atlas {
            if atlas.has_blocks()
                || !atlas.segments.is_empty()
                || !ctx.shares_device(&atlas.image.context)
                || meshes.iter().any(|mesh| mesh.2.is_none())
            {
                return Err(invalid("invalid camera path texture sources"));
            }
            let attrs = meshes
                .iter()
                .filter_map(|m| m.2.as_ref())
                .flat_map(|m| m.words.iter().copied())
                .collect::<Vec<_>>();
            (atlas.image.size[0], atlas.image.clone(), attrs)
        } else {
            (0, ctx.create_texture(1, 1)?, vec![])
        };
        let (attributes, mut attribute_id) = persistent(
            ctx,
            &mut batch,
            if attributes.is_empty() {
                &[[0.; 4]]
            } else {
                &attributes
            },
        )?;
        let offset = self.0.nodes.len() * 2;
        let mut control = [
            eye.extend(offset as f32).to_array(),
            [
                eps,
                width as f32,
                0.,
                (offset + self.0.items.len() * 23) as f32,
            ],
            [
                lights.len() as f32,
                cfg.bounces as f32,
                f32::from_bits(cfg.seed),
                cfg.view.far / cfg.view.near,
            ],
            cfg.sky.extend(f32::from(panorama.is_some())).to_array(),
            [w as f32, h as f32, 0., 0.],
            inv.x_axis.to_array(),
            inv.y_axis.to_array(),
            inv.w_axis.to_array(),
            [
                ocean.level,
                ocean.time,
                ocean.wind_speed,
                f32::from(ocean.enabled),
            ],
            Vec3::from(ocean.absorption).extend(0.).to_array(),
            toward
                .extend(f32::from(world.atmosphere.is_some()))
                .to_array(),
            world.atmosphere.map_or([0.; 4], |(a, power)| {
                a.sunlight(toward.y, power).extend(0.).to_array()
            }),
        ];
        let mut start = 0;
        let mut output = 0;
        let step = (4_194_304u32 / (w.saturating_mul(h))).clamp(1, 8);
        loop {
            let count = step.min(cfg.samples - start);
            control[4][2] = start as f32;
            control[4][3] = count as f32;
            let history = if start == 0 {
                NativeShaderResource(
                    batch
                        .batch
                        .float_table([1, 1], vec![0; 16])
                        .map_err(NativeError::Recording)?,
                )
            } else {
                batch.import_texture(&pair[1 - output])?
            };
            let out = batch.overwrite_texture(&pair[output])?;
            let mut bind = |texture: Option<&NativeTexture>| match texture {
                Some(t) => batch.import_texture(t),
                None => batch
                    .batch
                    .float_table([1, 1], vec![0; 16])
                    .map(NativeShaderResource)
                    .map_err(NativeError::Recording),
            };
            let background = bind(panorama.as_ref())?;
            let surface = bind(waves.as_ref())?;
            let args = [
                batch.buffer(bytemuck::cast_slice(&control).to_vec())?,
                batch.buffer(bytemuck::cast_slice(&data).to_vec())?,
                geo[0],
                geo[1],
                history,
                out,
                attribute_id,
                batch.import_texture(&map)?,
                background,
                surface,
            ];
            batch.record(&kernel, &args)?;
            start += count;
            if start == cfg.samples {
                batch
                    .batch
                    .readback(out.0)
                    .map_err(NativeError::Recording)?;
                let pixels = batch.submit()?.readback()?;
                return Ok(pixels[0]
                    .as_chunks::<16>()
                    .0
                    .iter()
                    .map(|pixel| bytemuck::pod_read_unaligned(pixel))
                    .collect());
            }
            batch.submit()?.wait()?;
            batch = NativeShaderBatch::new(ctx);
            geo = pool.bind(&mut batch)?;
            attribute_id = NativeShaderResource(
                batch
                    .batch
                    .import_buffer(&attributes, &[])
                    .map_err(NativeError::Recording)?,
            );
            output = 1 - output;
        }
    }
}

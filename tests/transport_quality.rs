//! One snapshot test for all procedural light paths. See `tests/transport_quality/README.md`.
#![cfg(all(
    any(feature = "dx12", feature = "vulkan"),
    any(feature = "quality-hybrid", feature = "quality-path")
))]
#[path = "support/graphics.rs"]
mod graphics;
#[path = "transport_quality/scenes.rs"]
mod scenes;

use glam::{Mat4, Vec3};
use scenes::{Case, Geometry, Kind, LodSwitch, Object, SIZE, TextureKind};
use std::{fs, io::BufWriter, path::Path, process::Command};
use tileink::{
    NativeContext, NativeTexture,
    scene3d::{
        AddressMode, LodChain, Mesh, Msaa, Renderer3D, SuperResolution, Vertex, View, deform,
        hybrid, pbr,
        sampling::{
            SamplingDevice,
            scene::{Daylight, GpuEnvironment, Light, LightKind, RayFilter, RayModel},
        },
    },
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
// Keep the optical walk comparable to the path and Cycles renders
// even when a single layer contains many internal reflections.
const BOUNCES: u32 = 6;
const API: &str = if cfg!(feature = "dx12") {
    "dx12"
} else {
    "vulkan"
};

impl scenes::Lamp {
    fn light(&self) -> Light {
        let kind = match self.kind {
            "point" => LightKind::Point {
                position: self.vector,
            },
            "sun" => LightKind::Directional {
                direction: Vec3::from(self.vector).normalize().to_array(),
            },
            "spot" => LightKind::Spot {
                position: self.vector,
                direction: self.axis.unwrap_or([0., -1., 0.]),
                inner_angle: 0.16,
                outer_angle: 0.24,
            },
            _ => unreachable!(),
        };
        Light::new(kind, self.rgb)
    }
}

impl Object {
    fn vertices(&self, geometry: &Geometry) -> Vec<Vertex> {
        geometry
            .vertices
            .iter()
            .enumerate()
            .map(|(i, &[x, y, z, u, v, w])| Vertex {
                position: [x, y, z],
                normal: [u, v, w],
                uv: if matches!(self.kind, Kind::Mask) || self.map.is_some() {
                    geometry.texcoords[i]
                } else {
                    [0.; 2]
                },
            })
            .collect()
    }

    fn mesh(&self, ctx: &NativeContext, geometry: &Geometry, raster_surface: bool) -> Result<Mesh> {
        let vertices = self.vertices(geometry);
        let indices = &geometry.indices;
        if raster_surface || self.tangent.is_some() {
            let attributes = vec![
                pbr::Attributes {
                    tangent: self.tangent.unwrap_or_default(),
                    ..Default::default()
                };
                vertices.len()
            ];
            Ok(Mesh::with_attributes(ctx, &vertices, indices, &attributes)?)
        } else {
            Ok(Mesh::new(ctx, &vertices, indices)?)
        }
    }

    fn poses(&self, ctx: &NativeContext) -> Result<Option<Vec<deform::Stream>>> {
        let Some(skin) = &self.skin else {
            return Ok(None);
        };
        let vertices = self.vertices(&self.geometry);
        let skinning = skin
            .joint_weights
            .iter()
            .map(|&w| deform::Influence {
                joints: [0, 1, 0, 0],
                weights: [1. - w, w, 0., 0.],
            })
            .collect::<Vec<_>>();
        let attrs = vec![pbr::Attributes::default(); vertices.len()];
        let (deformer, fence) = deform::Deformer::upload(ctx, &vertices, &attrs, &skinning, &[])?;
        fence.wait()?;
        let pivot = Vec3::from(skin.pivot);
        let mut poses = Vec::with_capacity(7);
        for frame in 0..=6_u16 {
            let stream = deformer.stream()?;
            let joint = Mat4::from_translation(pivot)
                * Mat4::from_rotation_z(skin.angle * f32::from(frame) / 6.)
                * Mat4::from_translation(-pivot);
            let pose = deform::Pose {
                joints: vec![Mat4::IDENTITY, joint],
                inverse_mesh: Mat4::IDENTITY,
                inverse_bind: vec![Mat4::IDENTITY; 2],
                weights: Vec::new(),
            };
            deformer.evaluate(&pose, &stream)?.wait()?;
            poses.push(stream);
        }
        Ok(Some(poses))
    }

    fn material(&self, mask_image: usize) -> pbr::Material {
        let [r, g, b] = self.rgb;
        let mut mat = pbr::Material {
            color: [r, g, b, 1.],
            metallic: 0.,
            roughness: self.rough,
            dispersion: self.dispersion,
            double_sided: true,
            ..Default::default()
        };
        match self.kind {
            Kind::Emit => {
                mat.emissive_strength = r.max(g).max(b).max(1.);
                mat.emissive = self.rgb.map(|v| v / mat.emissive_strength);
                mat.color = [0., 0., 0., 1.];
                mat.specular = 0.;
            }
            Kind::Matte => mat.specular = 0.,
            Kind::Dielectric => {}
            Kind::Leaf => {
                mat.specular = 0.;
                mat.diffuse_transmission = 0.45;
                // The two Cycles lobes have the same color. The native
                // transmission tint multiplies the base, so keep it white.
            }
            Kind::Mask => {
                mat.specular = 0.;
                mat.cutoff = Some(0.5);
                mat.maps[pbr::Slot::Base as usize] =
                    Some(linear_map(mask_image, AddressMode::Repeat));
            }
            Kind::Metal => mat.metallic = 1.,
            Kind::Sheet => mat.transmission = 1.,
            Kind::OpenGlass => {
                mat.transmission = 1.;
                mat.thickness = 1.;
                mat.open_interface = true;
            }
            Kind::Solid | Kind::Water | Kind::Mist | Kind::Absorb => {
                mat.transmission = 1.;
                mat.thickness = 1.;
                // Match bake_transport.py's Glass closure. The Abbe prism
                // uses Principled, and a scattering boundary has no glass.
                if !matches!(self.kind, Kind::Mist) && self.abbe.is_none() {
                    mat.workflow = pbr::Workflow::GlassBsdf;
                }
                if matches!(self.kind, Kind::Water) {
                    mat.ior = 1.333;
                }
                mat.abbe_number = self.abbe;
                if matches!(self.kind, Kind::Mist) {
                    mat.ior = 1.;
                    // Cycles Volume Scatter alone has sigma_s = sigma_t =
                    // density * color (D83). The native color is an albedo.
                    mat.scatter_color = [1.; 3];
                    mat.scatter_distance = 5.5 / 0.92;
                }
                if matches!(self.kind, Kind::Absorb) {
                    mat.ior = 1.;
                    mat.attenuation_color = [0.18, 0.65, 0.88];
                    mat.attenuation_distance = 1.;
                }
            }
        }
        if let Some(map) = self.map {
            let slot = match map.kind {
                TextureKind::Base => pbr::Slot::Base,
                TextureKind::Emissive => pbr::Slot::Emissive,
                TextureKind::Normal => pbr::Slot::Normal,
            };
            let mut sample = linear_map(map.image, AddressMode::Clamp);
            if matches!(map.kind, TextureKind::Base) {
                sample.nearest = true;
                sample.minification = pbr::Minification::Nearest;
            }
            mat.maps[slot as usize] = Some(sample);
        }
        mat
    }
}

fn linear_map(image: usize, address: AddressMode) -> pbr::Map {
    pbr::Map {
        image,
        uv: 0,
        offset: [0.; 2],
        scale: [1.; 2],
        rotation: 0.,
        address: [address; 2],
        nearest: false,
        minification: pbr::Minification::Linear,
    }
}

impl Case {
    // Keep history through a six-frame pan. Capture the arrival frame,
    // before any stationary settling. Cuts explicitly discard history.
    fn views(&self) -> impl Iterator<Item = (bool, View, f32)> {
        let steps = if self.capture_step.is_some() || (self.shift != 0. && !self.cut) {
            6_u16
        } else {
            1
        };
        let arrival = 29 + self.capture_step.unwrap_or(steps);
        (0..=arrival).map(move |frame| {
            let t = f32::from(frame.saturating_sub(29)) / f32::from(steps);
            let eye = Vec3::from(self.eye) + t * Vec3::new(self.shift, 0., self.travel);
            (
                self.cut && frame == arrival,
                View {
                    camera: Mat4::from_rotation_x(-self.pitch)
                        * Mat4::from_rotation_y(-self.yaw)
                        * Mat4::from_translation(-eye),
                    vertical_fov: self.fov,
                    near: if self.travel == 0. { 0.1 } else { 0.02 },
                    ..View::default()
                },
                t,
            )
        })
    }
}

impl LodSwitch {
    fn label(&self, frame: usize) -> Option<&'static str> {
        match self.frame.abs_diff(frame) {
            0 => Some("switch"),
            1 if frame < self.frame => Some("before"),
            1 => Some("after"),
            _ => None,
        }
    }
}

// Apply exactly the same display transform to both engines' linear RGB.
// Shared exposure, per-channel Reinhard compression, then sRGB (credit D62).
fn write_png(path: &Path, pixels: impl Iterator<Item = f32>) -> Result<()> {
    let bytes = pixels
        .map(|value| {
            let x = value.max(0.);
            let x = x / (1. + x);
            let display = if x <= 0.003_130_8 {
                12.92 * x
            } else {
                1.055 * x.powf(1. / 2.4) - 0.055
            };
            (255. * display).round() as u8
        })
        .collect::<Vec<_>>();
    let mut encoder = png::Encoder::new(BufWriter::new(fs::File::create(path)?), SIZE[0], SIZE[1]);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&bytes)?;
    writer.finish()?;
    Ok(())
}

fn bake_missing(blender: &std::ffi::OsStr, cases: &[Case], folder: &Path) -> Result<()> {
    let mut missing = Vec::new();
    for case in cases {
        if !has_reference(&folder.join(case.name).join("cycles.png"))? {
            missing.push(case);
        }
    }
    if missing.is_empty() {
        return Ok(());
    }
    // Blender treats braces and hashes in some OS temp paths as frame templates.
    let scratch = Path::new(env!("CARGO_MANIFEST_DIR")).join("artifact");
    fs::create_dir_all(&scratch)?;
    let temp = tempfile::tempdir_in(scratch)?;
    let input = temp.path().join("scenes.json");
    fs::write(&input, serde_json::to_vec(&(SIZE, &missing))?)?;
    let status = Command::new(blender)
        .args([
            "-b",
            "--factory-startup",
            "--disable-autoexec",
            "--python-exit-code",
            "1",
            "-P",
            "scripts/blender/bake_transport.py",
            "--",
        ])
        .arg(&input)
        .status()?;
    if !status.success() {
        return Err(format!("Cycles failed: {status}").into());
    }
    for case in missing {
        let dir = folder.join(case.name);
        fs::create_dir_all(&dir)?;
        let rgb = fs::read(temp.path().join(format!("{}.rgb", case.name)))?;
        let png = tempfile::NamedTempFile::new_in(&dir)?;
        write_png(
            png.path(),
            rgb.as_chunks::<4>()
                .0
                .iter()
                .copied()
                .map(f32::from_le_bytes),
        )?;
        png.persist_noclobber(dir.join("cycles.png"))?;
    }
    Ok(())
}

fn case_atlas(
    ctx: &NativeContext,
    case: &Case,
    masked: bool,
    compressed: bool,
) -> Result<pbr::Atlas> {
    if cfg!(feature = "quality-hybrid")
        && let Some(path) = case.point_path
    {
        // Use one shared point atlas as a host would. Untextured fixtures
        // use a single white texel so their reference material is unchanged.
        let (size, rgba) = match case.textures.as_slice() {
            [] => ([1, 1], vec![255; 4]),
            [texture] => (texture.size, bytemuck::cast_slice(&texture.rgba).to_vec()),
            _ => return Err("Point path fixtures support one atlas".into()),
        };
        let image = ctx.create_texture(size[0], size[1])?;
        image.upload_rgba8(rgba)?.wait()?;
        let mut atlas = pbr::Atlas::from_gpu_layers(&image, 1)?;
        atlas.set_point_path_base_program(pbr::PointPathShader {
            emission: None,
            path,
        })?;
        return Ok(atlas);
    }
    let mut images = case
        .textures
        .iter()
        .map(|texture| pbr::AtlasImage::Rgba {
            size: texture.size,
            base: bytemuck::cast_slice(&texture.rgba),
            mips: &[],
        })
        .collect::<Vec<_>>();
    let (levels, rgba);
    if masked && compressed {
        let mut blocks = Vec::new();
        for y in 0..32 {
            for x in 0..32 {
                // BC7 mode 6, two equal endpoints and index zero.
                let white = (1_u128 << 49) - 128 + 64;
                let alpha = if scenes::mask_alpha(x, y) { 127 } else { 0 };
                blocks.extend_from_slice(&(white | (alpha << 49) | (alpha << 56)).to_le_bytes());
            }
        }
        levels = [blocks];
        images.push(pbr::AtlasImage::Blocks {
            size: [128, 128],
            format: pbr::BlockFormat::Bc7,
            levels: &levels,
        });
    } else if masked {
        let mut pixels = Vec::new();
        for y in 0..128 {
            for x in 0..128 {
                let alpha = if scenes::mask_alpha(x / 4, y / 4) {
                    255
                } else {
                    0
                };
                pixels.extend([254, 254, 254, alpha]);
            }
        }
        rgba = pixels;
        images.push(pbr::AtlasImage::Rgba {
            size: [128, 128],
            base: &rgba,
            mips: &[],
        });
    }
    let (atlas, fence) = pbr::Atlas::upload_images(ctx, &images)?;
    fence.wait()?;
    Ok(atlas)
}

fn capture(
    ctx: &NativeContext,
    dev: &SamplingDevice,
    case: &Case,
    folder: &Path,
    still: Option<(&Path, std::num::NonZeroU16)>,
) -> Result<()> {
    let dir = folder.join(case.name);
    fs::create_dir_all(&dir)?;
    let masked = case.objects.iter().any(|o| matches!(o.kind, Kind::Mask));
    let bc7 = pbr::BlockFormat::Bc7.supported(ctx);
    let atlas = case_atlas(ctx, case, masked, bc7)?;
    let meshes = case
        .objects
        .iter()
        .map(|object| {
            if object.coarse.is_some() {
                // Exercise the renderer's continuous hierarchy on the Path entry point.
                Ok(Mesh::with_continuous_lod(
                    ctx,
                    &object.vertices(&object.geometry),
                    &object.geometry.indices,
                    None,
                )?)
            } else {
                object.mesh(ctx, &object.geometry, case.scenery.is_some())
            }
        })
        .collect::<Result<Vec<_>>>()?;
    let coarse = case
        .objects
        .iter()
        .map(|object| {
            object
                .coarse
                .as_ref()
                .map(|geometry| object.mesh(ctx, geometry, false))
                .transpose()
        })
        .collect::<Result<Vec<_>>>()?;
    let poses = case
        .objects
        .iter()
        .map(|o| o.poses(ctx))
        .collect::<Result<Vec<_>>>()?;
    let chains = meshes
        .iter()
        .zip(&poses)
        .map(|(mesh, streams)| {
            if let Some(streams) = streams {
                streams
                    .iter()
                    .enumerate()
                    .map(|(i, stream)| {
                        Ok(LodChain::new(mesh)
                            .with_stream(stream, i.checked_sub(1).map(|p| &streams[p]))?)
                    })
                    .collect::<Result<Vec<_>>>()
            } else {
                Ok(vec![LodChain::new(mesh)])
            }
        })
        .collect::<Result<Vec<_>>>()?;
    let hybrid_coarse = coarse
        .iter()
        .map(|level| level.as_ref().map(LodChain::new))
        .collect::<Vec<_>>();
    let stream_frame = case.views().count() - 1;
    let instances = |t: f32, coarse_geometry: bool, frame: usize| {
        let count = chains.len() - usize::from(case.stream_last && frame < stream_frame);
        chains
            .iter()
            .take(count)
            .enumerate()
            .map(|(i, levels)| pbr::Instance {
                geometry: if let (true, Some(coarse)) = (coarse_geometry, &hybrid_coarse[i]) {
                    coarse
                } else {
                    &levels[((6. * t).round() as usize).min(levels.len() - 1)]
                },
                motion_id: i as u64 + 1,
                material: i,
                model: Mat4::from_translation(Vec3::from(case.objects[i].motion) * t),
            })
            .collect::<Vec<_>>()
    };
    let items = instances(0., false, 0);
    let materials = case
        .objects
        .iter()
        .map(|object| {
            let mut surface = object.material(case.textures.len());
            if cfg!(feature = "quality-hybrid") && case.point_path.is_some() {
                surface.maps[pbr::Slot::Base as usize] = Some(pbr::Map {
                    nearest: true,
                    minification: pbr::Minification::Nearest,
                    ..linear_map(0, AddressMode::Clamp)
                });
            }
            surface
        })
        .collect::<Vec<_>>();
    let lights = case
        .lights
        .iter()
        .map(scenes::Lamp::light)
        .collect::<Vec<_>>();
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &materials,
        instances: &items,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 4,
    };
    let target = ctx.create_texture(SIZE[0], SIZE[1])?;
    if let Some(scenery) = case.scenery
        && let Some(direction) = scenery.backdrop
    {
        let mut renderer = Renderer3D::new(ctx);
        let view = case.views().last().ok_or("Missing atmosphere view")?.1;
        scene
            .render(
                &mut renderer,
                &target,
                SIZE,
                view,
                pbr::Scenery {
                    atmosphere: Some(pbr::Atmosphere {
                        haze: scenery.aerosols,
                        ..Default::default()
                    }),
                    sky_direction: Vec3::from(direction).normalize(),
                    ..Default::default()
                },
            )?
            .wait()?;
        target
            .readback()?
            .readback()?
            .save(dir.join(format!("{API}.atmosphere.png")))?;
    }
    let environment = if let Some(sky) = case.scenery {
        let env = Daylight {
            toward_sun: Vec3::from(sky.sun).normalize(),
            aerosols: sky.aerosols,
            ..Default::default()
        }
        .bake(dev)?;
        Some(if sky.z_up {
            env.rotated(glam::Quat::from_rotation_x(std::f32::consts::FRAC_PI_2).to_array())?
        } else {
            env
        })
    } else {
        case.hdr
            .as_ref()
            .map(|sky| GpuEnvironment::from_latlong(dev, sky.size, &sky.pixels(case.sky)))
            .transpose()?
    };
    let geometry_error = |frame| {
        case.lod_switch
            .as_ref()
            .filter(|change| frame >= change.frame)
            .map_or(0., |change| change.tolerance)
    };
    let lod_label = |frame| {
        case.lod_switch
            .as_ref()
            .and_then(|change| change.label(frame))
    };
    let save_image = |path: &Path, texture: &NativeTexture| -> Result<()> {
        let pixels = dev.read_f32(texture)?;
        write_png(path, pixels.iter().flat_map(|p| p[..3].iter().copied()))
    };
    let save = |name: &str, texture: &NativeTexture| {
        save_image(&dir.join(format!("{API}.{name}.png")), texture)
    };
    if cfg!(feature = "quality-hybrid") {
        let mut renderer = hybrid::Renderer::new(ctx);
        renderer.set_environment(environment.clone())?;
        let raw = std::env::var_os("TILEINK_QUALITY_HYBRID_RAW").is_some();
        let denoiser = if raw {
            hybrid::Denoiser::Off
        } else {
            hybrid::Denoiser::Nrd
        };
        let mut cfg = hybrid::Settings {
            intersection: hybrid::Intersection::Hardware,
            environment: case.sky,
            shadows: denoiser,
            specular: denoiser,
            diffuse: denoiser,
            anti_aliasing: if raw {
                hybrid::AntiAliasing::Off
            } else {
                hybrid::AntiAliasing::SuperResolution(SuperResolution::Dlaa)
            },
            ..Default::default()
        };
        let gi = std::env::var("TILEINK_QUALITY_GI").unwrap_or_else(|_| "orca-sharc".into());
        let output = match gi.as_str() {
            "off" => "hybrid-direct",
            "restir-gi" => {
                cfg.restir_gi = Some(hybrid::RestirGi::default());
                "hybrid-restir-gi"
            }
            "orca-sharc" => {
                cfg.orca_sharc = Some(hybrid::OrcaSharc::default());
                "hybrid-orca-sharc"
            }
            "nrc" => {
                cfg.nrc = Some(hybrid::NrcGi::default());
                "hybrid-nrc"
            }
            _ => return Err(format!("Unknown snapshot GI mode {gi:?}").into()),
        };
        let output = if raw {
            format!("{output}-raw")
        } else {
            output.to_owned()
        };
        if let Some(r) = &mut cfg.reflections {
            r.max_optical_bounces = std::num::NonZeroU32::new(BOUNCES);
        }
        cfg.filters.nrd.common.frame_time_ms = 16.;
        for (index, (cut, view, t)) in case.views().enumerate() {
            cfg.generation = u64::from(cut);
            let frame = pbr::Scene {
                // The Hybrid API consumes the caller's selected draw list.
                instances: &instances(t, geometry_error(index) > 0., index),
                ..scene
            };
            renderer
                .render(&frame, &target, view, cfg, &lights)?
                .wait()?;
            if let Some(stage) = lod_label(index) {
                save(
                    &format!("{output}-{stage}"),
                    renderer.linear().ok_or("No hybrid output")?,
                )?;
            }
        }
        let active = renderer.report().ok_or("No hybrid frame")?;
        if [active.restir_gi, active.orca_sharc, active.nrc]
            != [
                cfg.restir_gi.is_some(),
                cfg.orca_sharc.is_some(),
                cfg.nrc.is_some(),
            ]
        {
            return Err(format!("Requested GI did not initialize: {active:?}").into());
        }
        if masked {
            eprintln!(
                "{API} {} mapped triangles={} supported={}",
                case.name, active.opacity_mapped_triangles, active.opacity_micromaps_supported
            );
        }
        let has_mesh_light = case.objects.iter().any(|o| matches!(o.kind, Kind::Emit));
        if active.anti_aliasing != cfg.anti_aliasing
            || active.specular != denoiser
            || ((has_mesh_light || raw) && active.diffuse != denoiser)
            || (raw && active.shadows != denoiser)
        {
            return Err(
                format!("Requested denoising or antialiasing not active: {active:?}").into(),
            );
        }
        if case.lod_switch.is_none() {
            save(&output, renderer.linear().ok_or("No hybrid output")?)?;
        }
        if let Some((root, count)) = still {
            let dir = root.join(case.name).join(format!("{API}.{output}"));
            fs::create_dir_all(&dir)?;
            let (index, (_, view, t)) = case
                .views()
                .enumerate()
                .last()
                .ok_or("No still capture view")?;
            let frame = pbr::Scene {
                instances: &instances(t, geometry_error(index) > 0., index),
                ..scene
            };
            for image in 0..count.get() {
                renderer
                    .render(&frame, &target, view, cfg, &lights)?
                    .wait()?;
                save_image(
                    &dir.join(format!("{image:04}.png")),
                    renderer.linear().ok_or("No hybrid output")?,
                )?;
            }
            eprintln!(
                "Captured {} fixed-camera frames at {}",
                count,
                dir.display()
            );
        }
        if masked && bc7 {
            let fallback = case_atlas(ctx, case, true, false)?;
            let scene = pbr::Scene {
                atlas: &fallback,
                ..scene
            };
            let mut renderer = hybrid::Renderer::new(ctx);
            for (index, (_, view, t)) in case.views().enumerate() {
                let frame = pbr::Scene {
                    instances: &instances(t, false, index),
                    ..scene
                };
                renderer
                    .render(&frame, &target, view, cfg, &lights)?
                    .wait()?;
            }
            save(
                &format!("{output}-alpha"),
                renderer.linear().ok_or("No alpha-cutout output")?,
            )?;
        }
    }
    if cfg!(feature = "quality-path") {
        for samples in [1, 4] {
            let mut renderer = Renderer3D::new(ctx);
            renderer.set_ray_environment(environment.clone())?;
            let cfg = pbr::RaySettings {
                filter: Some(RayFilter::Rtxpt(RayModel::F)),
                environment: case.sky,
                samples,
                bounces: BOUNCES,
                path_roulette: true,
                caustics: case.caustics,
                ..Default::default()
            };
            for (index, (cut, view, t)) in case.views().enumerate() {
                if cut {
                    renderer.reset_history();
                }
                let stats = pbr::Scene {
                    instances: &instances(t, false, index),
                    max_error_pixels: geometry_error(index),
                    ..scene
                }
                .render_rays(&mut renderer, &target, SIZE, view, cfg, &lights)?
                .wait()?;
                if let Some(stage) = lod_label(index) {
                    eprintln!(
                        "{API} {} {stage} path-{samples}: {} triangles",
                        case.name, stats.triangles
                    );
                    save(
                        &format!("path-{samples}-{stage}"),
                        renderer.ray_output().ok_or("No RR F output")?,
                    )?;
                }
            }
            if case.lod_switch.is_none() {
                save(
                    &format!("path-{samples}"),
                    renderer.ray_output().ok_or("No RR F output")?,
                )?;
            }
        }
    }
    Ok(())
}

fn has_reference(path: &Path) -> Result<bool> {
    let mut header = [0; 24];
    match fs::File::open(path) {
        Ok(mut file) => std::io::Read::read_exact(&mut file, &mut header)?,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(err) => return Err(err.into()),
    }
    if header[..8] != *b"\x89PNG\r\n\x1a\n"
        || header[16..20] != SIZE[0].to_be_bytes()
        || header[20..24] != SIZE[1].to_be_bytes()
    {
        return Err(format!("Invalid reference PNG: {}", path.display()).into());
    }
    Ok(true)
}

#[test]
fn render_snapshots() -> Result<()> {
    let group = std::env::var("TILEINK_QUALITY_GROUP").unwrap_or_else(|_| "all".into());
    let mut cases = scenes::list(&group);
    if cases.is_empty() {
        let names = scenes::GROUPS.map(|(name, _)| name).join(", ");
        return Err(format!("Unknown snapshot group {group:?}. Use all or {names}.").into());
    }
    if let Ok(selection) = std::env::var("TILEINK_QUALITY_CASES") {
        let names = selection.split(',').map(str::trim).collect::<Vec<_>>();
        cases.retain(|scene| names.contains(&scene.name));
        if cases.len() != names.len() {
            return Err(format!("Unknown or repeated scene in group {group:?}").into());
        }
    }
    eprintln!("Snapshot group {group}, {} scenes", cases.len());
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"));
    let folder = repo.join("tests/transport_quality");
    if let Some(blender) = std::env::var_os("TILEINK_BAKE_CYCLES") {
        return bake_missing(&blender, &cases, &folder);
    }
    let scratch = repo.join("artifact");
    fs::create_dir_all(&scratch)?;
    let temp = tempfile::tempdir_in(&scratch)?;
    let still = std::env::var("TILEINK_QUALITY_STILL_FRAMES")
        .ok()
        .map(|count| count.parse::<std::num::NonZeroU16>())
        .transpose()?
        .map(|count| {
            tempfile::Builder::new()
                .prefix("transport-still-")
                .tempdir_in(&scratch)
                .map(|dir| (dir.keep(), count))
        })
        .transpose()?;
    let ctx = graphics::context()?;
    let device = SamplingDevice::new(&ctx);
    for scene in &cases {
        eprintln!("{API} {}", scene.name);
        capture(
            &ctx,
            &device,
            scene,
            temp.path(),
            still.as_ref().map(|(dir, count)| (dir.as_path(), *count)),
        )?;
    }
    // Replace complete PNGs after every selected scene has rendered successfully (D64).
    for scene in &cases {
        let destination = folder.join(scene.name);
        fs::create_dir_all(&destination)?;
        for file in fs::read_dir(temp.path().join(scene.name))? {
            let file = file?;
            fs::rename(file.path(), destination.join(file.file_name()))?;
        }
    }
    Ok(())
}

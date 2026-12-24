use glam::{Mat4, Vec3};
use serde::Deserialize;
use std::{env, fs, path::PathBuf};
use tileink::scene3d::{
    LodChain, Mesh, Msaa, pbr,
    sampling::{SamplingDevice, scene::*},
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
#[path = "assets.rs"]
mod assets;
#[path = "bench.rs"]
mod bench;
#[path = "live.rs"]
mod live;
use assets::{Panorama, Surface, create_mesh, decode_vertices};
#[derive(Deserialize)]
struct Camera {
    #[serde(default)]
    key_light: Option<f32>,
    #[serde(default)]
    environment_yaw: f32,
    eye: [f32; 3],
    target: [f32; 3],
}
impl Camera {
    fn world(&self, env: &GpuEnvironment) -> Result<GpuEnvironment> {
        assets::environment(self.environment_yaw, env)
    }
}
#[derive(Deserialize)]
struct Export {
    width: u32,
    height: u32,
    lens: f32,
    sensor: f32,
    seed: u32,
    bounces: u32,
    meshes: Vec<Surface>,
    #[serde(default)]
    textures: Vec<[u32; 2]>,
    cameras: Vec<Camera>,
    sky: [f32; 3],
    environment: Option<Panorama>,
}

#[path = "blender.rs"]
mod blender;

fn upload_mesh(ctx: &tileink::NativeContext, part: &[u8]) -> Result<Mesh> {
    let vertices = decode_vertices(part)?;
    create_mesh(ctx, &vertices)
}
pub fn run() -> Result<()> {
    let mut args = env::args_os().skip(1);
    let dir = PathBuf::from(args.next().ok_or("expected export folder")?);
    if dir.as_os_str() == "--blender" {
        return serve(&PathBuf::from(
            args.next().ok_or("expected exchange directory")?,
        ));
    }
    let arg = args.next().ok_or("expected sample count or bench")?;
    let benchmark = arg == "bench" || arg == "live";
    let samples = if benchmark {
        1
    } else {
        arg.to_str().ok_or("invalid SPP")?.parse()?
    };
    let export: Export = serde_json::from_slice(&fs::read(dir.join("scene.json"))?)?;
    let bytes = fs::read(dir.join("triangles.bin"))?;
    let mut stream = bytes.as_slice();
    let mut ctx = super::graphics::context()?;
    if benchmark {
        ctx.set_gpu_timing(true)?;
    }
    let initial = ctx.memory_usage().map(|m| m.used_bytes);
    let device = SamplingDevice::new(&ctx);
    // Materials share image indices across mesh groups and closed shells.
    let extents = &export.textures;
    if export
        .meshes
        .iter()
        .flat_map(|m| m.texture.into_iter().chain(m.emission_texture))
        .any(|id| id >= extents.len())
    {
        return Err("material references a missing color image".into());
    }
    let texels = (0..extents.len())
        .map(|id| fs::read(dir.join(format!("base-{id}.rgba"))))
        .collect::<std::io::Result<Vec<_>>>()?;
    let images = extents
        .iter()
        .copied()
        .zip(texels.iter().map(Vec::as_slice));
    let (atlas, job) = pbr::Atlas::upload(&ctx, images)?;
    job.wait()?;
    let mut meshes = Vec::new();
    let mut sources = Vec::new();
    for (row, item) in export.meshes.iter().enumerate() {
        if item.count == 0 || !item.count.is_multiple_of(3) || item.count > stream.len() / 32 {
            return Err("invalid vertex count".into());
        }
        let (part, tail) = stream.split_at(item.count * 32);
        stream = tail;
        meshes.push(upload_mesh(&ctx, part)?);
        if item.emission != [0.; 3] && item.emission_texture.is_none() {
            sources.push(MeshLight {
                instance: row as u64 + 1,
                emission: item.emission,
                two_sided: true,
            });
        }
    }
    if !stream.is_empty() {
        return Err("trailing mesh data".into());
    }
    let chains: Vec<_> = meshes.iter().map(LodChain::new).collect();
    let instances: Vec<_> = chains
        .iter()
        .enumerate()
        .map(|(i, geometry)| pbr::Instance {
            geometry,
            model: Mat4::IDENTITY,
            material: i,
            motion_id: i as u64 + 1,
        })
        .collect();
    let materials: Vec<_> = export.meshes.iter().map(Surface::material).collect();
    let scene = pbr::Scene {
        instances: &instances,
        materials: &materials,
        atlas: &atlas,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let world = export
        .environment
        .as_ref()
        .map(|e| e.upload(&device, &dir))
        .transpose()?;
    if arg == "live" {
        let root = PathBuf::from(args.next().ok_or("expected results folder")?);
        return live::run(&ctx, &scene, &export, world.as_ref(), initial, &root);
    }
    let mut cache = QueryCache::new(&device);
    let view = scene.queries(&mut cache, |_| QueryFlags::default())?;
    let mut hits = GpuVisibility::new(&device, [export.width, export.height])?;
    hits.request_materials(&atlas, &materials, MaterialOutput::Core, None)?;
    let mut lamps = GpuLights::new(&device, &[])?;
    lamps.set_mesh_lights(&sources)?;
    if world.is_none() {
        lamps.set_environment(Some(GpuEnvironment::from_latlong(
            &device,
            [1, 1],
            &[export.sky],
        )?))?;
    }
    let aspect = export.width as f32 / export.height as f32;
    let fov = 2. * (export.sensor / (2. * export.lens * aspect)).atan();
    let projection = glam::camera::rh::proj::directx::perspective(fov, aspect, 0.01, 10.);
    let backend = if cfg!(feature = "dx12") {
        "dx12"
    } else {
        "vulkan"
    };
    if benchmark {
        let root = PathBuf::from(args.next().ok_or("expected results folder")?);
        return bench::Scene {
            ctx: &ctx,
            device: &device,
            view,
            hits: &mut hits,
            lamps: &mut lamps,
            world: world.as_ref(),
            sources,
            key_light: 1.,
            export: &export,
            projection,
            backend,
            initial,
        }
        .run(&root);
    }
    let mut pt = GpuReferenceTracer::new(&hits)?;
    pt.schedule = bench::schedule()?;
    for (i, key) in export.cameras.iter().enumerate() {
        if let Some(env) = &world {
            lamps.set_environment(Some(key.world(env)?))?;
        }
        let vp = projection
            * glam::camera::rh::view::look_at_mat4(key.eye.into(), key.target.into(), Vec3::Z);
        hits.run(
            view,
            PrimaryCamera {
                view_projection: vp,
                ..Default::default()
            },
        )?
        .wait()?;
        pt.render(
            view,
            &hits,
            &lamps,
            ReferenceSettings {
                samples,
                max_bounces: export.bounces,
                seed: export.seed,
                ..Default::default()
            },
        )?
        .wait()?;
        let rgba = device.read_f32(pt.output().ok_or("unpublished frame")?)?;
        let invalid = rgba
            .iter()
            .filter(|p| p[3] != 1. || !p.iter().all(|v| v.is_finite()))
            .count();
        if invalid != 0 {
            return Err(format!("{invalid} pixels have incomplete samples").into());
        }
        let rgb: Vec<_> = rgba
            .iter()
            .flat_map(|p| p[..3].iter().flat_map(|x| x.to_le_bytes()))
            .collect();
        fs::write(dir.join(format!("{backend}-{samples}-{i}.rgb")), rgb)?;
        println!(
            "{backend}: frame {i}, {samples} spp, {:?}",
            pt.active_schedule().ok_or("missing schedule")?
        );
    }
    Ok(())
}

fn serve(dir: &std::path::Path) -> Result<()> {
    use blender::{Output, Session};
    use std::io::{self, BufRead, Write};
    let mut ctx = super::graphics::context()?;
    let profile = std::env::var_os("TILEINK_BLENDER_PROFILE").is_some();
    ctx.set_gpu_timing(profile)?;
    let mut session = Session::new(&ctx);
    for line in io::stdin().lock().lines() {
        let request = line?;
        let result = serde_json::from_str(&request)
            .map_err(Into::into)
            .and_then(|mut f| {
                session.draw(
                    &ctx,
                    dir,
                    &mut f,
                    Output {
                        profile,
                        viewport: false,
                    },
                )
            });
        let reply = match result {
            Ok(info) => info,
            Err(e) => {
                session = Session::new(&ctx);
                serde_json::json!({"error":e.to_string()})
            }
        };
        println!("TILEINK {reply}");
        io::stdout().flush()?;
    }
    Ok(())
}

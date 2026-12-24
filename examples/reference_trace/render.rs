use glam::{Mat4, Vec3};
use serde::Deserialize;
use std::{env, fs, path::PathBuf};
use tileink::scene3d::{
    LodChain, Mesh, Msaa, Vertex, pbr,
    sampling::{SamplingDevice, scene::*},
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
#[path = "bench.rs"]
mod bench;
#[path = "live.rs"]
mod live;
#[derive(Deserialize)]
struct Surface {
    #[serde(default)]
    rtxpt: pbr::RtxptGuides,
    #[serde(default)]
    name: String,
    count: usize,
    color: [f32; 3],
    rough: f32,
    metal: f32,
    spec: f32,
    glass: bool,
    transmission: Option<f32>,
    thickness: Option<f32>,
    #[serde(default)]
    open_interface: bool,
    alpha: Option<f32>,
    ior: Option<f32>,
    texture: Option<usize>,
    // Surface (G roughness, B metal), transmission (R), tangent normal.
    #[serde(default)]
    data_maps: [Option<usize>; 3],
    normal_scale: Option<f32>,
    #[serde(default)]
    coat: f32,
    #[serde(default)]
    coat_roughness: f32,
    #[serde(default)]
    sheen: [f32; 3],
    #[serde(default)]
    sheen_roughness: f32,
    #[serde(default)]
    anisotropy: f32,
    attenuation: Option<[f32; 3]>,
    distance: Option<f32>,
    #[serde(default)]
    emission: [f32; 3],
}
#[derive(Deserialize)]
struct Camera {
    #[serde(default)]
    key_light: Option<f32>,
    #[serde(default)]
    environment_yaw: f32,
    eye: [f32; 3],
    target: [f32; 3],
}
#[derive(Deserialize)]
struct Panorama {
    size: [u32; 2],
}

impl Camera {
    fn world(&self, env: &GpuEnvironment) -> Result<GpuEnvironment> {
        use glam::Quat;
        // Blender Z-up, u = 1/2 - atan2(y, x) / tau. Native +Y is north
        // and u = 0 points along local +X, so map X,Y,Z to -X,Z,Y.
        let q = Quat::from_rotation_z(self.environment_yaw + std::f32::consts::PI)
            * Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
        Ok(env.rotated(q.to_array())?)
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

impl Panorama {
    fn upload(&self, device: &SamplingDevice, dir: &std::path::Path) -> Result<GpuEnvironment> {
        let bytes = fs::read(dir.join("environment.f32"))?;
        let (texels, tail) = bytes.as_chunks::<12>();
        if !tail.is_empty() {
            return Err("partial RGB32F environment texel".into());
        }
        let pixels: Vec<_> = texels
            .iter()
            .map(|v| std::array::from_fn(|i| f32::from_le_bytes(v.as_chunks::<4>().0[i])))
            .collect();
        Ok(GpuEnvironment::from_latlong(device, self.size, &pixels)?)
    }
}
impl Surface {
    fn material(&self) -> pbr::Material {
        let strength = Vec3::from(self.emission).max_element().max(1.);
        let mut mat = pbr::Material {
            rtxpt: self.rtxpt,
            clearcoat: self.coat,
            coat_roughness: self.coat_roughness,
            sheen: self.sheen,
            sheen_roughness: self.sheen_roughness,
            anisotropy: self.anisotropy,
            attenuation_color: self.attenuation.unwrap_or([1.; 3]),
            attenuation_distance: self.distance.unwrap_or(f32::INFINITY),
            color: Vec3::from(self.color)
                .extend(self.alpha.unwrap_or(1.))
                .to_array(),
            roughness: self.rough,
            metallic: self.metal,
            specular: self.spec,
            ior: self.ior.unwrap_or(1.5),
            transmission: self.transmission.unwrap_or_else(|| f32::from(self.glass)),
            thickness: self.thickness.unwrap_or_else(|| f32::from(self.glass)),
            open_interface: self.open_interface,
            normal_scale: self.normal_scale.unwrap_or(1.),
            emissive: self.emission.map(|x| x / strength),
            emissive_strength: strength,
            ..Default::default()
        };
        let [surface, transmission, normal] = self.data_maps;
        for (slot, image) in [
            (pbr::Slot::Base, self.texture),
            (pbr::Slot::Surface, surface),
            (pbr::Slot::Transmission, transmission),
            (pbr::Slot::Normal, normal),
        ] {
            let Some(image) = image else { continue };
            mat.maps[slot as usize] = Some(pbr::Map {
                image,
                uv: 0,
                address: [tileink::scene3d::AddressMode::Repeat; 2],
                nearest: false,
                minification: pbr::Minification::Linear,
                offset: [0.; 2],
                scale: [1.; 2],
                rotation: 0.,
            });
        }
        mat
    }
}
#[path = "blender.rs"]
mod blender;

fn decode_vertices(part: &[u8]) -> Result<Vec<Vertex>> {
    if part.is_empty() || !part.len().is_multiple_of(96) {
        return Err("incomplete triangle list".into());
    }
    decode_vertex_stream(part)
}

fn decode_vertex_stream(part: &[u8]) -> Result<Vec<Vertex>> {
    if part.is_empty() || !part.len().is_multiple_of(32) {
        return Err("incomplete vertex stream".into());
    }
    let vertices: Vec<_> = part
        .as_chunks::<32>()
        .0
        .iter()
        .map(|v| {
            let word = |i: usize| f32::from_le_bytes([v[i], v[i + 1], v[i + 2], v[i + 3]]);
            Vertex {
                position: [word(0), word(4), word(8)],
                normal: [word(12), word(16), word(20)],
                uv: [word(24), word(28)],
            }
        })
        .collect();
    Ok(vertices)
}
fn upload_mesh(ctx: &tileink::NativeContext, part: &[u8]) -> Result<Mesh> {
    let vertices = decode_vertices(part)?;
    create_mesh(ctx, &vertices)
}
fn create_mesh(ctx: &tileink::NativeContext, vertices: &[Vertex]) -> Result<Mesh> {
    Ok(Mesh::new(
        ctx,
        vertices,
        &(0..u32::try_from(vertices.len())?).collect::<Vec<_>>(),
    )?)
}
pub fn run() -> Result<()> {
    let mut args = env::args_os().skip(1);
    let dir = PathBuf::from(args.next().ok_or("expected export folder")?);
    if dir.as_os_str() == "--blender" {
        return blender::serve(&PathBuf::from(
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
        .filter_map(|m| m.texture)
        .any(|id| id >= extents.len())
    {
        return Err("material references a missing base-colour image".into());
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
        if item.emission != [0.; 3] {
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

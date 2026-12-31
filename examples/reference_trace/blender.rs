//! Local, versioned Blender bridge. stdin carries one request per frame.
//! Large buffers stay in the private session directory. Only integer asset
//! identifiers cross the boundary. Native resources survive viewport updates.
use super::{
    Result,
    assets::{
        Panorama, Surface, create_mesh, decode_vertex_stream, decode_vertices, elapsed, environment,
    },
};
use glam::Mat4;
use serde::Deserialize;
use std::{
    collections::HashMap,
    fs,
    io::{Read, Seek, Write},
    path::Path,
};
use tileink::scene3d::{LodChain, Mesh, Msaa, Vertex, pbr, sampling::SamplingDevice};
use tileink::{
    NativeContext, NativeTexture,
    scene3d::{
        MegaGeometrySettings, Renderer3D, View,
        deform::{Stream, VertexUploads},
        sampling::scene::{
            GpuEnvironment, Light, LightKind, RadianceCache, RayFilter, RayModel, TransportMode,
        },
    },
};

#[path = "palette.rs"]
mod palette;
#[path = "pose_program.rs"]
mod pose_program;

#[derive(Deserialize)]
struct Instance {
    id: u64,
    geometry: u64,
    // V2 poses may share one immutable triangle index list.
    topology: Option<u64>,
    clusters: Option<u64>,
    // Stable across evaluated poses only while bind corner order and UVs match.
    pose: Option<u64>,
    model: [f32; 16],
    material: Surface,
    emission_track: Option<usize>,
    // An authored emitter remains two-sided at zero instantaneous power.
    #[serde(default)]
    emissive_surface: bool,
    gpu_material: Option<[u64; 2]>,
    // Optical properties can vary by object even when the mesh and
    // Blender material slots are shared. Some(0) is still a thin sheet.
    thin_diffuse: Option<f32>,
    alpha_cutoff: Option<f32>,
    #[serde(default)]
    alpha_blend: bool,
}
#[derive(Deserialize, PartialEq, Eq, Clone)]
struct Image {
    id: u64,
    size: [u32; 2],
    #[serde(default)]
    bc7_levels: u32,
}
impl Image {
    fn levels(&self, dir: &Path) -> Result<Vec<Vec<u8>>> {
        if self.bc7_levels == 0 {
            return Ok(vec![fs::read(dir.join(format!("{}.rgba", self.id)))?]);
        }
        let mut size = self.size;
        if size.contains(&0)
            || size[0].max(size[1]) > 16384
            || self.bc7_levels > size[0].max(size[1]).ilog2() + 1
        {
            return Err("invalid BC7 dimensions or mip count".into());
        }
        let mut file = fs::File::open(dir.join(format!("{}.bc7", self.id)))?;
        let mut levels = Vec::new();
        for _ in 0..self.bc7_levels {
            let len = pbr::BlockFormat::Bc7
                .level_bytes(size)
                .ok_or("invalid BC7 level")?;
            let mut level = vec![0; len];
            file.read_exact(&mut level)?;
            levels.push(level);
            size = size.map(|n| (n / 2).max(1));
        }
        if file.read(&mut [0])? != 0 {
            return Err("trailing BC7 data".into());
        }
        Ok(levels)
    }
}

#[derive(Deserialize)]
struct EmissionTrack {
    keys: Vec<(f64, f32)>,
}
impl EmissionTrack {
    fn sample(&self, time: f64) -> Result<f32> {
        let Some(&(duration, _)) = self.keys.last() else {
            return Err("empty emission track".into());
        };
        if !time.is_finite()
            || duration <= 0.
            || self.keys[0].0 != 0.
            || self.keys.windows(2).any(|pair| pair[0].0 >= pair[1].0)
            || self
                .keys
                .iter()
                .any(|(t, v)| !t.is_finite() || !v.is_finite() || *v < 0.)
        {
            return Err("invalid stepped emission track".into());
        }
        let t = time.rem_euclid(duration);
        let after = self.keys.partition_point(|(k, _)| *k <= t);
        Ok(self.keys[after - 1].1)
    }
}
#[cfg(test)]
mod source_tests {
    use super::{EmissionTrack, Instance};
    #[test]
    fn step_lights_switch_on_the_key_and_loop_together() {
        let mut track = EmissionTrack {
            keys: vec![(0., 0.), (0.5, 7.), (1., 0.)],
        };
        for (time, value) in [(0., 0_f32), (0.49, 0.), (0.5, 7.), (1., 0.), (1.5, 7.)] {
            assert_eq!(track.sample(time).unwrap().to_bits(), value.to_bits());
        }
        assert!(track.sample(f64::NAN).is_err());
        track.keys[1].0 = 1.;
        assert!(track.sample(0.).is_err());
    }

    #[test]
    fn imported_glass_bsdf_keeps_its_interface_law_and_palette_key() {
        let mut item: Instance=serde_json::from_value(serde_json::json!({
            "id":1,"geometry":2,"model":vec![0.;16],
            "material":{"count":3,"color":[1,1,1],"rough":0.,"metal":0,"spec":1,"glass":true,"ior":1.33}
        })).unwrap();
        let old = item.material_key();
        assert_eq!(
            item.appearance().workflow,
            super::pbr::Workflow::MetallicRoughness
        );
        item.material.abbe_number = Some(54.);
        assert_eq!(item.appearance().abbe_number, Some(54.));
        assert!(old != item.material_key());
        item.material.abbe_number = None;
        item.material.glass_bsdf = true;
        assert!(old != item.material_key());
        assert_eq!(item.appearance().workflow, super::pbr::Workflow::GlassBsdf);
    }

    #[test]
    fn palette_distinguishes_highlights_mip_bias_and_animated_lights() {
        let mut item: Instance = serde_json::from_value(serde_json::json!({
            "id": 9, "geometry": 3, "model": vec![0.;16],
            "material": {"count": 3,"color":[1,1,1],"rough":0.2,"metal":0,"spec":1,"glass":false}
        }))
        .unwrap();
        let plain = item.material_key();
        assert!(!item.appearance().double_sided);
        item.emissive_surface = true;
        assert!(item.appearance().double_sided);
        assert!(plain != item.material_key());
        item.emissive_surface = false;
        item.material.spec_gloss = Some([0.5; 3]);
        let glossy = item.material_key();
        assert!(plain != glossy);
        assert_eq!(
            item.appearance().workflow,
            super::pbr::Workflow::SpecularGlossiness
        );
        item.material.texture_lod_bias = -1.;
        let detailed = item.material_key();
        assert!(glossy != detailed);
        item.emission_track = Some(0);
        assert!(item.appearance().double_sided);
        assert!(detailed != item.material_key());
        item.material.emission = [1.; 3];
        let both = item.material_key();
        assert!(!item.appearance().front_emission_only);
        item.material.front_emission_only = true;
        assert!(both != item.material_key());
        assert!(item.appearance().double_sided && item.appearance().front_emission_only);
    }
}

#[derive(Deserialize, Clone, Copy)]
enum Lamp {
    Point {
        position: [f32; 3],
        #[serde(default)]
        radius: f32,
    },
    Directional {
        direction: [f32; 3],
    },
    Spot {
        position: [f32; 3],
        direction: [f32; 3],
        inner: f32,
        outer: f32,
        smooth_spot: Option<[f32; 2]>,
        #[serde(default)]
        radius: f32,
    },
    Rectangle {
        center: [f32; 3],
        u: [f32; 3],
        v: [f32; 3],
    },
}
impl From<Lamp> for LightKind {
    fn from(lamp: Lamp) -> Self {
        match lamp {
            Lamp::Point { position, .. } => Self::Point { position },
            Lamp::Directional { direction } => Self::Directional { direction },
            Lamp::Spot {
                position,
                direction,
                inner,
                outer,
                ..
            } => Self::Spot {
                position,
                direction,
                inner_angle: inner,
                outer_angle: outer,
            },
            Lamp::Rectangle { center, u, v } => Self::Rectangle {
                center,
                edge_u: u,
                edge_v: v,
            },
        }
    }
}

#[derive(Deserialize, PartialEq, Eq, Clone, Copy)]
pub(crate) enum Filter {
    Off,
    #[serde(rename = "RR_RTXPT")]
    Rtxpt,
    #[serde(rename = "RR_RTXPT_F")]
    RtxptF,
}
#[derive(Deserialize)]
enum Mode {
    Path,
}
#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
pub(crate) enum Cache {
    Off,
    Orca,
}
#[derive(Deserialize)]
struct FrameProfiling {
    #[serde(default)]
    timing_only: bool,
    #[serde(default)]
    cluster_diagnostics: bool,
}
#[derive(Deserialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "Independent options in the Blender wire protocol"
)]
pub(crate) struct RenderRequest {
    version: u32,
    pub size: [u32; 2],
    pub view: [f32; 16],
    fov: f32,
    near: f32,
    far: f32,
    objects: Vec<Instance>,
    #[serde(default)]
    reuse_objects: bool,
    #[serde(default)]
    gpu_poses: Vec<pose_program::Job>,
    lights: Vec<(Lamp, [f32; 3])>,
    images: Vec<Image>,
    #[serde(default)]
    emission_tracks: Vec<EmissionTrack>,
    animation_seconds: Option<f64>,
    sky: [f32; 3],
    environment: Option<Image>,
    yaw: f32,
    pub samples: u32,
    pub bounces: u32,
    #[serde(default)]
    pub display_exposure: f32,
    #[serde(default)]
    display: pbr::RayDisplay,
    #[serde(default)]
    pub path_roulette: bool,
    pub trace_percent: Option<u32>,
    pub roulette_threshold: Option<f32>,
    thin_glass_direct_lighting: Option<bool>,
    pub filter: Filter,
    #[serde(default)]
    pub queue_ahead: bool,
    mode: Mode,
    ray_geometry: Option<String>,
    tlas_mode: Option<String>,
    lod_mode: Option<String>,
    #[serde(flatten)]
    mega: MegaGeometrySettings,
    lod_cache_mib: Option<u32>,
    #[serde(flatten)]
    profiling: FrameProfiling,
    pub cache: Cache,
    #[serde(default)]
    pub sharc: bool,
    #[serde(default)]
    pub nrc: bool,
    pub orca_seed_percent: Option<f32>,
    pub orca_voxel_size: Option<f32>,
    #[serde(default)]
    pub single_frame: bool,
    pub reset: bool,
}
struct Asset {
    vertex_count: usize,
    topology: Option<u64>,
    clusters: Option<u64>,
    layout: [u32; 4],
    mesh: Mesh,
    bind: u64,
    current: u64,
    stream: Option<Stream>,
    gpu: bool,
    pose_scale: Option<f32>,
    compact: bool,
}

impl Instance {
    // Only shading inputs participate. In particular, None and Some(0)
    // for thin_diffuse differ in sidedness.
    #[expect(
        clippy::unneeded_field_pattern,
        reason = "New Surface fields must be considered for palette identity."
    )]
    fn material_key(&self) -> impl std::hash::Hash + Eq + use<> {
        let Surface {
            rtxpt,
            exclude_from_nee,
            front_emission_only,
            name: _,
            count: _,
            color,
            rough,
            metal,
            spec,
            spec_gloss,
            texture_lod_bias,
            glass,
            glass_bsdf,
            transmission,
            thickness,
            open_interface,
            alpha,
            normal_scale,
            data_maps,
            ior,
            abbe_number,
            texture,
            emission_texture,
            coat,
            coat_roughness,
            sheen,
            sheen_roughness,
            anisotropy,
            attenuation,
            distance,
            emission,
        } = self.material;
        (
            color.map(f32::to_bits),
            sheen.map(f32::to_bits),
            emission.map(f32::to_bits),
            [
                rough,
                metal,
                spec,
                coat,
                coat_roughness,
                sheen_roughness,
                anisotropy,
                texture_lod_bias,
            ]
            .map(f32::to_bits),
            [
                ior,
                abbe_number,
                distance,
                self.thin_diffuse,
                self.alpha_cutoff,
                transmission,
                thickness,
                alpha,
                normal_scale,
            ]
            .map(|v| v.map(f32::to_bits)),
            self.gpu_material,
            attenuation.map(|v| v.map(f32::to_bits)),
            (glass, glass_bsdf),
            (
                texture,
                spec_gloss.map(|rgb| rgb.map(f32::to_bits)),
                self.emission_track,
                self.emissive_surface,
                emission_texture,
                data_maps,
                open_interface,
                rtxpt,
                exclude_from_nee,
                front_emission_only,
            ),
            self.alpha_blend,
        )
    }

    fn appearance(&self) -> pbr::Material {
        let mut m = self.material.material();
        m.diffuse_transmission = self.thin_diffuse.unwrap_or(0.);
        m.cutoff = self.alpha_cutoff;
        m.blend = self.alpha_blend;
        m.double_sided = self.emissive_surface
            || self.emission_track.is_some()
            || self.material.emission != [0.; 3]
            || m.open_interface
            || self.thin_diffuse.is_some()
            || m.cutoff.is_some()
            || m.blend;
        m
    }

    fn asset(&self) -> u64 {
        self.pose.unwrap_or(self.geometry)
    }
}

fn read_words(path: &Path) -> Result<Vec<u32>> {
    let bytes = fs::read(path)?;
    let (words, tail) = bytes.as_chunks::<4>();
    if words.is_empty() || !tail.is_empty() {
        return Err("invalid Blender mesh data length".into());
    }
    Ok(words.iter().copied().map(u32::from_le_bytes).collect())
}

// Evaluated poses use the same little-endian, eight-float layout as Vertex.
// Bound the read by the topology we already accepted, including on a bad file.
fn read_pose(path: &Path, count: usize, dst: &mut Vec<Vertex>) -> Result<()> {
    let mut file = fs::File::open(path)?;
    if file.metadata()?.len() != (count * size_of::<Vertex>()) as u64 {
        return Err("pose vertex count mismatch".into());
    }
    dst.resize(count, bytemuck::Zeroable::zeroed());
    file.read_exact(bytemuck::cast_slice_mut(dst))?;
    #[cfg(target_endian = "big")]
    for word in bytemuck::cast_slice_mut::<_, u32>(dst) {
        *word = u32::from_le(*word);
    }
    Ok(())
}

// The v2 object list already fixes placements, material slots and topology.
// Camera, analytic lights and producer parameters may change independently.
#[derive(PartialEq)]
struct RayLayout {
    settings: pbr::RaySettings,
    size: [u32; 2],
    mega: MegaGeometrySettings,
    lod_error: f32,
    lod_cache_mib: Option<u32>,
    bounds: Vec<(u64, [[f32; 3]; 2])>,
}

#[derive(Clone, Copy)]
pub(crate) struct Output {
    pub profile: bool,
    pub viewport: bool,
}

pub(crate) struct Session {
    resident: Option<RayLayout>,
    animation_start: Option<std::time::Instant>,
    emission_values: Vec<f32>,
    output: Option<fs::File>,
    previous: Vec<Instance>,
    sources: Vec<usize>,
    geometry_rows: Vec<usize>,
    material_sources: Vec<usize>,
    renderer: Renderer3D,
    pose_vertices: Vec<Vec<Vertex>>,
    pose_uploads: VertexUploads,
    programs: pose_program::Programs,
    meshes: HashMap<u64, Asset>,
    atlas: Option<(Vec<Image>, usize, pbr::Atlas)>,
    sky: Option<(Image, GpuEnvironment)>,
    pub target: Option<NativeTexture>,
    material_rows: Vec<(u64, usize)>,
    pending: Option<Vec<tileink::NativeSubmission>>,
    /// Completed viewport render only. The host has not submitted its overlay
    /// or presentation yet. A queued view reports the previous render.
    pub viewport_gpu: Option<ViewportGpu>,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct ViewportGpu {
    pub setup: f64,
    pub transport: f64,
    pub reconstruction: f64,
    pub display: f64,
}

impl ViewportGpu {
    fn measure(jobs: impl Iterator<Item = tileink::NativeSubmission>) -> Result<Option<Self>> {
        let mut complete = true;
        let mut gpu = Self::default();
        for job in jobs {
            let stage = match job.pass_info().map(|p| p.0) {
                Some("Ray transport") => &mut gpu.transport,
                Some("RTXPT Ray Reconstruction") => &mut gpu.reconstruction,
                Some("Ray display") => &mut gpu.display,
                _ => &mut gpu.setup,
            };
            if let Some(duration) = job.wait_with_gpu_time()? {
                *stage += duration.as_secs_f64() * 1000.;
            } else {
                complete = false;
            }
        }
        Ok((complete && gpu.transport > 0.).then_some(gpu))
    }
}
impl RenderRequest {
    pub(crate) fn can_subsample(&self) -> bool {
        self.filter != Filter::Off && self.samples == 1 && self.cache == Cache::Off && !self.sharc
    }
}

impl Session {
    pub(crate) fn new(ctx: &NativeContext) -> Self {
        Self {
            resident: None,
            animation_start: None,
            emission_values: Vec::new(),
            output: None,
            previous: Vec::new(),
            sources: vec![],
            geometry_rows: vec![],
            material_sources: vec![],
            renderer: Renderer3D::new(ctx),
            pose_vertices: vec![],
            pose_uploads: VertexUploads::default(),
            programs: pose_program::Programs::default(),
            meshes: HashMap::new(),
            atlas: None,
            sky: None,
            target: None,
            material_rows: Vec::new(),
            pending: None,
            viewport_gpu: None,
        }
    }
    fn assets(&mut self, ctx: &NativeContext, dir: &Path, f: &RenderRequest) -> Result<usize> {
        // A live mesh keeps its topology across filter changes. Stable
        // correspondence is supplied by the exporter, even in RAW mode.
        let mut live = HashMap::new();
        let spatial = f.ray_geometry.as_deref() == Some("RtxMegaGeometry");
        let continuous =
            f.lod_mode.as_deref() == Some("Continuous") && f.mega.lod_error_pixels > 0.;
        // Shared cuts include spatial data even on the ordinary ray path.
        // A budget, a tolerance or a backend change need not re-upload a mesh.
        let layout = |clusters: Option<u64>| {
            let s = f.mega;
            if clusters.is_some() || !(continuous || spatial) {
                [0; 4]
            } else if continuous {
                [
                    s.cluster_triangles,
                    s.cluster_vertices,
                    s.cluster_group_size,
                    s.node_width,
                ]
            } else {
                [s.cluster_triangles, s.cluster_vertices, 0, 0]
            }
        };
        let mut gpu_streams = HashMap::new();
        if !f.gpu_poses.is_empty() && f.version != 2 {
            return Err("GPU poses require bridge v2".into());
        }
        for job in &f.gpu_poses {
            if job.lod_scale.is_some_and(|s| !s.is_finite() || s < 1.) {
                return Err("invalid GPU pose LOD scale".into());
            }
            for &id in &job.streams {
                if gpu_streams.insert(id, job.lod_scale).is_some() {
                    return Err("multiple GPU pose writers for a stream".into());
                }
            }
        }
        // A frozen object list has already been checked for aliases. Still
        // re-evaluate layout, pose ownership and residency per unique source.
        for &index in &self.sources {
            let o = &f.objects[index];
            let gpu = !gpu_streams.is_empty() && gpu_streams.contains_key(&o.asset());
            if gpu && o.pose.is_none() {
                return Err("GPU pose requires a live stream".into());
            }
            let pose = gpu || !f.single_frame && o.pose.is_some();
            if o.topology.is_some() && f.version != 2 {
                return Err("indexed geometry requires Blender bridge v2".into());
            }
            if o.clusters.is_some()
                && (f.version != 2 || f.ray_geometry.as_deref() != Some("RtxMegaGeometry"))
            {
                return Err(
                    "cluster labels require Blender bridge v2 and RTX Mega Geometry".into(),
                );
            }
            let input = (o.geometry, pose, o.topology, o.clusters);
            if live
                .insert(o.asset(), input)
                .is_some_and(|old| old != input)
            {
                return Err("conflicting pose instances".into());
            }
        }
        let mut changed_layout = false;
        // A saved export may contain a unique leading corner for
        // every triangle. Path only consumes the vertex attributes. Rebind
        // when switching back or when a stream starts driving this asset.
        let compact = |pose: bool, clusters: Option<u64>| {
            matches!(f.mode, Mode::Path) && !pose && clusters.is_none()
        };
        self.meshes.retain(|key, asset| {
            live.get(key)
                .is_some_and(|&(id, pose, topology, clusters)| {
                    let same_layout = layout(clusters) == asset.layout
                        && asset.compact == compact(pose, clusters)
                        && asset.gpu == gpu_streams.contains_key(key)
                        && asset.pose_scale == gpu_streams.get(key).copied().flatten()
                        && (!asset.gpu || asset.bind == id);
                    changed_layout |= !same_layout;
                    same_layout
                        && asset.topology == topology
                        && asset.clusters == clusters
                        && (pose || asset.bind == id)
                })
        });
        if changed_layout {
            self.renderer.reset_history();
        }
        let mut uploaded = 0;
        let mut pending = Vec::new();
        for (key, (id, pose, topology, clusters)) in live {
            if let Some(asset) = self.meshes.get(&key) {
                if asset.current == id && (!pose || asset.stream.is_some()) {
                    continue;
                }
                if pose && asset.stream.is_some() {
                    pending.push((key, id));
                    continue;
                }
            }
            let bytes = fs::read(dir.join(format!("{id}.bin")))?;
            let mut vertices = if topology.is_some() {
                decode_vertex_stream(&bytes)?
            } else {
                decode_vertices(&bytes)?
            };
            drop(bytes);
            let compact = compact(pose, clusters);
            let asset = match self.meshes.entry(key) {
                std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::hash_map::Entry::Vacant(e) => e.insert(Asset {
                    topology,
                    clusters,
                    layout: layout(clusters),
                    compact,
                    mesh: if topology.is_some() || spatial || continuous || compact {
                        let mut indices = if let Some(layout) = topology {
                            read_words(&dir.join(format!("{layout}.idx")))?
                        } else {
                            (0..u32::try_from(vertices.len())?).collect()
                        };
                        if compact {
                            Mesh::deduplicate_static(&mut vertices, &mut indices)?;
                        }
                        if let Some(token) = clusters {
                            let labels = read_words(&dir.join(format!("{token}.cls")))?;
                            Mesh::with_ray_clusters(ctx, &vertices, &indices, None, &labels)?
                        } else if continuous && let Some(&Some(scale)) = gpu_streams.get(&key) {
                            let levels = tileink::scene3d::deform::simplify_pose(
                                &vertices, &indices, scale,
                            )?;
                            Mesh::with_pose_levels(ctx, &vertices, &indices, None, &levels)?
                        } else if continuous && !gpu_streams.contains_key(&key) {
                            Mesh::with_continuous_lod(ctx, &vertices, &indices, None)?
                        } else if spatial {
                            Mesh::with_spatial_ray_clusters(ctx, &vertices, &indices, None)?
                        } else {
                            Mesh::new(ctx, &vertices, &indices)?
                        }
                    } else {
                        create_mesh(ctx, &vertices)?
                    },
                    vertex_count: vertices.len(),
                    bind: id,
                    current: id,
                    stream: None,
                    gpu: gpu_streams.contains_key(&key),
                    pose_scale: gpu_streams.get(&key).copied().flatten(),
                }),
            };
            if pose {
                // Queue ordered. The visibility pass owns its previous vertex
                // snapshot, so all instances share this one pose upload.
                let (stream, upload) = Stream::from_lod_vertices(&asset.mesh, &vertices)?;
                drop(upload);
                asset.stream = Some(stream);
            } else {
                // A still can return to the original bind geometry after
                // a different pose. Never label the old stream as current.
                asset.stream = None;
            }
            asset.current = id;
            uploaded += 1;
        }
        // GPU outputs and pending host poses have disjoint stream owners.
        // Start GPU evaluation while the host reads and packs its vertices.
        // The same queue orders both submissions before the scene build.
        if self
            .programs
            .dispatch(ctx, dir, &self.meshes, &f.gpu_poses)?
        {
            self.resident = None;
        }
        if !pending.is_empty() {
            // Read each shared pose once. Commit the identity changes together
            // only after the native queue accepts every updated stream.
            self.pose_vertices.resize_with(pending.len(), Vec::new);
            let mut updates = Vec::with_capacity(pending.len());
            for (&(key, id), vertices) in pending.iter().zip(&mut self.pose_vertices) {
                let asset = &self.meshes[&key];
                let stream = asset.stream.as_ref().ok_or("missing live pose")?;
                read_pose(&dir.join(format!("{id}.bin")), asset.vertex_count, vertices)?;
                updates.push((stream, vertices.as_slice()));
            }
            drop(self.pose_uploads.submit(&updates)?);
            uploaded += pending.len();
            for (key, id) in pending {
                self.meshes
                    .get_mut(&key)
                    .ok_or("missing live asset")?
                    .current = id;
            }
        }
        if self.sky.as_ref().map(|(i, _)| i) != f.environment.as_ref() {
            self.sky = if let Some(i) = &f.environment {
                let env = Panorama { size: i.size }.upload(&SamplingDevice::new(ctx), dir)?;
                Some((i.clone(), env))
            } else {
                None
            };
        }
        let world = self
            .sky
            .as_ref()
            .map(|(_, sky)| environment(f.yaw, sky))
            .transpose()?;
        self.renderer.set_ray_environment(world)?;
        Ok(uploaded)
    }

    fn upload_maps(
        &mut self,
        ctx: &NativeContext,
        dir: &Path,
        f: &RenderRequest,
        materials: &[pbr::Material],
    ) -> Result<()> {
        if let Some((images, count, atlas)) = &self.atlas
            && images == &f.images
            && (f.reuse_objects || (*count == materials.len() && atlas.covers(materials)))
        {
            return Ok(());
        }
        self.resident = None;
        self.atlas = None;
        let pixels = f
            .images
            .iter()
            .map(|i| i.levels(dir))
            .collect::<Result<Vec<_>>>()?;
        let views = f
            .images
            .iter()
            .zip(&pixels)
            .map(|(i, p)| {
                if i.bc7_levels == 0 {
                    pbr::AtlasImage::Rgba {
                        size: i.size,
                        base: &p[0],
                        mips: &[],
                    }
                } else {
                    pbr::AtlasImage::Blocks {
                        size: i.size,
                        format: pbr::BlockFormat::Bc7,
                        levels: p,
                    }
                }
            })
            .collect::<Vec<_>>();
        let (atlas, job) = pbr::Atlas::upload_materials(ctx, &views, materials)?;
        job.wait()?;
        self.atlas = Some((f.images.clone(), materials.len(), atlas));
        Ok(())
    }

    pub(crate) fn finish(&mut self) -> Result<()> {
        for job in self.pending.take().into_iter().flatten() {
            job.wait()?;
        }
        Ok(())
    }

    pub(crate) fn draw(
        &mut self,
        ctx: &NativeContext,
        dir: &Path,
        f: &mut RenderRequest,
        output: Output,
    ) -> Result<serde_json::Value> {
        let Output { profile, viewport } = output;
        let lighting_rate = pbr::RayLightingRate::from_percent(f.trace_percent.unwrap_or(100))
            .ok_or("Expected trace_percent of 100, 75, 50 or 25")?;
        if lighting_rate != pbr::RayLightingRate::Full && !f.can_subsample() {
            return Err("Sparse lighting requires RR, 1 SPP and cache Off".into());
        }
        if viewport && (!f.gpu_poses.is_empty() || f.version != 2) {
            return Err("expected a static, version 2 scene".into());
        }
        if f.reuse_objects {
            if !f.objects.is_empty() || f.version != 2 {
                return Err("invalid resident object request".into());
            }
            f.objects = std::mem::take(&mut self.previous);
        } else {
            self.previous.clear();
            self.resident = None;
        }
        let [w, h] = f.size;
        if !matches!(f.version, 1 | 2)
            || w == 0
            || h == 0
            || w > 16384
            || h > 16384
            || f.objects.is_empty()
        {
            return Err("invalid protocol, image extent or empty scene".into());
        }
        let geometry = match f.ray_geometry.as_deref() {
            Some("Tileink") | None => pbr::RayGeometry::Tileink,
            Some("RtxMegaGeometry") => pbr::RayGeometry::RtxMegaGeometry,
            Some(_) => return Err("unknown Tileink ray geometry mode".into()),
        };
        let tlas = pbr::TlasPolicy {
            mode: match f.tlas_mode.as_deref() {
                Some("Standard") | None => pbr::TlasMode::Standard,
                Some("Partitioned") => pbr::TlasMode::Partitioned,
                Some(_) => return Err("unknown TLAS mode".into()),
            },
            ..Default::default()
        };
        let lod_error = match f.lod_mode.as_deref() {
            Some("Original") | None => 0.,
            Some("Continuous") => f.mega.lod_error_pixels,
            Some(_) => return Err("unknown geometry LOD mode".into()),
        };
        if f.profiling.timing_only && !profile {
            return Err("timing-only frames require TILEINK_BLENDER_PROFILE".into());
        }
        self.renderer
            .set_lod_cache_budget(u64::from(f.lod_cache_mib.unwrap_or(64)) << 20);
        let cache = match f.cache {
            Cache::Off => RadianceCache::Native,
            Cache::Orca => RadianceCache::Orca {
                seed_percent: f
                    .orca_seed_percent
                    .unwrap_or(RadianceCache::DEFAULT_ORCA_SEED_PERCENT),
                voxel_size: f
                    .orca_voxel_size
                    .unwrap_or(RadianceCache::DEFAULT_ORCA_VOXEL_SIZE),
            },
        }
        .with_sharc(f.sharc);
        let seeds = if let Some((seed_percent, voxel_size)) = cache.orca_settings() {
            Some((
                seed_percent,
                voxel_size,
                RadianceCache::orca_seed_count(seed_percent, f.size)?,
            ))
        } else {
            None
        };
        ctx.set_mega_geometry_settings(f.mega)?;
        if !f.reuse_objects {
            let mut unique = HashMap::new();
            let mut palette = HashMap::new();
            let mut rows = Vec::with_capacity(f.objects.len());
            self.sources.clear();
            self.geometry_rows.clear();
            self.material_sources.clear();
            for (index, obj) in f.objects.iter().enumerate() {
                if viewport && (obj.material.count == 0 || !obj.material.count.is_multiple_of(3)) {
                    return Err(format!(
                        "Invalid triangle count for instance {} ({})",
                        obj.id, obj.material.name
                    )
                    .into());
                }
                let source = (
                    obj.asset(),
                    obj.pose.is_some(),
                    obj.geometry,
                    obj.topology,
                    obj.clusters,
                );
                let chain = unique.entry(source).or_insert_with(|| {
                    self.sources.push(index);
                    self.sources.len() - 1
                });
                self.geometry_rows.push(*chain);
                let row = palette.entry(obj.material_key()).or_insert_with(|| {
                    self.material_sources.push(index);
                    self.material_sources.len() - 1
                });
                rows.push((obj.id, *row));
            }
            palette::arrange(
                &mut self.material_sources,
                &mut rows,
                &f.objects,
                &f.images,
                ctx.capabilities().max_texture_dimension,
            );
            if !f.single_frame && self.material_rows != rows {
                self.renderer.reset_history();
            }
            self.material_rows = rows;
        }
        let uploaded = self.assets(ctx, dir, f)?;
        if self.target.as_ref().is_none_or(|t| t.size() != (w, h)) {
            self.target = Some(ctx.create_texture(w, h)?);
        }
        // Keep the atlas and geometry resident between step changes. Start
        // playback after loading the first frame, not during shader compilation.
        let time = f.animation_seconds.unwrap_or_else(|| {
            if viewport {
                self.animation_start
                    .map_or(0., |start| start.elapsed().as_secs_f64())
            } else {
                0.
            }
        });
        let values = f
            .emission_tracks
            .iter()
            .map(|track| track.sample(time))
            .collect::<Result<Vec<_>>>()?;
        if values != self.emission_values {
            self.resident = None;
            self.emission_values = values;
        }
        let mut materials = Vec::new();
        let mut segments = Vec::new();
        for &source in &self.material_sources {
            let obj = &f.objects[source];
            if obj
                .material
                .texture
                .into_iter()
                .chain(obj.material.emission_texture)
                .chain(obj.material.data_maps.into_iter().flatten())
                .any(|i| i >= f.images.len())
            {
                return Err("missing image".into());
            }
            let index = materials.len();
            let mut material = obj.appearance();
            if let Some(track) = obj.emission_track {
                material.emissive_strength *= self
                    .emission_values
                    .get(track)
                    .ok_or("missing emission track")?;
            }
            for (slot, map) in material.maps.iter_mut().enumerate() {
                let Some(map) = map else { continue };
                if f.images[map.image].bc7_levels > 0
                    && (slot == pbr::Slot::Surface as usize
                        || (slot == pbr::Slot::Base as usize
                            && obj.alpha_cutoff.is_none()
                            && !obj.alpha_blend))
                {
                    map.minification = pbr::Minification::LinearMipNearest;
                }
            }
            if let Some(key) = obj.gpu_material {
                let page = self.programs.bind(key, &mut material)?;
                segments.push((index..index + 1, page));
            }
            materials.push(material);
        }
        let static_count = materials.len() - segments.len();
        self.upload_maps(ctx, dir, f, &materials[..static_count])?;
        let mut chains = Vec::with_capacity(self.sources.len());
        for &source in &self.sources {
            let obj = &f.objects[source];
            let asset = &self.meshes[&obj.asset()];
            let mut chain = LodChain::new(&asset.mesh);
            if (!f.single_frame || asset.gpu)
                && obj.pose.is_some()
                && let Some(stream) = &asset.stream
            {
                chain = chain.with_stream(stream, None)?;
            }
            chains.push(chain);
        }
        if !f.single_frame && f.reset {
            self.renderer.reset_history();
        }
        let lamps: Vec<_> = f
            .lights
            .iter()
            .copied()
            .map(|(l, e)| Light {
                smooth_spot: if let Lamp::Spot { smooth_spot, .. } = l {
                    smooth_spot
                } else {
                    None
                },
                radius: match l {
                    Lamp::Point { radius, .. } | Lamp::Spot { radius, .. } => radius,
                    _ => 0.,
                },
                ..Light::new(l.into(), e)
            })
            .collect();
        self.renderer.set_ray_display(if viewport {
            f.display
        } else {
            pbr::RayDisplay::default()
        })?;
        let settings = pbr::RaySettings {
            filter: match f.filter {
                Filter::Off => None,
                Filter::Rtxpt => Some(RayFilter::Rtxpt(RayModel::Default)),
                Filter::RtxptF => Some(RayFilter::Rtxpt(RayModel::F)),
            },
            exposure: if viewport { f.display_exposure } else { 0. },
            geometry,
            tlas,
            samples: f.samples,
            single_frame: f.single_frame,
            bounces: f.bounces,
            path_roulette: f.path_roulette,
            thin_glass_direct_lighting: f.thin_glass_direct_lighting.unwrap_or(true),
            lighting_rate,
            roulette_threshold: f
                .roulette_threshold
                .unwrap_or(pbr::RaySettings::DEFAULT_ROULETTE_THRESHOLD),
            environment: f.sky,
            mode: match f.mode {
                Mode::Path => TransportMode::Path,
            },
            cache,
            nrc: f.nrc,
            ..Default::default()
        };
        let camera = View {
            camera: Mat4::from_cols_array(&f.view),
            vertical_fov: f.fov,
            near: f.near,
            far: f.far,
        };
        let layout = RayLayout {
            settings,
            size: f.size,
            mega: f.mega,
            lod_error,
            lod_cache_mib: f.lod_cache_mib,
            bounds: f
                .gpu_poses
                .iter()
                .flat_map(|job| job.streams.iter().map(|&id| (id, job.bounds)))
                .collect(),
        };
        let reuse_scene = f.reuse_objects
            && uploaded == 0
            && self.resident.as_ref() == Some(&layout)
            && self.renderer.can_render_ray_poses(camera);
        let target = self.target.as_ref().ok_or("missing target")?;
        let start = profile.then(std::time::Instant::now);
        let result = if reuse_scene {
            self.renderer.render_ray_poses(target, camera, &lamps)?
        } else {
            let instances: Vec<_> = f
                .objects
                .iter()
                .zip(&self.geometry_rows)
                .zip(&self.material_rows)
                .map(|((o, &chain), &(_, material))| pbr::Instance {
                    geometry: &chains[chain],
                    material,
                    model: Mat4::from_cols_array(&o.model),
                    motion_id: o.id,
                })
                .collect();
            let scene = pbr::Scene {
                instances: &instances,
                materials: &materials,
                atlas: &self
                    .atlas
                    .as_ref()
                    .ok_or("missing atlas")?
                    .2
                    .with_segments(segments)?,
                msaa: Msaa::Off,
                max_error_pixels: lod_error,
                max_transparent_layers: 1,
            };
            scene.render_rays(&mut self.renderer, target, f.size, camera, settings, &lamps)?
        };
        // The player composite runs on the same queue and consumes the current
        // display image in submission order. CPU readbacks always drain both.
        let queued =
            (viewport || f.profiling.timing_only) && f.queue_ahead && f.gpu_poses.is_empty();
        let completed = if queued {
            self.pending.replace(result.submissions)
        } else {
            self.finish()?;
            Some(result.submissions)
        };
        if viewport {
            self.viewport_gpu = if profile {
                let producer = self.programs.submission.take();
                ViewportGpu::measure(producer.into_iter().chain(completed.into_iter().flatten()))?
            } else {
                for job in completed.into_iter().flatten() {
                    job.wait()?;
                }
                None
            };
            self.animation_start
                .get_or_insert_with(std::time::Instant::now);
            self.resident = Some(layout);
            self.previous = std::mem::take(&mut f.objects);
            f.reuse_objects = true;
            f.reset = false;
            return Ok(serde_json::Value::Null);
        }
        let timing = if let Some(start) = start {
            let mut gpu_ms = 0.;
            let mut stages = std::collections::BTreeMap::<_, f64>::new();
            let ready = completed.is_some();
            for job in completed.into_iter().flatten() {
                let name = job.pass_info().map_or("Other", |pass| pass.0);
                let elapsed = elapsed(job)?;
                gpu_ms += elapsed;
                *stages.entry(name).or_default() += elapsed;
            }
            let producer = self
                .programs
                .submission
                .take()
                .map(elapsed)
                .transpose()?
                .unwrap_or_default();
            Some(serde_json::json!({
                "completed": ready,
                "frames_behind": u32::from(queued),
                "producer_ms": producer,
                "render_ms": start.elapsed().as_secs_f64() * 1000.,
                "gpu_ms": gpu_ms,
                "stages_ms": stages,
                "used_bytes": ctx.memory_usage().map(|m| m.used_bytes)
            }))
        } else {
            for job in completed.into_iter().flatten() {
                job.wait()?;
            }
            None
        };
        if !f.profiling.timing_only {
            let bytes = SamplingDevice::new(ctx)
                .read_f32_bytes(self.renderer.ray_output().ok_or("missing ray output")?)?;
            let (linear, tail) = bytes.as_chunks::<16>();
            if !tail.is_empty() || linear.len() != (w as usize) * (h as usize) {
                return Err("invalid frame byte count".into());
            }
            if let Some(index) = linear.iter().position(|bytes| {
                let pixel: [f32; 4] = bytemuck::pod_read_unaligned(bytes);
                pixel[3] != 1. || !pixel.iter().all(|x| x.is_finite())
            }) {
                let width = f.size[0] as usize;
                return Err(format!(
                    "non-finite or incomplete radiance at ({}, {}): {:?}",
                    index % width,
                    index / width,
                    bytemuck::pod_read_unaligned::<[f32; 4]>(&linear[index])
                )
                .into());
            }
            // The response synchronizes a single reader. Keep the same
            // exchange file and its allocated pages across frames.
            if self.output.is_none() {
                let mut options = fs::OpenOptions::new();
                options.write(true).create(true).truncate(false);
                #[cfg(windows)]
                {
                    use std::os::windows::fs::OpenOptionsExt;
                    options.attributes(0x100); // FILE_ATTRIBUTE_TEMPORARY
                }
                self.output = Some(options.open(dir.join("linear.rgba"))?);
            }
            let output = self.output.as_mut().ok_or("missing frame exchange file")?;
            output.rewind()?;
            output.write_all(&bytes)?;
            if output.metadata()?.len() != bytes.len() as u64 {
                output.set_len(bytes.len() as u64)?;
            }
        }
        let plan = self.renderer.ray_plan().ok_or("missing frame plan")?;
        let snapshot = self.renderer.ray_scene().ok_or("missing ray scene")?;
        let mut reply = serde_json::json!({"uploaded":uploaded,
            "tlas_mode":format!("{:?}",snapshot.tlas_mode()), "partitions":snapshot.partition_count(),"material_rows":materials.len(),"plugins":plan.passes,
            "history_index":self.renderer.ray_history_index(),
            "lod_error_pixels":lod_error, "lod_instances":result.stats.simplified,
            "lod_pages":result.stats.virtual_pages, "lod_upload_bytes":result.stats.page_upload_bytes,
            "lod_resident_bytes":result.stats.resident_bytes,"lod_acceleration_bytes":result.stats.lod_acceleration_bytes,
            "ray_geometry": if result.stats.ray_clusters>0 {"RtxMegaGeometry"} else {"Tileink"},
            "ray_clusters":result.stats.ray_clusters,"triangles":result.stats.triangles,
            "trace_percent":settings.lighting_rate.percent(),
            "path_roulette":settings.uses_path_roulette(),
            "roulette_threshold":settings.uses_path_roulette().then_some(settings.roulette_threshold),
            "thin_glass_direct_lighting":settings.thin_glass_direct_lighting,
            "orca_active":plan.cache.orca_settings().is_some(),
            "sharc_active":plan.cache.uses_sharc(),
            "nrc_active":self.renderer.nrc_active(),
            "sharc_seed_pixels":if plan.cache.uses_sharc() {
                Some(RadianceCache::orca_seed_count(plan.cache.orca_settings().map_or(RadianceCache::SHARC_SEED_PERCENT,|v|v.0),f.size)?)
            }else{None},
            "orca_seed_percent":seeds.map(|(pct,_,_)|pct),
            "orca_voxel_size":seeds.map(|(_,size,_)|size),
            "orca_seed_pixels":seeds.map(|(_,_,count)|count),
            "orca_effective_percent":seeds.map(|(_,_,count)|100.*f64::from(count)/f64::from(w*h)),
            "subpixel":plan.subpixel_visibility});
        reply["nee_at"] = true.into();
        reply["nee_at_history_index"] = self.renderer.nee_at_history_index().into();
        reply["gpu_pose_programs"] = f.gpu_poses.len().into();
        reply["mega_geometry"] = serde_json::to_value(f.mega)?;
        reply["mega_geometry_usage"] = serde_json::to_value(ctx.mega_geometry_usage())?;
        reply["omm_triangles"] = snapshot.opacity_mapped_triangles().into();
        reply["rr_preset_hint"] = match f.filter {
            Filter::Rtxpt => "Default".into(),
            Filter::RtxptF => "F".into(),
            Filter::Off => serde_json::Value::Null,
        };
        if f.profiling.cluster_diagnostics {
            reply["resident_scene"] = reuse_scene.into();
            let stats = snapshot.stats();
            let bytes = snapshot.acceleration_bytes();
            reply["top_bytes"] = bytes.top.into();
            reply["instance_bytes"] = bytes.instances.into();
            reply["scratch_bytes"] = bytes.scratch.into();
            reply["instance_writes_upper_bound"] = stats.instance_writes.into();
            reply["partitions_touched_upper_bound"] = stats.partitions_touched_upper_bound.into();
            reply["mesh_builds"] = stats.mesh_builds.into();
            reply["mesh_refits"] = stats.mesh_refits.into();
            reply["top_reused"] = stats.top_reused.into();
            reply["scene_update"] = format!("{:?}", stats.update).into();
            reply["template_builds"] = snapshot.cluster_template_builds().into();
            reply["cluster_updates"] = snapshot
                .read_cluster_updates(&SamplingDevice::new(ctx))?
                .into();
            reply["bottom_bytes"] = bytes.bottom.into();
        }
        if let Some(timing) = timing {
            reply["timing"] = timing;
        }
        self.resident = Some(layout);
        self.previous = std::mem::take(&mut f.objects);
        Ok(reply)
    }
}

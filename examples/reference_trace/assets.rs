//! Shared scene data for the reference tracer, Blender and standalone player.
use super::Result;
use glam::Vec3;
use serde::Deserialize;
use std::fs;
use tileink::scene3d::{
    Mesh, Vertex, pbr,
    sampling::{SamplingDevice, scene::GpuEnvironment},
};

#[derive(Deserialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "Independent material, emission and visibility flags in the scene format"
)]
pub(super) struct Surface {
    #[serde(default)]
    pub(super) rtxpt: pbr::RtxptGuides,
    #[serde(default)]
    pub(super) exclude_from_nee: bool,
    #[serde(default)]
    pub(super) front_emission_only: bool,
    #[serde(default)]
    pub(super) name: String,
    pub(super) count: usize,
    pub(super) color: [f32; 3],
    pub(super) rough: f32,
    pub(super) metal: f32,
    pub(super) spec: f32,
    // A separate workflow. RGB is the normal-incidence highlight color,
    // optionally modulated by Surface.rgb with gloss in Surface.a.
    pub(super) spec_gloss: Option<[f32; 3]>,
    pub(super) glass: bool,
    #[serde(default)]
    pub(super) glass_bsdf: bool,
    pub(super) transmission: Option<f32>,
    pub(super) thickness: Option<f32>,
    #[serde(default)]
    pub(super) open_interface: bool,
    pub(super) alpha: Option<f32>,
    pub(super) ior: Option<f32>,
    pub(super) abbe_number: Option<f32>,
    pub(super) texture: Option<usize>,
    pub(super) emission_texture: Option<usize>,
    // Surface (G roughness, B metal), transmission (R), tangent normal.
    #[serde(default)]
    pub(super) data_maps: [Option<usize>; 3],
    pub(super) normal_scale: Option<f32>,
    #[serde(default)]
    pub(super) texture_lod_bias: f32,
    #[serde(default)]
    pub(super) coat: f32,
    #[serde(default)]
    pub(super) coat_roughness: f32,
    #[serde(default)]
    pub(super) sheen: [f32; 3],
    #[serde(default)]
    pub(super) sheen_roughness: f32,
    #[serde(default)]
    pub(super) anisotropy: f32,
    pub(super) attenuation: Option<[f32; 3]>,
    pub(super) distance: Option<f32>,
    #[serde(default)]
    pub(super) emission: [f32; 3],
}
#[derive(Deserialize)]
pub(super) struct Panorama {
    pub(super) size: [u32; 2],
}

pub(super) fn environment(yaw: f32, env: &GpuEnvironment) -> Result<GpuEnvironment> {
    use glam::Quat;
    // Blender Z-up, u = 1/2 - atan2(y, x) / tau. Native +Y is north
    // and u = 0 points along local +X, so map X,Y,Z to -X,Z,Y.
    let q = Quat::from_rotation_z(yaw + std::f32::consts::PI)
        * Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
    Ok(env.rotated(q.to_array())?)
}
impl Panorama {
    pub(super) fn upload(
        &self,
        device: &SamplingDevice,
        dir: &std::path::Path,
    ) -> Result<GpuEnvironment> {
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
    pub(super) fn material(&self) -> pbr::Material {
        let strength = Vec3::from(self.emission).max_element().max(1.);
        let mut mat = pbr::Material {
            rtxpt: self.rtxpt,
            exclude_from_nee: self.exclude_from_nee,
            front_emission_only: self.front_emission_only,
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
            specular_color: self.spec_gloss.unwrap_or([1.; 3]),
            workflow: if self.spec_gloss.is_some() {
                pbr::Workflow::SpecularGlossiness
            } else if self.glass_bsdf {
                pbr::Workflow::GlassBsdf
            } else {
                pbr::Workflow::MetallicRoughness
            },
            ior: self.ior.unwrap_or(1.5),
            abbe_number: self.abbe_number,
            transmission: self.transmission.unwrap_or_else(|| f32::from(self.glass)),
            thickness: self.thickness.unwrap_or_else(|| f32::from(self.glass)),
            open_interface: self.open_interface,
            texture_lod_bias: self.texture_lod_bias,
            normal_scale: self.normal_scale.unwrap_or(1.),
            emissive: self.emission.map(|x| x / strength),
            emissive_strength: strength,
            ..Default::default()
        };
        let [surface, transmission, normal] = self.data_maps;
        for (slot, image) in [
            (pbr::Slot::Base, self.texture),
            (pbr::Slot::Emissive, self.emission_texture),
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
                // A distant highlight depends on the normal averaged over the
                // ray footprint. Both transport and RR consume that same normal.
                minification: if matches!(slot, pbr::Slot::Normal) {
                    pbr::Minification::LinearMipNearest
                } else {
                    pbr::Minification::Linear
                },
                offset: [0.; 2],
                scale: [1.; 2],
                rotation: 0.,
            });
        }
        mat
    }
}
pub(super) fn decode_vertices(part: &[u8]) -> Result<Vec<Vertex>> {
    if part.is_empty() || !part.len().is_multiple_of(96) {
        return Err("incomplete triangle list".into());
    }
    decode_vertex_stream(part)
}

pub(super) fn decode_vertex_stream(part: &[u8]) -> Result<Vec<Vertex>> {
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
pub(super) fn create_mesh(ctx: &tileink::NativeContext, vertices: &[Vertex]) -> Result<Mesh> {
    Ok(Mesh::new(
        ctx,
        vertices,
        &(0..u32::try_from(vertices.len())?).collect::<Vec<_>>(),
    )?)
}
pub(super) fn elapsed(job: tileink::NativeSubmission) -> Result<f64> {
    Ok(job
        .wait_with_gpu_time()?
        .ok_or("GPU timestamps unavailable")?
        .as_secs_f64()
        * 1000.)
}

//! Point diagnostics use the frozen frame. The replay is path #0 of the
//! independent reference sequence, never an inference from the RR image.
use super::super::{RayView, layers};
use super::{ProgressiveReference, Renderer3D, Result, SamplingDevice, invalid, live, output};
use crate::{
    NativeShaderBatch, ShaderBindingKind as B, ShaderPipeline, ShaderResource,
    ShaderResourceKind as R, ShaderTextureFormat as F,
};

type Color = [f32; 3];

/// Scene-linear values and precision at one top-left, zero-based film pixel.
/// RR planes and the replay address are captured with the same frozen camera.
#[derive(Debug, Clone)]
#[cfg_attr(any(feature = "dx12", feature = "vulkan"), derive(serde::Serialize))]
pub struct ReferencePixel {
    pub pixel: [u32; 2],
    pub resolution: [u32; 2],
    pub origin: [u32; 2],
    pub extent: [u32; 2],
    pub sample_count: u32,
    pub seed: u32,
    pub valid: bool,
    pub mean: Color,
    pub luminance: f32,
    pub standard_error: Option<f32>,
    pub relative_noise: Option<f32>,
    /// Dimensionless stability score, not a confidence interval.
    pub confidence: f32,
    pub noise_goal: f32,
    pub raw: Color,
    pub beauty: Color,
    pub rr: Option<ReconstructionPixel>,
    /// One additional, instrumented sample. Not included in the estimate.
    pub replay: ReferenceReplay,
}

/// Actual reconstruction planes before display mapping. Motion in UV units.
#[derive(Debug, Clone)]
#[cfg_attr(any(feature = "dx12", feature = "vulkan"), derive(serde::Serialize))]
pub struct ReconstructionPixel {
    pub input: Color,
    pub filtered: Color,
    pub motion: [f32; 2],
    pub reflection_motion: [f32; 2],
    pub normal: Color,
    pub roughness: f32,
    pub depth: f32,
    pub diffuse_albedo: Color,
    pub specular_albedo: Color,
}

/// Instrumented reference path. A miss can return light with zero vertices.
#[derive(Debug, Clone)]
#[cfg_attr(any(feature = "dx12", feature = "vulkan"), derive(serde::Serialize))]
pub struct ReferenceReplay {
    pub sample_index: u32,
    pub radiance: Color,
    pub events: Vec<ReferenceEvent>,
}

/// One interaction. A volume has no object, triangle or surface normal.
#[derive(Debug, Clone)]
#[cfg_attr(any(feature = "dx12", feature = "vulkan"), derive(serde::Serialize))]
pub struct ReferenceEvent {
    pub bounce: u32,
    pub object: Option<u32>,
    pub primitive: Option<u32>,
    pub position: Color,
    pub distance: f32,
    pub normal: Option<Color>,
    pub base_color: Color,
    pub roughness: Option<f32>,
    pub metallic: Option<f32>,
    pub transmission: Option<f32>,
    pub ior: Option<f32>,
    /// Throughput-weighted contribution of explicit direct light sampling.
    pub next_event: Color,
    pub outgoing: Option<Color>,
    pub transmitted: bool,
    pub delta: bool,
}

const fn rgb(p: [f32; 4]) -> Color {
    [p[0], p[1], p[2]]
}

fn decode_path(rows: &[[f32; 4]]) -> Result<ReferenceReplay> {
    if rows.len() != 7 * 35 || rows[0][3] != 1. {
        return Err(invalid("invalid reference replay"));
    }
    let mut events = Vec::new();
    for (i, row) in rows[7..].as_chunks::<7>().0.iter().enumerate() {
        let hit = row[0];
        if hit[0] == 0. {
            break;
        }
        let surface = hit[0] == 1.;
        let material = row[1];
        let encoding = row[6][3] as u32;
        let flags = encoding.saturating_sub(1);
        let id = |lo: f32, hi: f32| surface.then_some(lo as u32 | ((hi as u32) << 16));
        events.push(ReferenceEvent {
            bounce: i as u32,
            object: id(hit[1], hit[2]),
            primitive: id(material[0], material[1]),
            position: rgb(row[2]),
            distance: row[2][3],
            normal: surface.then(|| rgb(row[3])),
            base_color: rgb(row[4]),
            roughness: surface.then_some(row[3][3]),
            metallic: surface.then_some(hit[3]),
            transmission: surface.then_some(material[2]),
            ior: surface.then_some(material[3]),
            next_event: rgb(row[5]),
            outgoing: (encoding != 0).then(|| rgb(row[6])),
            transmitted: flags & 1 != 0,
            delta: flags & 2 != 0,
        });
    }
    Ok(ReferenceReplay {
        sample_index: 0,
        radiance: rgb(rows[0]),
        events,
    })
}

const PLANES: [(&str, RayView); 8] = [
    ("motion", RayView::Motion),
    ("normal", RayView::Normal),
    ("depth", RayView::Depth),
    ("diffuse", RayView::DiffuseAlbedo),
    ("specular", RayView::SpecularAlbedo),
    ("rrColor", RayView::RrInput),
    ("reflectedMotion", RayView::ReflectionMotion),
    ("rrFiltered", RayView::RrFiltered),
];

fn pipeline(rr: bool) -> Result<ShaderPipeline> {
    let mut source = String::new();
    let mut args = vec![
        ("Pick", B::Uniform(16), 0),
        ("meanFilm", B::Texture, 1),
        ("transport", B::Texture, 2),
        ("beauty", B::Texture, 3),
        ("recordOut", B::WriteTexture(F::Rgba32Float), 4),
    ];
    let mut kinds = vec![R::Buffer];
    kinds.resize(5, R::Texture(F::Rgba32Float));
    if rr {
        source.push_str("#define HAS_RR 1\n");
        for (name, view) in PLANES {
            let index = view
                .rr_plane()
                .ok_or_else(|| invalid("unknown RR source"))?;
            args.push((name, B::Texture, kinds.len()));
            kinds.push(R::Texture(
                crate::native::runtime::reconstruction::RTXPT_FORMATS[index],
            ));
        }
    }
    source.push_str(include_str!(
        "../../../../../shaders/sampling/scene/reference_pixel.hlsl"
    ));
    let pass = output::pass(source, [1, 1, 1], [1, 1, 1], &args)?;
    let resources = kinds
        .into_iter()
        .enumerate()
        .map(|(index, kind)| ShaderResource::External { index, kind })
        .collect();
    ShaderPipeline::new(resources, vec![pass]).map_err(|e| invalid(&e.to_string()))
}

fn precision(pixel: [f32; 4], n: u32, goal: f32) -> (f32, Option<f32>, Option<f32>, f32) {
    let y = pixel[0] * 0.2126 + pixel[1] * 0.7152 + pixel[2] * 0.0722;
    let m2 = pixel[3];
    let count = n as f32;
    let se = (m2 >= 0. && n >= 2).then(|| (m2 / (count * (count - 1.))).sqrt());
    let relative = se.filter(|_| y > 0.).map(|s| s / y);
    let score = relative.map_or(0., |noise| {
        (count / 32.).min(1.) / (1. + (noise / goal).powi(2))
    });
    (y, se, relative, score)
}

impl ProgressiveReference {
    /// Inspect a pixel on demand. Only a tiny record is read back. Replaying
    /// the first sample does not advance the accumulation or temporal history.
    /// # Errors
    /// Invalid coordinates/goal, empty or stale film, or device failure.
    pub fn inspect_pixel(
        &mut self,
        renderer: &Renderer3D,
        pixel: [u32; 2],
        noise_goal: f32,
    ) -> Result<ReferencePixel> {
        let v = live(renderer)?;
        self.window.validate(&v.hits)?;
        let [x, y] = pixel;
        let q = [
            x.wrapping_sub(self.origin[0]),
            y.wrapping_sub(self.origin[1]),
        ];
        if q[0] >= self.size[0] || q[1] >= self.size[1] || !(noise_goal > 0. && noise_goal <= 1.) {
            return Err(invalid(
                "pixel outside the reference region or invalid precision goal",
            ));
        }
        let ctx = &renderer.context;
        let device = SamplingDevice::new(ctx);
        let rr = v.plugins.diagnostic_input(RayView::RrInput).is_some();
        let dst =
            ctx.create_texture_format([if rr { 11 } else { 3 }, 1], 1, false, F::Rgba32Float)?;
        let raw = renderer
            .ray_transport_output()
            .ok_or_else(|| invalid("missing path color"))?;
        let color = renderer
            .ray_output()
            .ok_or_else(|| invalid("missing beauty"))?;
        let mut b = NativeShaderBatch::new(ctx);
        let mut args = vec![
            b.buffer(bytemuck::bytes_of(&[x, y, q[0], q[1]]).to_vec())?,
            b.import_texture(self.mean()?)?,
            b.import_texture(raw)?,
            b.import_texture(color)?,
            b.overwrite_texture(&dst)?,
        ];
        if rr {
            for (_, view) in PLANES {
                args.push(b.import_texture(layers::source(view, &v.transport, &v.plugins)?)?);
            }
        }
        b.record(&pipeline(rr)?, &args)?;
        b.submit()?.wait()?;
        let values = device.read_f32(&dst)?;
        let sample_count = self.samples;
        let (luminance, standard_error, relative_noise, confidence) =
            precision(values[0], sample_count, noise_goal);
        let path = self.window.probe(
            renderer
                .ray_scene()
                .ok_or_else(|| invalid("missing scene"))?,
            &v.hits,
            &v.lights,
            v.settings.bounces,
            pixel,
        )?;
        let replay = decode_path(&device.read_f32(path)?)?;
        Ok(ReferencePixel {
            pixel,
            resolution: v.size,
            origin: self.origin,
            extent: self.size,
            seed: super::super::ReferenceSettings::default().seed,
            valid: values[0][3] >= 0.,
            sample_count,
            mean: rgb(values[0]),
            luminance,
            standard_error,
            relative_noise,
            confidence,
            noise_goal,
            raw: rgb(values[1]),
            beauty: rgb(values[2]),
            replay,
            rr: rr.then(|| ReconstructionPixel {
                motion: [values[3][0], values[3][1]],
                normal: rgb(values[4]),
                roughness: values[4][3],
                depth: values[5][0],
                diffuse_albedo: rgb(values[6]),
                specular_albedo: rgb(values[7]),
                input: rgb(values[8]),
                reflection_motion: [values[9][0], values[9][1]],
                filtered: rgb(values[10]),
            }),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reference_inspector_distinguishes_missing_precision_from_zero_noise() {
        assert_eq!(precision([1., 1., 1., 0.], 1, 0.1).1, None);
        assert_eq!(precision([0.; 4], 64, 0.1).3, 0.);
        assert_eq!(precision([1., 1., 1., -1.], 32, 0.1).3, 0.);
        let (_, se, ratio, confidence) = precision([2., 2., 2., 2.], 2, 0.5);
        assert_eq!(se, Some(1.));
        assert_eq!(ratio, Some(0.5));
        assert_eq!(confidence, 1. / 32.);
        assert_eq!(precision([1., 1., 1., 0.], 32, 0.05).3, 1.);
    }
    #[test]
    fn reference_inspector_replay_ids_and_terminal_events() {
        let mut v = vec![[0.; 4]; 7 * 35];
        assert!(decode_path(&v).is_err());
        v[0][3] = 1.;
        assert!(decode_path(&v).unwrap().events.is_empty());
        v[7] = [1., 3., 512., 0.5];
        v[8] = [65535., 65535., 0.1, 1.2];
        v[13][3] = 4.;
        v[14][0] = 2.;
        let data = decode_path(&v).unwrap();
        assert_eq!(data.events[0].object, Some(33554435));
        assert_eq!(data.events[0].primitive, Some(u32::MAX));
        assert!(data.events[0].delta && data.events[0].transmitted);
        assert_eq!(data.events[1].object, None);
        assert_eq!(data.events[1].outgoing, None);
    }
}

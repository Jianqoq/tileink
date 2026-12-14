//! World-space, unlit strands.
//!
//! Evaluate coverage at the unjittered output
//! pixel after temporal resolve. A strand need not cover any raster sample
//! and cannot borrow the motion vector of whatever lies behind it.
use super::{
    Mat4, NativeContext, NativeError, NativeSubmission, NativeTexture, Renderer3D, Vec3, invalid,
};
use crate::{
    NativeShaderBatch, ShaderBinding, ShaderBindingKind as B, ShaderDispatch, ShaderKernel,
    ShaderPass, ShaderPipeline, ShaderResource, ShaderResourceKind as R, ShaderSources,
    ShaderTextureFormat as F,
};
use glam::{Vec2, Vec4};

/// A straight, round-ended segment with world-space diameter and straight
/// display RGB and alpha in [0,1]. Tessellate curved paths into segments.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Strand {
    pub start: Vec3,
    pub end: Vec3,
    pub diameter: f32,
    pub color: [f32; 4],
}
impl Strand {
    #[must_use]
    pub fn valid(&self) -> bool {
        self.start.is_finite()
            && self.end.is_finite()
            && self.diameter.is_finite()
            && self.diameter > 0.
            && self.color.iter().all(|x| (0.0..=1.).contains(x))
    }
}
impl Renderer3D {
    /// Set explicit PBR-view strands and minimum diameter in output pixels.
    /// Widening reduces opacity proportionally. Triangle meshes are unaffected.
    /// An empty input releases the auxiliary target.
    /// # Errors
    /// Rejects invalid strands, widths outside 0–2 pixels and over 1M segments.
    pub fn set_curves(&mut self, strands: &[Strand], min_pixels: f32) -> Result<(), NativeError> {
        if strands.len() > 1_000_000
            || !(0.0..=2.).contains(&min_pixels)
            || strands.iter().any(|s| !s.valid())
        {
            return Err(invalid("invalid curve segments or minimum width"));
        }
        if strands.is_empty() {
            self.curves = System::default();
        } else {
            self.curves.lines.clear();
            self.curves.lines.extend_from_slice(strands);
            self.curves.min_pixels = min_pixels;
        }
        Ok(())
    }
}
#[derive(Default)]
pub(super) struct System {
    lines: Vec<Strand>,
    min_pixels: f32,
    pass: Option<(NativeTexture, ShaderPipeline)>,
}
type Segment = [[f32; 4]; 3];
fn project(s: &Strand, m: Mat4, half: Vec2) -> Option<Segment> {
    let mut a = m * s.start.extend(1.);
    let mut b = m * s.end.extend(1.);
    // Clip in homogeneous space before dividing. The two depth planes also
    // reject endpoints behind the eye, even for an asymmetric projection.
    for n in [Vec4::Z, Vec4::W - Vec4::Z] {
        let (u, v) = (a.dot(n), b.dot(n));
        if u < 0. && v < 0. {
            return None;
        }
        if u < 0. {
            a = a.lerp(b, u / (u - v));
        } else if v < 0. {
            b = b.lerp(a, v / (v - u));
        }
    }
    if a.w <= 0. || b.w <= 0. {
        return None;
    }
    let width = s.diameter * m.row(1).truncate().length() * half.y;
    let pixel = |v: Vec4| {
        let p = v / v.w;
        [half.x * (1. + p.x), half.y * (1. - p.y), p.z, width / v.w]
    };
    let line = [pixel(a), pixel(b), s.color];
    line.iter().flatten().all(|v| v.is_finite()).then_some(line)
}
/// Compact prefix offsets and indices. Restrict each tile row to the
/// overlapping portion of the segment so long diagonals stay linear in length.
fn bins(lines: &[Segment], cols: u32, rows: u32, min: f32) -> Result<Vec<u32>, NativeError> {
    let mut offsets = vec![0u32; (cols * rows) as usize + 1];
    let mut pairs = Vec::new();
    let tile = |x: f32, n: u32| ((x / 16.).floor() as u32).min(n - 1);
    for (i, &[a, b, _]) in lines.iter().enumerate() {
        let pad = 0.5 * a[3].max(b[3]).max(min) + 1.;
        let (a, b) = if a[1] <= b[1] { (a, b) } else { (b, a) };
        if b[1] + pad < 0. || a[1] - pad > rows as f32 * 16. {
            continue;
        }
        for y in tile(a[1] - pad, rows)..=tile(b[1] + pad, rows) {
            let y0 = (y * 16) as f32;
            let x = |h: f32| {
                a[0] + (b[0] - a[0]) * ((h - a[1]) / (b[1] - a[1]).max(1e-8)).clamp(0., 1.)
            };
            let (l, r) = (x(y0 - pad), x(y0 + 16. + pad));
            if l.max(r) + pad < 0. || l.min(r) - pad > cols as f32 * 16. {
                continue;
            }
            for col in tile(l.min(r) - pad, cols)..=tile(l.max(r) + pad, cols) {
                if pairs.len() >= 8 * 1024 * 1024 {
                    return Err(invalid("curve tile budget exceeded"));
                }
                let id = (y * cols + col) as usize;
                offsets[id] += 1;
                pairs.push((id, i as u32));
            }
        }
    }
    let mut at = offsets.len() as u32;
    for count in &mut offsets {
        let n = *count;
        *count = at;
        at += n;
    }
    let mut data = offsets.clone();
    data.resize(at as usize, 0);
    for (tile, index) in pairs {
        data[offsets[tile] as usize] = index;
        offsets[tile] += 1;
    }
    Ok(data)
}
impl System {
    pub(super) fn prepare(
        &mut self,
        ctx: &NativeContext,
        size: [u32; 2],
        lit: bool,
    ) -> Result<u64, NativeError> {
        if !lit || self.lines.is_empty() {
            self.pass = None;
            return Ok(0);
        }
        if self.pass.as_ref().is_none_or(|(t, _)| t.size != size) {
            self.pass = Some((
                ctx.create_texture(size[0], size[1])?,
                pipeline(size).map_err(|e| invalid(&e.to_string()))?,
            ));
        }
        Ok(4 * u64::from(size[0]) * u64::from(size[1]))
    }
    pub(super) fn input(&self) -> Option<&NativeTexture> {
        self.pass.as_ref().map(|p| &p.0)
    }
    pub(super) fn draw(
        &self,
        ctx: &NativeContext,
        camera: Mat4,
        depth: &NativeTexture,
        out: &NativeTexture,
        scale: u32,
    ) -> Result<NativeSubmission, NativeError> {
        let start = std::time::Instant::now();
        let (scene, kernel) = self
            .pass
            .as_ref()
            .ok_or_else(|| invalid("missing curve target"))?;
        let [w, h] = scene.size;
        let half = Vec2::new(w as f32, h as f32) * 0.5;
        let min = self.min_pixels * scale as f32;
        let mut lines: Vec<_> = self
            .lines
            .iter()
            .filter_map(|s| project(s, camera, half))
            .collect();
        let cols = w.div_ceil(16);
        let tiles = bins(&lines, cols, h.div_ceil(16), min)?;
        if lines.is_empty() {
            lines.push([[0.; 4]; 3]);
        }
        let mut batch = NativeShaderBatch::new(ctx);
        let args = [
            batch.buffer(bytemuck::bytes_of(&[w, h, cols, min.to_bits()]).to_vec())?,
            batch.buffer(bytemuck::cast_slice(&lines).to_vec())?,
            batch.buffer(bytemuck::cast_slice(&tiles).to_vec())?,
            batch.import_texture(scene)?,
            batch.import_texture(depth)?,
            batch.overwrite_texture(out)?,
        ];
        batch.record(kernel, &args)?;
        Ok(batch.submit()?.measured("Curves", start, 0))
    }
}
fn pipeline([w, h]: [u32; 2]) -> Result<ShaderPipeline, crate::ShaderError> {
    let load = |s: &str| s.replace("/* DRAW */", include_str!("../../shaders/curves.hlsli"));
    let sources = ShaderSources {
        hlsl: Some(load(include_str!("../../shaders/curves.hlsl"))),
        metal: Some(load(include_str!("../../shaders/curves.metal"))),
    };
    let bindings = [
        ("params", B::Uniform(16)),
        ("segments", B::ReadBuffer),
        ("tiles", B::ReadBuffer),
        ("scene_map", B::Texture),
        ("depth_map", B::Texture),
        ("out_map", B::WriteTexture(F::Rgba8Unorm)),
    ];
    let kernel = ShaderKernel::new(
        sources,
        "draw_curves",
        [8, 8, 1],
        bindings
            .into_iter()
            .enumerate()
            .map(|(i, (name, kind))| ShaderBinding {
                slot: i as u32,
                name: name.into(),
                kind,
            })
            .collect(),
    )?;
    let t = R::Texture(F::Rgba8Unorm);
    ShaderPipeline::new(
        [R::Buffer, R::Buffer, R::Buffer, t, t, t]
            .into_iter()
            .enumerate()
            .map(|(index, kind)| ShaderResource::External { index, kind })
            .collect(),
        vec![ShaderPass {
            kernel,
            bindings: (0..6).map(|i| (i as u32, i)).collect(),
            dispatch: ShaderDispatch::Groups([w.div_ceil(8), h.div_ceil(8), 1]),
        }],
    )
}
#[test]
fn near_plane_clips_crossing_strands_and_diagonal_bins_stay_sparse() {
    let line = Strand {
        start: Vec3::Z,
        end: -Vec3::Z,
        diameter: 0.001,
        color: [1.; 4],
    };
    let [a, b, _] = project(
        &line,
        glam::camera::rh::proj::directx::perspective(1., 1., 0.1, 100.),
        Vec2::splat(256.),
    )
    .unwrap();
    assert!(a[2].abs() < 1e-4 && b[2] > 0. && a[3] > b[3]);
    let map = bins(&[[[0.; 4], [1024., 1024., 1., 1.], [1.; 4]]], 64, 64, 1.).unwrap();
    assert!(map.len() < 4097 + 64 * 4);
    for i in 0..64 {
        assert!(map[i * 65 + 1] > map[i * 65]);
    }
}

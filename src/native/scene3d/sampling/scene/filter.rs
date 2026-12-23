//! One ray reconstruction stream per viewport. Keep the raw combined image.
//! A sole built-in pass can consume SDK inputs directly from lighting when
//! no other stage reads the reusable split-radiance atlas.
use super::{GpuTransport, GpuVisibility, Result, invalid};
use crate::native::runtime::reconstruction::{
    self as sdk,
    ray_sdk::{Camera, Frame},
};
use crate::{
    NativeError, NativeShaderBatch, NativeSubmission, NativeTexture, ShaderBinding,
    ShaderBindingKind as B, ShaderDispatch, ShaderKernel, ShaderPass, ShaderPipeline,
    ShaderResource, ShaderResourceKind as R, ShaderSources, ShaderTextureFormat as F,
};
use glam::Mat4;
use std::rc::{Rc, Weak};

mod radiance;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u32)]
pub enum RayModel {
    #[default]
    Default = 0,
    D = 4,
    E = 5,
    F = 6,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RayFilter {
    Reblur,
    Relax,
    RayReconstruction(RayModel),
}
impl RayFilter {
    // SDK slot and shader resource. Completed paths can finish in either
    // dispatch. The first interaction alone owns all surface attributes.
    pub(super) const fn radiance_inputs(self) -> &'static [(usize, &'static str)] {
        match self {
            Self::RayReconstruction(_) => &[(5, "rr_specular"), (6, "rr_hdr"), (7, "rr_diffuse")],
            Self::Reblur | Self::Relax => {
                &[(3, "nrd_base"), (4, "nrd_diffuse"), (5, "nrd_specular")]
            }
        }
    }
    pub(super) const fn surface_inputs(self) -> &'static [(usize, &'static str)] {
        match self {
            Self::RayReconstruction(_) => &[
                (0, "rr_motion"),
                (1, "surface_nr"),
                (2, "rr_depth"),
                (3, "surface_base"),
                (4, "surface_f0"),
                (8, "rr_reflection"),
            ],
            Self::Reblur | Self::Relax => &[(0, "nrd_motion"), (1, "nrd_normal"), (2, "nrd_depth")],
        }
    }
}
/// Unjittered camera matrices. Jitter is in pixel units, positive down/right,
/// expressed as a sample offset (opposite to projected image displacement).
#[derive(Clone, Copy)]
pub struct FilterCamera {
    pub view: Mat4,
    pub projection: Mat4,
    pub jitter: [f32; 2],
    pub generation: u64,
}

/// Visibility stores previous minus current *projected* pixels. A positive
/// sample offset shifts projected geometry the opposite way. Cancel that
/// displacement once before either SDK applies its own jitter history.
pub(in crate::native::scene3d) fn jitter_correction(
    current: [f32; 2],
    previous: [f32; 2],
) -> [f32; 2] {
    [previous[0] - current[0], previous[1] - current[1]]
}

#[test]
fn stationary_surface_has_zero_sdk_motion_across_camera_jitter() {
    let current = [0.25, -0.375];
    let previous = [-0.125, 0.25];
    let delta = jitter_correction(current, previous);
    for i in 0..2 {
        assert_eq!(current[i] - previous[i] + delta[i], 0.);
    }
}
#[cfg(all(test, any(feature = "dx12", feature = "vulkan")))]
#[test]
fn rr_separates_reflection_rejection_from_receiver_motion() -> Result<()> {
    use crate::scene3d::sampling::SamplingDevice;
    let api = if cfg!(feature = "dx12") {
        crate::NativeBackend::Dx12
    } else {
        crate::NativeBackend::Vulkan
    };
    let ctx = crate::NativeContext::new(api, &crate::NativeContextOptions::default())?;
    let device = SamplingDevice::new(&ctx);
    let size = [4, 1];
    let mut hits = [[0.; 4]; 16];
    hits[8..12].fill([0.25, 0.25, 0., 0.]);
    hits[12..].fill([0., 0., 1., 1.]);
    let mut lobes = [[0.; 4]; 24];
    // A finite distance survives even when the previous object mismatches.
    // The dominant lobe may instead be transmission.
    lobes[16..18].fill([1., 1., 1., 5.]);
    lobes[19][3] = 65504.;
    lobes[12..16].fill([0., 0., 0., 1e8]);
    lobes[20..24].fill([0., 0., 0., 1e8]);
    let hits = device.upload([4, 4], &hits)?;

    let color = device.upload(size, &[[1.; 4]; 4])?;
    let mut paths = [[1e8, 1e8, 0., 0.]; 4];
    paths[1] = [-1.25, 0.625, 1e8, 1e8];
    let mut motion = [[0.; 4]; 8];
    motion[..4].copy_from_slice(&paths);
    for (guide, specular) in motion[4..].iter_mut().zip(&lobes[16..20]) {
        guide[3] = specular[3];
    }
    // The third receiver has no reflected target. In the shared layout it
    // carries primary sheet illumination. Blue must not become a distance.
    motion[6] = [-1., 0.25, 0.5, 0.75];
    motion[7][0] = 1.;
    // The distance-only producer omits RGB lighting, not either motion
    // vector. The third pixel falls back to the measured glossy distance.
    for i in 0..4 {
        lobes[i][3] = 2.;
        lobes[i + 4][3] = 3.;
    }
    let mut reduced = [[0.; 4]; 16];
    reduced[..4].fill([2., 3., 0., 0.]);
    reduced[4..].copy_from_slice(&lobes[8..20]);
    for (height, mode, values) in [
        (6, 0., &lobes[..]),
        (4, -1., &reduced[..]),
        (1, 0., &reduced[..4]),
    ] {
        let stage = if height == 1 {
            FilterStage::Shared
        } else {
            FilterStage::Prepare
        };
        let kernel = pipeline(RayFilter::RayReconstruction(RayModel::F), size, stage)?;
        // A moving target behind glass must drive both depth and motion,
        // including when the independent reflection was disoccluded.
        let mut optical = motion;
        if height != 1 {
            optical[0][2..].copy_from_slice(&[0.75, -0.375]);
            optical[4] = [1., 2., 3., -7.];
        }
        let optics = device.upload([4, 2], &optical)?;
        let lobes = device.upload([4, height], values)?;
        let mut b = NativeShaderBatch::new(&ctx);
        let params = [[0.0f32, 0., 1., 0.], [0.25, -0.125, mode, 1.]];
        let mut args = vec![
            b.buffer(bytemuck::bytes_of(&params).to_vec())?,
            b.import_texture(&hits)?,
            b.import_texture(&lobes)?,
            b.import_texture(&color)?,
        ];
        for (i, &format) in sdk::RR_FORMATS[..9].iter().enumerate() {
            if height == 1 && RR_SURFACE.contains(&i) {
                continue;
            }
            args.push(b.overwrite_texture(&ctx.create_texture_format(size, 1, false, format)?)?);
        }
        args.push(b.import_texture(&optics)?);
        b.record(&kernel, &args)?;
        // The shared pipeline binds just the six remaining RR outputs.
        for slot in if height == 1 {
            [4, 9, 6, 8, 5]
        } else {
            [4, 12, 9, 11, 6]
        } {
            b.batch
                .readback(args[slot].0)
                .map_err(NativeError::Recording)?;
        }
        if height == 1 {
            // Use the prepared HDR as an identity reconstructor. A single
            // tagged pixel must contribute exactly once, including across
            // its boundary with unmarked pixels and an optical receiver.
            // The shared producer only binds motion, depth, distances and
            // HDR. Reuse its RGBA16F color as the mock SDK result and
            // unused material guides. Slot 8 contains a scalar distance.
            let compose = pipeline(
                RayFilter::RayReconstruction(RayModel::F),
                size,
                FilterStage::Daylight,
            )?;
            let film = b.buffer(bytemuck::bytes_of(&[0.25f32, 0., 0., 0.]).to_vec())?;
            let result =
                b.overwrite_texture(&ctx.create_texture_format(size, 1, false, F::Rgba32Float)?)?;
            b.record(
                &compose,
                &[
                    args[3], args[10], args[7], args[7], film, result, args[7], args[7],
                ],
            )?;
            b.batch.readback(result.0).map_err(NativeError::Recording)?;
        }
        let data = b.submit()?.readback()?;
        // Half-float pairs after jitter removal and conversion to normalized UV.
        // Surface motion is (+.125,+.125). Reflections are respectively
        // rejected, valid (-.25,+.5), untraced and missed.
        let mut flows = [0x3000u16; 8];
        let mut depths = [1.0f32; 4];
        if height != 1 {
            flows[..2].copy_from_slice(&[0x3400, 0xb800]); // (+.25,-.5)
            depths[0] = 7.;
        }
        assert_eq!(data[0], bytemuck::bytes_of(&flows));
        assert_eq!(data[4], bytemuck::bytes_of(&depths));
        assert_eq!(
            data[1],
            bytemuck::bytes_of(&[0x4000u16, 0x4000, 0xb400, 0x3800, 0, 0, 0x4000, 0x4000])
        );
        assert_eq!(data[2], bytemuck::bytes_of(&[5.0f32, 5., 3., 65504.]));
        assert_eq!(data[3], bytemuck::bytes_of(&[2.0f32; 4]));
        if height == 1 {
            // Cubic B-spline integrated at a quarter-pixel shift. The
            // coefficients sum to 384/384, including the dark background.
            for (i, value) in data[5].chunks_exact(16).enumerate() {
                let rgba: [f32; 4] = bytemuck::pod_read_unaligned(value);
                let k = [1., 121., 235., 27.][i] / 384. - f32::from(i == 2);
                for (v, sun) in rgba.into_iter().zip([0.25, 0.5, 0.75, 0.]) {
                    assert!((v - (1. + k * sun)).abs() < 1e-5, "{i} {rgba:?}");
                }
            }
        }
    }
    ctx.check_validation()?;
    Ok(())
}
struct History {
    stream: Weak<()>,
    serial: u64,
    generation: u64,
    frame: Frame,
}
pub struct GpuRayFilter {
    kernel: FilterPass,
    out: NativeTexture,
}
// Normal/roughness, albedo and F0 in the RR SDK's plane order.
const RR_SURFACE: [usize; 3] = [1, 3, 4];

// The built-in pass lends its input attachments to lighting for this
// submission only. Public plugin layouts and output ownership are unchanged.
#[derive(Clone, Copy)]
pub(in crate::native::scene3d) struct FilterInputs<'a> {
    pub(super) method: RayFilter,
    pub(super) planes: &'a [NativeTexture],
    pub(super) view_z: [f32; 4],
    pub(super) shift: [f32; 2],
}
impl RayFilter {
    pub(super) const fn input_count(self) -> usize {
        if matches!(self, Self::RayReconstruction(_)) {
            sdk::RR_FORMATS.len() - 1
        } else {
            6
        }
    }
}

#[test]
fn fused_filter_writes_each_sdk_input_once() {
    for method in [
        RayFilter::RayReconstruction(RayModel::F),
        RayFilter::Reblur,
        RayFilter::Relax,
    ] {
        let mut slots = vec![false; method.input_count()];
        let mut bindings = std::collections::HashSet::new();
        for &(i, name) in method
            .surface_inputs()
            .iter()
            .chain(method.radiance_inputs())
        {
            assert!(
                !std::mem::replace(&mut slots[i], true),
                "{method:?} slot {i}"
            );
            assert!(bindings.insert(name));
        }
        assert!(slots.into_iter().all(|written| written));
    }
}

pub(in crate::native::scene3d) struct FilterPass {
    session: Rc<sdk::Session>,
    prepare: ShaderPipeline,
    shared_prepare: Option<ShaderPipeline>,
    pub(in crate::native::scene3d) method: RayFilter,
    compose: ShaderPipeline,
    daylight: Option<ShaderPipeline>,
    direct_compose: Option<ShaderPipeline>,
    planes: Vec<NativeTexture>,
    pending: Option<History>,
    history: Option<History>,
}
impl GpuRayFilter {
    /// # Errors
    /// Rejects missing SDKs or unsupported hardware without falling back silently.
    pub fn new(primary: &GpuVisibility, method: RayFilter) -> Result<Self> {
        let (device, size) = primary.extent();
        Ok(Self {
            kernel: FilterPass::new(&device.context, size, method)?,
            out: super::super::resident::texture(device, size)?,
        })
    }
    pub fn reset(&mut self) {
        self.kernel.reset();
    }
    #[must_use]
    pub fn output(&self) -> Option<&NativeTexture> {
        self.kernel.history.as_ref().map(|_| &self.out)
    }
    /// # Errors
    /// Requires split signals and visibility from the same submission chain.
    pub fn run(
        &mut self,
        primary: &GpuVisibility,
        transport: &GpuTransport,
        camera: FilterCamera,
    ) -> Result<NativeSubmission> {
        let mut batch = NativeShaderBatch::new(&self.out.context);
        let color = transport
            .output()
            .ok_or_else(|| invalid("missing transport output"))?;
        let output = batch.overwrite_texture(&self.out)?;
        self.kernel.record(
            &mut batch,
            RayFrame {
                color,
                primary,
                transport,
                camera,
                output,
            },
        )?;
        let job = batch.submit()?;
        self.kernel.accepted();
        Ok(job)
    }
}
use crate::scene3d::pbr::plugins::{
    RayFrame, RayPass, ReconstructionTargets, create_surface_target,
};
impl FilterPass {
    fn previous(&self, primary: &GpuVisibility, generation: u64) -> Option<&History> {
        self.history.as_ref().filter(|h| {
            h.stream.ptr_eq(&Rc::downgrade(&primary.stream))
                && h.serial.wrapping_add(1) == primary.serial
                && h.generation == generation
        })
    }
    pub(in crate::native::scene3d) fn inputs(
        &self,
        primary: &GpuVisibility,
        camera: FilterCamera,
    ) -> FilterInputs<'_> {
        let previous = self
            .previous(primary, camera.generation)
            .map_or(camera.jitter, |h| h.frame.current.jitter);
        FilterInputs {
            method: self.method,
            planes: &self.planes[..self.method.input_count()],
            view_z: camera.view.row(2).to_array(),
            shift: jitter_correction(camera.jitter, previous),
        }
    }
    pub(in crate::native::scene3d) fn new(
        ctx: &crate::NativeContext,
        size: [u32; 2],
        method: RayFilter,
    ) -> Result<Self> {
        let preset = match method {
            RayFilter::RayReconstruction(m) => Some(m as u32),
            _ => None,
        };
        let rr = preset.is_some();
        let session = sdk::Session::filter(ctx, size, preset, method == RayFilter::Relax)
            .ok_or_else(|| invalid("ray reconstruction unavailable"))?;
        let planes = (0..session.image_count())
            .map(|i| {
                if rr && RR_SURFACE.contains(&i) {
                    debug_assert_eq!(sdk::RR_FORMATS[i], F::Rgba16Float);
                    return create_surface_target(ctx, size);
                }
                ctx.create_texture_format(
                    size,
                    1,
                    false,
                    if rr {
                        sdk::RR_FORMATS[i]
                    } else if i == 1 {
                        F::Rgb10a2Unorm
                    } else {
                        F::Rgba16Float
                    },
                )
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Self {
            session,
            prepare: pipeline(method, size, FilterStage::Prepare)?,
            shared_prepare: rr
                .then(|| pipeline(method, size, FilterStage::Shared))
                .transpose()?,
            method,
            compose: pipeline(method, size, FilterStage::Compose)?,
            daylight: None,
            direct_compose: None,
            planes,
            history: None,
            pending: None,
        })
    }
}
impl RayPass for FilterPass {
    fn reconstruction_targets(&self) -> Option<ReconstructionTargets<'_>> {
        Some(ReconstructionTargets(self))
    }

    fn surface_targets(&self) -> Option<[&NativeTexture; 3]> {
        (!self.session.nrd()).then(|| RR_SURFACE.map(|i| &self.planes[i]))
    }

    fn scratch_bytes_per_pixel(&self) -> u32 {
        if self.session.nrd() {
            68
        } else {
            sdk::RR_FORMATS
                .iter()
                .map(|f| f.bytes_per_pixel() as u32)
                .sum()
        }
    }
    fn reset(&mut self) {
        self.history = None;
        self.pending = None;
    }
    fn history_index(&self) -> Option<u32> {
        self.history.as_ref().map(|h| h.frame.index)
    }
    fn accepted(&mut self) {
        self.history = self.pending.take();
    }
    fn record(&mut self, b: &mut NativeShaderBatch, input: RayFrame<'_>) -> Result<()> {
        let RayFrame {
            primary,
            transport,
            camera,
            output,
            ..
        } = input;
        let encoded = transport.direct_filter(primary) == Some(self.method);
        let secondary = transport.optical_motion();
        let direct_nrd = encoded && self.session.nrd();
        let split = if encoded {
            if direct_nrd {
                None
            } else {
                Some(secondary.ok_or_else(|| invalid("missing optical history"))?)
            }
        } else {
            Some(transport.matching_split(primary)?)
        };
        let (_, size) = primary.extent();
        if size != self.session.size
            || [camera.view, camera.projection]
                .iter()
                .any(|m| !m.is_finite() || m.determinant() == 0.)
            || !camera.jitter.iter().all(|v| v.is_finite() && v.abs() <= 1.)
        {
            return Err(invalid("invalid ray filter camera or extent"));
        }
        let current = Camera {
            view: camera.view.to_cols_array(),
            projection: camera.projection.to_cols_array(),
            jitter: camera.jitter,
        };
        let stream = Rc::downgrade(&primary.stream);
        let history = self.previous(primary, camera.generation);
        let previous = history.map_or(current, |h| h.frame.current);
        let frame = Frame {
            current,
            previous,
            index: history.map_or(0, |h| h.frame.index.wrapping_add(1)),
            sun: [0.; 3],
        };

        let shared =
            !encoded && !self.session.nrd() && split.is_some_and(|s| s.size().1 == size[1]);
        if shared && secondary.is_none() {
            return Err(invalid("shared surface guides require optical distances"));
        }
        let combined = b.import_texture(
            transport
                .output()
                .ok_or_else(|| invalid("missing radiance"))?,
        )?;
        let mut img = Vec::with_capacity(self.planes.len());
        for (i, plane) in self.planes.iter().enumerate() {
            img.push(
                if (encoded && i < self.method.input_count())
                    || (shared && RR_SURFACE.contains(&i))
                    || (self.session.nrd() && i >= 7 && history.is_some())
                {
                    b.import_texture(plane)?
                } else {
                    b.overwrite_texture(plane)?
                },
            );
        }
        let lobes = if let Some(t) = split {
            b.import_texture(t)?
        } else {
            combined
        };
        let mut optics = lobes;
        if !encoded {
            let [x, y] = jitter_correction(current.jitter, previous.jitter);
            let shift = [
                x,
                y,
                if split.is_some_and(|s| s.size().1 == size[1] * 4) {
                    -1.
                } else {
                    f32::from(transport.has_coverage())
                },
                f32::from(secondary.is_some()),
            ];
            let params =
                b.buffer(bytemuck::bytes_of(&[camera.view.row(2).to_array(), shift]).to_vec())?;
            let vis = b.import_texture(primary.hits())?;
            let mut args = vec![params, vis, lobes, combined];
            if self.session.nrd() {
                args.extend_from_slice(&img[..6]);
            } else {
                // Keep SDK plane order. The shared pipeline has no UAVs for the
                // three textures already written by the first lighting dispatch.
                for (i, &image) in img[..img.len() - 1].iter().enumerate() {
                    if !shared || !RR_SURFACE.contains(&i) {
                        args.push(image);
                    }
                }
                // A manually configured transport may omit the optical atlas.
                // shift.w prevents reads from the placeholder in that case.
                if let Some(secondary) = secondary {
                    optics = b.import_texture(secondary)?;
                }
                args.push(optics);
            }
            let prepare = if shared {
                self.shared_prepare
                    .as_ref()
                    .ok_or_else(|| invalid("missing RR producer"))?
            } else {
                &self.prepare
            };
            b.record(prepare, &args)?;
        }
        b.batch
            .reconstruct(sdk::Pass {
                session: Rc::clone(&self.session),
                params: sdk::Parameters::Filter(Box::new(frame)),
                images: img.iter().map(|v| v.0).collect(),
            })
            .map_err(NativeError::Recording)?;

        let mut resolve = vec![combined];
        if !direct_nrd {
            resolve.push(lobes);
        }
        resolve.push(img[3]);
        if self.session.nrd() {
            resolve.extend([img[7], img[8]]);
        } else {
            resolve.push(img[img.len() - 1]);
        }
        let compose = if direct_nrd {
            if let Some(kernel) = &self.direct_compose {
                kernel
            } else {
                self.direct_compose
                    .insert(pipeline(self.method, size, FilterStage::DirectNrd)?)
            }
        } else if (shared || encoded) && transport.has_daylight() {
            // Share the already bound optical atlas. Convert the SDK sample
            // offset back to the displacement of projected geometry.
            resolve[1] = optics;
            let [x, y] = current.jitter;
            resolve.push(b.buffer(bytemuck::bytes_of(&[-x, -y, 0., 0.]).to_vec())?);
            if let Some(kernel) = &self.daylight {
                kernel
            } else {
                self.daylight
                    .insert(pipeline(self.method, size, FilterStage::Daylight)?)
            }
        } else {
            &self.compose
        };
        resolve.push(output);
        if !self.session.nrd() {
            // Measure the signal actually presented to RR. The combined
            // image can also contain daylight that bypassed reconstruction.
            resolve.extend([img[6], img[4]]);
        }
        b.record(compose, &resolve)?;
        self.history = None;
        self.pending = Some(History {
            stream,
            serial: primary.serial,
            generation: camera.generation,
            frame,
        });
        Ok(())
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum FilterStage {
    Prepare,
    Shared,
    Compose,
    Daylight,
    DirectNrd,
}
fn pipeline(method: RayFilter, [w, h]: [u32; 2], stage: FilterStage) -> Result<ShaderPipeline> {
    let daylight = stage == FilterStage::Daylight;
    let direct_nrd = stage == FilterStage::DirectNrd;
    let compose = stage == FilterStage::Compose || daylight || direct_nrd;
    let shared = stage == FilterStage::Shared;
    let rr = matches!(method, RayFilter::RayReconstruction(_));
    let (entry, code, names, write) = if compose {
        let mut names = vec!["combined", "lobes", "tint", "filtered"];
        if daylight {
            names.push("Film");
        } else if !rr {
            names.push("gloss");
        }
        let write = names.len();
        names.push("result");
        (
            "compose",
            include_str!("../../../../shaders/sampling/scene/filter_compose.hlsl"),
            names,
            write,
        )
    } else {
        let mut names = vec![
            "Params",
            "visibility",
            "lobes",
            "combined",
            "motion_out",
            "normal_out",
            "depth_out",
            "albedo_out",
            "diffuse_out",
            "spec_out",
        ];
        if rr {
            names.extend(["hdr_out", "distance_out", "reflection_out", "optics"]);
        }
        (
            "prepare",
            concat!(
                include_str!("../../../../shaders/sampling/scene/filter_encode.hlsli"),
                include_str!("../../../../shaders/sampling/scene/filter.hlsl")
            ),
            names,
            4,
        )
    };
    let source = format!(
        "#define DIRECT_NRD {}\n#define DAYLIGHT {}\n#define SHARED_SURFACE {}\n#define RR {}\n#define RELAX {}\n#define OUTPUT u{write}\n#define RR_CELL {}\n{code}",
        u8::from(direct_nrd),
        u8::from(daylight),
        u8::from(shared),
        u8::from(rr),
        u8::from(method == RayFilter::Relax),
        radiance::CELL
    );
    let mut resources = Vec::new();
    let mut bindings = Vec::new();
    // Shader registers stay fixed. External resource indices stay dense.
    for (i, name) in names.iter().enumerate() {
        if direct_nrd && *name == "lobes" {
            continue;
        }
        if shared && i >= 4 && RR_SURFACE.contains(&(i - 4)) {
            continue;
        }
        let format =
            if (compose && (i < 2 || i == write)) || (!compose && (i < 4 || *name == "optics")) {
                F::Rgba32Float
            } else if !compose && rr {
                sdk::RR_FORMATS[i - 4]
            } else if !compose && i == 5 {
                F::Rgb10a2Unorm
            } else {
                F::Rgba16Float
            };
        let (kind, usage) = if *name == "Film" {
            (B::Uniform(16), R::Buffer)
        } else if !compose && i == 0 {
            (B::Uniform(32), R::Buffer)
        } else {
            (
                if i >= write && *name != "optics" {
                    B::WriteTexture(format)
                } else {
                    B::Texture
                },
                R::Texture(format),
            )
        };
        bindings.push(ShaderBinding {
            slot: i as u32,
            name: (*name).into(),
            kind,
        });
        resources.push(ShaderResource::External {
            index: resources.len(),
            kind: usage,
        });
    }
    let mut slots: Vec<_> = bindings
        .iter()
        .enumerate()
        .map(|(i, b)| (b.slot, i))
        .collect();
    let mut passes = Vec::new();
    if rr && compose {
        let field = radiance::measure([w, h], &mut resources, &mut passes)?;
        bindings.push(ShaderBinding {
            slot: 6,
            name: "residual".into(),
            kind: B::Texture,
        });
        slots.push((6, field));
    }
    let kernel = ShaderKernel::new(
        ShaderSources {
            hlsl: Some(source),
            metal: None,
        },
        entry,
        [8, 8, 1],
        bindings,
    )
    .map_err(|e| invalid(&e.to_string()))?;
    passes.push(ShaderPass {
        kernel,
        bindings: slots,
        dispatch: ShaderDispatch::Groups([w.div_ceil(8), h.div_ceil(8), 1]),
    });
    ShaderPipeline::new(resources, passes).map_err(|e| invalid(&e.to_string()))
}

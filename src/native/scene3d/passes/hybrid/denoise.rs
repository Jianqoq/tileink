//! SIGMA, RELAX and REBLUR share motion, normal and depth guides and
//! transient input/output images. Each owns an independent history.
use super::bindings::Frame;
use crate::native::runtime::reconstruction::{
    Parameters, Pass as External, Session,
    nrd_sdk::{self, Camera, Signal},
};
use crate::scene3d::{
    hybrid::{Denoiser, NrdSettings, Settings, ViewMode, program::Pass},
    passes::Result,
    sampling::{
        SamplingDevice,
        scene::{Light, LightKind},
    },
};
use crate::{
    NativeError, NativeShaderBatch, NativeShaderResource as Res, NativeTexture, ShaderTextureFormat,
};
use std::rc::Rc;

#[derive(Default)]
pub(in crate::native::scene3d) struct Filters {
    request: [Option<Signal>; 3],
    sessions: [Option<Rc<Session>>; 3],
    checkerboard: bool,
    guides: Option<Box<Images>>,
    last: Option<Camera>,
}

struct Images {
    motion: NativeTexture,
    normal: NativeTexture,
    depth: NativeTexture,
    input: NativeTexture,
    output: NativeTexture,
}

pub(in crate::native::scene3d) struct Bindings {
    pub guides: [Res; 3],
    pub input: Res,
    output: Res,
    current: Camera,
    previous: Camera,
    index: u32,
    checkerboard_phase: u32,
    sun: [f32; 3],
    filters: NrdSettings,
}

#[derive(Clone, Copy)]
pub(in crate::native::scene3d) struct FrameCamera {
    pub current: Camera,
    pub history: bool,
    pub key: Option<Light>,
    pub index: u32,
    pub settings: NrdSettings,
}

impl Filters {
    pub fn configure(
        &mut self,
        device: &SamplingDevice,
        size: [u32; 2],
        settings: &Settings,
        has_key_light: bool,
        noisy_direct: bool,
    ) -> Result<[Denoiser; 3]> {
        let mut requested = [settings.shadows, settings.specular, settings.diffuse];
        let checkerboard = settings.nrc.is_some_and(|nrc| nrc.checkerboard)
            && settings.view == ViewMode::Beauty
            && size[0] >= 2
            && nrd_sdk::available(Signal::DiffuseCheckerboard, &settings.filters.nrd);
        if !noisy_direct && !checkerboard {
            requested[2] = Denoiser::Off;
        }
        if !has_key_light || settings.direct.angular_radius <= 0. {
            requested[0] = Denoiser::Off;
        }
        if settings.reflections.is_none() || settings.view == ViewMode::ReflectionSource {
            requested[1] = Denoiser::Off;
        }
        let ctx = &device.context;
        let diffuse = if checkerboard {
            Signal::DiffuseCheckerboard
        } else {
            Signal::Diffuse
        };
        for (i, signal) in [Signal::Penumbra, Signal::Specular, diffuse]
            .into_iter()
            .enumerate()
        {
            let request = (requested[i].requests_nrd()
                && nrd_sdk::available(signal, &settings.filters.nrd))
            .then_some(signal);
            if request != self.request[i] {
                self.request[i] = request;
                self.sessions[i] = request.and_then(|signal| Session::denoise(ctx, size, signal));
                if i == 2 {
                    self.checkerboard =
                        request == Some(Signal::DiffuseCheckerboard) && self.sessions[i].is_some();
                }
                if noisy_direct
                    && request == Some(Signal::DiffuseCheckerboard)
                    && !self.checkerboard
                {
                    self.sessions[i] = Session::denoise(ctx, size, Signal::Diffuse);
                }
                self.last = None;
            }
            requested[i] = if self.sessions[i].is_some() {
                Denoiser::Nrd
            } else {
                Denoiser::Off
            };
        }
        if self.sessions.iter().all(Option::is_none) {
            self.guides = None;
        } else if self.guides.is_none() {
            let half =
                || ctx.create_texture_format(size, 1, false, ShaderTextureFormat::Rgba16Float);
            self.guides = Some(Box::new(Images {
                motion: half()?,
                normal: ctx.create_texture_format(
                    size,
                    1,
                    false,
                    ShaderTextureFormat::Rgb10a2Unorm,
                )?,
                depth: half()?,
                input: half()?,
                output: half()?,
            }));
        }
        Ok(requested)
    }

    pub const fn checkerboard(&self) -> bool {
        self.checkerboard
    }

    pub fn bytes(&self) -> u64 {
        self.guides.as_ref().map_or(0, |g| {
            u64::from(g.motion.size[0]) * u64::from(g.motion.size[1]) * 36
        })
    }

    pub fn begin(
        &mut self,
        b: &mut NativeShaderBatch,
        input: FrameCamera,
    ) -> Result<Option<Bindings>> {
        let Some(images) = self.guides.as_deref() else {
            return Ok(None);
        };
        let motion = b.overwrite_texture(&images.motion)?;
        let normal = b.overwrite_texture(&images.normal)?;
        let depth = b.overwrite_texture(&images.depth)?;
        let current = input.current;
        let previous = self.last.filter(|_| input.history);
        self.last = Some(current);
        let sun = match input.key.map(|key| key.kind) {
            Some(LightKind::Directional { direction }) => {
                -glam::Vec3::from_array(direction).normalize()
            }
            _ => glam::Vec3::Y,
        };
        Ok(Some(Bindings {
            guides: [motion, normal, depth],
            input: b.overwrite_texture(&images.input)?,
            output: b.overwrite_texture(&images.output)?,
            current,
            previous: previous.unwrap_or(current),
            index: if previous.is_some() { input.index } else { 0 },
            checkerboard_phase: input.index & 1,
            sun: sun.to_array(),
            filters: input.settings,
        }))
    }

    pub fn shadow(
        &self,
        batch: &mut NativeShaderBatch,
        guide: Option<&Bindings>,
    ) -> Result<Option<Res>> {
        self.record(batch, guide, Signal::Penumbra)
    }

    pub fn specular(
        &self,
        batch: &mut NativeShaderBatch,
        guide: Option<&Bindings>,
    ) -> Result<Option<Res>> {
        self.record(batch, guide, Signal::Specular)
    }

    pub fn pack_diffuse(
        batch: &mut NativeShaderBatch,
        frame: &mut Frame<'_>,
        guide: &Bindings,
        [geometry, direct, receivers, ray, distance]: [Res; 5],
    ) -> Result<()> {
        let args = [
            geometry,
            direct,
            receivers,
            ray,
            distance,
            guide.guides[2],
            guide.input,
        ];
        frame.multi(batch, Pass::DiffuseSignal, &args)
    }

    pub fn diffuse(
        &self,
        batch: &mut NativeShaderBatch,
        guide: Option<&Bindings>,
    ) -> Result<Option<Res>> {
        self.record(batch, guide, Signal::Diffuse)
    }

    fn record(
        &self,
        b: &mut NativeShaderBatch,
        targets: Option<&Bindings>,
        signal: Signal,
    ) -> Result<Option<Res>> {
        let index = match signal {
            Signal::Penumbra => 0,
            Signal::Specular => 1,
            Signal::Diffuse | Signal::DiffuseCheckerboard => 2,
        };
        let (Some(t), Some(session)) = (targets, &self.sessions[index]) else {
            return Ok(None);
        };
        let [motion, normal, z] = t.guides;
        b.batch
            .reconstruct(External {
                session: Rc::clone(session),
                params: Parameters::Denoise(Box::new(nrd_sdk::Frame {
                    current: t.current,
                    previous: t.previous,
                    sun: t.sun,
                    index: t.index,
                    filters: t.filters,
                    checkerboard_phase: t.checkerboard_phase,
                })),
                images: Box::new([motion.0, normal.0, z.0, t.input.0, t.output.0]),
            })
            .map_err(NativeError::Recording)?;
        Ok(Some(t.output))
    }
}

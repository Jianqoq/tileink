//! SIGMA, RELAX and REBLUR share motion, normal and depth guides and
//! transient input/output images. Each owns an independent history.
use super::{
    Denoiser, LightKind, Result, SamplingDevice,
    frame::{Frame, Input},
    program::Pass,
};
use crate::native::runtime::reconstruction::{
    Parameters, Pass as External, Session,
    nrd_sdk::{self, Camera, Signal},
};
use crate::{
    NativeError, NativeShaderBatch, NativeShaderResource as Res, NativeTexture, ShaderTextureFormat,
};
use std::rc::Rc;

#[derive(Default)]
pub(super) struct Filters {
    request: [bool; 3],
    sessions: [Option<Rc<Session>>; 3],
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

pub(super) struct Bindings {
    guides: [Res; 3],
    input: Res,
    output: Res,
    current: Camera,
    previous: Camera,
    index: u32,
    sun: [f32; 3],
    filters: super::NrdSettings,
}

impl Filters {
    pub fn configure(
        &mut self,
        device: &SamplingDevice,
        size: [u32; 2],
        frame: &Input<'_>,
        noisy_direct: bool,
    ) -> Result<[Denoiser; 3]> {
        let settings = frame.settings;
        let mut requested = [settings.shadows, settings.specular, settings.diffuse];
        if !noisy_direct {
            requested[2] = Denoiser::Off;
        }
        if frame.key.is_none() || settings.direct.angular_radius <= 0. {
            requested[0] = Denoiser::Off;
        }
        if settings.reflections.is_none() {
            requested[1] = Denoiser::Off;
        }
        let ctx = &device.context;
        for (i, signal) in [Signal::Penumbra, Signal::Specular, Signal::Diffuse]
            .into_iter()
            .enumerate()
        {
            let enable =
                requested[i] == Denoiser::Nrd && nrd_sdk::available(signal, &settings.filters.nrd);
            if enable != self.request[i] {
                self.request[i] = enable;
                self.sessions[i] = if enable {
                    Session::denoise(ctx, size, signal)
                } else {
                    None
                };
                self.last = None;
            }
            if self.sessions[i].is_none() {
                requested[i] = requested[i].fallback();
            }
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

    pub fn bytes(&self) -> u64 {
        self.guides.as_ref().map_or(0, |g| {
            u64::from(g.motion.size[0]) * u64::from(g.motion.size[1]) * 36
        })
    }

    pub fn begin(
        &mut self,
        b: &mut NativeShaderBatch,
        frame: &mut Frame<'_>,
        input: &Input<'_>,
        receivers: Res,
        g: Res,
    ) -> Result<Option<Bindings>> {
        let Some(images) = self.guides.as_deref() else {
            return Ok(None);
        };
        let motion = b.overwrite_texture(&images.motion)?;
        let normal = b.overwrite_texture(&images.normal)?;
        let depth = b.overwrite_texture(&images.depth)?;
        frame.multi(
            b,
            Pass::DenoiseGuides,
            &[receivers, g, motion, normal, depth],
        )?;
        let current = Camera {
            view: input.view.camera.to_cols_array(),
            projection: input.projection.to_cols_array(),
            jitter: input.jitter.map(|j| -j),
        };
        let previous = self.last.filter(|_| input.previous.is_some());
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
            sun: sun.to_array(),
            filters: input.settings.filters.nrd,
        }))
    }

    pub fn record(
        &self,
        b: &mut NativeShaderBatch,
        frame: &mut Frame<'_>,
        targets: Option<&Bindings>,
        signal: Signal,
        source: [Res; 2],
    ) -> Result<Option<Res>> {
        let (index, pass) = match signal {
            Signal::Penumbra => (0, Pass::Penumbra),
            Signal::Specular => (1, Pass::Specular),
            Signal::Diffuse => (2, Pass::Diffuse),
        };
        let (Some(t), Some(session)) = (targets, &self.sessions[index]) else {
            return Ok(None);
        };
        frame.multi(b, pass, &[source[0], source[1], t.input])?;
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
                })),
                images: Box::new([motion.0, normal.0, z.0, t.input.0, t.output.0]),
            })
            .map_err(NativeError::Recording)?;
        Ok(Some(t.output))
    }
}

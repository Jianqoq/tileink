//! SIGMA, RELAX and REBLUR share motion, normal and depth guides and
//! transient input/output images. Each owns an independent history.
use super::{Denoiser, NrdDiffuse, Result, SamplingDevice, frame::Input};
use crate::native::runtime::reconstruction::{
    Parameters, Pass as External, Session,
    nrd_sdk::{self, Camera, Signal, tuning::MaterialSeparation},
};
use crate::{
    NativeError, NativeShaderBatch, NativeShaderResource as Res, NativeTexture, ShaderTextureFormat,
};
use std::rc::Rc;

pub(super) use nrd_sdk::supports_confidence;

impl NrdDiffuse {
    pub(super) const fn signal(self) -> Signal {
        match self {
            Self::Relax => Signal::DiffuseRelax,
            Self::Reblur => Signal::DiffuseReblur,
        }
    }
}

#[derive(Default)]
pub(super) struct Filters {
    diffuse_filter: NrdDiffuse,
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
    pub guides: [Res; 3],
    pub input: Res,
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
        if !frame.key.is_some_and(|key| key.radius > 0.) {
            requested[0] = Denoiser::Off;
        }
        if settings.reflections.is_none() || settings.view == super::ViewMode::ReflectionSource {
            requested[1] = Denoiser::Off;
        }
        let ctx = &device.context;
        if self.diffuse_filter != settings.diffuse_filter {
            self.request[2] = false;
            self.sessions[2] = None;
            self.diffuse_filter = settings.diffuse_filter;
            self.last = None;
        }
        let signals = [
            Signal::Penumbra,
            Signal::Specular,
            self.diffuse_filter.signal(),
        ];
        for (i, signal) in signals.into_iter().enumerate() {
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
        input: &Input<'_>,
    ) -> Result<Option<Bindings>> {
        let Some(images) = self.guides.as_deref() else {
            return Ok(None);
        };
        let motion = b.overwrite_texture(&images.motion)?;
        let normal = b.overwrite_texture(&images.normal)?;
        let depth = b.overwrite_texture(&images.depth)?;
        let current = Camera {
            view: input.view.camera.to_cols_array(),
            projection: input.projection.to_cols_array(),
            jitter: input.jitter.map(|j| -j),
        };
        let previous = self.last.filter(|_| input.previous.is_some());
        self.last = Some(current);
        let sun = input.key.map_or(glam::Vec3::Y, |key| key.toward);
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
        targets: Option<&Bindings>,
        signal: Signal,
        confidence: Option<Res>,
        refraction: bool,
    ) -> Result<Option<Res>> {
        let index = match signal {
            Signal::Penumbra => 0,
            Signal::Specular => 1,
            Signal::DiffuseRelax | Signal::DiffuseReblur => 2,
        };
        let (Some(t), Some(session)) = (targets, &self.sessions[index]) else {
            return Ok(None);
        };
        let [motion, normal, z] = t.guides;
        let mut filters = t.filters;
        if refraction && filters.reblur.material_floor == MaterialSeparation::None {
            // H39. Medium boundaries keep their own class even when the user
            // allows mixing between the ordinary opaque material classes.
            filters.reblur.material_floor = MaterialSeparation::ThinOnly;
        }
        let frame = Box::new(nrd_sdk::Frame {
            current: t.current,
            previous: t.previous,
            sun: t.sun,
            index: t.index,
            filters,
        });
        let mut images = vec![motion.0, normal.0, z.0, t.input.0];
        images.extend(confidence.map(|hint| hint.0));
        images.push(t.output.0);
        b.batch
            .reconstruct(External {
                session: Rc::clone(session),
                params: if confidence.is_some() {
                    Parameters::DenoiseConfidence(frame)
                } else {
                    Parameters::Denoise(frame)
                },
                images: images.into_boxed_slice(),
            })
            .map_err(NativeError::Recording)?;
        Ok(Some(t.output))
    }
}

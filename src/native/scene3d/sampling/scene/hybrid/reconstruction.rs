//! One reconstruction per view. Vendor upscalers consume the same unfiltered
//! HDR and motion as TSR and own their own history. No TAA before or after.
use super::{
    AntiAliasing as Aa, Result, SamplingDevice,
    frame::{Frame, Input},
    program::Pass,
};
use crate::native::runtime::reconstruction::{
    Camera, Frame as Sample, Parameters, Pass as Upscale, Session,
};
use crate::scene3d::sampling::resident::texture;
use crate::{
    NativeError, NativeShaderBatch, NativeShaderResource as Res, NativeTexture, ShaderTextureFormat,
};
use std::{rc::Rc, time::Instant};

#[derive(Default)]
pub(super) enum Reconstruction {
    #[default]
    Off,
    Tsr {
        requested: Aa,
        pair: [NativeTexture; 2],
    },
    External(Box<External>),
}

pub(super) struct OpticalGuides {
    pub psr: Res,
    pub coverage: Option<Res>,
    pub mirror_history: bool,
}

impl OpticalGuides {
    pub fn supports_coverage(mode: Aa) -> bool {
        mode == Aa::SuperResolution(crate::scene3d::SuperResolution::Dlaa)
    }
}

pub(super) struct External {
    mode: Aa,
    session: Rc<Session>,
    motion: NativeTexture,
    depth: NativeTexture,
    color: NativeTexture,
    result: NativeTexture,
    linear: NativeTexture,
    last: Option<Instant>,
}

impl Reconstruction {
    fn new(device: &SamplingDevice, mode: Aa, input: [u32; 2], size: [u32; 2]) -> Result<Self> {
        let ctx = &device.context;
        let engine = match mode {
            Aa::Off => return Ok(Self::Off),
            Aa::SuperResolution(sr) if sr.fsr() => Session::fsr(ctx, input, size),
            Aa::SuperResolution(sr) => Session::dlss(ctx, input, size, sr.ngx()),
            Aa::Tsr => None,
        };
        let Some(session) = engine else {
            // Remember unavailable requests, so a missing runtime is not
            // initialized again until the user changes mode or output size.
            return Ok(Self::Tsr {
                requested: mode,
                pair: [texture(device, size)?, texture(device, size)?],
            });
        };
        let half =
            |extent| ctx.create_texture_format(extent, 1, false, ShaderTextureFormat::Rgba16Float);
        Ok(Self::External(Box::new(External {
            mode,
            session,
            motion: half(input)?,
            depth: half(input)?,
            color: half(input)?,
            result: half(size)?,
            linear: texture(device, size)?,
            last: None,
        })))
    }
    pub fn fsr_version(&self) -> Option<[u32; 3]> {
        if let Self::External(ext) = self {
            ext.session.fsr_version()
        } else {
            None
        }
    }
    pub fn active(&self) -> Aa {
        match self {
            Self::Off => Aa::Off,
            Self::Tsr { .. } => Aa::Tsr,
            Self::External(ext) => ext.mode,
        }
    }
    pub fn output(&self) -> Option<&NativeTexture> {
        match self {
            Self::Off => None,
            Self::Tsr { pair, .. } => Some(&pair[0]),
            Self::External(ext) => Some(&ext.linear),
        }
    }
    pub fn bytes(&self) -> u64 {
        let pixels = |t: &NativeTexture| u64::from(t.size[0]) * u64::from(t.size[1]);
        match self {
            Self::Off => 0,
            Self::Tsr { pair, .. } => pixels(&pair[0]) * 32,
            Self::External(ext) => pixels(&ext.color) * 24 + pixels(&ext.result) * 24,
        }
    }
    pub fn record(
        &mut self,
        device: &SamplingDevice,
        b: &mut NativeShaderBatch,
        frame: &mut Frame<'_>,
        input: &Input<'_>,
        [receivers, g, hdr, old_g]: [Res; 4],
        optics: Option<OpticalGuides>,
    ) -> Result<()> {
        let request = if input.settings.temporal() {
            input.settings.anti_aliasing
        } else {
            Aa::Off
        };
        let prior = match self {
            Self::Tsr { requested, .. } => *requested,
            _ => self.active(),
        };
        if prior != request {
            *self = Self::new(device, request, frame.size, input.output_size)?;
        }
        match self {
            Self::Off => {}
            Self::Tsr { pair, .. } => {
                let previous = if input.previous.is_some() {
                    b.import_texture(&pair[0])?
                } else {
                    hdr
                };
                frame.run(
                    b,
                    Pass::Temporal,
                    &[receivers, g, hdr, old_g, previous],
                    &pair[1],
                )?;
                pair.swap(0, 1);
            }
            Self::External(ext) => {
                let motion = b.overwrite_texture(&ext.motion)?;
                let depth = b.overwrite_texture(&ext.depth)?;
                let color = b.overwrite_texture(&ext.color)?;
                let coverage = optics
                    .as_ref()
                    .and_then(|optics| optics.coverage)
                    .filter(|_| OpticalGuides::supports_coverage(ext.mode));
                let mirror_history = optics
                    .as_ref()
                    .is_some_and(|optics| optics.mirror_history && input.output_size == frame.size);
                if let Some(optics) = optics {
                    frame.multi(
                        b,
                        Pass::Guides(true, coverage.is_some()),
                        &[receivers, g, hdr, optics.psr, motion, depth, color],
                    )?;
                } else {
                    frame.multi(
                        b,
                        Pass::Guides(false, false),
                        &[receivers, g, hdr, motion, depth, color],
                    )?;
                }
                let now = Instant::now();
                let ms = ext
                    .last
                    .filter(|_| input.previous.is_some())
                    .map_or(1000. / 60., |t| (now - t).as_secs_f32() * 1000.);
                let mut current = Camera {
                    jitter: input.jitter.map(|j| -j),
                    ..Default::default()
                };
                current.projection[..4].copy_from_slice(&[
                    input.view.near,
                    input.view.far,
                    input.view.vertical_fov,
                    ms.clamp(0.1, 250.),
                ]);
                let sample = Sample {
                    current,
                    index: if input.previous.is_some() {
                        input.index
                    } else {
                        0
                    },
                };
                let result = b.overwrite_texture(&ext.result)?;
                b.batch
                    .reconstruct(Upscale {
                        session: Rc::clone(&ext.session),
                        params: Parameters::Upscale(sample),
                        images: Box::new([motion.0, depth.0, color.0, result.0]),
                    })
                    .map_err(NativeError::Recording)?;
                let mut inputs = vec![result];
                if coverage.is_some() || mirror_history {
                    inputs.extend([hdr, motion]);
                }
                if let Some(coverage) = coverage {
                    inputs.extend([receivers, coverage]);
                }
                frame.run(
                    b,
                    Pass::Reconstructed(coverage.is_some(), mirror_history),
                    &inputs,
                    &ext.linear,
                )?;
                ext.last = Some(now);
            }
        }
        Ok(())
    }
}

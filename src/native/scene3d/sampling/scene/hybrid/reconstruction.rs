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

#[derive(Clone, Copy)]
pub(super) enum Source {
    Color {
        images: [Res; 4],
        virtual_guides: Option<[Res; 2]>,
    },
    Prepared([Res; 3]),
}

impl External {
    fn guide_outputs(&self, b: &mut NativeShaderBatch) -> Result<[Res; 3]> {
        Ok([
            b.overwrite_texture(&self.motion)?,
            b.overwrite_texture(&self.depth)?,
            b.overwrite_texture(&self.color)?,
        ])
    }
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
    pub fn prepare(
        &mut self,
        device: &SamplingDevice,
        size: [u32; 2],
        input: &Input<'_>,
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
            *self = Self::new(device, request, size, input.output_size)?;
        }
        Ok(())
    }
    pub fn guide_outputs(&self, b: &mut NativeShaderBatch) -> Result<Option<[Res; 3]>> {
        match self {
            Self::External(ext) => ext.guide_outputs(b).map(Some),
            _ => Ok(None),
        }
    }
    pub fn record(
        &mut self,
        device: &SamplingDevice,
        b: &mut NativeShaderBatch,
        frame: &mut Frame<'_>,
        input: &Input<'_>,
        source: Source,
    ) -> Result<()> {
        self.prepare(device, frame.size, input)?;
        match self {
            Self::Off => {}
            Self::Tsr { pair, .. } => {
                let Source::Color {
                    images: [receivers, g, hdr, old_g],
                    ..
                } = source
                else {
                    return Err(super::invalid("TSR requires a linear color input"));
                };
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
                let [motion, depth, color] = match source {
                    Source::Color {
                        images: [receivers, g, hdr, _],
                        virtual_guides,
                    } => {
                        let [motion, depth, color] = ext.guide_outputs(b)?;
                        b.profile_group("Hybrid reconstruction / Pack guides");
                        if let Some([velocity, z]) = virtual_guides {
                            frame.multi(
                                b,
                                Pass::Guides(true),
                                &[receivers, g, hdr, velocity, z, motion, depth, color],
                            )?;
                        } else {
                            frame.multi(
                                b,
                                Pass::Guides(false),
                                &[receivers, g, hdr, motion, depth, color],
                            )?;
                        }
                        [motion, depth, color]
                    }
                    Source::Prepared(images) => images,
                };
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
                b.profile_group("Hybrid reconstruction / Vendor");
                b.batch
                    .reconstruct(Upscale {
                        session: Rc::clone(&ext.session),
                        params: Parameters::Upscale(sample),
                        images: Box::new([motion.0, depth.0, color.0, result.0]),
                    })
                    .map_err(NativeError::Recording)?;
                b.profile_group("Hybrid reconstruction / Output");
                frame.run(b, Pass::Reconstructed, &[result], &ext.linear)?;
                ext.last = Some(now);
            }
        }
        Ok(())
    }
}

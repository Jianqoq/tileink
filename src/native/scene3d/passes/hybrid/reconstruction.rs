//! One reconstruction per view. Vendor upscalers consume the same unfiltered
//! HDR and motion as TSR and own their own history. No TAA before or after.
use super::bindings::Frame;
use crate::native::runtime::reconstruction::{
    Camera, Frame as Sample, Parameters, Pass as Upscale, Session,
};
use crate::scene3d::{
    View,
    hybrid::{AntiAliasing as Aa, program::Pass},
    passes::{Result, invalid},
    sampling::{SamplingDevice, resident::texture},
};
use crate::{
    NativeError, NativeShaderBatch, NativeShaderResource as Res, NativeTexture, ShaderTextureFormat,
};
use std::{rc::Rc, time::Instant};

#[derive(Default)]
pub(in crate::native::scene3d) enum Reconstruction {
    #[default]
    Off,
    Tsr {
        requested: Aa,
        pair: [NativeTexture; 2],
    },
    External(Box<External>),
}

pub(in crate::native::scene3d) struct External {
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
pub(in crate::native::scene3d) struct Request {
    pub mode: Aa,
    pub output: [u32; 2],
    pub view: View,
    pub jitter: [f32; 2],
    pub history: bool,
    pub index: u32,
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
        request: Request,
    ) -> Result<()> {
        let prior = match self {
            Self::Tsr { requested, .. } => *requested,
            _ => self.active(),
        };
        if prior != request.mode {
            *self = Self::new(device, request.mode, size, request.output)?;
        }
        Ok(())
    }
    pub fn guide_outputs(&self, b: &mut NativeShaderBatch) -> Result<Option<[Res; 3]>> {
        match self {
            Self::External(ext) => ext.guide_outputs(b).map(Some),
            _ => Ok(None),
        }
    }
    pub const fn vendor(&self) -> bool {
        matches!(self, Self::External(_))
    }

    pub fn temporal(
        &mut self,
        batch: &mut NativeShaderBatch,
        frame: &mut Frame<'_>,
        request: Request,
        [receivers, geometry, hdr, old_geometry]: [Res; 4],
    ) -> Result<()> {
        let Self::Tsr { pair, .. } = self else {
            return Err(invalid("missing TSR history"));
        };
        let previous = if request.history {
            batch.import_texture(&pair[0])?
        } else {
            hdr
        };
        frame.run(
            batch,
            Pass::Temporal,
            &[receivers, geometry, hdr, old_geometry, previous],
            &pair[1],
        )?;
        pair.swap(0, 1);
        Ok(())
    }

    pub fn pack(
        &self,
        batch: &mut NativeShaderBatch,
        frame: &mut Frame<'_>,
        [receivers, geometry, hdr]: [Res; 3],
        virtual_guides: Option<[Res; 2]>,
    ) -> Result<[Res; 3]> {
        let targets = self
            .guide_outputs(batch)?
            .ok_or_else(|| invalid("missing vendor guide targets"))?;
        let mut inputs = vec![receivers, geometry, hdr];
        inputs.extend(virtual_guides.into_iter().flatten());
        inputs.extend(targets);
        frame.multi(batch, Pass::Guides(virtual_guides.is_some()), &inputs)?;
        Ok(targets)
    }

    pub fn reconstruct(
        &mut self,
        batch: &mut NativeShaderBatch,
        request: Request,
        [motion, depth, color]: [Res; 3],
    ) -> Result<Res> {
        let Self::External(ext) = self else {
            return Err(invalid("missing vendor reconstruction"));
        };
        let now = Instant::now();
        let ms = ext
            .last
            .filter(|_| request.history)
            .map_or(1000. / 60., |t| (now - t).as_secs_f32() * 1000.);
        let current = Camera {
            jitter: request.jitter.map(|j| -j),
            projection: [
                request.view.near,
                request.view.far,
                request.view.vertical_fov,
                ms.clamp(0.1, 250.),
            ],
        };
        let sample = Sample {
            current,
            index: if request.history { request.index } else { 0 },
        };
        let result = batch.overwrite_texture(&ext.result)?;
        batch
            .batch
            .reconstruct(Upscale {
                session: Rc::clone(&ext.session),
                params: Parameters::Upscale(sample),
                images: Box::new([motion.0, depth.0, color.0, result.0]),
            })
            .map_err(NativeError::Recording)?;
        ext.last = Some(now);
        Ok(result)
    }

    pub fn normalize(
        &self,
        batch: &mut NativeShaderBatch,
        frame: &mut Frame<'_>,
        result: Res,
    ) -> Result<()> {
        let Self::External(ext) = self else {
            return Err(invalid("missing vendor result target"));
        };
        frame.run(batch, Pass::Reconstructed, &[result], &ext.linear)?;
        Ok(())
    }
}

//! One reconstruction history per viewport and resolution. NRD operates on
//! secondary signals. DLSS RR consumes the raw shaded HDR image instead.
use super::*;
use crate::native::scene3d::resolution::Plan;
pub(super) struct Maps {
    pub size: [u32; 2],
    plan: Plan,
    pub kernel: ShaderPipeline,
    pub water_kernel: Option<ShaderPipeline>,
    pub normals: Option<NativeTexture>,
    pub nrd: Option<Rc<Session>>,
    pub rr: Option<Reconstruction>,
    pub mask: u32,
    requested: Option<RayPreset>,
    pub guides: [NativeTexture; 6],
    pub outputs: Option<[NativeTexture; 3]>,
    pub combined: Option<NativeTexture>,
}
pub(super) struct Reconstruction {
    session: Rc<Session>,
    pub frame: Option<Frame>,
    pub hits: [NativeTexture; 2],
    albedo: [NativeTexture; 2],
    result: NativeTexture,
}
impl Hybrid {
    pub(in crate::native::scene3d) fn configure(
        &mut self,
        ctx: &NativeContext,
        plan: Plan,
    ) -> Result<Option<u32>, NativeError> {
        let size = plan.input;
        let mask = self.effects.mask();
        let requested = self.effects.dlss_rr;
        if self
            .maps
            .as_ref()
            .is_none_or(|m| m.plan != plan || m.mask != mask || m.requested != requested)
        {
            let mut nrd = Session::new(ctx, size, mask, requested, plan.output, plan.mode as u32);
            let h = size[1]
                .checked_mul(mask.count_ones())
                .ok_or_else(|| invalid("ray image overflow"))?;
            let image = || ctx.create_texture_format(size, 1, false, F::Rgba16Float);
            let rr = if let Some(session) = nrd.take_if(|s| s.uses_ngx()) {
                Some(Reconstruction {
                    session,
                    frame: None,
                    hits: [image()?, image()?],
                    albedo: [image()?, image()?],
                    result: ctx.create_texture_format(plan.output, 1, false, F::Rgba16Float)?,
                })
            } else {
                None
            };
            let normal = if nrd.is_some() {
                ctx.create_texture_format(size, 1, false, F::Rgb10a2Unorm)?
            } else {
                image()?
            };
            self.maps = Some(Maps {
                plan,
                size,
                mask,
                requested,
                normals: None,
                guides: [image()?, normal, image()?, image()?, image()?, image()?],
                outputs: if nrd.is_some() {
                    Some([image()?, image()?, image()?])
                } else {
                    None
                },
                water_kernel: None,
                kernel: pipeline::build(size, self.hardware, nrd.is_some(), rr.is_some(), false)
                    .map_err(|e| invalid(&e.to_string()))?,
                nrd,
                rr,
                combined: if mask.is_power_of_two() {
                    None
                } else {
                    Some(ctx.create_texture_format([size[0], h], 1, false, F::Rgba16Float)?)
                },
            });
            self.reset();
        }
        Ok(self
            .maps
            .as_ref()
            .and_then(|m| m.rr.as_ref())
            .map(|_| self.iteration))
    }
    pub(in crate::native::scene3d) fn bytes(&self) -> u64 {
        self.maps.as_ref().map_or(0, |m| {
            let bytes = 48
                + 8 * u64::from(m.mask.count_ones()) * u64::from(m.combined.is_some())
                + 20 * u64::from(m.nrd.is_some())
                + 32 * u64::from(m.rr.is_some())
                + 4 * u64::from(m.normals.is_some());
            u64::from(m.size[0]) * u64::from(m.size[1]) * bytes
                + m.plan.output_pixels() * 8 * u64::from(m.rr.is_some())
        })
    }
    pub(in crate::native::scene3d) fn albedos(&self) -> Option<&[NativeTexture; 2]> {
        Some(&self.maps.as_ref()?.rr.as_ref()?.albedo)
    }
    pub(in crate::native::scene3d) fn resolve(
        &self,
        ctx: &NativeContext,
        hdr: &NativeTexture,
        motion: Option<&NativeTexture>,
    ) -> Result<(NativeTexture, NativeSubmission), NativeError> {
        let start = std::time::Instant::now();
        let m = self
            .maps
            .as_ref()
            .ok_or_else(|| invalid("missing ray guides"))?;
        let rr =
            m.rr.as_ref()
                .ok_or_else(|| invalid("missing DLSS reconstruction"))?;
        let mut b = NativeShaderBatch::new(ctx);
        let [vel, normal, z, ..] = &m.guides;
        let images = [
            b.import_texture(motion.unwrap_or(vel))?,
            b.import_texture(normal)?,
            b.import_texture(z)?,
            b.import_texture(&rr.albedo[0])?,
            b.import_texture(&rr.albedo[1])?,
            b.import_texture(&rr.hits[0])?,
            b.import_texture(hdr)?,
            b.import_texture(&rr.hits[1])?,
            b.overwrite_texture(&rr.result)?,
        ]
        .map(|r| r.0);
        b.batch
            .reconstruct(Pass {
                session: Rc::clone(&rr.session),
                frame: rr.frame.ok_or_else(|| invalid("missing RR camera"))?,
                images,
            })
            .map_err(NativeError::Recording)?;
        Ok((
            rr.result.clone(),
            b.submit()?.measured("DLSS Ray Reconstruction", start, 0),
        ))
    }
}

//! Resource and pipeline bindings shared by hybrid passes.
use crate::scene3d::passes::dispatch;
use crate::scene3d::{
    hybrid::{
        emitters::STRATA_SIZE,
        program::{POOL_SIDE, Pass, Programs, Proposals},
    },
    passes::{Result, invalid},
    sampling::scene::Layout,
};
use crate::{NativeShaderBatch, NativeShaderResource as Res, NativeTexture};

pub(in crate::native::scene3d) struct Frame<'a> {
    pub(in crate::native::scene3d) size: [u32; 2],
    pub(in crate::native::scene3d) programs: &'a mut Programs,
    pub(in crate::native::scene3d) scene: Layout,
    pub(in crate::native::scene3d) point: Option<crate::scene3d::pbr::PointPathShader>,
    pub(in crate::native::scene3d) config: Res,
    pub(in crate::native::scene3d) raw: Res,
    pub(in crate::native::scene3d) geometry: Vec<Res>,
    pub(in crate::native::scene3d) lighting: [Res; 3],
    pub(in crate::native::scene3d) samples: Option<Res>,
    pub(in crate::native::scene3d) strata: Option<Res>,
}

impl Frame<'_> {
    pub(in crate::native::scene3d) const fn enclosed(&self) -> bool {
        self.programs.types.enclosed
    }

    pub(in crate::native::scene3d) const fn set_local_samples(&mut self, strata: Res) {
        self.strata = Some(strata);
    }

    pub(in crate::native::scene3d) fn record_light_pool(
        &mut self,
        batch: &mut NativeShaderBatch,
        target: Res,
    ) -> Result<()> {
        let [emitters, distribution, sky] = self.lighting;
        dispatch(
            batch,
            self.programs
                .get(Pass::Samples, [POOL_SIDE; 2], Layout::default(), None)?,
            &[self.config, self.raw, emitters, distribution, sky, target],
        )?;
        self.samples = Some(target);
        Ok(())
    }

    pub(in crate::native::scene3d) fn record_lit_geometry(
        &mut self,
        batch: &mut NativeShaderBatch,
        pass: Pass,
        inputs: &[Res],
    ) -> Result<()> {
        let mut args = vec![self.config, self.raw];
        args.extend_from_slice(inputs);
        args.extend(self.lighting);
        if self.programs.types.for_pass(pass).proposals == Proposals::Pool {
            args.push(
                self.samples
                    .ok_or_else(|| invalid("missing GI proposals"))?,
            );
        }
        args.extend_from_slice(&self.geometry);
        dispatch(
            batch,
            self.programs.get(pass, self.size, self.scene, None)?,
            &args,
        )?;
        Ok(())
    }

    pub(in crate::native::scene3d) fn multi(
        &mut self,
        b: &mut NativeShaderBatch,
        pass: Pass,
        inputs: &[Res],
    ) -> Result<()> {
        self.multi_filtered(b, pass, inputs, None)
    }
    pub(in crate::native::scene3d) fn multi_filtered(
        &mut self,
        b: &mut NativeShaderBatch,
        pass: Pass,
        inputs: &[Res],
        filter: Option<Res>,
    ) -> Result<()> {
        let types = self.programs.types.for_pass(pass);
        if inputs.len() != pass.resource_names(types).len() + pass.transmission_inputs(types).len()
        {
            return Err(invalid("hybrid guide list mismatch"));
        }
        let mut args = vec![self.config, self.raw];
        args.extend_from_slice(inputs);
        args.extend(filter);
        let mut extent = self.size;
        if self.programs.types.for_pass(pass).nrc_checkerboard {
            extent[0] = extent[0].div_ceil(2);
        }
        dispatch(b, self.programs.get(pass, extent, self.scene, None)?, &args)?;
        Ok(())
    }
    pub(in crate::native::scene3d) fn run(
        &mut self,
        b: &mut NativeShaderBatch,
        pass: Pass,
        inputs: &[Res],
        output: &NativeTexture,
    ) -> Result<Res> {
        self.run_with_filter(b, pass, inputs, None, output)
    }
    pub(in crate::native::scene3d) fn run_with_filter(
        &mut self,
        b: &mut NativeShaderBatch,
        pass: Pass,
        inputs: &[Res],
        filtered: Option<Res>,
        output: &NativeTexture,
    ) -> Result<Res> {
        let out = b.overwrite_texture(output)?;
        self.write(b, pass, inputs, filtered, out, output.size)?;
        Ok(out)
    }

    pub(in crate::native::scene3d) fn write(
        &mut self,
        b: &mut NativeShaderBatch,
        pass: Pass,
        inputs: &[Res],
        filtered: Option<Res>,
        out: Res,
        size: [u32; 2],
    ) -> Result<()> {
        let camera = self.programs.types.enclosed && matches!(pass, Pass::GBuffer(_));
        let types = self.programs.types.for_pass(pass);
        if inputs.len()
            != pass.resource_names(types).len()
                + usize::from(camera)
                + pass.transmission_inputs(types).len()
        {
            return Err(invalid("hybrid resource list mismatch"));
        }
        let mut args = vec![self.config, self.raw];
        args.extend_from_slice(inputs);
        if matches!(pass, Pass::Direct(_)) {
            args.extend(self.strata);
        }
        args.extend(filtered);
        if pass.lighting() {
            args.extend(self.lighting);
        }
        if self.programs.types.for_pass(pass).proposals == Proposals::Pool {
            args.push(
                self.samples
                    .ok_or_else(|| invalid("missing hybrid light samples"))?,
            );
        }
        if pass.geometry() {
            args.extend_from_slice(&self.geometry);
        }
        args.push(out);
        let extent = if types.nrc_checkerboard {
            [self.size[0].div_ceil(2), self.size[1]]
        } else if pass == Pass::LocalSamples {
            STRATA_SIZE
        } else if matches!(
            pass,
            Pass::Temporal | Pass::Reconstructed | Pass::SharcSeeds
        ) {
            size
        } else {
            self.size
        };
        dispatch(
            b,
            self.programs.get(pass, extent, self.scene, self.point)?,
            &args,
        )
    }
}

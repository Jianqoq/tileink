//! Ordered native path filter and linear-effect passes. Each session publishes
//! history only after its own submission is accepted.
use super::inspect::RayView;
use crate::scene3d::{
    invalid,
    pbr::plugins::{RayFrame, RayPass, RayPlugin},
    sampling::scene::{FilterCamera, GpuTransport, GpuVisibility, RayFilter},
};
use crate::{
    NativeContext, NativeError, NativeShaderBatch, NativeSubmission, NativeTexture,
    ShaderTextureFormat,
};
use std::time::Instant;

struct Active {
    name: &'static str,
    pass: Box<dyn RayPass>,
    out: NativeTexture,
}

pub(in crate::native::scene3d) struct Chain(Vec<Active>);
impl Chain {
    pub(in crate::native::scene3d) fn new(
        ctx: &NativeContext,
        film: crate::native::scene3d::resolution::Plan,
        builtin: Option<RayFilter>,
        plugins: &[Box<dyn RayPlugin>],
    ) -> Result<Self, NativeError> {
        let size = film.output;
        let mut active = Vec::new();
        if let Some(method) = builtin {
            let pass =
                crate::scene3d::sampling::scene::FilterPass::with_resolution(ctx, film, method)?;
            active.push(Active {
                name: method.name(),
                pass: Box::new(pass),
                out: ctx.create_texture_format(size, 1, false, ShaderTextureFormat::Rgba32Float)?,
            });
        }
        for p in plugins {
            active.push(Active {
                name: p.name(),
                pass: p.create(ctx, size)?,
                out: ctx.create_texture_format(size, 1, false, ShaderTextureFormat::Rgba32Float)?,
            });
        }
        Ok(Self(active))
    }

    pub(in crate::native::scene3d) fn diagnostic_input(
        &self,
        view: RayView,
    ) -> Option<&NativeTexture> {
        self.0.iter().find_map(|a| a.pass.diagnostic_input(view))
    }
    pub(in crate::native::scene3d) fn history_index(&self) -> Option<u32> {
        self.0.iter().find_map(|a| a.pass.history_index())
    }
    pub(in crate::native::scene3d) fn reset(&mut self) {
        for a in &mut self.0 {
            a.pass.reset();
        }
    }
    pub(in crate::native::scene3d) fn emission_changed(&mut self) {
        for a in &mut self.0 {
            a.pass.emission_changed();
        }
    }
    pub(in crate::native::scene3d) fn bytes_per_pixel(&self) -> u64 {
        self.0
            .iter()
            .map(|a| 16 + u64::from(a.pass.scratch_bytes_per_pixel()))
            .sum()
    }
    pub(in crate::native::scene3d) fn output<'a>(
        &'a self,
        transport: &'a GpuTransport,
    ) -> Option<&'a NativeTexture> {
        self.0
            .last()
            .map_or_else(|| transport.output(), |a| Some(&a.out))
    }
    pub(in crate::native::scene3d) fn submit_pass(
        &mut self,
        index: usize,
        primary: &GpuVisibility,
        transport: &GpuTransport,
        camera: FilterCamera,
        jobs: &mut Vec<NativeSubmission>,
    ) -> Result<(), NativeError> {
        let (before, after) = self.0.split_at_mut(index);
        let active = &mut after[0];
        let color = before
            .last()
            .map_or_else(|| transport.output(), |pass| Some(&pass.out))
            .ok_or_else(|| invalid("missing ray radiance"))?;
        let start = Instant::now();
        let mut batch = NativeShaderBatch::new(&active.out.context);
        let output = batch.overwrite_texture(&active.out)?;
        active.pass.record(
            &mut batch,
            RayFrame {
                color,
                primary,
                transport,
                camera,
                output,
            },
        )?;
        if !batch.batch.has_shader_writer(output.0) {
            return Err(invalid("ray plugin did not write output"));
        }
        jobs.push(batch.submit()?.measured(active.name, start, 0));
        active.pass.accepted();
        Ok(())
    }
}

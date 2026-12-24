//! Generate one candidate per existing primary hit. Both proposals preserve
//! original light IDs and return an estimator weight for later integration.
use super::super::{Domain, Sampler, Sequence, Sequences, resident};
use super::light_program::Programs;
use super::light_selection::GridCache;
use super::{GpuLights, GpuVisibility, LightSelection, QueryView, Result, SamplingDevice, invalid};
use crate::{NativeShaderBatch, NativeSubmission, NativeTexture};

#[derive(Clone, Copy, Debug)]
pub struct LightDraw {
    pub sampler: Sampler,
    /// Index inside the sampler's per-frame block.
    pub index: u32,
    /// Blocker mask independent of the camera. Zero skips visibility checks.
    /// Path intersections and relay geometry use all active instances.
    pub mask: u8,
}

pub struct GpuLightSampler {
    /// Per-view selection. Change before any draw without rebuilding the scene.
    pub selection: LightSelection,
    device: SamplingDevice,
    size: [u32; 2],
    kernel: Programs,
    image: NativeTexture,
    ready: bool,
}

impl GpuLightSampler {
    /// # Errors
    /// Failed to allocate the per-view output.
    pub fn new(primary: &GpuVisibility) -> Result<Self> {
        let (device, size) = primary.extent();
        let image = resident::texture(device, [size[0], size[1] * 3])?;
        Ok(Self {
            selection: LightSelection::default(),
            device: device.clone(),
            size,
            kernel: Programs::default(),
            image,
            ready: false,
        })
    }

    /// Draw one connection to a light per primary hit. Multiple draws can reuse the same
    /// visibility, at different indices, without touching camera history.
    /// # Errors
    /// Missing or stale hits, incompatible devices or extents, invalid
    /// grid or sample index, or GPU failure.
    pub fn run(
        &mut self,
        scene: &QueryView,
        primary: &GpuVisibility,
        lights: &GpuLights,
        draw: LightDraw,
    ) -> Result<NativeSubmission> {
        let (device, size) = primary.extent();
        if !primary.matches_scene(scene) || size != self.size {
            return Err(invalid("light sampling requires current primary hits"));
        }
        let context = &self.device.context;
        if !lights.base.device.context.shares_device(context)
            || !device.context.shares_device(context)
        {
            return Err(invalid("light sampling requires one device"));
        }
        let s = draw.sampler;
        if draw.index >= s.capacity() {
            return Err(invalid("light sample outside block"));
        }
        let environment = lights.extra.environment.as_ref();
        let mut cfg = lights.lighting_params(self.size);
        let resolved = lights.resolve(scene)?;
        let lights = resolved.as_ref();
        let routes = Sequences::uniform(s.sequence(Domain::LightChoice))
            .with(Domain::LightSurface, s.sequence(Domain::LightSurface));
        let program =
            self.kernel
                .prepare(self.size, scene.descriptors(), routes, self.selection)?;
        cfg[0][2] = lights.active;
        cfg[0][3] = s.frame;
        cfg[1] = [s.seed, s.bits, routes.packed(), draw.index];
        cfg[4] = [
            Domain::LightChoice as u32,
            Domain::LightSurface as u32,
            u32::from(draw.mask),
            lights.table_capacity(),
        ];
        let cells = if let Some(g) = self.selection.plan(primary)? {
            cfg[2..4].copy_from_slice(&g.constants());
            Some(GridCache::prepare(
                &self.device,
                lights,
                g,
                s.seed,
                s.frame,
            )?)
        } else {
            None
        };
        let mut b = NativeShaderBatch::new(&self.device.context);
        let mut args = vec![
            b.buffer(bytemuck::bytes_of(&cfg).to_vec())?,
            b.import_texture(primary.hits())?,
            b.import_texture(&lights.data)?,
            b.import_texture(lights.light_table()?)?,
        ];
        args.push(if let Some(env) = environment {
            b.import_texture(env.distribution(false)?)?
        } else {
            args[2]
        });
        if let Some(cells) = cells {
            args.push(b.import_texture(&cells)?);
        }
        if routes.uses(Sequence::Stbn) {
            args.push(b.import_texture(self.device.blue_noise()?)?);
        }
        args.extend(scene.bind(&mut b)?);
        args.push(b.overwrite_texture(&self.image)?);
        b.record(program, &args)?;
        let job = b.submit()?;
        self.ready = true;
        Ok(job)
    }

    /// Owned RGBA32F output bytes, excluding shared scene data.
    #[must_use]
    pub fn storage_bytes(&self) -> u64 {
        let bytes = |t: &NativeTexture| u64::from(t.size().0) * u64::from(t.size().1) * 16;
        bytes(&self.image)
    }
    /// Vertical RGBA32F planes, overwritten on each successful run.
    /// 0. Unit direction to light and distance (max float for directional).
    /// 1. Unmodified linear emission and one-based index in the input list.
    /// 2. Selection weight W, conditional density per steradian (zero for
    ///    delta lights), cone factor and segment transmittance. Multiply
    ///    by W, which is 1/PMF for independent NEE-AT draws and a
    ///    streaming RIS weight for `ReGIR`. A zero mask disables blockers.
    ///
    /// An all-zero record is a null draw, including back-facing panels.
    /// Blocked samples keep their weight. Count both toward the budget.
    #[must_use]
    pub fn output(&self) -> Option<&NativeTexture> {
        self.ready.then_some(&self.image)
    }
}

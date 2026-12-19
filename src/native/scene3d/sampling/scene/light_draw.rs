//! Generate one candidate per existing primary hit. Both proposals preserve
//! original light IDs and return an estimator weight for later integration.
use super::super::{Domain, Sampler, Sequence, Sequences, resident};
use super::light_selection::GridCache;
use super::{GpuLights, GpuVisibility, LightSelection, QueryView, Result, SamplingDevice, invalid};
use super::{
    LightReuse,
    light_program::Programs,
    light_reuse::{Bank, BankUse},
};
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
    pub reuse: LightReuse,
    /// Optional RGBA32F secondary motion, XY in previous-minus-current pixels.
    /// Enhanced only. Without it, search locally around the reprojected pixel.
    pub alternate_motion: Option<NativeTexture>,
    pub(super) usage: BankUse,
    bank: Option<Bank>,
    device: SamplingDevice,
    size: [u32; 2],
    kernel: Programs,
    image: NativeTexture,
    planes: u32,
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
            reuse: LightReuse::Independent,
            bank: None,
            usage: BankUse::Public,
            device: device.clone(),
            size,
            kernel: Programs::default(),
            alternate_motion: None,
            image,
            planes: 3,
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
        let mut enhanced = None;
        let mut budget = [0; 4];
        let mut atlas = 0;
        if let LightReuse::Restir(settings) = self.reuse {
            budget = settings.validate(s.capacity() - draw.index)?;
            enhanced = settings.options();
            if budget[0] == 3 {
                atlas = primary
                    .current_materials()
                    .map_or(0, |v| v.size().0 / size[0]);
            }
        }
        let palette = if enhanced.is_some_and(super::EnhancedLights::needs_materials) {
            let palette = primary.palette()?;
            // A full atlas can supply the first material. Core attributes
            // support adaptive budgets; otherwise shade from the palette.
            atlas = palette.image().map_or(0, |t| t.size().0 / size[0]);
            Some(palette)
        } else {
            None
        };
        let environment = lights.extra.environment.as_ref();
        let mut cfg = lights.lighting_params(self.size);
        let resolved = lights.resolve(scene)?;
        let lights = resolved.as_ref();
        let routes = Sequences::uniform(s.sequence(Domain::LightChoice))
            .with(Domain::LightSurface, s.sequence(Domain::LightSurface));
        let mut layout = scene.descriptors();
        layout.pages = palette.map_or(0, super::material::Evaluation::pages_count);
        self.kernel.usage = self.usage;
        let programs =
            self.kernel
                .prepare(self.size, layout, routes, self.selection, self.reuse, atlas)?;
        cfg[0][2] = lights.active;
        cfg[0][3] = s.frame;
        cfg[1] = [s.seed, s.bits, routes.packed(), draw.index];
        cfg[4] = [
            Domain::LightChoice as u32,
            Domain::LightSurface as u32,
            u32::from(draw.mask),
            lights.leaf_base(),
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
        // Stage new storage separately. An invalid configuration or failed
        // submission must not expose a different layout as the last good frame.
        let mut replacement = None;
        let mut planes = 3;
        let bank = if let LightReuse::Restir(settings) = self.reuse {
            let domain = settings.domain(self.usage);
            if enhanced.is_some() {
                planes = 5;
            }
            let bank = if let Some(old) = self.bank.as_ref().filter(|b| b.fits(domain)) {
                old
            } else {
                replacement.insert(Bank::new(primary, domain)?)
            };
            let valid = bank.domain == domain
                && settings.history_limit > 0
                && bank.matches(primary, &resolved, s.frame);
            cfg[5] = [
                budget[1],
                settings.history_limit,
                settings.neighbors,
                u32::from(valid),
            ];
            Some(bank)
        } else {
            None
        };
        let output = (self.planes != planes)
            .then(|| resident::texture(device, [size[0], size[1] * planes]))
            .transpose()?;
        let mut b = NativeShaderBatch::new(&self.device.context);
        let mut args = vec![
            b.buffer(bytemuck::bytes_of(&cfg).to_vec())?,
            b.import_texture(primary.hits())?,
            b.import_texture(&lights.data)?,
            b.import_texture(lights.hierarchy()?)?,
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
        let donor = args.len();
        if let Some(bank) = bank {
            args.push(if cfg[5][3] != 0 {
                b.import_texture(&bank.previous)?
            } else {
                args[1]
            });
            if let LightReuse::Restir(settings) = self.reuse {
                if enhanced.is_some() || budget[0] == 3 {
                    args.push(b.buffer(settings.parameters(
                        primary,
                        self.alternate_motion.is_some(),
                        budget,
                    )?)?);
                }
                if atlas > 0 {
                    args.push(
                        b.import_texture(
                            primary
                                .current_materials()
                                .ok_or_else(|| invalid("missing surface attributes"))?,
                        )?,
                    );
                }
            }
        }
        let result = b.overwrite_texture(output.as_ref().unwrap_or(&self.image))?;
        if enhanced.is_some() {
            args.push(result);
            args.push(if let Some(motion) = &self.alternate_motion {
                if motion.size() != (size[0], size[1]) {
                    return Err(invalid("alternate motion extent mismatch"));
                }
                b.import_texture(motion)?
            } else {
                args[1]
            });
        }
        args.extend(scene.bind(&mut b)?);
        if let Some(material) = palette {
            material.append(&mut b, &mut args)?;
        }
        // Temporal reads the last published bank before a spatial pass can
        // overwrite it. The final pass emits history and output together.
        if let Some(bank) = bank {
            let next = b.overwrite_texture(&bank.next)?;
            let rounds = if enhanced.is_some() { cfg[5][2] } else { 0 };
            let mut dst = next;
            let previous = if rounds > 0 {
                if cfg[5][3] != 0 {
                    args[donor]
                } else {
                    b.overwrite_texture(&bank.previous)?
                }
            } else {
                next
            };
            let original = args[0];
            for stage in 0..=rounds {
                if stage > 0 {
                    cfg[5][3] = stage - 1;
                    args[0] = b.buffer(bytemuck::bytes_of(&cfg).to_vec())?;
                }
                args.push(dst);
                b.record(&programs[usize::from(stage > 0)], &args)?;
                args.pop();
                args[donor] = dst;
                dst = if stage % 2 == 0 { previous } else { next };
            }
            args[0] = original;
        }
        if enhanced.is_none() {
            args.push(result);
            b.record(&programs[programs.len() - 1], &args)?;
        }
        let job = b.submit()?;
        if let Some(image) = output {
            self.image = image;
            self.planes = planes;
        }
        if bank.is_none() || replacement.is_some() {
            self.bank = replacement;
        }
        if let (Some(bank), LightReuse::Restir(settings)) = (&mut self.bank, self.reuse) {
            bank.domain = settings.domain(self.usage);
            bank.publish(primary, &resolved, s.frame);
        }
        self.ready = true;
        Ok(job)
    }

    /// Owned RGBA32F output + history bytes, excluding shared scene data.
    #[must_use]
    pub fn storage_bytes(&self) -> u64 {
        let bytes = |t: &NativeTexture| u64::from(t.size().0) * u64::from(t.size().1) * 16;
        bytes(&self.image)
            + self.bank.as_ref().map_or(0, |b| {
                bytes(&b.next)
                    + if std::rc::Rc::ptr_eq(&b.next.state, &b.previous.state) {
                        0
                    } else {
                        bytes(&b.previous)
                    }
            })
    }
    /// Plane 0 is the emitter, UV and W. Plane 2 holds face, count and
    /// relative variance. Direct stores normal/depth in plane 1. Enhanced
    /// packs octahedral normal, depth, seed, path length and local budget
    /// there, followed by RGB and transmission in plane 3 and optional
    /// selection replay coordinates in plane 4.
    #[must_use]
    pub fn reservoirs(&self) -> Option<&NativeTexture> {
        self.bank.as_ref().and_then(Bank::published)
    }
    /// Vertical RGBA32F planes, overwritten on each successful run.
    /// 0. Unit direction to light and distance (max float for directional).
    /// 1. Unmodified linear emission and one-based index in the input list.
    /// 2. Selection weight W, conditional density per steradian (zero for
    ///    delta lights), cone factor and segment transmittance. Multiply
    ///    by W, which is 1/PMF for independent BVH draws and a
    ///    reservoir weight for `ReGIR` or `ReSTIR`.
    ///    Transmission includes the prefix. A zero mask disables blockers.
    /// 3. Enhanced only. Last surface position and segment count.
    /// 4. Enhanced only. Replay seed (low and high 16 bits, with a delta-event
    ///    mask above the high half at bit 16), product of
    ///    prefix densities or discrete masses, and canonical length PMF. Divide by
    ///    both densities in addition to the light's non-delta density.
    ///
    /// An all-zero record is a null draw, including back-facing panels.
    /// Blocked samples keep their weight. Count both toward the budget.
    #[must_use]
    pub fn output(&self) -> Option<&NativeTexture> {
        self.ready.then_some(&self.image)
    }
}

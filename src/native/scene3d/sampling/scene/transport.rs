//! All three modes share exactly one radiance kernel. Only primary
//! visibility, frame addressing and ownership of next-event samples differ.
use super::super::{Sampler, Sequence, Sequences};
use super::{
    EnhancedLights, GpuLightSampler, GpuLights, GpuReferenceTracer, GpuVisibility, LightDraw,
    LightReuse, LightSelection, LightStrategy, PrefixProposal, QueryView, ReferenceSettings,
    RestirLights, Result, invalid,
};
use crate::{NativeSubmission, NativeTexture};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TransportMode {
    /// Reuse the visibility pass, trace secondary rays.
    Hybrid,
    /// Trace camera and continuation rays. Reuse locks the camera sample
    /// to the receiver centre so the path and the bank see the same face.
    #[default]
    Path,
    /// Independent jittered camera addresses, no history, fixed frame zero.
    Reference,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TransportReuse {
    #[default]
    Off,
    Direct,
    /// Exactly one relay, replayed using its original random numbers.
    Indirect,
    /// Positive prefix lengths, direct lighting stays independent.
    Path,
    /// One reservoir covers zero through `max_bounces` inclusive.
    Enhanced,
}
impl TransportReuse {
    fn plan(self, depth: u32) -> Result<Option<(RestirLights, u32, u32)>> {
        if self == Self::Off {
            return Ok(None);
        }
        let (lo, hi) = match self {
            Self::Direct => (0, 0),
            Self::Indirect => (1, 1),
            Self::Path => (1, depth),
            Self::Enhanced => (0, depth),
            Self::Off => unreachable!(),
        };
        if lo > hi || hi > depth || hi > 7 {
            return Err(invalid("invalid reservoir depth"));
        }
        let strategy = if self == Self::Direct {
            LightStrategy::Direct
        } else {
            LightStrategy::Enhanced(EnhancedLights {
                min_bounces: lo,
                max_bounces: hi,
                prefix: PrefixProposal::Surface,
                ..Default::default()
            })
        };
        Ok(Some((
            RestirLights {
                strategy,
                ..Default::default()
            },
            lo,
            hi,
        )))
    }
}

#[derive(Clone, Copy, Debug)]
pub struct TransportSettings {
    pub mode: TransportMode,
    pub frame: u32,
    pub rays: ReferenceSettings,
    pub reuse: TransportReuse,
    /// Selection for the reused connection. Independent NEE uses the light BVH.
    pub selection: LightSelection,
}
impl Default for TransportSettings {
    fn default() -> Self {
        Self {
            mode: TransportMode::Path,
            frame: 0,
            rays: ReferenceSettings {
                samples: 1,
                ..Default::default()
            },
            reuse: TransportReuse::Off,
            selection: LightSelection::LightBvh,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Inputs<'a> {
    pub settings: TransportSettings,
    pub bank: Option<(&'a NativeTexture, u32, u32)>,
    pub raster: Option<&'a NativeTexture>,
}

/// Unfiltered GPU inputs from a single, matching visibility generation.
/// This does not pretend a combined signal is a demodulated NRD signal.
pub struct TransportSignals<'a> {
    /// Linear combined radiance and valid sample fraction.
    pub radiance: &'a NativeTexture,
    /// Planes contain normal/depth, face/barycentrics, motion and world position.
    pub visibility: &'a NativeTexture,
    /// Full or core material atlas with linear base color, roughness and normal.
    pub materials: &'a NativeTexture,
}

pub struct GpuTransport {
    core: GpuReferenceTracer,
    sampler: Option<GpuLightSampler>,
    guides: Option<(std::rc::Weak<()>, u64)>,
}
impl GpuTransport {
    /// # Errors
    /// Returns allocation errors from the floating-point accumulation images.
    pub fn new(primary: &GpuVisibility) -> Result<Self> {
        Ok(Self {
            core: GpuReferenceTracer::new(primary)?,
            sampler: None,
            guides: None,
        })
    }
    /// # Errors
    /// Returns an error for stale geometry, invalid path bounds or a GPU failure.
    pub fn render(
        &mut self,
        scene: &QueryView,
        primary: &GpuVisibility,
        lights: &GpuLights,
        settings: TransportSettings,
    ) -> Result<NativeSubmission> {
        let reuse = settings.reuse.plan(settings.rays.max_bounces)?;
        let bank = if let Some((params, lo, hi)) = reuse {
            if settings.mode == TransportMode::Reference
                || settings.rays.samples != 1
                || settings.rays.exterior_ior != 1.
            {
                return Err(invalid(
                    "reservoirs require one real-time sample and unit exterior IOR",
                ));
            }
            if self.sampler.is_none() {
                self.sampler = Some(GpuLightSampler::new(primary)?);
            }
            let sampler = self
                .sampler
                .as_mut()
                .ok_or_else(|| invalid("missing light sampler"))?;
            sampler.reuse = LightReuse::Restir(params);
            sampler.selection = settings.selection;
            let sequence = Sampler::new(
                settings.rays.seed ^ 0xb302_ad9b,
                Sequences::uniform(Sequence::Pcg),
                64,
            )
            .map_err(|e| invalid(&e.to_string()))?
            .frame(settings.frame);
            let _scheduled = sampler.run(
                scene,
                primary,
                lights,
                LightDraw {
                    sampler: sequence,
                    index: 0,
                    mask: 255,
                },
            )?;
            Some((
                sampler
                    .output()
                    .ok_or_else(|| invalid("missing reservoir output"))?,
                lo,
                hi,
            ))
        } else {
            self.sampler = None;
            None
        };
        self.guides = None;
        let job = self.core.integrate(
            scene,
            primary,
            lights,
            Inputs {
                settings,
                bank,
                raster: None,
            },
        )?;
        if settings.mode == TransportMode::Hybrid || bank.is_some() {
            self.guides = Some((std::rc::Rc::downgrade(&primary.stream), primary.serial));
        }
        Ok(job)
    }
    /// Use an engine-supplied four-plane RGBA32F visibility atlas in the
    /// `GpuVisibility::hits` layout. The caller owns the matching camera, TLAS
    /// slot/primitive IDs and perspective-correct barycentrics.
    /// # Errors
    /// External hits cannot be paired with a reservoir built on another atlas.
    pub fn render_raster(
        &mut self,
        scene: &QueryView,
        primary: &GpuVisibility,
        lights: &GpuLights,
        hits: &NativeTexture,
        settings: TransportSettings,
    ) -> Result<NativeSubmission> {
        if settings.mode != TransportMode::Hybrid
            || settings.reuse != TransportReuse::Off
            || hits.size() != primary.hits().size()
            || hits.format != primary.hits().format
            || hits.array
            || !hits.context.shares_device(&primary.hits().context)
        {
            return Err(invalid("invalid external visibility for hybrid transport"));
        }
        self.sampler = None;
        self.guides = None;
        self.core.integrate(
            scene,
            primary,
            lights,
            Inputs {
                settings,
                bank: None,
                raster: Some(hits),
            },
        )
    }
    /// Linear RGB, fraction of valid samples in alpha. No temporal filtering.
    #[must_use]
    pub fn output(&self) -> Option<&NativeTexture> {
        self.core.output()
    }
    /// Pixel-centre guides are invalid for jittered film samples, external
    /// G-buffers and newer camera frames. Never pair them silently.
    #[must_use]
    pub fn signals<'a>(&'a self, primary: &'a GpuVisibility) -> Option<TransportSignals<'a>> {
        let (stream, serial) = self.guides.as_ref()?;
        if !stream.ptr_eq(&std::rc::Rc::downgrade(&primary.stream)) || *serial != primary.serial {
            return None;
        }
        Some(TransportSignals {
            radiance: self.output()?,
            visibility: primary.hits(),
            materials: primary.current_materials()?,
        })
    }
}

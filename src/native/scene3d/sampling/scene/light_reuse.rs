//! Reuse source coordinates, never a previous direction or a visibility result.
//! Enhanced retains spatial samples for lineage-aware confidence limiting.
use super::super::{
    resident,
    restir::{Enhancements, Settings, Strategy},
};
use super::{
    CandidateBudget, GpuVisibility, LightStrategy, PrefixProposal, Result, invalid, light::LightSet,
};
use crate::NativeTexture;
use std::rc::{Rc, Weak};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum LightReuse {
    #[default]
    Independent,
    Restir(RestirLights),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RestirLights {
    /// What is reused. The emitter proposal is chosen separately.
    pub strategy: LightStrategy,
    /// Total draws must fit the sampler block and may not exceed 64.
    pub budget: CandidateBudget,
    /// Cap the previous reservoir's represented count. Zero disables temporal reuse.
    pub history_limit: u32,
    /// Neighbor count, 0..=8. Enhanced uses one frozen pass per neighbor.
    pub neighbors: u32,
}
impl Default for RestirLights {
    fn default() -> Self {
        Self {
            strategy: LightStrategy::Direct,
            budget: CandidateBudget::Fixed(4),
            history_limit: 32,
            neighbors: 4,
        }
    }
}

/// Geometry-only Enhanced controls. The emitter draw remains independent
/// of the path family, so switching a flag does not move random addresses.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EnhancedLights {
    /// Inclusive. Zero means direct. The maximum supported value is seven.
    pub min_bounces: u32,
    pub max_bounces: u32,
    pub prefix: PrefixProposal,
    pub enhancements: Enhancements,
    /// Minimum footprint relative to the primary ray.
    pub footprint_scale: f32,
    /// World-space threshold when footprint tests are disabled.
    pub min_distance: f32,
    /// Temporal confidence decay exponent. None disables duplication scoring.
    pub duplication: Option<f32>,
    /// Radius of the spatial pattern in pixels.
    pub radius: f32,
    /// Minimum share reserved for the receiving pixel.
    pub defensive: f32,
}
impl Default for EnhancedLights {
    fn default() -> Self {
        let s = Settings::new(Strategy::Enhanced);
        Self {
            min_bounces: 0,
            max_bounces: 1,
            prefix: PrefixProposal::Reconnect,
            enhancements: s.enhancements,
            footprint_scale: s.footprint_scale,
            min_distance: s.min_distance,
            duplication: s.duplication,
            radius: s.radius,
            defensive: s.defensive,
        }
    }
}
impl EnhancedLights {
    pub(super) const fn needs_materials(self) -> bool {
        self.max_bounces > 0 && matches!(self.prefix, PrefixProposal::Surface)
    }
    fn settings(self, passes: u32) -> Settings {
        Settings {
            enhancements: self.enhancements,
            spatial_passes: passes,
            radius: self.radius,
            footprint_scale: self.footprint_scale,
            min_distance: self.min_distance,
            duplication: self.duplication,
            defensive: self.defensive,
            ..Settings::new(Strategy::Enhanced)
        }
    }
}
impl RestirLights {
    pub(super) fn parameters(
        self,
        primary: &GpuVisibility,
        external: bool,
        budget: [u32; 4],
    ) -> Result<Vec<u8>> {
        let o = self.options().unwrap_or_default();
        let mut scatter = match o.prefix {
            PrefixProposal::Material(m) => m,
            _ => super::Scatter::Lambert,
        }
        .encode()?;
        if o.needs_materials() {
            // The receiver can be embedded in a different closed shell.
            // Surface prefixes do not use the uniform lobe parameters.
            scatter[0][0] = u32::from(primary.palette()?.has_solids);
        }
        let rows = [
            [
                o.footprint_scale,
                o.min_distance,
                o.duplication.unwrap_or(0.),
                o.defensive,
            ]
            .map(f32::to_bits),
            [
                o.enhancements.bits(),
                u32::from(external),
                o.radius.to_bits(),
                match self.strategy {
                    LightStrategy::Indirect => 1,
                    LightStrategy::Path { .. } => 2,
                    _ => 0,
                },
            ],
            primary.ray_origin()?.map(f32::to_bits),
            budget,
            scatter[0],
            scatter[1],
            primary.cone()?,
        ];
        let mut data = bytemuck::bytes_of(&rows).to_vec();
        if o.needs_materials() {
            data.extend_from_slice(bytemuck::bytes_of(&primary.ray_frame()?));
        }
        Ok(data)
    }
}

/// Public draws expose the RGB statistic. Transport stores only replay data.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum BankUse {
    #[default]
    Public,
    Replay,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Domain {
    pub usage: BankUse,
    strategy: LightStrategy,
    temporal: bool,
    enhanced: Option<(EnhancedLights, u32)>,
}

struct Stamp {
    stream: Weak<()>,
    serial: u64,
    frame: u32,
    lights: Weak<LightSet>,
}

pub(super) struct Bank {
    pub previous: NativeTexture,
    pub next: NativeTexture,
    stamp: Option<Stamp>,
    pub domain: Domain,
}

impl Bank {
    fn shape(domain: Domain) -> (u32, bool) {
        let planes = domain.enhanced.map_or(3, |(o, _)| {
            3 + u32::from(domain.usage == BankUse::Public)
                + u32::from(!o.enhancements.contains(Enhancements::FORCE_NEE))
        });
        (
            planes,
            domain.temporal || domain.enhanced.is_some_and(|(_, passes)| passes > 0),
        )
    }
    pub fn fits(&self, domain: Domain) -> bool {
        Self::shape(self.domain) == Self::shape(domain)
    }
    pub fn new(primary: &GpuVisibility, domain: Domain) -> Result<Self> {
        let (device, [w, h]) = primary.extent();
        let (planes, pair) = Self::shape(domain);
        let make = || resident::texture(device, [w, planes * h]);
        let next = make()?;
        let previous = if pair { make()? } else { next.clone() };
        Ok(Self {
            previous,
            next,
            stamp: None,
            domain,
        })
    }
    pub fn published(&self) -> Option<&NativeTexture> {
        self.stamp.as_ref().map(|_| &self.previous)
    }
    pub fn matches(&self, primary: &GpuVisibility, lights: &Rc<LightSet>, frame: u32) -> bool {
        self.stamp.as_ref().is_some_and(|old| {
            old.frame.wrapping_add(1) == frame
                && old.serial.wrapping_add(1) == primary.serial
                && old.stream.ptr_eq(&Rc::downgrade(&primary.stream))
                && old.lights.ptr_eq(&Rc::downgrade(lights))
        })
    }
    pub fn publish(&mut self, primary: &GpuVisibility, lights: &Rc<LightSet>, frame: u32) {
        self.stamp = Some(Stamp {
            stream: Rc::downgrade(&primary.stream),
            serial: primary.serial,
            frame,
            lights: Rc::downgrade(lights),
        });
        if self
            .domain
            .enhanced
            .is_none_or(|(_, rounds)| rounds % 2 == 0)
        {
            std::mem::swap(&mut self.previous, &mut self.next);
        }
    }
}
impl RestirLights {
    pub(super) fn domain(self, usage: BankUse) -> Domain {
        Domain {
            usage,
            strategy: self.strategy,
            temporal: self.history_limit > 0,
            enhanced: self.options().map(|o| (o, self.neighbors)),
        }
    }
    pub(super) fn options(self) -> Option<EnhancedLights> {
        match self.strategy {
            LightStrategy::Direct => None,
            LightStrategy::Indirect | LightStrategy::Path { .. } => Some(EnhancedLights {
                min_bounces: 1,
                max_bounces: match self.strategy {
                    LightStrategy::Path { max_bounces } => max_bounces,
                    _ => 1,
                },
                prefix: PrefixProposal::Surface,
                enhancements: Enhancements::FORCE_NEE,
                duplication: None,
                ..Default::default()
            }),
            LightStrategy::Enhanced(o) => Some(o),
        }
    }
    pub(super) fn validate(self, remaining: u32) -> Result<[u32; 4]> {
        let bounds = if let Some(o) = self.options() {
            o.settings(self.neighbors)
                .validate()
                .map_err(|_| invalid("invalid Enhanced light settings"))?;
            (o.min_bounces, o.max_bounces)
        } else {
            (0, 0)
        };
        if self.history_limit > 65535 || self.neighbors > 8 {
            return Err(invalid("invalid history limit or neighborhood"));
        }
        self.budget.encode(bounds.0, bounds.1, remaining)
    }
}

#[test]
fn transport_omits_only_the_diagnostic_plane() {
    for (strategy, public, replay) in [
        (LightStrategy::Direct, 3, 3),
        (LightStrategy::Indirect, 4, 3),
        (LightStrategy::Path { max_bounces: 6 }, 4, 3),
        (
            LightStrategy::Enhanced(EnhancedLights {
                enhancements: Enhancements::ALL.without(Enhancements::FORCE_NEE),
                ..Default::default()
            }),
            5,
            4,
        ),
    ] {
        let settings = RestirLights {
            strategy,
            ..Default::default()
        };
        let external = settings.domain(BankUse::Public);
        let internal = settings.domain(BankUse::Replay);
        assert_eq!(Bank::shape(external), (public, true));
        assert_eq!(Bank::shape(internal), (replay, true));
        assert!(external != internal);
    }
}

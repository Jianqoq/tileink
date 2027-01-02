//! The hybrid renderer declares native attachments and passes for the
//! generic 3D graph. Program variants and physical resources stay with their
//! stages and the native recorder.
use crate::scene3d::passes::{Result, invalid};
use crate::scene3d::render_graph::{CompiledGraph, RenderGraph};
use std::iter::once;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "The features can be toggled independently"
)]
pub(in crate::native::scene3d) struct Modules {
    pub local_proposals: bool,
    pub light_pool: bool,
    pub reconstruction: Reconstruction,
    pub restir_gi: bool,
    pub restir_reuse: bool,
    pub orca_sharc: bool,
    pub nrc: bool,
    pub optics: bool,
    pub split_optics: bool,
    pub optical_matte: bool,
    pub rear_receivers: bool,
    pub rear_matte: bool,
    pub shadow: bool,
    pub diffuse: bool,
    pub specular: bool,
}

impl Modules {
    pub const fn pixel_gi(self) -> bool {
        self.restir_gi || self.orca_sharc || self.nrc
    }

    const fn secondary(self) -> bool {
        self.optics
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::native::scene3d) enum Reconstruction {
    Off,
    Tsr,
    Vendor { fused_guides: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Attachment {
    Receivers,
    PreviousFrame,
    LocalLightDraws,
    LightDraws,
    GBuffer,
    Reservoirs,
    SecondaryQueue,
    ClearedQueue,
    Direct,
    FilteredShadow,
    Ambient,
    SecondaryWork,
    SharcClearedCache,
    SharcSeeds,
    SharcResolvedCache,
    SharcCache,
    IndirectLight,
    GiCandidates,
    NrcRecords,
    RearIndirect,
    RearReceiverSignal,
    RearMatte,
    FilteredDiffuse,
    PackedDiffuse,
    BaseHdr,
    OpticalRecords,
    OpticalContinuation,
    OpticalMatte,
    TransmissionResidual,
    ResolvedReflection,
    ResolvedTransmission,
    FilteredSpecular,
    LinearHdr,
    VendorGuides,
    VendorResult,
    ReconstructedHdr,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::native::scene3d) enum Stage {
    LocalProposals,
    LightPool,
    ClearQueue,
    Geometry,
    Direct,
    Shadow,
    Ambient,
    RestirGi,
    RestirCandidates,
    RestirResample,
    SharcClear,
    SharcSeeds,
    SharcUpdate,
    SharcPublish,
    Orca,
    NrcTrace,
    NrcUpdate,
    RearReceivers,
    RearMatte,
    Diffuse,
    PackDiffuse,
    Base,
    Optics,
    OpticalContinuation,
    OpticalMatte,
    OpticalResolve,
    Specular,
    Compose,
    Temporal,
    VendorGuides,
    VendorReconstruction,
    VendorOutput,
}

impl Stage {
    pub const fn profile_name(self) -> &'static str {
        match self {
            Self::LocalProposals | Self::LightPool => "Hybrid light proposals",
            Self::ClearQueue | Self::Geometry => "Hybrid geometry and reservoirs",
            Self::Direct => "Hybrid direct light",
            Self::Shadow => "Hybrid shadow denoise",
            Self::Ambient => "Hybrid contact shadows and work queues",
            Self::RestirGi => "Hybrid indirect / ReSTIR GI",
            Self::RestirCandidates => "Hybrid indirect / ReSTIR GI candidate",
            Self::RestirResample => "Hybrid indirect / ReSTIR GI resampling",
            Self::SharcClear => "Hybrid indirect / ORCA + SHaRC clear",
            Self::SharcSeeds => "Hybrid indirect / ORCA + SHaRC seeds",
            Self::SharcUpdate => "Hybrid indirect / SHaRC resolve",
            Self::SharcPublish => "Hybrid indirect / SHaRC publish",
            Self::Orca => "Hybrid indirect / ORCA reconstruction",
            Self::NrcTrace => "Hybrid indirect / NRC trace",
            Self::NrcUpdate => "Hybrid indirect / NRC update and query",
            Self::RearReceivers => "Hybrid optics / Transmission receivers",
            Self::RearMatte => "Hybrid optics / Rear diffuse continuation",
            Self::Diffuse => "Hybrid diffuse denoise / Filter",
            Self::PackDiffuse => "Hybrid diffuse denoise / Pack signal",
            Self::Base => "Hybrid base lighting",
            Self::Optics => "Hybrid optics",
            Self::OpticalContinuation => "Hybrid optics / Continuation",
            Self::OpticalMatte => "Hybrid optics / Deferred matte",
            Self::OpticalResolve => "Hybrid optics / Resolve",
            Self::Specular => "Hybrid specular denoise",
            Self::Compose => "Hybrid compose",
            Self::Temporal => "Hybrid reconstruction",
            Self::VendorGuides => "Hybrid reconstruction / Pack guides",
            Self::VendorReconstruction => "Hybrid reconstruction / Vendor",
            Self::VendorOutput => "Hybrid reconstruction / Output",
        }
    }
}

fn compile(m: Modules) -> Result<CompiledGraph<Stage, Attachment>> {
    use Attachment as A;
    use Stage as S;
    let mut graph = RenderGraph::new([A::Receivers, A::PreviousFrame]);
    let maybe = |enabled: bool, attachment| enabled.then_some(attachment);
    if m.local_proposals {
        graph.add_pass(S::LocalProposals, [], [A::LocalLightDraws]);
    }
    if m.light_pool {
        graph.add_pass(S::LightPool, [], [A::LightDraws]);
    }
    if m.secondary() {
        graph.add_pass(S::ClearQueue, [], [A::ClearedQueue]);
    }
    graph.add_pass(
        S::Geometry,
        [A::Receivers, A::PreviousFrame]
            .into_iter()
            .chain(maybe(m.light_pool, A::LightDraws))
            .chain(maybe(m.secondary(), A::ClearedQueue)),
        [A::GBuffer, A::Reservoirs]
            .into_iter()
            .chain(maybe(m.secondary(), A::SecondaryQueue)),
    );
    graph.add_pass(
        S::Direct,
        [A::GBuffer, A::Reservoirs, A::Receivers]
            .into_iter()
            .chain(maybe(m.local_proposals, A::LocalLightDraws)),
        [A::Direct],
    );
    if m.shadow {
        graph.add_pass(S::Shadow, [A::Direct], [A::FilteredShadow]);
    }
    graph.add_pass(
        S::Ambient,
        [A::GBuffer, A::Direct, A::Receivers]
            .into_iter()
            .chain(maybe(m.shadow, A::FilteredShadow))
            .chain(maybe(m.secondary(), A::SecondaryQueue)),
        once(A::Ambient).chain(maybe(m.secondary(), A::SecondaryWork)),
    );
    if m.restir_gi && m.restir_reuse {
        graph.add_pass(
            S::RestirCandidates,
            [A::Receivers, A::GBuffer, A::PreviousFrame]
                .into_iter()
                .chain(maybe(m.light_pool, A::LightDraws)),
            [A::GiCandidates],
        );
        graph.add_pass(
            S::RestirResample,
            [A::Receivers, A::GBuffer, A::PreviousFrame, A::GiCandidates],
            [A::IndirectLight],
        );
    } else if m.restir_gi {
        graph.add_pass(
            S::RestirGi,
            [A::Receivers, A::GBuffer, A::PreviousFrame]
                .into_iter()
                .chain(maybe(m.light_pool, A::LightDraws)),
            [A::IndirectLight],
        );
    } else if m.orca_sharc {
        graph.add_pass(S::SharcClear, [A::PreviousFrame], [A::SharcClearedCache]);
        graph.add_pass(
            S::SharcSeeds,
            [A::Receivers, A::GBuffer, A::SharcClearedCache],
            [A::SharcSeeds],
        );
        graph.add_pass(S::SharcUpdate, [A::SharcSeeds], [A::SharcResolvedCache]);
        graph.add_pass(S::SharcPublish, [A::SharcResolvedCache], [A::SharcCache]);
        graph.add_pass(
            S::Orca,
            [A::Receivers, A::GBuffer, A::SharcSeeds, A::SharcCache],
            [A::IndirectLight],
        );
    } else if m.nrc {
        graph.add_pass(
            S::NrcTrace,
            [A::Receivers, A::GBuffer]
                .into_iter()
                .chain(maybe(m.light_pool, A::LightDraws)),
            [A::NrcRecords],
        );
        graph.add_pass(S::NrcUpdate, [A::NrcRecords], [A::IndirectLight]);
    }
    // The consumers order reuse of the physical NRD scratch. Shadow is read
    // by Ambient before Diffuse writes it, then Base and Optics finish using
    // the diffuse result before Specular writes it again.
    if m.rear_receivers {
        graph.add_pass(
            S::RearReceivers,
            [
                A::Receivers,
                A::GBuffer,
                A::PreviousFrame,
                A::Direct,
                A::Ambient,
                A::IndirectLight,
                A::SecondaryWork,
            ],
            [A::RearIndirect, A::RearReceiverSignal],
        );
    }
    if m.rear_matte {
        graph.add_pass(
            S::RearMatte,
            [A::RearIndirect, A::RearReceiverSignal, A::SecondaryWork],
            [A::RearMatte],
        );
    }
    let indirect = if m.rear_matte {
        Some(A::RearMatte)
    } else if m.rear_receivers {
        Some(A::RearIndirect)
    } else {
        maybe(m.pixel_gi(), A::IndirectLight)
    };
    if m.diffuse && m.pixel_gi() {
        graph.add_pass(
            S::PackDiffuse,
            [A::Ambient, A::Direct, A::Receivers, A::GBuffer]
                .into_iter()
                .chain(indirect)
                .chain(maybe(m.rear_receivers, A::RearReceiverSignal)),
            [A::PackedDiffuse],
        );
    }
    if m.diffuse {
        graph.add_pass(
            S::Diffuse,
            once(A::Ambient).chain(maybe(m.pixel_gi(), A::PackedDiffuse)),
            [A::FilteredDiffuse],
        );
    }
    graph.add_pass(
        S::Base,
        [A::Receivers, A::GBuffer, A::Direct, A::Ambient]
            .into_iter()
            .chain(indirect)
            .chain(maybe(m.diffuse, A::FilteredDiffuse)),
        [A::BaseHdr],
    );
    let mut optical = A::OpticalRecords;
    if m.optics {
        graph.add_pass(
            S::Optics,
            [A::Receivers, A::GBuffer, A::BaseHdr, A::SecondaryWork]
                .into_iter()
                .chain(maybe(m.rear_receivers, A::RearReceiverSignal))
                .chain(maybe(m.diffuse, A::FilteredDiffuse)),
            once(optical).chain(maybe(
                m.rear_receivers && !m.split_optics,
                A::TransmissionResidual,
            )),
        );
        if m.split_optics {
            graph.add_pass(
                S::OpticalContinuation,
                [
                    optical,
                    A::Receivers,
                    A::GBuffer,
                    A::BaseHdr,
                    A::SecondaryWork,
                ]
                .into_iter()
                .chain(maybe(m.rear_receivers, A::RearReceiverSignal))
                .chain(maybe(m.diffuse, A::FilteredDiffuse)),
                once(A::OpticalContinuation)
                    .chain(maybe(m.rear_receivers, A::TransmissionResidual)),
            );
            optical = A::OpticalContinuation;
        }
        if m.optical_matte {
            graph.add_pass(
                S::OpticalMatte,
                [optical, A::Receivers, A::SecondaryWork],
                [A::OpticalMatte],
            );
            optical = A::OpticalMatte;
        }
        graph.add_pass(
            S::OpticalResolve,
            [
                A::Receivers,
                A::GBuffer,
                A::Direct,
                A::SecondaryWork,
                optical,
            ]
            .into_iter()
            .chain(maybe(m.rear_receivers, A::TransmissionResidual)),
            once(A::ResolvedReflection).chain(maybe(m.rear_receivers, A::ResolvedTransmission)),
        );
    }
    if m.specular {
        graph.add_pass(S::Specular, [A::ResolvedReflection], [A::FilteredSpecular]);
    }
    graph.add_pass(
        S::Compose,
        [A::Receivers, A::GBuffer, A::Direct, A::Ambient, A::BaseHdr]
            .into_iter()
            .chain(
                m.optics
                    .then_some([optical, A::ResolvedReflection])
                    .into_iter()
                    .flatten(),
            )
            .chain(maybe(m.rear_receivers, A::ResolvedTransmission))
            .chain(maybe(m.specular, A::FilteredSpecular)),
        [
            if m.reconstruction == (Reconstruction::Vendor { fused_guides: true }) {
                A::VendorGuides
            } else {
                A::LinearHdr
            },
        ],
    );
    let output = match m.reconstruction {
        Reconstruction::Off => A::LinearHdr,
        Reconstruction::Tsr => {
            graph.add_pass(
                S::Temporal,
                [A::Receivers, A::GBuffer, A::PreviousFrame, A::LinearHdr],
                [A::ReconstructedHdr],
            );
            A::ReconstructedHdr
        }
        Reconstruction::Vendor { fused_guides } => {
            if !fused_guides {
                graph.add_pass(
                    S::VendorGuides,
                    [A::Receivers, A::GBuffer, A::LinearHdr],
                    [A::VendorGuides],
                );
            }
            graph.add_pass(
                S::VendorReconstruction,
                [A::VendorGuides, A::PreviousFrame],
                [A::VendorResult],
            );
            graph.add_pass(S::VendorOutput, [A::VendorResult], [A::ReconstructedHdr]);
            A::ReconstructedHdr
        }
    };
    graph.compile(&[output])
}

pub(in crate::native::scene3d) struct Plan {
    pub modules: Modules,
    compiled: CompiledGraph<Stage, Attachment>,
}

impl Plan {
    pub fn passes(&self) -> &[Stage] {
        self.compiled.passes()
    }
}

#[derive(Default)]
pub(in crate::native::scene3d) struct HybridGraph(Option<Plan>);

impl HybridGraph {
    pub fn plan(&mut self, modules: Modules) -> Result<&Plan> {
        if self
            .0
            .as_ref()
            .is_none_or(|cached| cached.modules != modules)
        {
            let compiled = compile(modules)?;
            self.0 = Some(Plan { modules, compiled });
        }
        self.0
            .as_ref()
            .ok_or_else(|| invalid("missing compiled hybrid frame plan"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hybrid_graph_prunes_disabled_modules_and_validates_scratch_consumers() {
        let mut graph = HybridGraph::default();
        for flags in 0..16384 {
            let rear = flags & 1024 != 0 && flags & 10 == 10 && flags & 896 != 0;
            let modules = Modules {
                light_pool: flags & 16 != 0,
                local_proposals: flags & 1 != 0,
                reconstruction: match flags & 96 {
                    32 => Reconstruction::Tsr,
                    64 => Reconstruction::Vendor {
                        fused_guides: false,
                    },
                    96 => Reconstruction::Vendor { fused_guides: true },
                    _ => Reconstruction::Off,
                },
                restir_gi: flags & 128 != 0,
                restir_reuse: flags & 384 == 384,
                orca_sharc: flags & 384 == 256,
                nrc: flags & 896 == 512,
                optics: flags & 2 != 0,
                split_optics: flags & 2050 == 2050,
                optical_matte: flags & 4098 == 4098 && flags & 8 == 0,
                rear_receivers: rear,
                rear_matte: rear && flags & 8192 != 0,
                shadow: flags & 4 != 0,
                diffuse: flags & 8 != 0,
                specular: flags & 64 != 0 && flags & 2 != 0,
            };
            let plan = graph.plan(modules).unwrap();
            assert_eq!(
                plan.compiled
                    .lifetime(&Attachment::SecondaryQueue)
                    .is_some(),
                modules.secondary()
            );
            let expected = [
                (Stage::LocalProposals, modules.local_proposals),
                (Stage::LightPool, modules.light_pool),
                (Stage::ClearQueue, modules.secondary()),
                (Stage::Geometry, true),
                (Stage::Direct, true),
                (Stage::Shadow, modules.shadow),
                (Stage::Ambient, true),
                (Stage::RestirGi, modules.restir_gi && !modules.restir_reuse),
                (
                    Stage::RestirCandidates,
                    modules.restir_gi && modules.restir_reuse,
                ),
                (
                    Stage::RestirResample,
                    modules.restir_gi && modules.restir_reuse,
                ),
                (Stage::SharcClear, modules.orca_sharc),
                (Stage::SharcSeeds, modules.orca_sharc),
                (Stage::SharcUpdate, modules.orca_sharc),
                (Stage::SharcPublish, modules.orca_sharc),
                (Stage::Orca, modules.orca_sharc),
                (Stage::NrcTrace, modules.nrc),
                (Stage::NrcUpdate, modules.nrc),
                (Stage::RearReceivers, modules.rear_receivers),
                (Stage::RearMatte, modules.rear_matte),
                (Stage::PackDiffuse, modules.diffuse && modules.pixel_gi()),
                (Stage::Diffuse, modules.diffuse),
                (Stage::Base, true),
                (Stage::Optics, modules.optics),
                (Stage::OpticalContinuation, modules.split_optics),
                (Stage::OpticalMatte, modules.optical_matte),
                (Stage::OpticalResolve, modules.optics),
                (Stage::Specular, modules.specular),
                (Stage::Compose, true),
                (
                    Stage::Temporal,
                    modules.reconstruction == Reconstruction::Tsr,
                ),
                (
                    Stage::VendorGuides,
                    modules.reconstruction
                        == Reconstruction::Vendor {
                            fused_guides: false,
                        },
                ),
                (
                    Stage::VendorReconstruction,
                    matches!(modules.reconstruction, Reconstruction::Vendor { .. }),
                ),
                (
                    Stage::VendorOutput,
                    matches!(modules.reconstruction, Reconstruction::Vendor { .. }),
                ),
            ]
            .into_iter()
            .filter_map(|(s, enabled)| enabled.then_some(s))
            .collect::<Vec<_>>();
            assert_eq!(plan.passes(), expected);
            let allocation = plan.passes().as_ptr();
            assert_eq!(graph.plan(modules).unwrap().passes().as_ptr(), allocation);
        }
        let modules = Modules {
            local_proposals: false,
            light_pool: false,
            reconstruction: Reconstruction::Off,
            restir_gi: false,
            restir_reuse: false,
            orca_sharc: false,
            nrc: false,
            optics: false,
            split_optics: false,
            optical_matte: false,
            rear_receivers: false,
            rear_matte: false,
            shadow: false,
            diffuse: false,
            specular: true,
        };
        assert!(graph.plan(modules).is_err());
    }
}

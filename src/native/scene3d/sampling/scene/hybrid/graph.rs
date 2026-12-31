//! The hybrid renderer declares native attachments and passes for the
//! generic 3D graph. Program variants and physical resources stay with their
//! stages and the native recorder.
use super::super::{Result, invalid};
use crate::scene3d::render_graph::{CompiledGraph, RenderGraph};
use std::iter::once;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "The features can be toggled independently"
)]
pub(super) struct Modules {
    pub proposals: bool,
    pub reconstruction: bool,
    pub indirect: bool,
    pub restir_gi: bool,
    pub orca_sharc: bool,
    pub nrc: bool,
    pub optics: bool,
    pub shadow: bool,
    pub diffuse: bool,
    pub specular: bool,
}

impl Modules {
    pub const fn pixel_gi(self) -> bool {
        self.restir_gi || self.orca_sharc || self.nrc
    }

    const fn secondary(self) -> bool {
        (self.indirect && !self.pixel_gi()) || self.optics
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Attachment {
    Receivers,
    PreviousFrame,
    LightDraws,
    GBuffer,
    Reservoirs,
    SecondaryQueue,
    Direct,
    FilteredShadow,
    Ambient,
    SecondaryWork,
    ProbeField,
    ProbeSamples,
    FilteredDiffuse,
    BaseHdr,
    OpticalRecords,
    ResolvedReflection,
    FilteredSpecular,
    LinearHdr,
    ReconstructedHdr,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Stage {
    LightProposals,
    Geometry,
    Direct,
    Shadow,
    Ambient,
    Indirect,
    RestirGi,
    OrcaSharc,
    Nrc,
    Diffuse,
    Base,
    Optics,
    Specular,
    Compose,
    Reconstruction,
}

impl Stage {
    pub const fn profile_name(self) -> &'static str {
        match self {
            Self::LightProposals => "Hybrid light proposals",
            Self::Geometry => "Hybrid geometry and reservoirs",
            Self::Direct => "Hybrid direct light",
            Self::Shadow => "Hybrid shadow denoise",
            Self::Ambient => "Hybrid ambient and work queues",
            Self::Indirect => "Hybrid indirect",
            Self::RestirGi => "Hybrid indirect / ReSTIR GI",
            Self::OrcaSharc => "Hybrid indirect / ORCA + SHaRC",
            Self::Nrc => "Hybrid indirect / NRC",
            Self::Diffuse => "Hybrid diffuse denoise",
            Self::Base => "Hybrid base lighting",
            Self::Optics => "Hybrid optics",
            Self::Specular => "Hybrid specular denoise",
            Self::Compose => "Hybrid compose",
            Self::Reconstruction => "Hybrid reconstruction",
        }
    }
}

fn compile(m: Modules) -> Result<CompiledGraph<Stage, Attachment>> {
    use Attachment as A;
    use Stage as S;
    let mut graph = RenderGraph::new([A::Receivers, A::PreviousFrame]);
    let maybe = |enabled: bool, attachment| enabled.then_some(attachment);
    if m.proposals {
        graph.add_pass(S::LightProposals, [], [A::LightDraws]);
    }
    graph.add_pass(
        S::Geometry,
        [A::Receivers, A::PreviousFrame]
            .into_iter()
            .chain(maybe(m.proposals, A::LightDraws)),
        [A::GBuffer, A::Reservoirs]
            .into_iter()
            .chain(maybe(m.secondary(), A::SecondaryQueue)),
    );
    graph.add_pass(
        S::Direct,
        [A::GBuffer, A::Reservoirs, A::Receivers],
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
    if m.restir_gi {
        graph.add_pass(
            S::RestirGi,
            [A::Receivers, A::GBuffer, A::PreviousFrame],
            [A::ProbeSamples],
        );
    } else if m.orca_sharc {
        graph.add_pass(
            S::OrcaSharc,
            [A::Receivers, A::GBuffer, A::PreviousFrame],
            [A::ProbeSamples],
        );
    } else if m.nrc {
        graph.add_pass(S::Nrc, [A::Receivers, A::GBuffer], [A::ProbeSamples]);
    } else if m.indirect {
        graph.add_pass(
            S::Indirect,
            [A::Receivers, A::GBuffer, A::Direct, A::SecondaryWork],
            [A::ProbeField, A::ProbeSamples],
        );
    }
    // The consumers order reuse of the physical NRD scratch. Shadow is read
    // by Ambient before Diffuse writes it, then Base and Optics finish using
    // the diffuse result before Specular writes it again.
    let probes = || {
        maybe(m.indirect && !m.pixel_gi(), A::ProbeField)
            .into_iter()
            .chain(maybe(m.indirect, A::ProbeSamples))
    };
    if m.diffuse {
        graph.add_pass(
            S::Diffuse,
            [A::Ambient, A::Direct, A::Receivers, A::GBuffer]
                .into_iter()
                .chain(probes())
                .chain(maybe(m.pixel_gi() && m.optics, A::SecondaryWork)),
            [A::FilteredDiffuse],
        );
    }
    graph.add_pass(
        S::Base,
        [A::Receivers, A::GBuffer, A::Direct, A::Ambient]
            .into_iter()
            .chain(probes())
            .chain(maybe(m.diffuse, A::FilteredDiffuse)),
        [A::BaseHdr],
    );
    if m.optics {
        graph.add_pass(
            S::Optics,
            [A::Receivers, A::GBuffer, A::BaseHdr, A::SecondaryWork],
            [A::OpticalRecords, A::ResolvedReflection],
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
                    .then_some([A::OpticalRecords, A::ResolvedReflection])
                    .into_iter()
                    .flatten(),
            )
            .chain(maybe(m.specular, A::FilteredSpecular)),
        [A::LinearHdr],
    );
    if m.reconstruction {
        graph.add_pass(
            S::Reconstruction,
            [A::Receivers, A::GBuffer, A::PreviousFrame, A::LinearHdr],
            [A::ReconstructedHdr],
        );
    }
    let output = if m.reconstruction {
        A::ReconstructedHdr
    } else {
        A::LinearHdr
    };
    graph.compile(&[output])
}

pub(super) struct Plan {
    pub modules: Modules,
    pub secondary: bool,
    compiled: CompiledGraph<Stage, Attachment>,
}

impl Plan {
    pub fn passes(&self) -> &[Stage] {
        self.compiled.passes()
    }
}

#[derive(Default)]
pub(super) struct HybridGraph(Option<Plan>);

impl HybridGraph {
    pub fn plan(&mut self, modules: Modules) -> Result<&Plan> {
        if self
            .0
            .as_ref()
            .is_none_or(|cached| cached.modules != modules)
        {
            let compiled = compile(modules)?;
            let secondary = compiled.lifetime(&Attachment::SecondaryQueue).is_some();
            self.0 = Some(Plan {
                modules,
                secondary,
                compiled,
            });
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
        for flags in 0..1024 {
            let modules = Modules {
                proposals: flags & 16 != 0,
                reconstruction: flags & 32 != 0,
                indirect: flags & 897 != 0,
                restir_gi: flags & 128 != 0,
                orca_sharc: flags & 384 == 256,
                nrc: flags & 896 == 512,
                optics: flags & 2 != 0,
                shadow: flags & 4 != 0,
                diffuse: flags & 8 != 0,
                specular: flags & 64 != 0 && flags & 2 != 0,
            };
            let plan = graph.plan(modules).unwrap();
            assert_eq!(plan.secondary, modules.secondary());
            let expected = [
                (Stage::LightProposals, modules.proposals),
                (Stage::Geometry, true),
                (Stage::Direct, true),
                (Stage::Shadow, modules.shadow),
                (Stage::Ambient, true),
                (Stage::Indirect, modules.indirect && !modules.pixel_gi()),
                (Stage::RestirGi, modules.restir_gi),
                (Stage::OrcaSharc, modules.orca_sharc),
                (Stage::Nrc, modules.nrc),
                (Stage::Diffuse, modules.diffuse),
                (Stage::Base, true),
                (Stage::Optics, modules.optics),
                (Stage::Specular, modules.specular),
                (Stage::Compose, true),
                (Stage::Reconstruction, modules.reconstruction),
            ]
            .into_iter()
            .filter_map(|(s, enabled)| enabled.then_some(s))
            .collect::<Vec<_>>();
            assert_eq!(plan.passes(), expected);
            let allocation = plan.passes().as_ptr();
            assert_eq!(graph.plan(modules).unwrap().passes().as_ptr(), allocation);
        }
        let modules = Modules {
            proposals: false,
            reconstruction: false,
            indirect: false,
            restir_gi: false,
            orca_sharc: false,
            nrc: false,
            optics: false,
            shadow: false,
            diffuse: false,
            specular: true,
        };
        assert!(graph.plan(modules).is_err());
    }
}

use super::inspect::RayView;
use crate::scene3d::passes::Result;
use crate::scene3d::render_graph::{CompiledGraph, RenderGraph};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::native::scene3d) enum Output {
    Beauty,
    Raw,
    DiagnosticColor,
    DiagnosticData,
}

impl Output {
    pub(in crate::native::scene3d) const fn for_view(view: RayView, scaled: bool) -> Self {
        match view {
            RayView::Beauty => Self::Beauty,
            RayView::Raw if !scaled => Self::Raw,
            view if view.data() => Self::DiagnosticData,
            _ => Self::DiagnosticColor,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::native::scene3d) enum Stage {
    Visibility,
    Transport,
    Filter(usize),
    Inspect,
    Display,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Attachment {
    Scene,
    PreviousFrame,
    Visibility,
    Transport,
    Filter(usize),
    Diagnostic,
    Target,
}

fn compile(output: Output, filters: usize) -> Result<CompiledGraph<Stage, Attachment>> {
    use Attachment as A;
    let mut graph = RenderGraph::new([A::Scene, A::PreviousFrame]);
    graph.add_pass(
        Stage::Visibility,
        [A::Scene, A::PreviousFrame],
        [A::Visibility],
    );
    graph.add_pass(
        Stage::Transport,
        [A::Scene, A::Visibility, A::PreviousFrame],
        [A::Transport],
    );
    let mut color = A::Transport;
    for index in 0..filters {
        let filtered = A::Filter(index);
        graph.add_pass(
            Stage::Filter(index),
            [A::Transport, A::Visibility, A::PreviousFrame]
                .into_iter()
                .chain((index != 0).then_some(color)),
            [filtered],
        );
        color = filtered;
    }
    // The raw and filtered outputs remain available to the caller. Temporal
    // filters accept a frame even when the screen shows another output.
    let mut exports = vec![A::Target, A::Transport];
    if filters != 0 {
        exports.push(color);
    }
    match output {
        Output::Beauty => {
            graph.add_pass(Stage::Display, [color], [A::Target]);
        }
        Output::Raw => {
            graph.add_pass(Stage::Display, [A::Transport], [A::Target]);
        }
        Output::DiagnosticColor | Output::DiagnosticData => {
            let direct = output == Output::DiagnosticData;
            graph.add_pass(
                Stage::Inspect,
                std::iter::once(A::Transport).chain((filters != 0).then_some(color)),
                std::iter::once(A::Diagnostic).chain(direct.then_some(A::Target)),
            );
            exports.push(A::Diagnostic);
            if !direct {
                graph.add_pass(Stage::Display, [A::Diagnostic], [A::Target]);
            }
        }
    }
    graph.compile(&exports)
}

pub(in crate::native::scene3d) struct PathGraph {
    output: Output,
    filters: usize,
    plan: CompiledGraph<Stage, Attachment>,
}

impl PathGraph {
    pub(in crate::native::scene3d) fn new(output: Output, filters: usize) -> Result<Self> {
        Ok(Self {
            output,
            filters,
            plan: compile(output, filters)?,
        })
    }

    pub(in crate::native::scene3d) fn stages(&mut self, output: Output) -> Result<&[Stage]> {
        if self.output != output {
            self.plan = compile(output, self.filters)?;
            self.output = output;
        }
        Ok(self.plan.passes())
    }
}

#[test]
fn path_frame_graph_preserves_filter_history_in_preview_and_skips_unused_passes() {
    use Stage::*;
    let mut raw = PathGraph::new(Output::Beauty, 0).unwrap();
    assert_eq!(
        raw.stages(Output::Beauty).unwrap(),
        [Visibility, Transport, Display]
    );
    let mut filtered = PathGraph::new(Output::Beauty, 2).unwrap();
    let beauty = [Visibility, Transport, Filter(0), Filter(1), Display];
    assert_eq!(filtered.stages(Output::Beauty).unwrap(), beauty);
    assert_eq!(filtered.stages(Output::Raw).unwrap(), beauty);
    assert_eq!(
        filtered.stages(Output::DiagnosticColor).unwrap(),
        [
            Visibility,
            Transport,
            Filter(0),
            Filter(1),
            Inspect,
            Display
        ]
    );
    assert_eq!(
        filtered.stages(Output::DiagnosticData).unwrap(),
        [Visibility, Transport, Filter(0), Filter(1), Inspect]
    );
    assert_eq!(filtered.stages(Output::Beauty).unwrap(), beauty);
}

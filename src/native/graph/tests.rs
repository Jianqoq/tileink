use super::*;
use GraphResource::{Imported, Persistent, Temporary};
fn edge(input: usize, output: usize) -> GraphPass {
    GraphPass {
        stage: GraphStage::Copy,
        reads: vec![input],
        output,
    }
}

fn context() -> Result<NativeContext, NativeError> {
    use crate::{NativeBackend, NativeContextOptions};
    let backend = if cfg!(feature = "dx12") {
        NativeBackend::Dx12
    } else if cfg!(feature = "vulkan") {
        NativeBackend::Vulkan
    } else {
        NativeBackend::Metal
    };
    NativeContext::new(backend, &NativeContextOptions::default())
}

#[test]
fn rejected_resize_preserves_the_previous_persistent_target() -> Result<(), NativeError> {
    let context = context()?;
    let mut renderer = crate::NativeRenderer::with_context(&context, 8, 8)?;
    let output = context.create_texture(8, 8)?;
    let mut graph = RenderGraph::new(
        &context,
        &[Persistent, Imported],
        vec![
            GraphPass {
                stage: GraphStage::Canvas,
                reads: vec![],
                output: 0,
            },
            GraphPass {
                stage: GraphStage::Copy,
                reads: vec![0],
                output: 1,
            },
        ],
    )?;
    for receipt in graph.execute([8, 8], &[&output], |pass| {
        renderer.render_to_texture(&crate::Canvas::new(8, 8, 1.), pass.output)
    })? {
        receipt.wait()?;
    }
    let previous = graph.storage[0].clone();
    assert!(
        graph
            .execute([16, 8], &[&output], |_| unreachable!())
            .is_err()
    );
    assert!(previous.aliases(&graph.storage[0]));
    Ok(())
}

#[test]
fn partial_failure_retires_accepted_passes_including_a_foreign_receipt() -> Result<(), NativeError>
{
    use crate::{Canvas, NativeRenderer};
    let context = context()?;
    let mut renderer = NativeRenderer::with_context(&context, 8, 8)?;
    let mut foreign = NativeRenderer::new(context.backend(), 8, 8)?;
    let output = context.create_texture(8, 8)?;
    let canvas = Canvas::new(8, 8, 1.);
    renderer.render_to_texture(&canvas, &output)?.wait()?;
    let mut graph = RenderGraph::new(
        &context,
        &[Temporary, Imported],
        vec![
            GraphPass {
                stage: GraphStage::Canvas,
                reads: vec![],
                output: 0,
            },
            GraphPass {
                stage: GraphStage::Canvas,
                reads: vec![0],
                output: 1,
            },
        ],
    )?;
    for submit_foreign in [false, true] {
        let mut completions = Vec::new();
        let result = graph.execute([8, 8], &[&output], |pass| {
            let receipt = if pass.index == 0 {
                renderer.render_to_texture(&canvas, pass.output)?
            } else if submit_foreign {
                foreign.render(&canvas)?
            } else {
                return Err(invalid("recording failed after the first submission"));
            };
            completions.push(receipt.completion());
            Ok(receipt)
        });
        assert!(result.is_err());
        assert_eq!(completions.len(), 1 + usize::from(submit_foreign));
        assert!(completions.iter().all(|done| done.get()));
    }
    Ok(())
}
#[test]
fn no_forward_edges_feedback_or_duplicate_writes() {
    for passes in [
        vec![edge(0, 0)],
        vec![edge(1, 0)],
        vec![edge(1, 0), edge(0, 1)],
        vec![edge(0, 1), edge(0, 1)],
        vec![edge(0, 2)],
    ] {
        assert!(Plan::compile(&[Imported, Temporary], &passes).is_err());
    }
}
#[test]
fn reuse_requires_disjoint_lifetimes_and_temporary_ownership() -> Result<(), NativeError> {
    let plan = Plan::compile(
        &[
            Imported, Temporary, Temporary, Temporary, Persistent, Imported,
        ],
        &[edge(0, 1), edge(1, 2), edge(2, 3), edge(3, 4), edge(4, 5)],
    )?;
    assert_eq!(plan.allocations, 3);
    assert!(matches!((plan.slots[1],plan.slots[3]),(Slot::Owned(x),Slot::Owned(y)) if x==y));
    Ok(())
}

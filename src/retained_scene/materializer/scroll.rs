//! Compare against the existing materialized placements before applying the
//! transaction. A shared immutable source makes the paint check valid across
//! transform edits. Replacing a source creates a new, unclassified placement.
use super::*;
use crate::{
    Brush,
    shared::{affine::GpuAffine, draw_record::DrawTag},
};

impl PersistentSceneMaterializer {
    pub(crate) fn scroll_delta(
        &mut self,
        scene: &RetainedScene,
        changes: &SceneChangeSet,
    ) -> Option<[i32; 2]> {
        if changes.topology_changed
            || changes.hierarchy_changed
            || changes.surface_changed
            || changes.invalidate_all
            || !changes.invalidated_rects.is_empty()
            || !changes.changed_layers.is_empty()
            || !changes.removed_nodes.is_empty()
            || changes.changed_nodes.is_empty()
        {
            return None;
        }
        let mut shift = None;
        for (id, node) in &scene.nodes {
            let (canvas, transform) = match &node.kind {
                NodeKind::Group => continue,
                NodeKind::Scene {
                    canvas,
                    transform,
                    translation_damage: None,
                } => (canvas, *transform),
                // A fixed clip, mask or effect need not move with its contents.
                NodeKind::Layer(_) | NodeKind::Scene { .. } => return None,
            };
            let previous = self.chunks.get_mut(id)?.placement.as_mut()?;
            if !Rc::ptr_eq(canvas, &previous.source) {
                return None;
            }
            let old = Affine::new(previous.transform_bits.map(f64::from_bits));
            let [x, y] = pixel_translation(old, scene.scale_factor())?;
            let [u, v] = pixel_translation(transform, scene.scale_factor())?;
            let delta = [u - x, v - y];
            if delta == [0, 0]
                || shift.is_some_and(|other| other != delta)
                || !*previous
                    .scroll_safe
                    .get_or_insert_with(|| flat_geometry(canvas))
            {
                return None;
            }
            shift = Some(delta);
        }
        shift
    }
}

fn pixel_translation(transform: Affine, scale: f32) -> Option<[i32; 2]> {
    let matrix = GpuAffine::from_logical(transform, scale);
    let x = matrix.e;
    let y = matrix.f;
    // Keep pixel centres exactly representable in the shader's local f32 space.
    let exact = |v: f32| v.abs() <= 4_194_304. && v.fract() == 0.;
    (GpuAffine {
        e: 0.,
        f: 0.,
        ..matrix
    } == GpuAffine::IDENTITY
        && exact(x)
        && exact(y))
    .then_some([x as i32, y as i32])
}

fn flat_geometry(canvas: &Canvas) -> bool {
    canvas.command_lists.len() == 1
        && canvas.command_lists[0]
            .commands
            .iter()
            .all(|cmd| matches!(cmd, Command::Draw(_)))
        && canvas.draw_records.iter().all(|draw| {
            draw.tag == DrawTag::Brush
                && draw.transform == GpuAffine::IDENTITY
                && matches!(
                    canvas.draw_sdf(draw),
                    Some(Sdf::Rect(_) | Sdf::Circle(_) | Sdf::Line(_) | Sdf::CandleStick(_))
                )
                && matches!(canvas.draw_brush_for_record(draw), Some(Brush::Solid(_)))
        })
}

#[cfg(test)]
#[test]
fn scroll_eligibility_is_in_physical_pixels_and_excludes_clipped_groups() {
    assert_eq!(
        pixel_translation(Affine::translate((-4., 8.)), 1.25),
        Some([-5, 10])
    );
    assert_eq!(pixel_translation(Affine::translate((1., 0.)), 1.25), None);
    assert_eq!(pixel_translation(Affine::scale(2.), 1.), None);
    let mut canvas = Canvas::new(96, 96, 1.);
    let rect = Rect::new(0., 0., 64., 64.);
    canvas.push_rect(rect, crate::Radius::ZERO, peniko::Color::WHITE);
    assert!(flat_geometry(&canvas));
    canvas.push_clip_sdf_rect_layer(rect, crate::Radius::ZERO);
    canvas.push_rect(rect, crate::Radius::ZERO, peniko::Color::BLACK);
    canvas.pop_layer();
    assert!(!flat_geometry(&canvas));
}

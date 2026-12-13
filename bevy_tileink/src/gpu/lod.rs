//! Generate independent error bounds against LOD 0, then compact each
//! simplified index stream. All vertex attributes use the same remap.
use super::*;

pub(super) fn simplify(
    vertices: &[Vertex],
    attributes: &[pbr::Attributes],
    source: &[u32],
    mut upload: impl FnMut(&[Vertex], &[pbr::Attributes], &[u32], f32) -> Result<()>,
) -> Result<()> {
    if source.len() < 300 {
        return Ok(());
    }
    let view =
        meshopt::VertexDataAdapter::new(bytemuck::cast_slice(vertices), size_of::<Vertex>(), 0)
            .map_err(|e| NativeError::Recording(e.to_string().into()))?;
    let scale = meshopt::simplify_scale(&view);
    if !scale.is_finite() || scale <= 0. {
        return Ok(());
    }
    let mut previous = source.len();
    let mut bound = 0f32;
    let original: Vec<_> = (0..vertices.len() as u32).collect();
    for ratio in [2, 4, 8] {
        let mut error = 0.;
        let mut indices = meshopt::simplify(
            source,
            &view,
            source.len() / (ratio * 3) * 3,
            0.03,
            meshopt::SimplifyOptions::LockBorder,
            Some(&mut error),
        );
        if indices.is_empty() || indices.len() >= previous {
            continue;
        }
        // Planar reductions can have identical zero residual. Round bounds
        // upward to keep a strictly ordered chain without enabling LOD at 0.
        bound = (error.max(f32::EPSILON) * scale).max(bound.next_up());
        if !bound.is_finite() {
            break;
        }
        previous = indices.len();
        let order = meshopt::optimize_vertex_fetch(&mut indices, &original);
        let positions: Vec<_> = order.iter().map(|&i| vertices[i as usize]).collect();
        let attrs: Vec<_> = order.iter().map(|&i| attributes[i as usize]).collect();
        upload(&positions, &attrs, &indices, bound)?;
    }
    Ok(())
}

#[test]
fn grid_keeps_multiple_levels_and_corresponding_attributes() -> Result<()> {
    let side = 33u32;
    let mut vertices = vec![];
    let mut attrs = vec![];
    let mut indices = vec![];
    for y in 0..side {
        for x in 0..side {
            let k = y * side + x;
            vertices.push(Vertex {
                position: [x as f32, y as f32, 0.],
                normal: [0., 0., 1.],
                uv: [k as f32, 0.],
            });
            attrs.push(pbr::Attributes {
                color: [k as f32; 4],
                ..Default::default()
            });
            if x > 0 && y > 0 {
                indices.extend([k - side - 1, k - side, k, k - side - 1, k, k - 1]);
            }
        }
    }
    let mut count = indices.len();
    let mut error = 0.;
    let mut levels = 0;
    simplify(&vertices, &attrs, &indices, |v, a, i, e| {
        assert!(e > error && i.len() < count && v.len() < vertices.len());
        assert!(i.iter().all(|&id| (id as usize) < v.len()));
        assert!(a.iter().zip(v).all(|(a, v)| a.color[0] == v.uv[0]));
        levels += 1;
        count = i.len();
        error = e;
        Ok(())
    })?;
    assert!(levels >= 2);
    Ok(())
}

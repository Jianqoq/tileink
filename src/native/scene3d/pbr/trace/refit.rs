//! Refit the immutable bind tree in linear time. The original remains
//! available to other instances and older GPU submissions. Topology changes
//! (including collapsed faces) require rebuilding the active face list.
use super::*;
impl Mesh {
    /// Build opaque transport data for one posed version of this topology.
    /// Positions must be in mesh space, in the source vertex order.
    /// # Errors
    /// Rejects missing vertices and non-finite positions or edges.
    pub fn refit(&self, positions: &[[f32; 3]], indices: &[u32]) -> Result<Self, NativeError> {
        if !indices.len().is_multiple_of(3) {
            return Err(invalid("incomplete posed triangle"));
        }
        let triangle = |face: u32| -> Result<Triangle, NativeError> {
            let at = |idx: u32| {
                positions
                    .get(idx as usize)
                    .copied()
                    .map(Vec3::from)
                    .ok_or_else(|| invalid("invalid posed index"))
            };
            let [a, b, c] = indices.as_chunks::<3>().0[face as usize];
            let p = at(a)?;
            let (u, v) = (at(b)? - p, at(c)? - p);
            if !p.is_finite() || !u.is_finite() || !v.is_finite() {
                return Err(invalid("nonfinite posed triangle"));
            }
            Ok(Triangle { face, p, u, v })
        };
        let count = indices.len() / 3;
        let mut items = Vec::with_capacity(count);
        let mut rebuild =
            count != self.0.items.len() || self.0.items.iter().any(|t| t.face as usize >= count);
        for i in 0..count {
            let t = triangle(if rebuild {
                i as u32
            } else {
                self.0.items[i].face
            })?;
            if t.u.cross(t.v).length_squared() > 0. {
                items.push(t);
            }
        }
        rebuild |= items.len() != count;
        let tree = if rebuild {
            Tree::new(items, Triangle::bounds)
        } else {
            let mut nodes: Vec<_> = self
                .0
                .nodes
                .iter()
                .map(|n| Node {
                    first: n.first,
                    end: n.end,
                    skip: n.skip,
                    bounds: n.bounds,
                })
                .collect();
            for i in (0..nodes.len()).rev() {
                let n = &nodes[i];
                let bounds = if n.skip == i + 1 {
                    items[n.first..n.end]
                        .iter()
                        .map(Triangle::bounds)
                        .reduce(Bounds::union)
                        .ok_or_else(|| invalid("empty refit leaf"))?
                } else {
                    let left = &nodes[i + 1];
                    left.bounds.union(nodes[left.skip].bounds)
                };
                nodes[i].bounds = bounds;
            }
            Tree { nodes, items }
        };
        Ok(Self(tree.into(), next_mesh_id(), None, self.3))
    }
}
#[test]
fn refitted_bvh_follows_pose_and_excludes_disabled_materials() -> Result<(), NativeError> {
    let vertices =
        [[-1., -1., 0.], [1., -1., 0.], [1., 1., 0.], [-1., 1., 0.]].map(|position| Vertex {
            position,
            normal: [0., 0., 1.],
            uv: [0.; 2],
        });
    let indices = [0, 1, 2, 0, 2, 3].repeat(5);
    let source = Mesh::build(&vertices, &indices)?;
    let mut positions = vertices
        .iter()
        .map(|v| (Vec3::from(v.position) + Vec3::Z * 2.).to_array())
        .collect::<Vec<_>>();
    let posed = source.refit(&positions, &indices)?;
    assert_ne!(source.1, posed.1);
    assert_eq!(source.3, posed.3);
    let mut material = Material::default();
    let world = Scene::new(vec![
        Instance::new(&posed, Mat4::IDENTITY, &material).unwrap(),
    ]);
    let (lo, hi) = world.bounds().unwrap();
    assert!(lo.z > 1. && hi.z < 3.);
    assert!(world.hit(Vec3::Z * 3., -Vec3::Z, 1.5).is_some());
    material.ray_visible = false;
    assert!(Instance::new(&posed, Mat4::IDENTITY, &material).is_none());
    assert!(Instance::optical(&posed, Mat4::IDENTITY, &material).is_some());
    positions[0][0] = f32::NAN;
    assert!(source.refit(&positions, &indices).is_err());
    assert!(source.refit(&[], &indices).is_err());
    assert!(source.refit(&[], &[1]).is_err());
    Ok(())
}

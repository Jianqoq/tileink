use tileink::scene3d::{Mat4, Vec3, Vertex};
pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
#[derive(Default)]
pub struct Geometry {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
}
impl Geometry {
    pub fn open(path: &str) -> Result<Self> {
        let glb = gltf::Gltf::open(path)?;
        let data = glb.blob.as_deref().ok_or("expected a binary GLB")?;
        if glb
            .buffers()
            .any(|b| !matches!(b.source(), gltf::buffer::Source::Bin) || b.length() > data.len())
        {
            return Err("expected self-contained buffers".into());
        }
        let scene = glb
            .default_scene()
            .or_else(|| glb.scenes().next())
            .ok_or("empty scene")?;
        let mut mesh = Self::default();
        for root in scene.nodes() {
            mesh.visit(&root, Mat4::IDENTITY, data, 0)?;
        }
        mesh.fit()?;
        Ok(mesh)
    }

    fn visit(
        &mut self,
        node: &gltf::Node<'_>,
        parent: Mat4,
        data: &[u8],
        depth: u32,
    ) -> Result<()> {
        if depth > 256 || node.skin().is_some() {
            return Err("expected a static, acyclic GLB scene".into());
        }
        let world = parent * Mat4::from_cols_array_2d(&node.transform().matrix());
        if let Some(mesh) = node.mesh() {
            for prim in mesh.primitives() {
                if prim.mode() != gltf::mesh::Mode::Triangles
                    || prim.morph_targets().next().is_some()
                {
                    return Err("expected static triangle primitives".into());
                }
                let start = u32::try_from(self.vertices.len())?;
                let reader = prim.reader(|_| Some(data));
                for v in reader.read_positions().ok_or("missing positions")? {
                    let pos = world.transform_point3(v.into());
                    if !pos.is_finite() {
                        return Err("nonfinite asset".into());
                    }
                    self.vertices.push(Vertex {
                        position: pos.to_array(),
                        normal: [0., 0., 1.],
                        uv: [0.; 2],
                    });
                }
                let end = u32::try_from(self.vertices.len())?;
                if let Some(indices) = reader.read_indices() {
                    for i in indices.into_u32() {
                        if i >= end - start {
                            return Err("bad glTF index".into());
                        }
                        self.indices.push(start + i);
                    }
                } else if prim.indices().is_none() {
                    self.indices.extend(start..end);
                } else {
                    return Err("invalid indices".into());
                }
                if !self.indices.len().is_multiple_of(3) {
                    return Err("incomplete triangle".into());
                }
            }
        }
        for child in node.children() {
            self.visit(&child, world, data, depth + 1)?;
        }
        Ok(())
    }

    fn fit(&mut self) -> Result<()> {
        let angle = Mat4::from_rotation_x(0.47) * Mat4::from_rotation_y(-0.37);
        let mut min = Vec3::splat(f32::INFINITY);
        let mut max = -min;
        for v in &mut self.vertices {
            let p = angle.transform_point3(v.position.into());
            min = min.min(p);
            max = max.max(p);
            v.position = p.to_array();
        }
        let size = (max - min).max_element();
        if !size.is_finite() || size <= 0. || self.indices.is_empty() {
            return Err("empty or degenerate mesh".into());
        }
        for v in &mut self.vertices {
            let p = (Vec3::from(v.position) - (max + min) * 0.5) / size;
            v.position = (p * Vec3::new(1.72, 1.72, 0.86) + 0.5 * Vec3::Z).to_array();
        }
        // Static input only. Normalize before classifying to catch
        // triangles collapsed by the f32 transform as well as source
        // degenerates. Keep the CPU reference in the same face order.
        let mut count = 0;
        for i in (0..self.indices.len()).step_by(3) {
            let at = |k: usize| Vec3::from(self.vertices[self.indices[i + k] as usize].position);
            let (a, b, c) = (at(0), at(1), at(2));
            if (b - a).cross(c - a).try_normalize().is_some() {
                self.indices.copy_within(i..i + 3, count);
                count += 3;
            }
        }
        if count == 0 {
            return Err("no valid triangles".into());
        }
        println!("degenerate={}", (self.indices.len() - count) / 3);
        self.indices.truncate(count);
        Ok(())
    }

    pub fn position(&self, [slot, prim, u, v]: [f32; 4]) -> Result<Vec3> {
        if slot != 0.
            || !prim.is_finite()
            || prim < 0.
            || prim.fract() != 0.
            || !u.is_finite()
            || !v.is_finite()
            || u.min(v) < -1e-5
            || u + v > 1.00001
        {
            return Err("invalid receiver".into());
        }
        let triangle = self
            .indices
            .as_chunks::<3>()
            .0
            .get(prim as usize)
            .ok_or("invalid primitive")?;
        let at = |i: usize| Vec3::from(self.vertices[triangle[i] as usize].position);
        let a = at(0);
        Ok(a + (at(1) - a) * u + (at(2) - a) * v)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn verifies_world_positions_and_invalid_receiver_ids() -> Result<()> {
        let mut mesh = Geometry::default();
        assert!(mesh.fit().is_err());
        mesh.vertices = [Vec3::X, Vec3::Y, Vec3::Z]
            .map(|p| Vertex {
                position: p.to_array(),
                normal: [1., 0., 0.],
                uv: [0.; 2],
            })
            .to_vec();
        mesh.indices = vec![0, 1, 2];
        assert_eq!(
            mesh.position([0., 0., 0.25, 0.5])?,
            Vec3::new(0.25, 0.25, 0.5)
        );
        assert!(mesh.position([0., 1., 0., 0.]).is_err());
        assert!(mesh.position([0., 0., 0.6, 0.6]).is_err());
        mesh.indices.extend_from_slice(&[1, 1, 2]);
        mesh.fit()?;
        assert_eq!(mesh.indices, [0, 1, 2]);
        mesh.indices = vec![1, 1, 0];
        assert!(mesh.fit().is_err());
        assert!(
            mesh.vertices
                .iter()
                .all(|v| (0.0..=1.0).contains(&v.position[2]))
        );
        Ok(())
    }
}

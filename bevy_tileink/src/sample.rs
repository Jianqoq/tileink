//! A small studio still life for first launch. All surfaces use the same
//! mesh, material and scene path as imported assets.
use crate::asset::{Material, Model, Node, Primitive};
use glam::{Mat4, Vec3};
use tileink::scene3d::Vertex;

fn lathe(profile: &[(f32, f32)], material: usize, flutes: f32, segments: usize) -> Primitive {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    for (j, &(r, y)) in profile.iter().enumerate() {
        let (r0, h0) = profile[j.saturating_sub(1)];
        let (r1, h1) = profile[(j + 1).min(profile.len() - 1)];
        for i in 0..=segments {
            let u = i as f32 / segments as f32;
            let a = u * std::f32::consts::TAU;
            let radial = Vec3::new(a.cos(), 0., a.sin());
            let tangent = Vec3::new(-a.sin(), 0., a.cos());
            let k = (a * 36.).cos() * flutes + 1.;
            let normal = (radial * (h1 - h0) - Vec3::Y * (r1 - r0) * k
                + tangent * ((a * 36.).sin() * 36. * flutes * (h1 - h0) / k))
                .normalize();
            vertices.push(Vertex {
                position: (radial * r * k + Vec3::Y * y).to_array(),
                normal: normal.to_array(),
                uv: [u, j as f32 / (profile.len() - 1) as f32],
            });
            if i > 0 && j > 0 {
                let m = (segments + 1) as u32;
                let b = vertices.len() as u32 - 1;
                indices.extend([b - m - 1, b - 1, b, b - m - 1, b, b - m]);
            }
        }
    }
    Primitive {
        bind: None,
        lods: Vec::new(),
        attributes: vec![crate::asset::Attributes::default(); vertices.len()],
        variants: vec![],
        colors: vec![],
        vertices,
        indices,
        material,
    }
}
pub fn sample() -> Model {
    let mut model = Model {
        name: "Fluted porcelain".into(),
        nodes: vec![],
        materials: vec![],
        material_names: vec![],
        variants: vec![],
        primitives: vec![],
        images: vec![],
        warnings: vec![],
        dependencies: vec![],
        rigs: vec![],
    };
    let mut part = |name: &str, color, metal, rough, profile: &[(f32, f32)], flutes| {
        let id = model.nodes.len();
        model.nodes.push(Node {
            name: name.into(),
            parent: None,
            local: Mat4::IDENTITY,
            primitives: id..id + 1,
        });
        model.material_names.push(name.into());
        model.materials.push(Material {
            double_sided: true,
            color,
            metallic: metal,
            roughness: rough,
            ..Material::default()
        });
        model.primitives.push(lathe(profile, id, flutes, 192));
    };
    part(
        "Porcelain",
        [0.065, 0.28, 0.32, 1.],
        0.08,
        0.27,
        &[
            (0., -1.),
            (0.6, -1.),
            (0.67, -0.98),
            (0.71, -0.91),
            (0.82, -0.35),
            (0.84, -0.05),
            (0.83, 0.12),
            (0.79, 0.28),
            (0.72, 0.41),
            (0.60, 0.52),
            (0.41, 0.64),
            (0.34, 0.72),
            (0.32, 0.8),
            (0.32, 0.95),
            (0.30, 0.97),
            (0.27, 0.96),
            (0.27, 0.55),
            (0., 0.52),
        ],
        0.011,
    );
    part(
        "Brass rim",
        [0.88, 0.50, 0.16, 1.],
        0.90,
        0.22,
        &[
            (0.31, 0.91),
            (0.337, 0.92),
            (0.34, 0.98),
            (0.33, 1.),
            (0.267, 1.),
            (0.26, 0.98),
            (0.26, 0.92),
        ],
        0.,
    );
    part(
        "Foot",
        [0.80, 0.41, 0.11, 1.],
        0.88,
        0.25,
        &[
            (0.0, -1.07),
            (0.63, -1.07),
            (0.66, -1.045),
            (0.66, -0.99),
            (0.64, -0.96),
            (0.57, -0.96),
        ],
        0.,
    );
    part(
        "Slate plinth",
        [0.1, 0.11, 0.14, 1.],
        0.14,
        0.5,
        &[
            (0., -1.22),
            (1.09, -1.22),
            (1.13, -1.18),
            (1.13, -1.10),
            (1.10, -1.07),
            (0., -1.07),
        ],
        0.,
    );
    model
}

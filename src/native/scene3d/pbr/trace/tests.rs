use super::*;
pub(super) fn quad() -> Mesh {
    let vertices =
        [[-1., -1., 0.], [1., -1., 0.], [1., 1., 0.], [-1., 1., 0.]].map(|position| Vertex {
            position,
            normal: [0., 0., 1.],
            uv: [0.; 2],
        });
    Mesh::build_shaded(&vertices, &[0, 1, 2, 0, 2, 3]).unwrap()
}

#[test]
fn grazing_box_keeps_boundary_triangle_candidates() {
    let b = Bounds(Vec3::new(-1., -1., 0.), Vec3::new(1., 1., 0.));
    let o = Vec3::new(0.300_000_1, -0.42, -0.42);
    assert!(b.overlaps(o, Vec3::new(0.625, 1., 0.375).recip(), 100.));
    assert!(!b.overlaps(
        o + Vec3::X * 0.001,
        Vec3::new(0.625, 1., 0.375).recip(),
        100.
    ));
}
#[test]
fn rays_on_the_shared_diagonal_never_fall_through_both_triangles() {
    let mesh = quad();
    let m = Material::default();
    let world = Scene::new(vec![
        Instance::new(&mesh, Mat4::from_translation(Vec3::Z * 0.53), &m).unwrap(),
    ]);
    let ray = Vec3::new(0.125, 0.125, 1.).normalize();
    for i in -512..512 {
        let x = i as f32 / 800.;
        let o = Vec3::new(x, x, -0.4);
        assert!(world.blocked(o, ray, 2.), "diagonal hole at {x}");
    }
}

#[test]
fn world_distance_survives_mirroring_scaling_and_empty_instances() {
    let mesh = quad();
    let mat = Material::default();
    let mut objects = Vec::new();
    for z in 0..16 {
        let world =
            Mat4::from_translation(Vec3::Z * z as f32) * Mat4::from_scale(Vec3::new(-1., 2., 3.));
        objects.push(Instance::new(&mesh, world, &mat).unwrap());
    }
    assert!(Instance::new(&mesh, Mat4::ZERO, &mat).is_none());
    let scene = Scene::new(objects);
    let o = Vec3::new(0.2, 0.4, 20.);
    let h = scene.hit(o, -Vec3::Z, 100.).unwrap();
    assert!((h.t - 5.).abs() < 1e-4);
    assert_eq!(h.normal, Vec3::Z);
    assert!(std::ptr::eq(h.material, &mat));
    assert!(scene.hit(o, Vec3::Y, 100.).is_none());
    assert!(!scene.blocked(o, -Vec3::Z, 4.99));
    assert!(scene.blocked(o, -Vec3::Z, 5.01));
    assert!(Scene::new(vec![]).hit(o, -Vec3::Z, 100.).is_none());
}

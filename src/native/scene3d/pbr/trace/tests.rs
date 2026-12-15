use super::*;
#[test]
fn offline_gpu_bake_matches_reference_at_different_grid_sizes() -> Result<(), NativeError> {
    let ctx = crate::native::scene3d::lifetime_tests::context()?;
    let mesh = quad();
    let mat = Material {
        emissive: [2., 0.1, 0.4],
        metallic: 0.,
        ..Default::default()
    };
    let scene = Scene::new(vec![Instance::new(&mesh, Mat4::IDENTITY, &mat).unwrap()]);
    let (lo, hi) = (Vec3::splat(-0.42), Vec3::splat(0.42));
    for side in [2u32, 4, 8] {
        let mut cpu = Volume::new(lo, hi, side)?;
        for _ in 0..4 {
            cpu.update(&scene, &[], side.pow(3) as usize);
        }
        let gpu = scene.bake(&ctx, &[], lo, hi, side, 4)?;
        assert_eq!(gpu.len(), cpu.grid(1., 1.).texels.len());
        for (index, (a, b)) in gpu.iter().zip(cpu.grid(1., 1.).texels).enumerate() {
            assert!(
                (Vec4::from(*a) - Vec4::from(*b)).abs().max_element() < 0.001,
                "{side} grid, tap {index}: {a:?}/{b:?}"
            );
        }
    }
    assert!(scene.bake(&ctx, &[], lo, hi, 1, 1).is_err());
    assert!(scene.bake(&ctx, &[], lo, hi, 2, 0).is_err());
    ctx.check_validation()
}
#[test]
fn device_probes_match_reference_hits_occlusion_and_indirect_energy() -> Result<(), NativeError> {
    use crate::native::scene3d::{ComputeBatch, lifetime_tests::context};
    let ctx = context()?;
    let mesh = quad();
    let wall = Material {
        metallic: 0.,
        ..Default::default()
    };
    let glow = Material {
        emissive: [0., 1., 0.],
        emissive_strength: 2.,
        ..Default::default()
    };
    let render = |z| {
        Scene::new(vec![
            Instance::new(&mesh, Mat4::from_translation(Vec3::Z * z), &glow).unwrap(),
            Instance::new(&mesh, Mat4::from_translation(-Vec3::Z * 0.65), &wall).unwrap(),
        ])
    };
    let lights = [Light::Point {
        position: Vec3::ZERO,
        intensity: Vec3::splat(0.1),
        range: 2.,
    }];
    let (lo, hi) = (Vec3::splat(-0.4), Vec3::splat(0.4));
    let mut cpu = Volume::new(lo, hi, 3)?;
    let mut gpu = GpuVolume::new(&ctx)?;
    for z in [0.53, 0.53, 0.53, 0.78] {
        let world = render(z);
        cpu.update(&world, &lights, 27);
        gpu.update(&ctx, &world, &lights, lo, hi)?
            .expect("new bounce")
            .wait()?;
        let mut read = ComputeBatch::new();
        let id = read
            .import_texture(gpu.image())
            .map_err(NativeError::Recording)?;
        read.readback(id).map_err(NativeError::Recording)?;
        let data = ctx.submit_compute(&read)?.readback()?;
        for (i, c) in cpu.grid(1., 1.).texels.iter().enumerate() {
            let k = (400 * (i / 396) + i % 396) * 16;
            let g = bytemuck::pod_read_unaligned::<[f32; 4]>(&data[0][k..k + 16]);
            for j in 0..4 {
                assert!(
                    (g[j] - c[j]).abs() < 0.001,
                    "probe {} tap {} at z={z}: {g:?} vs {c:?}",
                    i / 396,
                    i % 396
                );
            }
        }
        if z == 0.78 {
            assert_eq!(gpu.geometry_uploads(), 1);
        }
    }
    ctx.check_validation()
}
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
    assert!(scene.hit(o, Vec3::Y, 100.).is_none());
    assert!(!scene.blocked(o, -Vec3::Z, 4.99));
    assert!(scene.blocked(o, -Vec3::Z, 5.01));
    assert!(Scene::new(vec![]).hit(o, -Vec3::Z, 100.).is_none());
}
#[test]
fn moving_an_emitter_changes_radiance_and_visibility_in_one_sweep() {
    let mesh = quad();
    let mat = Material {
        emissive: [1., 0., 0.],
        emissive_strength: 4.,
        ..Default::default()
    };
    let scene = Scene::new(vec![Instance::new(&mesh, Mat4::IDENTITY, &mat).unwrap()]);
    let mut field = Volume::new(Vec3::splat(-0.4), Vec3::splat(0.4), 2).unwrap();
    assert!(field.grid(1., 1.).valid());
    field.update(&scene, &[], 1);
    let data = field.grid(1., 1.);
    assert!(data.texels[388][0] > 1.);
    assert!(data.texels[394][0] < 1.);
    assert!(data.texels[396..].iter().all(|&c| c == [0.; 4]));
    let dark = Scene::new(vec![]);
    field.update(&dark, &[], 8);
    assert_eq!(field.grid(1., 1.).texels[388], [0.; 4]);
    assert_eq!(field.grid(1., 1.).texels[394][0], 1.);
    assert!(Volume::new(Vec3::ZERO, Vec3::ZERO, 4).is_err());
}
#[test]
fn indirect_light_bounces_between_facing_surfaces() {
    let mesh = quad();
    let glow = Material {
        emissive: [0., 1., 0.],
        emissive_strength: 3.,
        ..Default::default()
    };
    let white = Material {
        metallic: 0.,
        color: [1.; 4],
        ..Default::default()
    };
    let scene = Scene::new(vec![
        Instance::new(&mesh, Mat4::from_translation(Vec3::Z * 0.5), &glow).unwrap(),
        Instance::new(&mesh, Mat4::from_translation(-Vec3::Z * 0.5), &white).unwrap(),
    ]);
    let mut field = Volume::new(Vec3::splat(-0.4), Vec3::splat(0.4), 2).unwrap();
    field.update(&scene, &[], 8);
    assert_eq!(field.grid(1., 1.).texels[5 * 64 + 36][1], 0.);
    field.update(&scene, &[], 8);
    assert!(field.grid(1., 1.).texels[5 * 64 + 36][1] > 0.1);
}

#[test]
fn batched_bounces_match_serial_updates_and_preserve_stable_bounds() -> Result<(), NativeError> {
    let ctx = crate::native::scene3d::lifetime_tests::context()?;
    let mesh = quad();
    let mat = Material {
        emissive: [0.3, 0.4, 0.1],
        metallic: 0.,
        ..Default::default()
    };
    let scene = Scene::new(vec![Instance::new(&mesh, Mat4::IDENTITY, &mat).unwrap()]);
    assert!(GpuVolume::with_quality(&ctx, 3, 3, 0).is_err());
    assert!(GpuVolume::with_quality(&ctx, 3, 3, 4).is_err());
    let mut multi = GpuVolume::with_quality(&ctx, 3, 3, 2)?;
    let mut serial = GpuVolume::new(&ctx)?;
    let extent = Vec3::splat(0.45);
    let [lo, hi] = multi.fit(-extent, extent);
    for field in [&mut multi, &mut serial] {
        for _ in 0..3u32.div_ceil(field.quality()[2]) {
            field.update(&ctx, &scene, &[], lo, hi)?.unwrap().wait()?;
        }
        assert!(field.update(&ctx, &scene, &[], lo, hi)?.is_none());
        assert_eq!(field.fit(-extent, extent + Vec3::X * 0.01), [lo, hi]);
        assert_ne!(field.fit(-extent, extent + Vec3::X), [lo, hi]);
    }
    let mut read = crate::native::scene3d::ComputeBatch::new();
    for field in [&multi, &serial] {
        let id = read
            .import_texture(field.image())
            .map_err(NativeError::Recording)?;
        read.readback(id).map_err(NativeError::Recording)?;
    }
    let results = ctx.submit_compute(&read)?.readback()?;
    assert_eq!(results[0], results[1]);
    ctx.check_validation()
}

#[test]
fn refitted_probe_geometry_preserves_indirect_bounces() -> Result<(), NativeError> {
    use crate::native::scene3d::{ComputeBatch, lifetime_tests::context};
    let ctx = context()?;
    let glow = Material {
        emissive: [0., 3., 0.],
        ..Default::default()
    };
    let wall = Material {
        metallic: 0.,
        color: [1.; 4],
        ..Default::default()
    };
    let emit = quad();
    let template = quad();
    let mut field = GpuVolume::with_quality(&ctx, 2, 2, 1)?;
    let lo = Vec3::splat(-0.4);
    let mut out = Vec::new();
    for source in [&template, &template, &quad()] {
        let posed = source.refit(
            &[[-1., -1., 0.], [1., -1., 0.], [1., 1., 0.], [-1., 1., 0.]],
            &[0, 1, 2, 0, 2, 3],
        )?;
        let scene = Scene::new(vec![
            Instance::new(&emit, Mat4::from_translation(Vec3::Z * 0.5), &glow).unwrap(),
            Instance::new(&posed, Mat4::from_translation(-Vec3::Z * 0.5), &wall).unwrap(),
        ]);
        field.update(&ctx, &scene, &[], lo, -lo)?.unwrap().wait()?;
        let mut read = ComputeBatch::new();
        let id = read
            .import_texture(field.image())
            .map_err(NativeError::Recording)?;
        read.readback(id).map_err(NativeError::Recording)?;
        out.push(ctx.submit_compute(&read)?.readback()?.remove(0));
    }
    assert!(
        out[0] != out[1],
        "a fresh pose should still receive the second bounce"
    );
    assert_eq!(out[0], out[2], "unrelated geometry starts a new lattice");
    ctx.check_validation()
}

// A finite wall blocks the forward lobe. Grazing rays that missed the
// wall must not swamp the directional distance with the extent of the grid.
#[test]
fn probe_depth_distinguishes_a_near_wall_from_open_space() {
    let m = Material::default();
    let mesh = quad();
    let center = Mat4::from_translation(Vec3::Z * 0.25) * Mat4::from_scale(Vec3::splat(0.25));
    let world = Scene::new(vec![Instance::new(&mesh, center, &m).unwrap()]);
    let mut field = Volume::new(Vec3::splat(-1.), Vec3::ONE, 3).unwrap();
    field.update(&world, &[], 27);
    let taps = &field.grid(1., 1.).texels[13 * 396..];
    let front = taps[394];
    assert!(
        front[0] < 0.15 && front[1] - front[0].powi(2) < 0.04,
        "{front:?}"
    );
    assert_eq!(taps[395][0], 1.);
}

#[test]
fn indirect_field_drops_extinguished_emission_on_the_next_sweep() -> Result<(), NativeError> {
    let ctx = crate::native::scene3d::lifetime_tests::context()?;
    let white = Material {
        color: [1.; 4],
        metallic: 0.,
        ..Default::default()
    };
    let glow = Material {
        emissive: [1.; 3],
        emissive_strength: 3.,
        ..white.clone()
    };
    let mesh = quad();
    let lo = Vec3::splat(-0.4);
    let mut gpu = GpuVolume::with_quality(&ctx, 2, 3, 1)?;
    let mut cpu = Volume::new(lo, -lo, 2)?;
    for mat in [&glow, &glow, &white] {
        let world = Scene::new(vec![
            Instance::new(&mesh, Mat4::from_translation(Vec3::Z * 0.55), mat).unwrap(),
            Instance::new(&mesh, Mat4::from_translation(-Vec3::Z * 0.55), &white).unwrap(),
        ]);
        gpu.update(&ctx, &world, &[], lo, -lo)?.unwrap().wait()?;
        cpu.update(&world, &[], 8);
    }
    let mut read = crate::native::scene3d::ComputeBatch::new();
    let id = read
        .import_texture(gpu.image())
        .map_err(NativeError::Recording)?;
    read.readback(id).map_err(NativeError::Recording)?;
    let data = ctx.submit_compute(&read)?.readback()?;
    for i in 0..8 {
        for j in 0..390 {
            let offset = (i * 400 + j) * 16;
            let gpu = bytemuck::pod_read_unaligned::<[f32; 4]>(&data[0][offset..offset + 16]);
            assert_eq!(gpu[..3], [0.; 3]);
            assert_eq!(cpu.grid(1., 1.).texels[i * 396 + j][..3], [0.; 3]);
        }
    }
    ctx.check_validation()
}

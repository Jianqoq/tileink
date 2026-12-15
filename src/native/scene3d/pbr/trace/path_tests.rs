use super::*;
use crate::scene3d::View;

#[test]
fn reflected_sun_uses_filtered_water_lighting_even_at_one_surface_hit() -> Result<(), NativeError> {
    use crate::scene3d::pbr::{Atmosphere, Ocean};
    let ctx = crate::native::scene3d::lifetime_tests::context()?;
    let scene = Scene::new(vec![]);
    let cfg = PathOptions {
        size: [96, 64],
        samples: 16,
        sky: Vec3::ZERO,
        view: View {
            camera: Mat4::from_translation(Vec3::new(0., -2., -3.)),
            light: Vec3::new(0., 0.3, -1.).normalize(),
            ..Default::default()
        },
        ..Default::default()
    };
    let world = PathWorld {
        atmosphere: Some((Atmosphere::default(), Vec3::splat(6.))),
        ocean: Ocean {
            enabled: true,
            wind_speed: 0.,
            ..Default::default()
        },
        ..Default::default()
    };
    let peak = |bounces| -> Result<f32, NativeError> {
        let image =
            scene.path_trace_world(&ctx, &[], PathOptions { bounces, ..cfg }, None, world)?;
        Ok(image[96 * 32..].iter().map(|v| v[0]).fold(0., f32::max))
    };
    // Direct illumination from a finite solar source must not depend on a
    // rare secondary ray falling inside its disk and saturating a pixel.
    let continued = peak(3)?;
    assert!((0.1..128.).contains(&continued), "peak {continued}");
    let direct = peak(1)?;
    assert!(
        direct > 0.1 && (continued - direct).abs() < 0.2,
        "direct {direct}, continued {continued}"
    );
    ctx.check_validation()
}

#[test]
fn camera_paths_see_the_snapshot_sky_and_moving_sea() -> Result<(), NativeError> {
    use crate::scene3d::pbr::{Atmosphere, EnvironmentMap, Ocean};
    let ctx = crate::native::scene3d::lifetime_tests::context()?;
    let empty = Scene::new(vec![]);
    let cfg = PathOptions {
        size: [24, 16],
        view: View {
            camera: Mat4::from_translation(Vec3::new(0., -2., -3.)),
            light: Vec3::Y,
            ..Default::default()
        },
        samples: 4,
        bounces: 4,
        sky: Vec3::ONE,
        ..Default::default()
    };
    let panorama = EnvironmentMap::integrate([2, 1], &[[0.25, 0.5, 2.]; 2])?;
    let image = empty.path_trace_world(
        &ctx,
        &[],
        cfg,
        None,
        PathWorld {
            panorama: Some(&panorama),
            ..Default::default()
        },
    )?;
    assert!(
        image
            .iter()
            .all(|p| Vec3::from_slice(p).abs_diff_eq(Vec3::new(0.25, 0.5, 2.), 1e-5))
    );
    let sky = PathWorld {
        atmosphere: Some((Atmosphere::default(), Vec3::splat(6.))),
        ..Default::default()
    };
    let dry = empty.path_trace_world(&ctx, &[], cfg, None, sky)?;
    assert_ne!(dry[0], dry[12 * 24]);
    let wet = |time| {
        empty.path_trace_world(
            &ctx,
            &[],
            cfg,
            None,
            PathWorld {
                ocean: Ocean {
                    enabled: true,
                    time,
                    ..Default::default()
                },
                ..sky
            },
        )
    };
    let a = wet(0.)?;
    assert_eq!(&a[..144], &dry[..144]);
    assert_ne!(&a[240..], &dry[240..]);
    assert!(a.iter().flatten().all(|x| x.is_finite() && *x >= 0.));
    assert_eq!(a, wet(0.)?);
    assert_ne!(a, wet(1.)?);
    assert!(wet(f32::NAN).is_err());
    ctx.check_validation()
}

#[test]
fn camera_path_filters_srgb_texels_in_linear_space_and_checks_uv_sets() -> Result<(), NativeError> {
    use crate::scene3d::{
        AddressMode,
        pbr::{Atlas, Map, Minification, Slot},
    };
    let ctx = crate::native::scene3d::lifetime_tests::context()?;
    let pixels = [255u8, 0, 0, 255, 0, 0, 0, 255];
    let (atlas, upload) = Atlas::upload(&ctx, [([2, 1], pixels.as_slice())])?;
    upload.wait()?;
    let mut lamp = Material {
        workflow: Workflow::Unlit,
        ..Default::default()
    };
    lamp.maps[Slot::Base as usize] = Some(Map {
        image: 0,
        uv: 0,
        address: [AddressMode::Clamp; 2],
        nearest: false,
        minification: Minification::Nearest,
        offset: [0.5, 0.5],
        scale: [1., 1.],
        rotation: 0.,
    });
    let mesh = super::tests::quad();
    let render = |mat: &Material| {
        let scene = Scene::new(vec![Instance::optical(&mesh, Mat4::IDENTITY, mat).unwrap()]);
        scene.path_trace_with_atlas(
            &ctx,
            &[],
            PathOptions {
                size: [7, 7],
                samples: 1,
                ..Default::default()
            },
            Some(&atlas),
        )
    };
    let image = render(&lamp)?;
    assert!((image[24][0] - 0.5).abs() < 1e-4 && image[24][1] == 0.);
    lamp.maps[Slot::Base as usize].as_mut().unwrap().uv = 1;
    assert!(render(&lamp).is_err());
    let vertices = [[-2., -2., 0.], [2., -2., 0.], [0., 2., 0.]].map(|position| Vertex {
        position,
        normal: [0., 0., 1.],
        uv: [0.; 2],
    });
    let attrs = crate::scene3d::pbr::Attributes {
        color: [0.25, 1., 1., 1.],
        extra_uv: [[-0.25, 0.]; 3],
        ..Default::default()
    };
    assert!(Mesh::build_with_attributes(&vertices, &[0, 1, 2], &[attrs; 2]).is_err());
    let detailed = Mesh::build_with_attributes(&vertices, &[0, 1, 2], &[attrs; 3])?;
    let scene = Scene::new(vec![
        Instance::optical(&detailed, Mat4::IDENTITY, &lamp).unwrap(),
    ]);
    let image = scene.path_trace_with_atlas(
        &ctx,
        &[],
        PathOptions {
            size: [7, 7],
            samples: 1,
            ..Default::default()
        },
        Some(&atlas),
    )?;
    assert!((image[24][0] - 0.25).abs() < 1e-4, "{:?}", image[24]);
    ctx.check_validation()
}

#[test]
fn inline_queries_match_compute_on_transformed_instances() -> Result<(), NativeError> {
    let ctx = crate::native::scene3d::lifetime_tests::context()?;
    if !ctx.supports_ray_queries() {
        assert!(Traversal::Hardware.resolve(&ctx).is_err());
        return Ok(());
    }
    eprintln!("testing hardware ray queries on {}", ctx.backend());
    let mesh = super::tests::quad();
    let second = super::tests::quad();
    let red = Material {
        color: [0.8, 0.05, 0.02, 1.],
        metallic: 0.,
        ..Default::default()
    };
    let green = Material {
        color: [0.1, 0.9, 0.04, 1.],
        metallic: 0.,
        ..Default::default()
    };
    let scene = Scene::new(vec![
        Instance::new(
            &mesh,
            Mat4::from_translation(Vec3::X * -0.58) * Mat4::from_scale(Vec3::new(-0.48, 0.85, 1.)),
            &red,
        )
        .unwrap(),
        Instance::new(
            &second,
            Mat4::from_translation(Vec3::X * 0.65)
                * Mat4::from_rotation_y(0.7)
                * Mat4::from_scale(Vec3::splat(0.65)),
            &green,
        )
        .unwrap(),
    ]);
    let lights = [Light::Directional {
        toward: Vec3::Z,
        irradiance: Vec3::splat(2.),
    }];
    let render = |traversal| {
        scene.path_trace(
            &ctx,
            &lights,
            PathOptions {
                size: [27, 19],
                samples: 9,
                bounces: 3,
                traversal,
                ..Default::default()
            },
        )
    };
    let actual = render(Traversal::Hardware)?;
    let reference = render(Traversal::Compute)?;
    for (a, b) in actual.into_iter().zip(reference) {
        assert!(
            Vec4::from(a).abs_diff_eq(Vec4::from(b), 0.001),
            "{a:?} {b:?}"
        );
    }
    ctx.check_validation()
}

#[test]
fn camera_transport_obeys_emission_visibility_mirrors_and_glass() -> Result<(), NativeError> {
    let ctx = crate::native::scene3d::lifetime_tests::context()?;
    let mesh = super::tests::quad();
    let neon = Material {
        emissive: [2., 0.5, 0.25],
        color: [0., 0., 0., 1.],
        ..Default::default()
    };
    let mirror = Material {
        roughness: 0.,
        ..Default::default()
    };
    let glass = Material {
        transmission: 1.,
        metallic: 0.,
        ior: 1.,
        roughness: 0.,
        ..Default::default()
    };
    let render = |mat: &Material, z, bounces, samples| {
        let scene = Scene::new(vec![
            Instance::optical(&mesh, Mat4::IDENTITY, mat).unwrap(),
            Instance::optical(
                &mesh,
                Mat4::from_translation(Vec3::Z * z) * Mat4::from_scale(Vec3::splat(3.)),
                &neon,
            )
            .unwrap(),
        ]);
        let settings = PathOptions {
            size: [9, 7],
            view: View::default(),
            sky: Vec3::ZERO,
            bounces,
            samples,
            ..Default::default()
        };
        scene
            .path_trace(&ctx, &[], settings)
            .map(|p| Vec3::from_slice(&p[31]))
    };
    let e = Vec3::from(neon.emissive);
    assert!(render(&mirror, 4., 1, 2)?.abs_diff_eq(Vec3::ZERO, 1e-5));
    assert!(render(&mirror, 4., 2, 9)?.abs_diff_eq(e, 1e-4));
    assert!(render(&glass, -1., 2, 5)?.abs_diff_eq(e, 1e-4));
    assert!(render(&glass, -1., 0, 1).is_err());
    assert!(render(&glass, -1., 3, 0).is_err());
    ctx.check_validation()
}

#[test]
fn lambert_under_uniform_sky_conserves_energy_across_samples() -> Result<(), NativeError> {
    let ctx = crate::native::scene3d::lifetime_tests::context()?;
    let mesh = super::tests::quad();
    let wall = Material {
        metallic: 0.,
        specular: 0.,
        color: [0.7, 0.25, 0.9, 1.],
        ..Default::default()
    };
    let scene = Scene::new(vec![
        Instance::optical(&mesh, Mat4::IDENTITY, &wall).unwrap(),
    ]);
    let settings = PathOptions {
        size: [5, 5],
        sky: Vec3::new(0.5, 1., 3.),
        samples: 16,
        bounces: 3,
        ..Default::default()
    };
    let hdr = scene.path_trace(&ctx, &[], settings)?;
    assert_eq!(hdr.len(), 25);
    assert!(
        Vec3::from_slice(&hdr[12]).abs_diff_eq(Vec3::new(0.35, 0.25, 2.7), 1e-5),
        "{:?}",
        hdr[12]
    );
    let miss = Scene::new(vec![]).path_trace(&ctx, &[], settings)?;
    assert!(miss.iter().all(|p| *p == [0.5, 1., 3., 1.]));
    ctx.check_validation()
}

#[test]
fn gpu_pose_opens_collapsed_faces_and_owns_prior_vertices() -> Result<(), NativeError> {
    use crate::scene3d::deform::{Deformer, MorphDelta, Pose};
    let ctx = crate::native::scene3d::lifetime_tests::context()?;
    let mut v = [[-1., -1., 0.], [1., -1., 0.], [0., -1., 0.]].map(|position| Vertex {
        position,
        normal: [0., 0., 1.],
        uv: [0.; 2],
    });
    let idx = [0, 1, 2].repeat(9);
    let source = PoseSource::new(&v, &idx)?;
    assert!(PoseSource::new(&v, &[]).is_err());
    let mut delta = [MorphDelta::default(); 3];
    delta[2].position = [0., 2., 0.];
    let (d, upload) = Deformer::upload(
        &ctx,
        &v,
        &[super::super::Attributes::default(); 3],
        &[],
        &delta,
    )?;
    let stream = d.stream()?;
    assert!(source.capture(&stream).is_err());
    let pose = |w| Pose {
        weights: vec![w],
        ..Default::default()
    };
    let pending = d.evaluate(&pose(1.), &stream)?;
    let (open, a) = source.capture(&stream)?;
    let pending2 = d.evaluate(&pose(0.), &stream)?;
    let (closed, b) = source.capture(&stream)?;
    for work in [upload, pending, a, pending2, b] {
        work.wait()?;
    }
    let mat = Material {
        emissive: [3., 0., 0.],
        ..Default::default()
    };
    v[2].position[1] = 1.;
    let mesh = Mesh::build(&v, &idx)?;
    let render = |item, traversal| {
        Scene::new(vec![item]).path_trace(
            &ctx,
            &[],
            PathOptions {
                size: [11, 9],
                samples: 4,
                bounces: 1,
                traversal,
                ..Default::default()
            },
        )
    };
    let expected = render(
        Instance::new(&mesh, Mat4::IDENTITY, &mat).unwrap(),
        Traversal::Compute,
    )?;
    for t in [Traversal::Compute, Traversal::Auto] {
        let actual = render(open.instance(Mat4::IDENTITY, &mat).unwrap(), t)?;
        let zero = render(closed.instance(Mat4::IDENTITY, &mat).unwrap(), t)?;
        assert_ne!(actual, zero);
        for (x, y) in actual.into_iter().zip(&expected) {
            assert!(Vec4::from(x).abs_diff_eq(Vec4::from(*y), 0.001));
        }
    }
    // Path tracing builds an independent acceleration structure per call.
    // Also exercise queued pose updates through the persistent hybrid pool.
    if ctx.supports_ray_queries() {
        let mut renderer = crate::scene3d::Renderer3D::new(&ctx);
        let mut pending = Vec::new();
        let depth = ctx.create_texture(32, 32)?;
        depth.upload_rgba8(vec![0; 4096])?.wait()?;
        for pose in [&open, &closed, &open] {
            let scene = Scene::new(vec![pose.instance(Mat4::IDENTITY, &mat).unwrap()]);
            renderer.set_ray_effects(
                &scene,
                RayEffects {
                    shadows: true,
                    traversal: Traversal::Hardware,
                    ..Default::default()
                },
            )?;
            let trace = renderer.rays.as_mut().unwrap();
            trace.configure(
                &ctx,
                crate::scene3d::resolution::Plan::native([32; 2]),
                ReconstructionMode::Nrd,
            )?;
            let normal = trace.prepare(&ctx, true)?.unwrap();
            normal
                .upload_rgba8([128, 128, 255, 255].repeat(1024))?
                .wait()?;
            let (_, ticket) = trace.trace(
                &ctx,
                &mut [[0.; 4]; 102],
                (&depth, &normal, None),
                Default::default(),
                0.,
            )?;
            pending.push(ticket);
        }
        for work in pending {
            work.wait()?;
        }
    }
    ctx.check_validation()
}

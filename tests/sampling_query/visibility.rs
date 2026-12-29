use super::*;

/// A section can disappear behind a mirror without invalidating every
/// reflected object. Never carry that history across a wholly new scene.
#[cfg(any(feature = "vulkan", feature = "dx12"))]
#[test]
fn streamed_rr_tracks_survivors_only_across_membership_edits() -> Result<()> {
    use tileink::scene3d::{Msaa, Renderer3D, View, pbr};
    if std::env::var_os("TILEINK_DLSS_RR").is_none() {
        return Ok(());
    }
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (atlas, job) = pbr::Atlas::upload(&ctx, [])?;
    job.wait()?;
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let fresh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let replacement = LodChain::new(&fresh);
    let materials = [
        pbr::Material {
            metallic: 1.,
            roughness: 0.,
            ..Default::default()
        },
        pbr::Material {
            color: [0., 1., 0., 1.],
            double_sided: true,
            workflow: pbr::Workflow::Unlit,
            ray_visibility: pbr::RayVisibility::Secondary,
            ..Default::default()
        },
    ];
    let size = [128, 96];
    let target = ctx.create_texture(size[0], size[1])?;
    for stream in [false, true] {
        let mut renderer = Renderer3D::new(&ctx);
        renderer.set_ray_streaming(stream);
        let ids: &[&[u64]] = &[
            &[11, 12, 13],
            &[11, 12, 13],
            &[12, 13],
            &[14, 12, 13],
            &[15, 13, 12],
            &[15, 13, 12],
            &[15, 13, 12],
            &[21, 22, 23],
        ];
        for (frame, group) in ids.iter().enumerate() {
            let mut instances = vec![];
            for &id in *group {
                let (model, material) = match id {
                    12 | 22 => (Mat4::IDENTITY, 0),
                    13 | 23 => (Mat4::from_translation(Vec3::Z * 4.), 1),
                    _ => (Mat4::from_translation(Vec3::X * 30.), 0),
                };
                instances.push(pbr::Instance {
                    motion_id: id,
                    geometry: if frame >= 6 || id == 15 {
                        &replacement
                    } else {
                        &chain
                    },
                    model,
                    material,
                });
            }
            let scene = pbr::Scene {
                atlas: &atlas,
                materials: &materials,
                instances: &instances,
                msaa: Msaa::Off,
                max_error_pixels: 0.,
                max_transparent_layers: 1,
            };
            let rays = pbr::RaySettings {
                filter: Some(RayFilter::Rtxpt(RayModel::F)),
                environment: [0.; 3],
                bounces: 2,
                ..Default::default()
            };
            scene
                .render_rays(
                    &mut renderer,
                    &target,
                    size,
                    View {
                        vertical_fov: 0.3,
                        ..Default::default()
                    },
                    rays,
                    &[],
                )?
                .wait()?;
            let actual = renderer.ray_history_index().unwrap();
            if frame == 7 || (frame == 2 && !stream) {
                assert_eq!(actual, 0, "unrelated scene or disabled stream");
            } else if stream && frame < 6 {
                assert_eq!(actual, frame as u32, "stream discontinuity at {frame}");
            }
            for p in d.read_f32(renderer.ray_transport_output().unwrap())? {
                assert!(
                    (p[1] - 1.).abs() < 0.001 && p[0] == 0. && p[2] == 0.,
                    "{p:?}"
                );
            }
        }
    }
    ctx.check_validation()?;
    Ok(())
}

/// A camera-relative model must not block the reflection of its physical
/// counterpart. Move both through the lens on the resident transform path.
#[test]
fn managed_ray_visibility_hides_the_body_and_reflects_it_once() -> Result<()> {
    use pbr::RayVisibility::{CameraOnly, Secondary};
    use tileink::scene3d::{Msaa, Renderer3D, View, pbr};
    let Some((ctx, device)) = device()? else {
        return Ok(());
    };
    let (atlas, job) = pbr::Atlas::upload(&ctx, [])?;
    job.wait()?;
    let size = [32, 32];
    let target = ctx.create_texture(size[0], size[1])?;
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let materials = [
        pbr::Material {
            metallic: 1.,
            roughness: 0.,
            ..Default::default()
        },
        // A reflecting emitter would also illuminate itself through the mirror.
        // An unlit surface isolates the visibility signal from BSDF samples.
        pbr::Material {
            color: [1., 0., 0., 1.],
            workflow: pbr::Workflow::Unlit,
            double_sided: true,
            ray_visibility: Secondary,
            ..Default::default()
        },
        pbr::Material {
            color: [0., 0., 0., 1.],
            specular: 0.,
            metallic: 0.,
            double_sided: true,
            ray_visibility: CameraOnly,
            ..Default::default()
        },
    ];
    let at = |z: f32| Mat4::from_translation(Vec3::Z * z);
    let instances = [0, 1, 2].map(|i| pbr::Instance {
        geometry: &chain,
        model: at([0., 1., 4.][i]),
        motion_id: 1 + i as u64,
        material: i,
    });
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &materials,
        instances: &instances,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let mut renderer = Renderer3D::new(&ctx);
    let camera = View {
        vertical_fov: 0.25,
        ..Default::default()
    };
    let rays = pbr::RaySettings {
        environment: [0.; 3],
        bounces: 2,
        single_frame: true,
        ..Default::default()
    };
    scene
        .render_rays(&mut renderer, &target, size, camera, rays, &[])?
        .wait()?;
    let check = |r: &Renderer3D, red: f32| -> Result<()> {
        let p = device.read_f32(r.ray_transport_output().ok_or("no transport")?)?;
        let bad = p
            .iter()
            .enumerate()
            .filter(|(_, px)| {
                (px[0] - red).abs() >= 0.001 || !px[0].is_finite() || px[1] != 0. || px[2] != 0.
            })
            .collect::<Vec<_>>();
        assert!(
            bad.is_empty(),
            "expected red {red}, got {} mismatches starting at {:?}",
            bad.len(),
            bad.first()
        );
        Ok(())
    };
    check(&renderer, 1.)?;
    // Put the view model in front of the eye. Only it should be visible.
    renderer
        .render_ray_transforms(&target, camera, &[], &[(2, at(2.))])?
        .wait()?;
    check(&renderer, 0.)?;
    // Both are now behind the eye. The mirror must see past the closer
    // view model without rebuilding the shared BLAS.
    renderer
        .render_ray_transforms(&target, camera, &[], &[(1, at(5.)), (2, at(4.))])?
        .wait()?;
    let stats = renderer.ray_scene().ok_or("no scene")?.stats();
    assert_eq!(
        (
            stats.mesh_builds,
            stats.mesh_refits,
            stats.checked_instances
        ),
        (0, 0, 2)
    );
    check(&renderer, 1.)?;
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn managed_ray_visibility_preserves_diffuse_bounces_behind_the_lens() -> Result<()> {
    use tileink::scene3d::{Msaa, Renderer3D, View, pbr};
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let size = [48, 48];
    let target = ctx.create_texture(size[0], size[1])?;
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let instances = [0, 1].map(|i| pbr::Instance {
        geometry: &chain,
        model: if i == 0 {
            Mat4::IDENTITY
        } else {
            Mat4::from_translation(Vec3::Z * 4.) * Mat4::from_scale(Vec3::splat(10.))
        },
        motion_id: (i + 1) as u64,
        material: i,
    });
    let mut renderer = Renderer3D::new(&ctx);
    // With black sky and no analytic lights only diffuse bounces from the
    // receiver can reach the panel. A camera-only panel must add no energy.
    for physical in [true, false] {
        let materials = [
            pbr::Material {
                metallic: 0.,
                specular: 0.,
                roughness: 1.,
                ..Default::default()
            },
            pbr::Material {
                workflow: pbr::Workflow::Unlit,
                color: [0., 1., 0., 1.],
                double_sided: true,
                ray_visibility: if physical {
                    pbr::RayVisibility::Secondary
                } else {
                    pbr::RayVisibility::CameraOnly
                },
                ..Default::default()
            },
        ];
        let scene = pbr::Scene {
            atlas: &atlas,
            materials: &materials,
            instances: &instances,
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 1,
        };
        let rays = pbr::RaySettings {
            bounces: 2,
            environment: [0.; 3],
            single_frame: true,
            ..Default::default()
        };
        scene
            .render_rays(&mut renderer, &target, size, View::default(), rays, &[])?
            .wait()?;
        let pixels = d.read_f32(renderer.ray_transport_output().ok_or("no transport")?)?;
        let mean = pixels.iter().map(|p| p[1]).sum::<f32>() / pixels.len() as f32;
        assert!(pixels.iter().all(|p| p[0] == 0. && p[2] == 0.));
        if physical {
            assert!(mean > 0.2, "missing bounce {mean}");
        } else {
            assert_eq!(mean, 0.);
        }
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn visibility_needs_no_endpoint_and_respects_depth_convention_and_masks() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let albedo = ctx.create_texture(1, 1)?;
    let source = layers(&ctx, &chain, &albedo, &[0.25, 0.75])?;
    let mut cache = QueryCache::new(&d);
    let v = source.queries(&mut cache, |id| QueryFlags {
        mask: 1 << id,
        endpoints: false,
    })?;
    let mut pipeline = GpuVisibility::new(&d, [1, 1])?;
    for (reverse, mask, z) in [
        (false, 3, 0.25),
        (true, 3, 0.75),
        (true, 1, 0.25),
        (false, 0, 0.),
    ] {
        pipeline
            .run(
                v,
                PrimaryCamera {
                    reverse_z: reverse,
                    mask,
                    ..Default::default()
                },
            )?
            .wait()?;
        let out = d.read_f32(pipeline.hits())?;
        assert_eq!(out[3], [0., 0., z, if mask == 0 { 0. } else { 1. }]);
    }
    assert!(
        pipeline
            .run(
                v,
                PrimaryCamera {
                    view_projection: Mat4::ZERO,
                    ..Default::default()
                }
            )
            .is_err()
    );
    let vp = glam::camera::lh::proj::directx::perspective_infinite_reverse(1., 1., 0.1);
    pipeline
        .run(
            v,
            PrimaryCamera {
                view_projection: vp,
                reverse_z: true,
                ..Default::default()
            },
        )?
        .wait()?;
    let out = d.read_f32(pipeline.hits())?;
    assert!((out[0][3] - 0.15).abs() < 1e-5);
    Ok(())
}

#[test]
fn surface_reconstruction_interpolates_world_frame_color_and_uv_footprint() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mut verts = vertices();
    for v in &mut verts {
        v.uv = [v.position[0] / 8. + 0.5, v.position[1] / 8. + 0.5];
        v.normal = [1., 0., 1.];
    }
    let mesh = Mesh::new(&ctx, &verts, QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let mut scene = Scene3D::new(&ctx);
    let mut inst = layer(&chain, &tex, 0.5);
    inst.model *= Mat4::from_scale(Vec3::new(-2., 1., 1.));
    scene.set(1, inst)?;
    let mut cache = QueryCache::new(&d);
    let v = scene.tracked_queries(&mut cache)?;
    let mut pass = GpuVisibility::new(&d, [1, 1])?;
    pass.enable_surfaces()?;
    pass.run(v, PrimaryCamera::default())?.wait()?;
    let s = d.read_f32(pass.surfaces().ok_or("no surfaces")?)?;
    assert_eq!(s[2], [1.; 4]);
    assert_eq!(s[3], [0.5, 0.5, 0., 0.]);
    assert_eq!(s[5], [-0.125, 0., 0., 0.]);
    assert_eq!(s[7], [0., -0.25, 0., 0.]);
    assert!((s[0][0] - 0.447_213_6).abs() < 1e-5);
    assert!((s[0][2] + 0.894_427_2).abs() < 1e-5);
    assert!((s[0][0] * s[1][0] + s[0][2] * s[1][2]).abs() < 1e-5);
    pass.run(
        v,
        PrimaryCamera {
            mask: 0,
            ..Default::default()
        },
    )?
    .wait()?;
    assert!(
        d.read_f32(pass.surfaces().ok_or("no surfaces")?)?
            .iter()
            .all(|v| *v == [0.; 4])
    );
    Ok(())
}

#[test]
fn surface_layout_changes_with_equal_descriptor_counts() -> Result<()> {
    use tileink::scene3d::pbr::{self, Attributes};
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let verts = vertices();
    let basic = Mesh::new(&ctx, &verts, QUAD)?;
    let attr = Attributes {
        color: [0.5, 0.25, 0., 1.],
        extra_uv: [[1., 2.]; 3],
        ..Default::default()
    };
    let extended = Mesh::with_attributes(&ctx, &verts, QUAD, &[attr; 4])?;
    // Same pipeline, layout and descriptor count, different buffers.
    // A retired command slot must refresh its table on both replacements.
    let other = Attributes {
        color: [0., 1., 0.5, 1.],
        extra_uv: [[4., 3.]; 3],
        ..attr
    };
    let replacement = Mesh::with_attributes(&ctx, &verts, QUAD, &[other; 4])?;
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let materials = [pbr::Material::default()];
    let mut cache = QueryCache::new(&d);
    let mut pass = GpuVisibility::new(&d, [1, 1])?;
    pass.enable_surfaces()?;
    for (mesh, expected) in [
        (&basic, Attributes::default()),
        (&extended, attr),
        (&replacement, other),
        (&extended, attr),
        (&basic, Attributes::default()),
    ] {
        let chain = LodChain::new(mesh);
        let scene = pbr::Scene {
            instances: &[pbr::Instance {
                geometry: &chain,
                model: Mat4::from_translation(Vec3::Z * 0.5),
                material: 0,
                motion_id: 1,
            }],
            materials: &materials,
            atlas: &atlas,
            msaa: tileink::scene3d::Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 1,
        };
        pass.run(
            scene.queries(&mut cache, |_| QueryFlags::default())?,
            PrimaryCamera::default(),
        )?
        .wait()?;
        let s = d.read_f32(pass.surfaces().ok_or("no surfaces")?)?;
        assert_eq!(s[2], expected.color);
        assert_eq!(&s[3][2..], &expected.extra_uv[0]);
    }
    Ok(())
}

#[test]
fn material_maps_distinguish_linear_data_from_srgb_and_obey_slot_changes() -> Result<()> {
    use tileink::scene3d::{AddressMode, Msaa, pbr};
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::with_attributes(&ctx, &vertices(), QUAD, &[pbr::Attributes::default(); 4])?;
    let chain = LodChain::new(&mesh);
    let (atlas, job) = pbr::Atlas::upload(&ctx, [([1, 1], &[128u8, 64, 255, 255][..])])?;
    job.wait()?;
    let mut m = pbr::Material {
        metallic: 0.4,
        roughness: 0.5,
        transmission: 0.25,
        ..Default::default()
    };
    let map = pbr::Map {
        image: 0,
        uv: 0,
        address: [AddressMode::Repeat; 2],
        nearest: false,
        minification: pbr::Minification::default(),
        offset: [-1., 0.],
        scale: [1.; 2],
        rotation: 0.,
    };
    m.maps[0] = Some(map);
    m.maps[1] = Some(map);
    let materials = [pbr::Material::default(), m];
    let mut cache = QueryCache::new(&d);
    let mut pass = GpuVisibility::new(&d, [1, 1])?;
    pass.set_materials(&atlas, &materials)?;
    for slot in [0, 1] {
        let instances = [pbr::Instance {
            motion_id: 1,
            material: slot,
            geometry: &chain,
            model: Mat4::from_translation(Vec3::Z * 0.5),
        }];
        let scene = pbr::Scene {
            instances: &instances,
            materials: &materials,
            atlas: &atlas,
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 1,
        };
        let view = scene.queries(&mut cache, |_| QueryFlags::default())?;
        pass.run(view, PrimaryCamera::default())?.wait()?;
        let out = d.read_f32(pass.materials().ok_or("material output")?)?;
        if slot == 0 {
            assert_eq!(out[0], [1.; 4]);
        } else {
            assert!((out[0][0] - 0.21586).abs() < 0.0001);
            assert!((out[1][0] - 0.4).abs() < 0.0001);
            assert!((out[1][1] - 32. / 255.).abs() < 0.0001);
            assert_eq!(out[8][2], 0.25);
            for request in [1., 0., 1.] {
                let mask = d.upload([1, 1], &[[request, 0., 0., 0.]])?;
                pass.request_materials(&atlas, &materials, MaterialOutput::Core, Some(&mask))?;
                pass.run(view, PrimaryCamera::default())?.wait()?;
                let core = d.read_f32(pass.materials().unwrap())?;
                for (k, full) in [0, 1, 12, 14].into_iter().enumerate() {
                    assert_eq!(core[k], if request > 0. { out[full] } else { [0.; 4] });
                }
            }
        }
    }
    Ok(())
}

#[test]
fn motion_shares_the_primary_dispatch_and_preserves_misses() -> Result<()> {
    let Some((mut ctx, _)) = device()? else {
        return Ok(());
    };
    ctx.set_pass_profiling(true)?;
    let d = SamplingDevice::new(&ctx);
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let mut source = layers(&ctx, &chain, &tex, &[0.5])?;
    let mut cache = QueryCache::new(&d);
    let mut pass = GpuVisibility::new(&d, [32, 16])?;
    pass.enable_motion();
    for (x, expected) in [(0., 0.), (0.125, -2.), (0.125, 0.)] {
        let mut instance = layer(&chain, &tex, 0.5);
        instance.model =
            Mat4::from_translation(Vec3::new(x, 0., 0.5)) * Mat4::from_scale(Vec3::splat(0.125));
        source.set(0, instance)?;
        let scene = source.queries(&mut cache, |_| QueryFlags::default())?;
        let job = pass.run(scene, PrimaryCamera::default())?;
        let profile = job.wait_with_gpu_profile()?.expect("profiled visibility");
        let hits = d.read_f32(pass.hits())?;
        let velocities = &hits[2 * 512..3 * 512];
        assert_eq!(velocities[0], [1e8; 4]);
        let v = velocities[8 * 32 + 16];
        assert!((v[0] - expected).abs() < 1e-4 && v[1].abs() < 1e-4, "{v:?}");
        assert_eq!(
            profile
                .passes
                .iter()
                .filter(|p| p.grid == Some([4, 2, 1]))
                .count(),
            1
        );
    }
    Ok(())
}

#[test]
fn evaluated_stream_preserves_rows_and_cannot_overwrite_gpu_tangents() -> Result<()> {
    use tileink::scene3d::{
        deform::{Deformer, Pose, Stream},
        pbr::Attributes,
    };
    let Some((ctx, _)) = device()? else {
        return Ok(());
    };
    let mut verts = vec![vertices()[0]; 257];
    for (i, v) in verts.iter_mut().enumerate() {
        v.position[0] = i as f32;
        v.normal = [0., 1., i as f32];
    }
    let mut attrs = vec![
        Attributes {
            tangent: [1., 0., 0., 1.],
            ..Default::default()
        };
        verts.len()
    ];
    let (driver, bind) = Deformer::upload(&ctx, &verts, &attrs, &[], &[])?;
    bind.wait()?;
    let (compact, upload) = Stream::from_evaluated_vertices(&ctx, &verts)?;
    upload.wait()?;
    assert!(driver.evaluate(&Pose::default(), &compact).is_err());
    let mut output = vec![vertices()[1]; verts.len()];
    compact.snapshot(&mut output, &mut attrs)?;
    for ((v, expected), a) in output.iter().zip(&verts).zip(&attrs) {
        assert_eq!(v.position, expected.position);
        assert_eq!(v.normal, expected.normal);
        assert_eq!(a.tangent, [0.; 4]);
    }
    let (full, upload) = Stream::from_vertices(&ctx, &verts)?;
    upload.wait()?;
    driver.evaluate(&Pose::default(), &full)?.wait()?;
    full.snapshot(&mut output, &mut attrs)?;
    assert_eq!(attrs[256].tangent, [1., 0., 0., 1.]);
    Ok(())
}

#[test]
fn evaluated_batch_publishes_all_poses_or_none_across_layout_changes() -> Result<()> {
    use tileink::scene3d::{
        deform::{Stream, VertexUploads},
        pbr::Attributes,
    };
    let Some((ctx, _)) = device()? else {
        return Ok(());
    };
    let base = vertices();
    let mut moved = base;
    moved[0].position[0] += 0.5;
    moved[1].normal = [0., 2., 1.];
    let (a, first) = Stream::from_evaluated_vertices(&ctx, &base)?;
    let (b, second) = Stream::from_vertices(&ctx, &moved)?;
    let mut uploads = VertexUploads::default();
    let mut bad = base;
    bad[3].position[0] = f32::NAN;
    assert!(uploads.submit(&[]).is_err());
    assert!(uploads.submit(&[(&a, &moved), (&a, &base)]).is_err());
    assert!(uploads.submit(&[(&a, &moved), (&b, &bad)]).is_err());
    // Invalid values in a middle row must survive a vector min/max
    // reduction, even when the last row is valid and in the other layout.
    for normal in [
        [0.; 3],
        [f32::NAN, 0., 1.],
        [0., f32::INFINITY, 0.],
        [f32::MAX; 3],
        [f32::MIN_POSITIVE; 3],
    ] {
        let mut bad = base;
        bad[1].normal = normal;
        assert!(uploads.submit(&[(&a, &bad), (&b, &base)]).is_err());
        assert!(uploads.submit(&[(&a, &moved), (&b, &bad)]).is_err());
    }
    let check = |s: &Stream, v: &[tileink::scene3d::Vertex]| -> Result<()> {
        let mut data = base;
        let mut attrs = [Attributes::default(); 4];
        s.snapshot(&mut data, &mut attrs)?;
        for ((got, want), attr) in data.iter().zip(v).zip(attrs) {
            assert_eq!(got.position, want.position);
            assert_eq!(got.normal, want.normal);
            assert_eq!(attr.tangent, [0.; 4]);
        }
        Ok(())
    };
    check(&a, &base)?;
    check(&b, &moved)?;
    let update = uploads.submit(&[(&a, &moved), (&b, &base)])?;
    // Reuse both CPU staging slots before waiting on either queue ticket.
    let next = uploads.submit(&[(&b, &moved), (&a, &moved)])?;
    check(&a, &moved)?;
    check(&b, &moved)?;
    for job in [first, second, update, next] {
        job.wait()?;
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn sparse_pose_capture_tracks_each_rotating_destination() -> Result<()> {
    use tileink::scene3d::deform::Stream;
    let Some((mut ctx, _)) = device()? else {
        return Ok(());
    };
    let timings = ctx.capabilities().gpu_timestamps;
    if timings {
        ctx.set_pass_profiling(true)?;
    }
    let d = SamplingDevice::new(&ctx);
    let quad = vertices().map(|mut v| {
        v.position[0] *= 0.125;
        v
    });
    let mut big = vec![quad[0]; 256];
    big.extend(quad);
    let a = Mesh::new(
        &ctx,
        &big,
        &QUAD.iter().map(|i| i + 256).collect::<Vec<_>>(),
    )?;
    let b = Mesh::new(&ctx, &quad, QUAD)?;
    let (left, _first) = Stream::from_evaluated_vertices(&ctx, &big)?;
    let (right, _second) = Stream::from_vertices(&ctx, &quad)?;
    let a = LodChain::new(&a).with_stream(&left, None)?;
    let b = LodChain::new(&b).with_stream(&right, None)?;
    let tex = ctx.create_texture(1, 1)?;
    let mut source = Scene3D::new(&ctx);
    for (id, chain, x) in [(0, &a, -0.5), (1, &b, 0.5)] {
        let mut item = layer(chain, &tex, 0.5);
        item.model.w_axis.x = x;
        source.set(id, item)?;
    }
    let mut cache = QueryCache::new(&d);
    let mut pass = GpuVisibility::new(&d, [8, 2])?;
    pass.enable_secondary_motion();
    let mut prior = [0f32; 2];
    let mut grids = Vec::new();
    // At frame 2, left has stopped but the destination still contains
    // frame 0. From frame 3 both copies have the correct left pose.
    for offsets in [
        [0., 0.],
        [0.1, 0.],
        [0.1, 0.08],
        [0.1, -0.05],
        [-0.1, -0.05],
        [-0.1, 0.1],
    ] {
        for (i, stream, bind) in [(0, &left, big.as_slice()), (1, &right, quad.as_slice())] {
            if offsets[i] != prior[i] {
                let mut moved = bind.to_vec();
                for v in &mut moved {
                    v.position[0] += offsets[i];
                }
                drop(stream.update_vertices(&moved)?);
            }
        }
        let view = source.queries(&mut cache, |_| QueryFlags::default())?;
        let job = pass.run(view, PrimaryCamera::default())?;
        if timings {
            let profile = job
                .wait_with_gpu_profile()?
                .expect("missing motion profile");
            grids.push(
                profile
                    .passes
                    .iter()
                    .rev()
                    .find_map(|p| p.grid)
                    .expect("missing capture grid"),
            );
        } else {
            job.wait()?;
        }
        let hits = d.read_f32(pass.hits())?;
        for (i, pixel) in [(0, 2), (1, 6)] {
            let expected = 4. * (prior[i] - offsets[i]);
            let velocity = hits[32 + pixel][0];
            assert!(
                (velocity - expected).abs() < 1e-4,
                "slot {i}: {velocity} expected {expected}"
            );
        }
        prior = offsets;
    }
    if timings {
        assert!(grids[3][0] < grids[2][0], "{grids:?}");
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn evaluated_stream_reprojects_nonrigid_vertices_with_prior_transform() -> Result<()> {
    for compact in [false, true] {
        reproject_evaluated_stream(compact)?;
    }
    Ok(())
}

fn reproject_evaluated_stream(compact: bool) -> Result<()> {
    use tileink::scene3d::deform::Stream;
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let base = vertices();
    let mesh = Mesh::new(&ctx, &base, QUAD)?;
    let (pose, upload) = if compact {
        Stream::from_evaluated_vertices(&ctx, &base)?
    } else {
        Stream::from_vertices(&ctx, &base)?
    };
    upload.wait()?;
    let chain = LodChain::new(&mesh).with_stream(&pose, None)?;
    let tex = ctx.create_texture(1, 1)?;
    let mut source = Scene3D::new(&ctx);
    let mut cache = QueryCache::new(&d);
    let mut visibility = GpuVisibility::new(&d, [8, 2])?;
    visibility.enable_secondary_motion();
    let mut bad = base;
    bad[0].normal = [0.; 3];
    assert!(pose.update_vertices(&bad).is_err());
    assert!(pose.update_vertices(&base[..3]).is_err());
    let mut prior = (0., 0., 0);
    for (shear, x, generation) in [
        (0., 0., 0),
        (0.5, 0.25, 0),
        // The other history image still contains x = 0. Warm both
        // images, reuse the affine prefix, then move and cut the camera.
        (0.125, 0.25, 0),
        (0.375, 0.25, 0),
        (-0.25, 0., 0),
        (0., 0., 1),
        (0.25, 0., 1),
        (-0.125, -0.25, 1),
        (0.25, -0.25, 1),
        (0.125, -0.25, 1),
    ] {
        let data = base.map(|mut v| {
            v.position[0] += v.position[1] * shear;
            v
        });
        let job = pose.update_vertices(&data)?;
        let mut item = layer(&chain, &tex, 0.5);
        item.model.w_axis.x = x;
        source.set(0, item)?;
        let query = source.queries(&mut cache, |_| QueryFlags::default())?;
        if shear != 0. {
            assert_eq!(query.stats().instance_writes, usize::from(prior.1 != x));
        }
        visibility
            .run(
                query,
                PrimaryCamera {
                    generation,
                    ..Default::default()
                },
            )?
            .wait()?;
        job.wait()?;
        let values = d.read_f32(visibility.hits())?;
        for (pixel, y) in [(3, 0.5), (11, -0.5)] {
            let expected = if generation == prior.2 {
                4. * ((prior.0 - shear) * y + prior.1 - x)
            } else {
                0.
            };
            let velocity = values[32 + pixel];
            assert!(
                (velocity[0] - expected).abs() < 1e-4 && velocity[1].abs() < 1e-4,
                "{velocity:?} expected {expected}"
            );
        }
        prior = (shear, x, generation);
    }
    Ok(())
}

#[test]
fn primary_rays_reproject_to_pixel_centers_with_short_near_plane() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let scene = layers(&ctx, &chain, &tex, &[0.5])?;
    let mut cache = QueryCache::new(&d);
    let query = scene.queries(&mut cache, |_| QueryFlags::default())?;
    let mut visibility = GpuVisibility::new(&d, [1920, 8])?;
    let camera = glam::camera::rh::view::look_at_mat4(
        Vec3::new(1.1, 1.32, 3.36),
        Vec3::new(-0.15, 0.53, 0.5),
        Vec3::Y,
    );
    let vp = glam::camera::rh::proj::directx::perspective(0.54, 16. / 9., 0.005, 100.) * camera;
    visibility
        .run(
            query,
            PrimaryCamera {
                view_projection: vp,
                ..Default::default()
            },
        )?
        .wait()?;
    let values = d.read_f32(visibility.hits())?;
    let n = 1920 * 8;
    for p in [240, 940, 1700, 7 * 1920 + 1350] {
        assert_eq!(values[3 * n + p][3], 1.);
        let drift = values[2 * n + p][0];
        assert!(
            drift.abs() < 0.003,
            "stationary hit moved by {drift} pixels"
        );
    }
    Ok(())
}

#[test]
fn motion_tracks_rigid_morph_and_skin_and_resets_on_cut() -> Result<()> {
    use tileink::scene3d::{
        deform::{Deformer, Influence, MorphDelta, Pose},
        pbr::Attributes,
    };
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let verts = vertices();
    let mesh = Mesh::new(&ctx, &verts, QUAD)?;
    let (driver, job) = Deformer::upload(
        &ctx,
        &verts,
        &[Attributes::default(); 4],
        &[Influence {
            joints: [0; 4],
            weights: [1., 0., 0., 0.],
        }; 4],
        &[MorphDelta {
            position: [0.25, 0., 0.],
            ..Default::default()
        }; 4],
    )?;
    job.wait()?;
    let stream = driver.stream()?;
    let chain = LodChain::new(&mesh).with_stream(&stream, None)?;
    let tex = ctx.create_texture(1, 1)?;
    let mut source = Scene3D::new(&ctx);
    for (dense, only_poses) in [(false, false), (true, false), (true, true)] {
        let mut cache = QueryCache::new(&d);
        assert!(cache.gpu_poses().is_err());
        if only_poses {
            cache.policy.max_refits = 2;
        }
        let mut v = GpuVisibility::new(&d, [8, 2])?;
        v.enable_motion();
        let mut camera_only = GpuVisibility::new(&d, [8, 2])?;
        for (i, (x, morph, joint, generation, expected)) in [
            (0., 0., 0., 0, 0.),
            (0.25, 0., 0., 0, -1.),
            (0.25, 1., 0., 0, -1.),
            (0.25, 1., 0.5, 0, -2.),
            (0.25, 1., 0., 1, 0.), // cut restores the complete pose snapshot
            (0.25, 0., 0., 1, 1.),
            (0., 0., 0., 2, 0.),
        ]
        .into_iter()
        .enumerate()
        {
            driver
                .evaluate(
                    &Pose {
                        joints: vec![Mat4::from_translation(Vec3::X * joint)],
                        inverse_mesh: Mat4::IDENTITY,
                        inverse_bind: vec![Mat4::IDENTITY],
                        weights: vec![morph],
                    },
                    &stream,
                )?
                .wait()?;
            let mut item = layer(&chain, &tex, 0.5);
            item.model.w_axis.x = x;
            source.set(0, item)?;
            let view = if only_poses && (2..=5).contains(&i) {
                let snapshot = cache.gpu_poses()?;
                assert_eq!(snapshot.stats().instance_writes, 0);
                assert_eq!(snapshot.stats().upload_bytes, 0);
                snapshot
            } else if dense && i > 0 {
                let rows = d.upload(
                    [1, 3],
                    &[[1., 0., 0., x], [0., 1., 0., 0.], [0., 0., 1., 0.5]],
                )?;
                cache.gpu_transforms(&rows)?
            } else {
                source.queries(&mut cache, |_| QueryFlags::default())?
            };
            v.run(
                view,
                PrimaryCamera {
                    generation,
                    ..Default::default()
                },
            )?
            .wait()?;
            if only_poses || !dense {
                camera_only.run(view, PrimaryCamera::default())?.wait()?;
                if (2..=5).contains(&i) {
                    assert_eq!(d.read_f32(camera_only.hits())?[35][0], 1e8);
                    // A second view of this snapshot is safe to reproject.
                    camera_only.run(view, PrimaryCamera::default())?.wait()?;
                    assert!(d.read_f32(camera_only.hits())?[35][0].abs() < 1e-4);
                }
            }
            assert_eq!(view.tlas_mode(), TlasMode::Standard);
            let out = d.read_f32(v.hits())?;
            assert!(
                (out[35][0] - expected).abs() < 1e-4,
                "step {i}: {:?}",
                out[35]
            );
        }
    }
    Ok(())
}

#[test]
fn diagnostic_views_share_visibility_and_reject_missing_inputs() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let source = layers(&ctx, &chain, &tex, &[0.75, 0.25])?;
    let mut cache = QueryCache::new(&d);
    let mut pass = GpuVisibility::new(&d, [1, 1])?;
    assert!(pass.inspect(Some(DebugView::BaseColor)).is_err());
    for mode in [TlasMode::Standard, TlasMode::Partitioned] {
        if mode == TlasMode::Partitioned && !d.supports_partitioned_queries() {
            continue;
        }
        cache.policy.tlas.mode = mode;
        cache.policy.tlas.group_size = 1;
        let v = source.tracked_queries(&mut cache)?;
        for view in [
            DebugView::Partition,
            DebugView::Instance,
            DebugView::Depth,
            DebugView::GeometricNormal,
        ] {
            pass.inspect(Some(view))?;
            pass.run(v, PrimaryCamera::default())?.wait()?;
            let rgba = d.read_f32(pass.debug_texture().ok_or("debug view")?)?[0];
            assert_eq!(rgba[3], 1.);
            if view == DebugView::GeometricNormal {
                assert_eq!(rgba, [0.5, 0.5, 0., 1.]);
            }
            if view == DebugView::Depth {
                assert!((rgba[0] - 0.2).abs() < 1e-5);
            }
        }
    }
    pass.inspect(None)?;
    assert!(pass.debug_texture().is_none());
    Ok(())
}

#[test]
fn odd_grid_projection_matches_float_reciprocal_pixel_centers() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let scene = layers(&ctx, &chain, &tex, &[0.5])?;
    let mut cache = QueryCache::new(&d);
    let v = scene.tracked_queries(&mut cache)?;
    let mut pass = GpuVisibility::new(&d, [811, 1])?;
    pass.run(v, PrimaryCamera::default())?.wait()?;
    let data = d.read_f32(pass.hits())?;
    for (x, h) in data[3 * 811..].iter().enumerate() {
        let expected = (x as f32 + 0.5) * (2. / 811.) - 1.;
        assert!((h[0] - expected).abs() <= f32::EPSILON);
        assert_eq!(h[3], 1.);
    }
    Ok(())
}

#[test]
fn audit_perspective_uv_is_invariant_to_projection_scale() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mut vertices = vertices();
    for v in &mut vertices {
        v.uv = [v.position[0] / 8. + 0.5, v.position[1] / 8. + 0.5];
    }
    let mesh = Mesh::new(&ctx, &vertices, QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let scene = layers(&ctx, &chain, &tex, &[2.])?;
    let mut cache = QueryCache::new(&d);
    let v = scene.tracked_queries(&mut cache)?;
    let mut pass = GpuVisibility::new(&d, [1, 1])?;
    pass.enable_surfaces()?;
    for scale in [1., 2.] {
        let projection = glam::camera::lh::proj::directx::perspective_infinite_reverse(
            std::f32::consts::FRAC_PI_2,
            1.,
            0.1,
        );
        pass.run(
            v,
            PrimaryCamera {
                view_projection: projection * scale,
                reverse_z: true,
                ..Default::default()
            },
        )?
        .wait()?;
        let s = d.read_f32(pass.surfaces().unwrap())?;
        assert!(
            (s[5][0] - 0.5).abs() < 1e-5 && (s[7][1] + 0.5).abs() < 1e-5,
            "{:?}",
            &s[5..]
        );
    }
    Ok(())
}

#[test]
fn audit_bad_cpu_update_keeps_gpu_scene() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let scene = layers(&ctx, &chain, &tex, &[0.5])?;
    let mut cache = QueryCache::new(&d);
    let mut pass = GpuVisibility::new(&d, [1, 1])?;
    let rows = d.upload(
        [1, 3],
        &[[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.75]],
    )?;
    pass.run(scene.tracked_queries(&mut cache)?, PrimaryCamera::default())?
        .wait()?;
    pass.run(cache.gpu_transforms(&rows)?, PrimaryCamera::default())?
        .wait()?;
    assert!(
        Scene3D::new(&ctx)
            .queries(&mut cache, |_| QueryFlags::default())
            .is_err()
    );
    pass.run(cache.gpu_transforms(&rows)?, PrimaryCamera::default())?
        .wait()?;
    assert_eq!(d.read_f32(pass.hits())?[0][3], 0.75);
    Ok(())
}

#[test]
fn audit_previous_receivers_survive_a_camera_change() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let scene = layers(&ctx, &chain, &tex, &[0.5])?;
    let mut cache = QueryCache::new(&d);
    let v = scene.tracked_queries(&mut cache)?;
    let mut pass = GpuVisibility::new(&d, [1, 1])?;
    pass.run(v, PrimaryCamera::default())?.wait()?;
    let previous = pass.hits().clone();
    pass.run(
        v,
        PrimaryCamera {
            view_projection: Mat4::from_translation(Vec3::X * 10.),
            ..Default::default()
        },
    )?
    .wait()?;
    assert_eq!(d.read_f32(pass.hits())?[3][3], 0.);
    assert_eq!(d.read_f32(&previous)?[3][3], 1.);
    Ok(())
}

#[test]
fn sparse_rigid_edits_are_atomic_and_reconcile_with_journal() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let scene = layers(&ctx, &chain, &tex, &[0.5, 0.7])?;
    let mut cache = QueryCache::new(&d);
    let mut pass = GpuVisibility::new(&d, [1, 1])?;
    pass.run(scene.tracked_queries(&mut cache)?, PrimaryCamera::default())?
        .wait()?;
    let t = Mat4::from_translation(Vec3::Z * 0.25);
    assert!(cache.edit_transforms([(1, t), (1, t)]).is_err());
    assert!(cache.edit_transforms([(0, t), (2, t)]).is_err());
    assert!(cache.edit_transforms([(1, Mat4::ZERO)]).is_err());
    pass.run(cache.edit_transforms([])?, PrimaryCamera::default())?
        .wait()?;
    assert_eq!(d.read_f32(pass.hits())?[0][3], 0.5);
    pass.run(cache.edit_transforms([(1, t)])?, PrimaryCamera::default())?
        .wait()?;
    assert_eq!(d.read_f32(pass.hits())?[0][3], 0.25);
    pass.run(scene.tracked_queries(&mut cache)?, PrimaryCamera::default())?
        .wait()?;
    assert_eq!(d.read_f32(pass.hits())?[0][3], 0.5);
    Ok(())
}

#[test]
fn packed_attributes_preserve_normals_uv_and_materials() -> Result<()> {
    use tileink::scene3d::pbr;
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mut verts = vertices();
    for x in &mut verts {
        x.normal = [0.3, -0.5, 0.8];
        x.uv = [x.position[0] * 0.1 + 0.37, x.position[1] * 0.1 + 0.61];
    }
    let mesh = Mesh::new(&ctx, &verts, QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let scene = layers(&ctx, &chain, &tex, &[0.5])?;
    let mut cache = QueryCache::new(&d);
    let view = scene.tracked_queries(&mut cache)?;
    let mut pass = GpuVisibility::new(&d, [3, 3])?;
    let (atlas, t) = pbr::Atlas::upload(&ctx, [])?;
    t.wait()?;
    pass.set_materials(&atlas, &[pbr::Material::default()])?;
    for diagnostic in [
        DebugView::Uv,
        DebugView::Footprint,
        DebugView::ShadingNormal,
        DebugView::Tangent,
    ] {
        pass.inspect(Some(diagnostic))?;
        let mut read = |packed| -> Result<Vec<[f32; 4]>> {
            pass.set_packed_surfaces(packed)?;
            pass.run(view, PrimaryCamera::default())?.wait()?;
            let mut r = d.read_f32(pass.debug_texture().unwrap())?;
            r.extend(d.read_f32(pass.materials().unwrap())?);
            Ok(r)
        };
        let full = read(false)?;
        let compact = read(true)?;
        for (a, b) in full.iter().flatten().zip(compact.iter().flatten()) {
            assert!((a - b).abs() < 0.0005, "{a} vs {b}");
        }
    }
    pass.run(
        view,
        PrimaryCamera {
            mask: 0,
            ..Default::default()
        },
    )?
    .wait()?;
    let out = d.read_f32(pass.surfaces().unwrap())?;
    assert_eq!(out, vec![[0.; 4]; 36]);
    Ok(())
}

// Barycentric roundoff must not turn white into the preceding half-float
// or reduce full opacity on constant vertex colors.
#[test]
fn constant_vertex_color_survives_surface_packing() -> Result<()> {
    use tileink::scene3d::pbr;
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let verts = [[-0.94, -0.87], [0.87, -0.9], [0.11, 0.93]].map(|[x, y]| Vertex {
        position: [x, y, 0.],
        normal: [0., 0., 1.],
        uv: [0., 0.],
    });
    let mesh = Mesh::with_attributes(&ctx, &verts, &[0, 1, 2], &[pbr::Attributes::default(); 3])?;
    let chain = LodChain::new(&mesh);
    let mut cache = QueryCache::new(&d);
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let materials = [pbr::Material::default()];
    let scene = pbr::Scene {
        instances: &[pbr::Instance {
            geometry: &chain,
            model: Mat4::from_translation(Vec3::Z * 0.5),
            material: 0,
            motion_id: 1,
        }],
        materials: &materials,
        atlas: &atlas,
        msaa: tileink::scene3d::Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let view = scene.queries(&mut cache, |_| QueryFlags::default())?;
    let (w, h) = (97, 67);
    let mut pass = GpuVisibility::new(&d, [w, h])?;
    pass.request_materials(&atlas, &materials, MaterialOutput::Core, None)?;
    for packed in [true, false] {
        pass.set_packed_surfaces(packed)?;
        pass.run(view, PrimaryCamera::default())?.wait()?;
        let out = d.read_f32(pass.materials().unwrap())?;
        let mut tested = 0;
        for y in 0..h {
            for x in 0..w {
                let i = (y * 2 * w + x) as usize;
                if out[i + ((2 * h + 1) * w) as usize][3] > 0. {
                    assert_eq!(out[i], [1.; 4], "pixel {x},{y}, packed={packed}");
                    tested += 1;
                }
            }
        }
        assert!(tested > 1000);
    }
    Ok(())
}

#[test]
fn distant_object_keeps_local_gradient_and_normal() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mut verts = vertices();
    for v in &mut verts {
        v.uv = [v.position[0] / 8. + 0.5, v.position[1] / 8. + 0.5];
    }
    let mesh = Mesh::new(&ctx, &verts, QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let mut pass = GpuVisibility::new(&d, [1, 1])?;
    pass.enable_surfaces()?;
    pass.enable_motion();
    let mut cache = QueryCache::new(&d);
    let mut scene = Scene3D::new(&ctx);
    for x in [0., 1_048_576.] {
        let mut inst = layer(&chain, &tex, 0.5);
        inst.model *= Mat4::from_scale(Vec3::new(0.3, 1., 1.));
        inst.model.w_axis.x = x;
        scene.set(1, inst)?;
        let v = scene.tracked_queries(&mut cache)?;
        let camera = PrimaryCamera {
            view_projection: Mat4::from_translation(Vec3::new(-x, 0., 0.)),
            ..Default::default()
        };
        for _ in 0..2 {
            pass.run(v, camera)?.wait()?;
        }
        let s = d.read_f32(pass.surfaces().unwrap())?;
        let hits = d.read_f32(pass.hits())?;
        assert_eq!(hits[3][3], 1.);
        assert!(hits[0][2] < -0.99);
        assert!(hits[2][0].abs() < 1e-5);
        assert!(
            (s[5][0] - 0.25 / 0.3).abs() < 1e-5,
            "x={x} gradient={:?}",
            s[5]
        );
    }
    Ok(())
}

#[test]
fn rotating_pose_reprojects_previous_vertices() -> Result<()> {
    use tileink::scene3d::deform::Stream;
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let mut streams = Vec::new();
    for shear in [0., 0.25, -0.4] {
        let v = vertices().map(|mut p| {
            p.position[0] += shear * p.position[1];
            p
        });
        let (pose, upload) = Stream::from_evaluated_vertices(&ctx, &v)?;
        upload.wait()?;
        streams.push(pose);
    }
    let chains = streams
        .iter()
        .enumerate()
        .map(|(i, s)| LodChain::new(&mesh).with_stream(s, i.checked_sub(1).map(|n| &streams[n])))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let tex = ctx.create_texture(1, 1)?;
    let mut source = Scene3D::new(&ctx);
    let mut cache = QueryCache::new(&d);
    let mut visibility = GpuVisibility::new(&d, [8, 2])?;
    visibility.enable_secondary_motion();
    for (chain, delta) in chains.iter().zip([0., -0.25, 0.65]) {
        source.set(0, layer(chain, &tex, 0.5))?;
        let query = source.queries(&mut cache, |_| QueryFlags::default())?;
        visibility.run(query, PrimaryCamera::default())?.wait()?;
        let values = d.read_f32(visibility.hits())?;
        for (pixel, y) in [(3, 0.5), (11, -0.5)] {
            let x = values[32 + pixel][0];
            let expected = 4. * delta * y;
            assert!((x - expected).abs() < 1e-4, "{x} expected {expected}");
        }
    }
    ctx.check_validation()?;
    Ok(())
}

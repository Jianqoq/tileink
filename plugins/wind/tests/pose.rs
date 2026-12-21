//! The same GPU producer drives multiple renderer packets on both backends.
use glam::Vec3;
use tileink::{
    NativeBackend, NativeContext, NativeContextOptions,
    scene3d::{Vertex, deform::Stream, pbr::Attributes},
};
use tileink_wind::{Binding, Point, Rig, Wind, evaluate};

#[test]
fn narrow_blade_tracks_pivot_area_and_full_detail_across_rebinds()
-> Result<(), Box<dyn std::error::Error>> {
    use glam::Mat4;
    use tileink::scene3d::{View, deform::PoseView};
    use tileink_wind::lod::{Model, Source, Surface};
    let backend = if cfg!(feature = "dx12") {
        NativeBackend::Dx12
    } else {
        NativeBackend::Vulkan
    };
    let ctx = NativeContext::new(backend, &NativeContextOptions::default())?;
    let wind = Wind {
        cycles: 0.,
        direction_degrees: 42.,
        strength: 1.,
        flex: 0.7,
        flutter: 1.,
    };
    let points = [
        [0., 0.],
        [0.001, 0.01],
        [-0.001, 0.01],
        [0.001, 0.09],
        [-0.001, 0.09],
        [0., 0.10],
    ]
    .map(|[x, y]| Point {
        position: [x, y, 1.],
        arm: [x, y, 0.],
        axis: [0., 1., 0.],
        pendant: 0.,
    });
    let vertices = points.map(|p| Vertex {
        position: p.position,
        normal: [0., 0., 1.],
        uv: [0.; 2],
    });
    let faces = [[0, 1, 2], [1, 3, 2], [2, 3, 4], [3, 5, 4]];
    let source = |p: [Point; 6]| Source {
        points: p.to_vec(),
        faces: faces.to_vec(),
        maximum: wind,
        surfaces: vec![Surface {
            vertices: vertices.to_vec(),
            indices: faces.as_flattened().to_vec(),
            map: (0..6).collect(),
        }],
    };
    let mut model = Model::new(&ctx, vec![source(points)])?;
    let preview = PoseView::new(View::default(), [1920, 1080], 1.)?;
    let film = PoseView::new(View::default(), [1920, 1080], 0.)?;
    let far = Mat4::from_translation(-Vec3::Z * 50.);
    let near = Mat4::IDENTITY;
    let mut camera_points = Vec::new();
    for (view, transform) in [
        (preview, far),
        (preview, near),
        (film, far),
        (preview, near),
        (preview, far),
    ] {
        let rig = &model.prepare(&[view], &[transform])?[0];
        let packet = &rig.packets[0];
        let ids = packet.source_vertices();
        if packet.minimum_error() > 0. {
            assert_eq!(ids, [6, 7, 8]);
            assert_eq!(transform, far);
        } else {
            assert_eq!(&ids[..6], &[0, 1, 2, 3, 4, 5]);
        }
        camera_points.push(ids.len());
        let mut prev = None;
        for cycles in [0.01, 0.18] {
            evaluate(&[Binding {
                rig: &rig.rig,
                wind: Wind { cycles, ..wind },
                outputs: &[&packet.stream],
            }])?
            .wait()?;
            let mut v = vec![vertices[0]; ids.len()];
            packet
                .stream
                .snapshot(&mut v, &mut vec![Attributes::default(); ids.len()])?;
            let p = |i: usize| Vec3::from(v[i].position);
            let area = |[a, b, c]: [usize; 3]| (p(b) - p(a)).cross(p(c) - p(a));
            let n = if ids.len() == 3 {
                area([0, 1, 2])
            } else {
                faces.iter().map(|t| area(t.map(|i| i as usize))).sum()
            };
            assert!((n.length() - 0.00036).abs() < 1e-7 && n.z > 0.);
            if ids.len() == 9 {
                assert_eq!(p(0), p(6));
                assert!(area([6, 7, 8]).abs_diff_eq(n, 1e-7));
            }
            assert_ne!(prev, Some(n));
            prev = Some(n);
        }
    }
    // A warm preview keeps the window that covers both views. Moving
    // away changes the draw cut but must not reallocate the wind rig.
    assert_eq!(camera_points, [3, 9, 6, 9, 9]);
    model.evict();
    let fresh = &model.prepare(&[preview], &[far])?[0].packets[0];
    assert_eq!(fresh.source_vertices(), [6, 7, 8]);
    let mut split = points;
    split[3].axis = [1., 0., 0.];
    let mut other = Model::new(&ctx, vec![source(split)])?;
    let packet = &other.prepare(&[preview], &[far])?[0].packets[0];
    assert_eq!(packet.source_vertices(), [0, 1, 2, 3, 4, 5]);
    Ok(())
}

#[test]
fn shared_pivot_and_split_normals() -> Result<(), Box<dyn std::error::Error>> {
    let backend = if cfg!(feature = "dx12") {
        NativeBackend::Dx12
    } else {
        NativeBackend::Vulkan
    };
    let ctx = NativeContext::new(
        backend,
        &NativeContextOptions {
            validation: false,
            physical_adapter: std::env::var("TILEINK_NATIVE_GPU").ok(),
        },
    )?;
    let points = [
        Point {
            position: [0., 0., 2.],
            ..Point::default()
        },
        Point {
            position: [1., 0., 2.],
            ..Point::default()
        },
        Point {
            position: [0., 1., 2.],
            arm: [0., 1., 0.],
            axis: [1., 0., 0.],
            ..Point::default()
        },
        Point {
            position: [0., 0., 3.],
            ..Point::default()
        },
    ];
    let first = [0, 1, 2];
    let second = [0, 2, 3];
    let faces = [first, second];
    let rig = Rig::new(&ctx, &points, &faces, &[&first, &second])?;
    assert!(Rig::new(&ctx, &points, &[[0, 1, 4]], &[&first]).is_err());
    assert!(Rig::new(&ctx, &points, &[first], &[&second]).is_err());
    let src = |i: u32| Vertex {
        position: points[i as usize].position,
        normal: [0., 0., 1.],
        uv: [0.; 2],
    };
    let mut a = first.map(src);
    let mut b = second.map(src);
    let (left, job) = Stream::from_evaluated_vertices(&ctx, &a)?;
    job.wait()?;
    let (right, job) = Stream::from_evaluated_vertices(&ctx, &b)?;
    job.wait()?;
    let wind = Wind {
        cycles: 0.3125,
        direction_degrees: 15.,
        strength: 1.,
        flex: 1.,
        flutter: 1.,
    };
    let run = |wind| {
        evaluate(&[Binding {
            rig: &rig,
            wind,
            outputs: &[&left, &right],
        }])
    };
    assert!(
        run(Wind {
            cycles: f32::NAN,
            ..wind
        })
        .is_err()
    );
    assert!(
        run(Wind {
            strength: -1.,
            ..wind
        })
        .is_err()
    );
    assert!(
        evaluate(&[Binding {
            rig: &rig,
            wind,
            outputs: &[&left]
        }])
        .is_err()
    );
    run(wind)?.wait()?;
    let mut aux = [Attributes::default(); 3];
    left.snapshot(&mut a, &mut aux)?;
    right.snapshot(&mut b, &mut aux)?;
    assert_eq!(a[0].position, b[0].position);
    assert_eq!(a[2].position, b[1].position);
    assert_eq!(a[0].normal, b[0].normal);
    assert_eq!(a[2].normal, b[1].normal);
    let anchor = Vec3::from(a[0].position);
    let blade = Vec3::from(a[2].position) - anchor;
    assert!((anchor - Vec3::from(points[0].position)).length() > 0.0001);
    assert!((blade.length() - 1.).abs() < 1e-5 && blade.z.abs() > 0.001);
    let n = Vec3::from(a[0].normal);
    assert!(n.x > 0.3 && n.z > 0.3 && (n.length() - 1.).abs() < 1e-5);
    run(Wind {
        cycles: 1024. + wind.cycles,
        ..wind
    })?
    .wait()?;
    let mut repeat = first.map(src);
    left.snapshot(&mut repeat, &mut aux)?;
    assert_eq!(repeat.map(|v| v.position), a.map(|v| v.position));
    run(Wind {
        strength: 0.,
        ..wind
    })?
    .wait()?;
    left.snapshot(&mut a, &mut aux)?;
    assert_eq!(a.map(|v| v.position), first.map(|i| src(i).position));
    Ok(())
}

#[test]
fn tiled_wind_matches_scattered_topology_across_rows() -> Result<(), Box<dyn std::error::Error>> {
    let backend = if cfg!(feature = "dx12") {
        NativeBackend::Dx12
    } else {
        NativeBackend::Vulkan
    };
    let ctx = NativeContext::new(backend, &NativeContextOptions::default())?;
    // The 37th fan crosses a workgroup boundary, the compact rotation
    // table crosses a 2048-texel row, and the final group has padding.
    let mut points = Vec::new();
    let mut faces = Vec::new();
    for f in 0..2305u32 {
        let center = Vec3::new(0.25 * f as f32, 0.4, 1. + 0.03 * f as f32);
        points.push(Point {
            position: center.to_array(),
            ..Point::default()
        });
        for j in 0..6 {
            let (s, c) = (std::f32::consts::TAU * j as f32 / 6.).sin_cos();
            let arm = Vec3::new(c, s, c * s) * 0.1;
            points.push(Point {
                position: (center + arm).to_array(),
                arm: arm.to_array(),
                axis: [0., 1., (f % 3) as f32],
                ..Point::default()
            });
            faces.push([7 * f, 7 * f + 1 + j, 7 * f + 1 + (j + 1) % 6]);
        }
    }
    let count = points.len() as u32;
    let map = (0..count).chain([256, 257]).collect::<Vec<_>>();
    let local = Rig::new(&ctx, &points, &faces, &[&map])?;
    // Permute the same rest mesh so that the neighbor offsets no longer
    // fit in a nibble. Keep stream order and triangle winding unchanged.
    let reindex = |id: u32| 37 * id % count;
    let mut scattered = points.clone();
    for i in 0..count {
        scattered[reindex(i) as usize] = points[i as usize];
    }
    let remapped = map.iter().copied().map(reindex).collect::<Vec<_>>();
    let other_faces = faces
        .iter()
        .map(|face| face.map(reindex))
        .collect::<Vec<_>>();
    let general = Rig::new(&ctx, &scattered, &other_faces, &[&remapped])?;
    let mut a = map
        .iter()
        .map(|&i| Vertex {
            position: points[i as usize].position,
            normal: [0., 0., 1.],
            uv: [0.; 2],
        })
        .collect::<Vec<_>>();
    let mut b = a.clone();
    let (left, job) = Stream::from_evaluated_vertices(&ctx, &a)?;
    job.wait()?;
    let (right, job) = Stream::from_evaluated_vertices(&ctx, &b)?;
    job.wait()?;
    let wind = Wind {
        cycles: 0.15625,
        direction_degrees: 39.,
        strength: 1.,
        flex: 0.7,
        flutter: 1.,
    };
    evaluate(&[
        Binding {
            rig: &local,
            wind,
            outputs: &[&left],
        },
        Binding {
            rig: &general,
            wind,
            outputs: &[&right],
        },
    ])?
    .wait()?;
    let mut aux = vec![Attributes::default(); a.len()];
    left.snapshot(&mut a, &mut aux)?;
    right.snapshot(&mut b, &mut aux)?;
    assert_ne!(a[256].position, points[256].position);
    assert_eq!(a[256].normal, a[count as usize].normal);
    for (i, (a, b)) in a.iter().zip(&b).enumerate() {
        assert!(
            Vec3::from(a.position).abs_diff_eq(b.position.into(), 1e-6),
            "position {i}"
        );
        assert!(
            Vec3::from(a.normal).abs_diff_eq(b.normal.into(), 1e-5),
            "normal {i}"
        );
    }
    Ok(())
}

#[test]
fn wind_levels_share_rig_preserve_original_fans_and_restore_film_geometry()
-> Result<(), Box<dyn std::error::Error>> {
    use glam::Mat4;
    use tileink::scene3d::{View, deform::PoseView};
    use tileink_wind::lod::{Model, Source, Surface};
    let backend = if cfg!(feature = "dx12") {
        NativeBackend::Dx12
    } else {
        NativeBackend::Vulkan
    };
    let ctx = NativeContext::new(backend, &NativeContextOptions::default())?;
    let wind = Wind {
        cycles: 0.05,
        direction_degrees: 13.,
        strength: 1.,
        flex: 0.7,
        flutter: 0.9,
    };
    let mut points = Vec::new();
    let mut faces = Vec::new();
    // Separate blades. Each has a tip at either end and five
    // interior rows. The compact packet spans >288 input points per row.
    for j in 0..64 {
        let center = Vec3::new((j % 8) as f32 * 0.22, (j / 8) as f32 * 0.22, 1.);
        let start = points.len() as u32;
        let mut push = |x, y| {
            let arm = Vec3::new(x, y, 0.);
            points.push(Point {
                position: (center + arm).to_array(),
                arm: arm.to_array(),
                axis: [1., 0., 0.],
                ..Default::default()
            });
        };
        push(0., 0.);
        faces.push([start, start + 1, start + 2]);
        for row in 0..5 {
            let y = (row + 1) as f32 * 0.03;
            push(0.04, y);
            push(-0.04, y);
            if row > 0 {
                let a = start + 2 * row - 1;
                faces.extend([[a, a + 2, a + 1], [a + 1, a + 2, a + 3]]);
            }
        }
        push(0., 0.18);
        faces.push([start + 9, start + 11, start + 10]);
    }
    let map = (0..points.len() as u32).collect::<Vec<_>>();
    let src = points
        .iter()
        .map(|p| Vertex {
            position: p.position,
            normal: [0., 0., 1.],
            uv: [0., 0.],
        })
        .collect::<Vec<_>>();
    let packet = || Surface {
        vertices: src.clone(),
        indices: faces.as_flattened().to_vec(),
        map: map.clone(),
    };
    let source = |surface| Source {
        points: points.clone(),
        faces: faces.clone(),
        surfaces: vec![surface],
        maximum: wind,
    };
    let mut bad = packet();
    bad.map[0] = points.len() as u32;
    assert!(Model::new(&ctx, vec![source(bad)]).is_err());
    let mut model = Model::new(&ctx, vec![source(packet())])?;
    let preview = PoseView::new(View::default(), [1920, 1080], 1.)?;
    let full = PoseView::new(View::default(), [1920, 1080], 0.)?;
    let far = Mat4::from_translation(-Vec3::Z * 5000.);
    let near = Mat4::from_translation(-Vec3::Z * 30.);
    assert!(model.prepare(&[], &[far]).is_err());
    assert!(model.prepare(&[preview], &[]).is_err());
    let far_count = model.prepare(&[preview], &[far])?[0].packets[0]
        .source_vertices()
        .len();
    let original = Rig::new(&ctx, &points, &faces, &[&map])?;
    let (all, upload) = Stream::from_evaluated_vertices(&ctx, &src)?;
    upload.wait()?;
    let rigs = model.prepare(&[preview], &[far, near])?;
    assert_eq!(rigs.len(), 1);
    let shared = &rigs[0];
    let packet = &shared.packets[0];
    assert!(far_count < packet.source_vertices().len());
    assert!(packet.source_vertices().len() < src.len());
    let jobs = |w| {
        evaluate(&[
            Binding {
                rig: &original,
                wind: w,
                outputs: &[&all],
            },
            Binding {
                rig: &shared.rig,
                wind: w,
                outputs: &[&packet.stream],
            },
        ])
    };
    assert!(
        jobs(Wind {
            flutter: 1.1,
            ..wind
        })
        .is_err()
    );
    let mut previous = None;
    for cycles in [0.05, 0.27] {
        jobs(Wind { cycles, ..wind })?.wait()?;
        let mut all_v = src.clone();
        let mut out = vec![src[0]; packet.source_vertices().len()];
        let mut aux = vec![Attributes::default(); src.len()];
        all.snapshot(&mut all_v, &mut aux)?;
        let n = out.len();
        packet.stream.snapshot(&mut out, &mut aux[..n])?;
        for (&i, v) in packet.source_vertices().iter().zip(&out) {
            let expected = all_v[i as usize];
            assert!(Vec3::from(v.position).abs_diff_eq(expected.position.into(), 1e-6));
            assert!(Vec3::from(v.normal).abs_diff_eq(expected.normal.into(), 1e-5));
        }
        assert_ne!(previous, Some(out[1].position));
        previous = Some(out[1].position);
    }
    let exact = &model.prepare(&[preview, full], &[far])?[0].packets[0];
    assert_eq!(exact.source_vertices(), map);
    assert_eq!(exact.minimum_error(), 0.);
    model.evict();
    assert_eq!(
        model.prepare(&[preview], &[far])?[0].packets[0]
            .source_vertices()
            .len(),
        far_count
    );
    Ok(())
}

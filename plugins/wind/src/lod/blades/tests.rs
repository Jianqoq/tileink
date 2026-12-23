use super::super::{Local, Wind};
use super::*;

fn sample(widths: &[(usize, usize)]) -> Source {
    let mut points = Vec::new();
    let mut faces = Vec::new();
    for (i, &(width, rows)) in widths.iter().enumerate() {
        let base = points.len() as u32;
        let start = Vec3::new(0.5 * i as f32, 0., 1.);
        let mut point = |u: f32, v: f32| {
            let arc = v * (1. - v);
            let arm = Vec3::new(0.36 * arc * u, v, (0.06 * u.abs() + 0.04) * arc);
            points.push(Point {
                position: (start + arm).to_array(),
                arm: arm.to_array(),
                axis: [0., 1., 0.],
                pendant: 0.,
            });
        };
        point(0., 0.);
        for r in 1..=rows {
            for j in 0..width {
                point(
                    1. - 2. * j as f32 / (width - 1) as f32,
                    r as f32 / (rows + 1) as f32,
                );
            }
        }
        point(0., 1.);
        // Interleave the sides and wind each triangle from different corners.
        let tip = points.len() as u32 - 1;
        for j in 1..width as u32 {
            let mut v = base + j;
            faces.push([v, v + 1, base]);
            for _ in 1..rows {
                let u = v + width as u32;
                faces.extend([[u, u + 1, v + 1], [v + 1, v, u]]);
                v = u;
            }
            faces.push([tip, v + 1, v]);
        }
    }
    let n = points.len() as u32;
    points.extend(
        [[0., 0., 5.], [1., 0., 5.], [1., 1., 5.]].map(|position| Point {
            position,
            ..Point::default()
        }),
    );
    faces.insert(1, [n, n + 1, n + 2]);
    let map = (0..n + 3).rev().collect::<Vec<_>>();
    let vertices = map
        .iter()
        .map(|&id| Vertex {
            position: points[id as usize].position,
            normal: [0., 0., 1.],
            uv: [id as f32, 0.],
        })
        .collect();
    let indices = faces.iter().rev().flatten().map(|&v| n + 2 - v).collect();
    Source {
        points,
        faces,
        maximum: Wind {
            cycles: 0.,
            direction_degrees: 0.,
            strength: 1.,
            flex: 1.,
            flutter: 1.,
        },
        surfaces: vec![Surface {
            map,
            vertices,
            indices,
        }],
    }
}

#[test]
fn folded_strips_survive_reordering_mixed_widths_and_unrelated_faces() {
    let source = sample(&[(3, 7), (4, 10), (5, 5)]);
    let original = source.points.clone();
    let n = original.len();
    let local = Local::build(source).unwrap();
    assert!(local.auxiliary);
    assert_eq!(
        bytemuck::cast_slice::<_, u8>(&original),
        bytemuck::cast_slice::<_, u8>(&local.input.points[..n])
    );
    let p = &local.packets[0];
    let level = p
        .levels
        .iter()
        .find(|l| l.indices.iter().any(|&id| id as usize >= n))
        .unwrap();
    assert!(level.error > 0. && level.error < 0.1);
    assert_eq!(level.indices.len() / 3, 1 + (2 + 3 + 4) * 6);
    assert!(level.indices.as_chunks::<3>().0.contains(&[2, 1, 0]));
    let added = &local.input.points[n..];
    assert_eq!(added.len(), (3 + 4 + 5) * 3 + 6);
    let mut roots = Vec::new();
    for (i, point) in added.iter().enumerate() {
        let v = p.surface.vertices[n + i];
        let pivot = Vec3::from(point.position) - Vec3::from(point.arm);
        let old = original[v.uv[0] as usize];
        assert!(pivot.abs_diff_eq(Vec3::from(old.position) - Vec3::from(old.arm), 1e-6));
        if point.arm == [0.; 3] {
            roots.push(point.position[0]);
        }
        if point.position[1] == 1. {
            assert_eq!(old.position, point.position);
        }
    }
    assert_eq!(roots, [1., 0.5, 0.]);
    assert_eq!(
        local.finish(5.).unwrap().surfaces[0].triangle_count(0.),
        1 + 28 + 60 + 40
    );
}

#[test]
fn folded_strips_reject_attachments_seams_and_unrelated_motion() {
    for kind in 0..5 {
        let mut source = sample(&[(3, 8)]);
        match kind {
            0 => source.faces.push([2, 3, 0]),
            1 => source.points[2].axis = [0., 0., 1.],
            2 => source.points[3].arm[0] += 0.05,
            3 => source.points[4].pendant = 0.1,
            _ => {
                let s = &mut source.surfaces[0];
                s.indices.swap(0, 1);
            }
        }
        let input = source.points.len();
        let part = Local::build(source).unwrap();
        assert!(!part.auxiliary, "case {kind}");
        assert_eq!(part.input.points.len(), input);
        assert_eq!(part.packets[0].surface.vertices.len(), input);
    }
}

#[test]
fn a_cheaper_cut_with_the_same_error_keeps_its_original_points() {
    let template = || {
        let mut src = sample(&[(3, 7)]);
        let surface = src.surfaces.pop().unwrap();
        let mut packet = Hierarchy::local(surface, &src).unwrap();
        packet.levels.clear();
        (src, packet)
    };
    let (mut src, mut trial) = template();
    append(&mut src, std::slice::from_mut(&mut trial));
    let error = trial.levels[0].error;

    // Simulate an index-only cut at the same error using two of the
    // seven original rows, plus the unrelated stationary triangle.
    let (mut src, mut packet) = template();
    let n = src.points.len();
    let mut faces = Vec::new();
    topology::triangles(0, 3, 2, &mut faces);
    let ids = [0, 4, 5, 6, 16, 17, 18, 22];
    let mut indices = vec![2, 1, 0];
    indices.extend(
        faces
            .as_flattened()
            .iter()
            .map(|&v| n as u32 - 1 - ids[v as usize]),
    );
    packet.levels.push(PoseLevel {
        error,
        indices: indices.clone(),
    });
    append(&mut src, std::slice::from_mut(&mut packet));
    assert_eq!(packet.levels.len(), 1);
    assert_eq!(packet.levels[0].indices, indices);
    assert_eq!(src.points.len(), n);
    assert_eq!(packet.surface.map.len(), n);
}

#[test]
fn motion_error_is_local_even_when_packets_share_a_rig() {
    let mut source = sample(&[(3, 8)]);
    let n = source.points.len() as u32;
    let plain = [n - 1, n - 2, n - 3];
    let branch = Motion::measure(&source, &plain);
    let all = Motion::measure(&source, &source.surfaces[0].map);
    assert_eq!(branch.extra, 0.);
    assert!(all.extra > 0.);
    source.points[9].arm = [0., 3., 0.];
    source.points[8].position[2] = 20.;
    let fresh = Motion::measure(&source, &plain);
    assert_eq!(fresh.stretch, branch.stretch);
    assert_eq!(fresh.extra, branch.extra);
    assert!(Motion::measure(&source, &source.surfaces[0].map).stretch > all.stretch);
    let residual = 0.016;
    let budget = all.extra + residual;
    assert_eq!(all.span(0.01, residual), 0.);
    assert!(branch.span(budget, residual) > all.span(budget, residual));
    let span = all.span(budget + 0.25, residual);
    assert!(span > 0.);
    assert!(
        f64::from(span) * f64::from(all.stretch) + f64::from(all.extra) + f64::from(residual)
            <= f64::from(budget + 0.25)
    );
}

#[test]
fn folded_strips_keep_animated_endpoints_and_restore_exact_normals()
-> Result<(), Box<dyn std::error::Error>> {
    use crate::{Binding, evaluate, lod::Model};
    use glam::Mat4;
    use tileink::{
        NativeBackend, NativeContext, NativeContextOptions,
        scene3d::{View, deform::PoseView, pbr::Attributes},
    };
    let backend = if cfg!(feature = "dx12") {
        NativeBackend::Dx12
    } else {
        NativeBackend::Vulkan
    };
    let ctx = NativeContext::new(backend, &NativeContextOptions::default())?;
    let src = sample(&[(3, 7)]);
    let n = src.points.len();
    let view = |px| PoseView::new(View::default(), [1920, 1080], px);
    let near = Mat4::from_translation(Vec3::NEG_Z * 5.);
    let far = Mat4::from_translation(Vec3::NEG_Z * 32.);
    let maximum = src.maximum;
    let mut model = Model::new(&ctx, vec![src])?;
    for cycles in [0.05, 0.38] {
        let mut read = |pixels, place| -> Result<Vec<Vertex>, Box<dyn std::error::Error>> {
            let rig = &model.prepare(&[view(pixels)?], &[place])?[0];
            let packet = &rig.packets[0];
            evaluate(&[Binding {
                rig: &rig.rig,
                wind: Wind { cycles, ..maximum },
                outputs: &[&packet.stream],
            }])?
            .wait()?;
            let m = packet.source_vertices().len();
            let mut out = vec![
                Vertex {
                    position: [0.; 3],
                    normal: [0.; 3],
                    uv: [0.; 2]
                };
                m
            ];
            packet
                .stream
                .snapshot(&mut out, &mut vec![Attributes::default(); m])?;
            assert!(out.iter().all(|v|Vec3::from(v.position).is_finite() && Vec3::from(v.normal).is_finite()));
            Ok(out)
        };
        let preview = read(1., near)?;
        assert_eq!(preview.len(), n + 11);
        // The original vertex map is reversed; the last three input
        // points belong to the independent stationary triangle.
        assert_eq!(preview[n - 1].position, preview[n].position);
        assert_eq!(preview[3].position, preview[n + 10].position);
        let exact = read(0., near)?;
        assert_eq!(exact.len(), n);
        assert_eq!(
            bytemuck::cast_slice::<_, u8>(&exact),
            bytemuck::cast_slice::<_, u8>(&preview[..n])
        );
        let restored = read(1., near)?;
        assert_eq!(
            bytemuck::cast_slice::<_, u8>(&preview),
            bytemuck::cast_slice::<_, u8>(&restored)
        );
        model.evict();
        let distant = &model.prepare(&[view(1.)?], &[far])?[0].packets[0];
        assert!(distant.minimum_error() > 0. && distant.source_vertices().len() < preview.len());
        model.evict();
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn layered_respects_packet_eligibility_and_motion_domains() {
    use super::super::Prepared;
    let build = |weights| Prepared::layered(sample(&[(3, 12), (2, 8)]), weights);
    assert!(build(vec![]).is_err());
    assert!(build(vec![Some(f32::NAN)]).is_err());
    assert!(build(vec![Some(1.1)]).is_err());
    let (untouched, _) = build(vec![None]).unwrap();
    assert_eq!(untouched.surfaces[0].level_count(), 1);
    let (model, _) = build(vec![Some(0.3)]).unwrap();
    let mesh = &model.surfaces[0];
    assert!(mesh.level_count() > 1);
    assert_eq!(mesh.triangle_count(0.), model.faces.len());
    assert!(mesh.triangle_count(100.) < model.faces.len());

    let mut rig = sample(&[(3, 12)]);
    rig.points[4].axis = [1., 0., 0.];
    let (model, _) = Prepared::layered(rig, vec![Some(0.3)]).unwrap();
    assert_eq!(model.surfaces[0].level_count(), 1);
    let mut bad = sample(&[(3, 12)]);
    bad.surfaces[0].indices[0] = u32::MAX;
    assert!(Prepared::layered(bad, vec![Some(0.1)]).is_err());
}

#[test]
fn layered_wind_reuses_real_vertices_and_restores_film() -> Result<(), Box<dyn std::error::Error>> {
    use crate::{Binding, evaluate, lod::Model};
    use glam::Mat4;
    use tileink::{
        NativeBackend, NativeContext, NativeContextOptions,
        scene3d::{View, deform::PoseView, pbr::Attributes},
    };
    let backend = if cfg!(feature = "dx12") {
        NativeBackend::Dx12
    } else {
        NativeBackend::Vulkan
    };
    let ctx = NativeContext::new(backend, &NativeContextOptions::default())?;
    let src = sample(&[(3, 12), (3, 10), (2, 10)]);
    let wind = src.maximum;
    let n = src.points.len();
    let mut model = Model::layered(&ctx, vec![(src, vec![Some(0.4)])])?;
    let placement = Mat4::from_translation(Vec3::NEG_Z * 100.);
    for cycles in [0.07, 0.53] {
        let mut read = |px| -> Result<_, Box<dyn std::error::Error>> {
            let rig = &model.prepare(
                &[PoseView::new(View::default(), [128, 128], px)?],
                &[placement],
            )?[0];
            let packet = &rig.packets[0];
            evaluate(&[Binding {
                rig: &rig.rig,
                wind: Wind { cycles, ..wind },
                outputs: &[&packet.stream],
            }])?
            .wait()?;
            let ids = packet.source_vertices().to_vec();
            let mut out = vec![
                Vertex {
                    position: [0.; 3],
                    normal: [0.; 3],
                    uv: [0.; 2]
                };
                ids.len()
            ];
            packet
                .stream
                .snapshot(&mut out, &mut vec![Attributes::default(); ids.len()])?;
            Ok((ids, out))
        };
        let (ids, coarse) = read(1.)?;
        assert!(ids.len() < n);
        let (all, full) = read(0.)?;
        assert_eq!(all.len(), n);
        for (&i, vertex) in ids.iter().zip(coarse) {
            let source = &full[i as usize];
            assert_eq!(vertex.position, source.position);
            assert_eq!(vertex.normal, source.normal);
            assert_eq!(vertex.uv, source.uv);
        }
        model.evict();
    }
    ctx.check_validation()?;
    Ok(())
}

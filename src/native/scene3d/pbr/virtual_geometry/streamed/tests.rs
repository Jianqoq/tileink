use super::super::tests::grid;
use super::*;

#[test]
fn exact_buffers_are_leased_and_root_budget_is_independent() -> Recording<()> {
    let ctx = crate::scene3d::lifetime_tests::context()?;
    let (v, i) = grid(96);
    let mesh = Mesh::streamed(&ctx, &v, &i, &vec![Attributes::default(); v.len()], 0)?;
    let s = mesh.stream().unwrap();
    assert!(s.store.levels.len() > 1);
    assert!(s.exact.live.borrow().upgrade().is_none());
    let first = mesh.exact()?;
    assert!(Rc::ptr_eq(&first, &mesh.exact()?));
    drop(first);
    assert!(s.exact.live.borrow().upgrade().is_none());
    assert!(Mesh::streamed(&ctx, &v, &[0, 1, 99999], &[], 0).is_err());
    Ok(())
}

#[test]
fn streamed_visibility_handles_subpixel_geometry_shared_pages_and_mirrors() -> Recording<()> {
    use crate::scene3d::{Lighting, LodChain, Mat4, Msaa, Renderer3D, Vec3, View, pbr};
    let ctx = crate::scene3d::lifetime_tests::context()?;
    let mut renderer = Renderer3D::new(&ctx);
    let env = ctx.create_texture(1, 1)?;
    env.upload_rgba8(vec![255; 4])?.wait()?;
    let dst = ctx.create_texture(95, 95)?;
    let (atlas, receipt) = pbr::Atlas::upload(&ctx, [])?;
    receipt.wait()?;
    let (v, i) = grid(96);
    let a = vec![Attributes::default(); v.len()];
    let mesh = Mesh::streamed(&ctx, &v, &i, &a, 16 << 20)?;
    let stream = mesh.stream().unwrap();
    let chain = LodChain::new(&mesh);
    let instances = [
        pbr::Instance {
            motion_id: 1,
            geometry: &chain,
            model: Mat4::IDENTITY,
            material: 0,
        },
        pbr::Instance {
            motion_id: 2,
            geometry: &chain,
            model: Mat4::from_translation(Vec3::Z * 0.4)
                * Mat4::from_scale(Vec3::new(-0.5, 0.5, 1.)),
            material: 1,
        },
    ];
    let material = |color| pbr::Material {
        color,
        workflow: pbr::Workflow::Unlit,
        ..Default::default()
    };
    let mut scene = pbr::Scene {
        atlas: &atlas,
        materials: &[material([1., 0., 0., 1.]), material([0., 1., 0., 1.])],
        instances: &instances,
        msaa: Msaa::Off,
        max_error_pixels: 1e-9,
        contact_radius: 0.,
        max_transparent_layers: 1,
    };
    // Serial renderers retire every receipt before starting the next
    // frame. Reuse the exact upload while requested, then release it on
    // the first streamed-only frame (checked inside the loop below).
    let regular = pbr::Scene {
        max_error_pixels: 0.,
        ..scene
    };
    let mut render_exact = || -> Recording<_> {
        regular
            .render(
                &mut renderer,
                &dst,
                [95; 2],
                View::default(),
                Lighting::new(&env),
            )?
            .wait()?;
        Ok(stream.exact.live.borrow().clone())
    };
    let previous = render_exact()?;
    assert!(previous.upgrade().is_some());
    assert!(previous.ptr_eq(&render_exact()?));
    let mut pages = 0;
    let mut frames = Vec::new();
    for _ in 0..stream.store.levels.len() + 2 {
        let frame = scene.render(
            &mut renderer,
            &dst,
            [95, 95],
            View::default(),
            Lighting::new(&env),
        )?;
        let labels = frame
            .submissions
            .iter()
            .filter_map(|s| s.pass_info().map(|x| x.0))
            .collect::<Vec<_>>();
        assert!(!labels.contains(&"Geometry visibility"));
        assert_eq!(
            labels
                .iter()
                .filter(|s| s.starts_with("Visibility + "))
                .count(),
            1
        );
        let stats = frame.wait()?;
        assert_eq!(stats.streamed_instances, 2);
        assert_eq!(
            stats.page_feedback,
            if stats.virtual_pages == stream.store.demands.len() {
                0
            } else {
                stream.store.demands.len()
            }
        );
        assert!(stats.virtual_pages >= pages);
        pages = stats.virtual_pages;
        assert!(stream.exact.live.borrow().upgrade().is_none());
        let pixels = dst.readback()?.readback()?.pixels;
        frames.push(pixels);
    }
    assert_eq!(pages, stream.store.demands.len());
    let fixed = renderer.pbr.as_ref().unwrap().program;
    // Adding a single program must switch the whole mixed table. Its mirror
    // overrides green with blue while the rigid red instance stays unchanged.
    let custom = pbr::graph::Graph {
        nodes: vec![pbr::graph::Node {
            op: pbr::graph::Op::Constant,
            inputs: Vec::new(),
            value: [0., 0., 1.],
        }],
        outputs: [Some(0), None, None, None],
    };
    let override_materials = [
        material([1., 0., 0., 1.]),
        pbr::Material {
            shader: Some(custom.into()),
            ..material([0., 1., 0., 1.])
        },
    ];
    let original = scene.materials;
    scene.materials = &override_materials;
    scene
        .render(
            &mut renderer,
            &dst,
            [95, 95],
            View::default(),
            Lighting::new(&env),
        )?
        .wait()?;
    let graph = renderer.pbr.as_ref().unwrap().program;
    let pixels = dst.readback()?.readback()?.pixels;
    let reference = frames.last().unwrap();
    assert_eq!(pixels[47 * 95 + 25], reference[47 * 95 + 25]);
    assert_eq!(pixels[47 * 95 + 47].to_le_bytes(), [0, 0, 255, 255]);
    assert!(
        fixed != graph,
        "a fixed visibility pass still runs the graph interpreter"
    );
    scene.materials = original;
    scene.max_error_pixels = 0.;
    let stats = scene
        .render(
            &mut renderer,
            &dst,
            [95, 95],
            View::default(),
            Lighting::new(&env),
        )?
        .wait()?;
    assert_eq!(stats.streamed_instances, 0);
    let exact = dst.readback()?.readback()?.pixels;
    assert_ne!(exact[47 * 95 + 47], exact[47 * 95 + 25]);
    assert_ne!(exact[47 * 95 + 25], exact[0]);
    for (id, pixels) in frames.iter().enumerate() {
        let mismatches = exact
            .iter()
            .zip(pixels)
            .enumerate()
            .filter(|(_, (a, b))| a != b)
            .map(|(p, _)| (p % 95, p / 95, pixels[p], exact[p]))
            .collect::<Vec<_>>();
        assert!(
            mismatches.is_empty(),
            "frame {id} differs at {} pixels, first {:?}",
            mismatches.len(),
            mismatches.first()
        );
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn packed_requests_span_word_and_mesh_boundaries_and_ignore_late_results() {
    let first: Rc<[Demand]> = std::iter::repeat_with(Demand::default).take(33).collect();
    let second: Rc<[Demand]> = std::iter::repeat_with(Demand::default).take(3).collect();
    let result = |tick| Feedback::Packed {
        output: 1,
        tick,
        meshes: vec![Rc::clone(&first), Rc::clone(&second)],
    };
    result(9).apply(&[Vec::new(), vec![1, 0, 0, 128, 11, 0, 0, 0]]);
    result(4).apply(&[Vec::new(), vec![0; 8]]);
    for (id, demand) in first.iter().chain(second.iter()).enumerate() {
        assert_eq!(
            demand.visible.get(),
            if matches!(id, 0 | 31 | 32 | 33 | 35) {
                9
            } else {
                0
            }
        );
    }
}

#[test]
fn mixed_page_receipt_updates_both_mesh_kinds() -> Recording<()> {
    use crate::scene3d::{Lighting, LodChain, Mat4, Msaa, Renderer3D, Vec3, View, pbr};
    let ctx = crate::scene3d::lifetime_tests::context()?;
    let mut renderer = Renderer3D::new(&ctx);
    let env = ctx.create_texture(1, 1)?;
    env.upload_rgba8(vec![255; 4])?.wait()?;
    let dst = ctx.create_texture(128, 128)?;
    let (atlas, receipt) = pbr::Atlas::upload(&ctx, [])?;
    receipt.wait()?;
    // Two levels expose a terminal indexed probe on the first frame,
    // before an asynchronous intermediate page would have to arrive.
    let (v, i) = grid(9);
    let a = vec![Attributes::default(); v.len()];
    let stream = Mesh::streamed(&ctx, &v, &i, &a, 16 << 20)?;
    assert_eq!(stream.stream().unwrap().store.levels.len(), 2);
    let s = stream.stream().unwrap();
    assert!(s.prefer_indexed(stream.bounds, Mat4::IDENTITY, [1024; 2]));
    assert!(!s.prefer_indexed(stream.bounds, Mat4::IDENTITY, [64; 2]));
    let indexed = Mesh::virtualized(&ctx, &v, &i, &a)?;
    let left = LodChain::new(&stream);
    let right = LodChain::new(&indexed);
    let instances =
        [(&left, -0.5, 1), (&right, 0.5, 2)].map(|(geometry, x, motion_id)| pbr::Instance {
            motion_id,
            geometry,
            model: Mat4::from_translation(Vec3::X * x) * Mat4::from_scale(Vec3::splat(0.45)),
            material: 0,
        });
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &[pbr::Material {
            workflow: pbr::Workflow::Unlit,
            ..Default::default()
        }],
        instances: &instances,
        msaa: Msaa::Off,
        max_error_pixels: 1e-9,
        contact_radius: 0.,
        max_transparent_layers: 1,
    };
    let frame = scene.render(
        &mut renderer,
        &dst,
        [128; 2],
        View::default(),
        Lighting::new(&env),
    )?;
    assert_eq!(frame.submissions.len(), 1);
    frame.wait()?;
    assert!(
        stream
            .stream()
            .unwrap()
            .store
            .demands
            .iter()
            .any(|d| d.visible.get() > 0)
    );
    assert!(
        indexed
            .pages
            .as_ref()
            .unwrap()
            .demands
            .iter()
            .any(|d| d.answered.get() > 0)
    );
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn abandoned_first_upload_retries_every_root_before_reusing_atlas() -> Recording<()> {
    let ctx = crate::scene3d::lifetime_tests::context()?;
    let (v, i) = grid(64);
    let mesh = Mesh::streamed(&ctx, &v, &i, &vec![Attributes::default(); v.len()], 0)?;
    let stream = mesh.stream().unwrap();
    ctx.geometry_pool.prepare(&ctx, [stream])?;
    let programs = Programs::default();
    let record = || -> Recording<_> {
        let mut batch = ComputeBatch::new();
        let mut stats = SceneStats::default();
        let (image, _) =
            stream
                .store
                .upload(&programs, &mut batch, &*stream.atlas()?, &mut stats)?;
        batch.readback(image)?;
        Ok((batch, stats.page_upload_bytes))
    };
    let (abandoned, bytes) = record()?;
    assert!(bytes > 0);
    drop(abandoned);
    let (retry, resent) = record()?;
    assert_eq!(resent, bytes);
    let pixels = ctx.submit_compute(&retry)?.readback()?;
    assert!(pixels[0].iter().any(|b| *b != 0));
    let (cached, sent) = record()?;
    assert_eq!(sent, 0);
    assert_eq!(ctx.submit_compute(&cached)?.readback()?, pixels);
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn debug_views_count_fragments_once_and_release_the_counter() -> Recording<()> {
    use crate::scene3d::{DebugView, Lighting, LodChain, Mat4, Msaa, Renderer3D, View, pbr};
    let ctx = crate::scene3d::lifetime_tests::context()?;
    let env = ctx.create_texture(1, 1)?;
    env.upload_rgba8(vec![255; 4])?.wait()?;
    let dst = ctx.create_texture(65, 65)?;
    let (atlas, work) = pbr::Atlas::upload(&ctx, [])?;
    work.wait()?;
    let (v, i) = grid(96);
    ctx.set_geometry_page_budget(0);
    let mesh = Mesh::streamed(
        &ctx,
        &v,
        &i,
        &vec![Attributes::default(); v.len()],
        16 << 20,
    )?;
    let geo = LodChain::new(&mesh);
    let instances = (1..=66)
        .map(|motion_id| pbr::Instance {
            geometry: &geo,
            motion_id,
            model: Mat4::IDENTITY,
            material: 0,
        })
        .collect::<Vec<_>>();
    let materials = [pbr::Material {
        double_sided: true,
        ..Default::default()
    }];
    let mut renderer = Renderer3D::new(&ctx);
    let mut render = |view, n| -> Recording<_> {
        renderer.set_debug_view(view);
        let scene = pbr::Scene {
            atlas: &atlas,
            instances: &instances[..n],
            materials: &materials,
            msaa: Msaa::Off,
            max_error_pixels: 1e-9,
            contact_radius: 0.,
            max_transparent_layers: 1,
        };
        let stats = scene
            .render(
                &mut renderer,
                &dst,
                [65; 2],
                View::default(),
                Lighting::new(&env),
            )?
            .wait()?;
        assert_eq!(stats.streamed_batches, 1, "{n} shared instances must batch");
        let pixels = dst.readback()?.readback()?.pixels;
        Ok((
            pixels[32 * 65 + 32].to_le_bytes(),
            stats.surface_bytes,
            pixels,
        ))
    };
    let (cold, bytes, _) = render(DebugView::Overdraw, 1)?;
    let (hot, _, _) = render(DebugView::Overdraw, 66)?;
    assert!(cold[2] > cold[0] && hot[0] > hot[2]);
    let (root, smaller, _) = render(DebugView::Residency, 1)?;
    assert!(root[0] > 245 && root[1] > 120 && root[2] < 50);
    assert_eq!(bytes - smaller, 65 * 65 * 4);
    // A pinned root alone can simplify a plane into one cluster. Read
    // back the finest cut, after every child demand has had time to retire.
    ctx.set_geometry_page_budget(16 << 20);
    for _ in 0..mesh.stream().unwrap().store.levels.len() + 2 {
        render(DebugView::Meshlets, 1)?;
    }
    let (_, _, clusters) = render(DebugView::Meshlets, 1)?;
    assert!(
        clusters
            .into_iter()
            .collect::<std::collections::HashSet<_>>()
            .len()
            > 4
    );
    let (fine, _, _) = render(DebugView::GeometryLod, 1)?;
    assert!(fine[2] > fine[0]);
    let (work, _, _) = render(DebugView::MaterialCost, 1)?;
    assert_ne!(work, fine);
    assert_eq!(render(DebugView::Overdraw, 1)?.0, cold);
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn disk_stream_keeps_roots_and_matches_resident_pixels_after_refinement() -> Recording<()> {
    use crate::scene3d::{Lighting, LodChain, Mat4, Msaa, Renderer3D, View, pbr};
    let ctx = crate::scene3d::lifetime_tests::context()?;
    let env = ctx.create_texture(1, 1)?;
    env.upload_rgba8(vec![170, 200, 135, 255])?.wait()?;
    let dst = ctx.create_texture(96, 96)?;
    let (atlas, ticket) = pbr::Atlas::upload(&ctx, [])?;
    ticket.wait()?;
    let (v, i) = grid(96);
    let a = vec![Attributes::default(); v.len()];
    let dir = tempfile::tempdir()?;
    assert!(Mesh::streamed_on_disk(&ctx, &v, &i, &a, 1, dir.path().join("missing")).is_err());
    let disk = Mesh::streamed_on_disk(&ctx, &v, &i, &a, 16 << 20, dir.path())?;
    let memory = Mesh::streamed(&ctx, &v, &i, &a, 16 << 20)?;
    assert!(Rc::ptr_eq(&disk.exact()?, &disk.exact()?));
    let render = |mesh: &Mesh| -> Recording<_> {
        let mut renderer = Renderer3D::new(&ctx);
        let chain = LodChain::new(mesh);
        let scene = pbr::Scene {
            atlas: &atlas,
            materials: &[pbr::Material::default()],
            instances: &[pbr::Instance {
                motion_id: 1,
                geometry: &chain,
                model: Mat4::IDENTITY,
                material: 0,
            }],
            msaa: Msaa::Off,
            max_error_pixels: 1e-9,
            contact_radius: 0.,
            max_transparent_layers: 1,
        };
        let count = mesh.stream().unwrap().store.demands.len();
        let start = std::time::Instant::now();
        loop {
            let stats = scene
                .render(
                    &mut renderer,
                    &dst,
                    [96; 2],
                    View::default(),
                    Lighting::new(&env),
                )?
                .wait()?;
            assert!(stats.virtual_pages > 0);
            if stats.virtual_pages == count {
                break;
            }
            assert!(start.elapsed().as_secs() < 20, "disk refinement stalled");
        }
        Ok(dst.readback()?.readback()?.pixels)
    };
    assert_eq!(render(&disk)?, render(&memory)?);
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn physical_slot_dispatch_matches_full_cluster_scan_at_root_cut() -> Recording<()> {
    use crate::scene3d::{Lighting, LodChain, Mat4, Msaa, Renderer3D, View, pbr};
    let ctx = crate::scene3d::lifetime_tests::context()?;
    let env = ctx.create_texture(1, 1)?;
    env.upload_rgba8(vec![170, 200, 135, 255])?.wait()?;
    let dst = ctx.create_texture(96, 96)?;
    let (atlas, ticket) = pbr::Atlas::upload(&ctx, [])?;
    ticket.wait()?;
    let (v, i) = grid(224);
    let a = vec![Attributes::default(); v.len()];
    let mut captures = vec![];
    for cap in [0, 128 << 20] {
        let mesh = Mesh::streamed(&ctx, &v, &i, &a, cap)?;
        let chain = LodChain::new(&mesh);
        let scene = pbr::Scene {
            atlas: &atlas,
            materials: &[pbr::Material::default()],
            instances: &[pbr::Instance {
                motion_id: 1,
                geometry: &chain,
                model: Mat4::IDENTITY,
                material: 0,
            }],
            msaa: Msaa::Off,
            max_error_pixels: 1.,
            contact_radius: 0.,
            max_transparent_layers: 1,
        };
        assert_eq!(
            mesh.stream().unwrap().store.resident_groups().is_some(),
            cap == 0
        );
        scene
            .render(
                &mut Renderer3D::new(&ctx),
                &dst,
                [96; 2],
                View::default(),
                Lighting::new(&env),
            )?
            .wait()?;
        let pixels = dst.readback()?.readback()?.pixels;
        assert_ne!(pixels[0], pixels[48 * 96 + 48]);
        captures.push(pixels);
    }
    assert_eq!(captures[0], captures[1]);
    ctx.check_validation()?;
    Ok(())
}

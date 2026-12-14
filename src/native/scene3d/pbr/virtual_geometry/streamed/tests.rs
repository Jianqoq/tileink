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

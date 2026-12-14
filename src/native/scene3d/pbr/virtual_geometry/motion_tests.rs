use super::{Attributes, Mesh, tests::grid};
use crate::scene3d::{
    Lighting, LodChain, Mat4, Msaa, Renderer3D, View,
    deform::{Deformer, MorphDelta, Pose},
    pbr,
};

#[test]
fn indexed_deformation_matches_camera_cut_at_intersections()
-> Result<(), Box<dyn std::error::Error>> {
    let ctx = crate::scene3d::lifetime_tests::context()?;
    let mut renderer = Renderer3D::new(&ctx);
    renderer.set_effects(pbr::Effects {
        shutter: 1.,
        ..Default::default()
    })?;
    let env = ctx.create_texture(1, 1)?;
    env.upload_rgba8(vec![255; 4])?.wait()?;
    let size = [96; 2];
    let dst = ctx.create_texture(size[0], size[1])?;
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;

    // A shallow corrugated rigid sheet cuts through the moving plane. Its
    // simplified intersections differ from the original high-frequency surface.
    let (mut v, i) = grid(32);
    for vert in &mut v {
        let [x, y, _] = vert.position;
        vert.position[2] = (31. * x + 14. * y).sin() * 0.014;
    }
    let sheet =
        Mesh::virtualized_with_budget(&ctx, &v, &i, &vec![Attributes::default(); v.len()], 0)?;
    let fixed = LodChain::new(&sheet);
    let (v, i) = grid(1);
    let attrs = [Attributes::default(); 4];
    let quad = Mesh::with_attributes(&ctx, &v, &i, &attrs)?;
    let (deformer, upload) = Deformer::upload(
        &ctx,
        &v,
        &attrs,
        &[],
        &[MorphDelta {
            position: [0.1, 0., 0.],
            ..Default::default()
        }; 4],
    )?;
    upload.wait()?;
    let old = deformer.stream()?;
    let now = deformer.stream()?;
    for (stream, weight) in [(&old, 1.), (&now, 0.)] {
        deformer
            .evaluate(
                &Pose {
                    weights: vec![weight],
                    ..Default::default()
                },
                stream,
            )?
            .wait()?;
    }
    let moving = LodChain::new(&quad).with_stream(&now, Some(&old))?;
    let instances = [(&fixed, 1), (&moving, 2)].map(|(geometry, motion_id)| pbr::Instance {
        geometry,
        motion_id,
        material: 0,
        model: Mat4::IDENTITY,
    });
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &[pbr::Material {
            workflow: pbr::Workflow::Unlit,
            ..Default::default()
        }],
        instances: &instances,
        msaa: Msaa::Off,
        max_error_pixels: 100.,
        contact_radius: 0.,
        max_transparent_layers: 1,
    };
    let stats = scene
        .render(
            &mut renderer,
            &dst,
            size,
            View::default(),
            Lighting::new(&env),
        )?
        .wait()?;
    assert!(stats.virtual_pages > 0);
    let targets = renderer.pbr.as_ref().unwrap();
    let ids = targets
        .effects
        .as_ref()
        .unwrap()
        .objects
        .as_ref()
        .unwrap()
        .readback()?
        .readback()?
        .pixels;
    let mut batch = crate::native::runtime::compute::ComputeBatch::new();
    let warp = batch.import_texture(&targets.warp.as_ref().unwrap().1)?;
    batch.readback(warp)?;
    let data = ctx.submit_compute(&batch)?.readback()?;
    let mut totals = [0; 3];
    let mut wrong = 0;
    let (motion, trailing) = data[0].as_chunks::<8>();
    assert!(trailing.is_empty());
    assert_eq!(ids.len(), motion.len());
    for (id, motion) in ids.iter().zip(motion) {
        let slot = (id & 255) as usize;
        totals[slot] += 1;
        let moved = u16::from_le_bytes([motion[0], motion[1]]) & 0x7fff != 0;
        wrong += usize::from(moved != (slot == 2));
    }
    assert!(totals[1] > 0 && totals[2] > 0);
    assert_eq!(
        wrong, 0,
        "object ID and deformation came from different surfaces"
    );
    ctx.check_validation()?;
    Ok(())
}

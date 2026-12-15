//! Reproject a high contrast interior. Sky is valid only at a silhouette,
//! and an old depth on another surface cannot contribute to a moving edge.
use super::*;

#[test]
fn temporal_rejects_uncovered_and_occluded_interior_history()
-> Result<(), Box<dyn std::error::Error>> {
    let ctx = crate::scene3d::lifetime_tests::context()?;
    let size = [5, 5];
    let kernel = pipeline::build(size, AntiAliasing::Taa)?;
    let cfg = Params {
        jitter: [0., 0., 0., -1.],
        extent: [5, 5, 1, 8],
        stable: [0.; 4],
        water: motion::Water::default(),
    };
    let mut motion = [[0u32; 20]; 2];
    motion[1][..16].copy_from_slice(&Mat4::IDENTITY.to_cols_array().map(f32::to_bits));
    motion[1][16] = 1;
    // A single draw can contain both walls. At a depth step the
    // unjittered fallback should not depend on splitting the draw into IDs.
    for (old_id, old_depth, step, slope) in [
        (0, 0, false, 255),
        (1, 240, false, 255),
        (1, 128, false, 128),
        (1, 240, true, 255),
        (1, 192, true, 255),
        (1, 128, false, 255),
        (1, 128, false, 0),
        (1, 128, false, 254), // alternating flat field, no current feature
        (1, 240, true, 253),  // opposing, unequal depth steps
    ] {
        let mut cfg = cfg;
        if step {
            cfg.jitter[0] = 0.375;
        }
        let mut b = NativeShaderBatch::new(&ctx);
        let mut pixels = [240u8, 240, 240, 255].repeat(25);
        pixels[12 * 4..12 * 4 + 3].fill(16);
        if slope == 254 {
            pixels.fill(16);
        }
        let color = b.texture_rgba8(size, pixels)?;
        let history = b.texture_rgba8(size, [200, 200, 200, 255].repeat(25))?;
        let ids = b.texture_rgba8(size, [1, 0, 0, 255].repeat(25))?;
        let prior = b.texture_rgba8(
            size,
            [old_id, 0, 0, if old_id == 0 { 0 } else { 255 }].repeat(25),
        )?;
        let mut depths = [0, 0, 128, 255].repeat(25);
        if step {
            for row in depths.chunks_exact_mut(20) {
                if slope == 253 {
                    row[2] = 160;
                    row[6] = 160;
                }
                row[14] = 192;
                row[18] = 192;
            }
        }
        let z = b.texture_rgba8(size, depths)?;
        let prior_z = b.texture_rgba8(size, [0, 0, old_depth, 255].repeat(25))?;
        let params = b.buffer(bytemuck::bytes_of(&cfg).to_vec())?;
        let table = b.buffer(bytemuck::cast_slice(&motion).to_vec())?;
        let out = b.overwrite_texture(&ctx.create_texture(5, 5)?)?;
        let features = b.texture_rgba8(
            size,
            if slope == 128 {
                [0u8; 100].to_vec()
            } else {
                [128, 200, slope, 192].repeat(25)
            },
        )?;
        let updated = b.overwrite_texture(&ctx.create_texture(5, 5)?)?;
        b.record(
            &kernel,
            &[
                params, color, z, history, prior_z, ids, prior, table, out, ids, features, updated,
            ],
        )?;
        b.batch.readback(out.0)?;
        b.batch.readback(updated.0)?;
        let result = b.submit()?.readback()?;
        let sample = result[0][12 * 4];
        if slope == 254 {
            assert!(
                result[1][51] < 192,
                "flat alternation must not renew a feature"
            );
            continue;
        }
        if slope == 253 {
            assert!(
                sample.abs_diff(184) <= 1,
                "two-dimensional resolve: {sample}"
            );
            continue;
        }
        // Depth rejection and an empty history must kill stale locks.
        // A layer that was present on the other side of this same-draw
        // edge is valid when the velocities agree. A third depth is not.
        if step && old_depth == 192 {
            assert!(
                sample > 140,
                "rejected the other side of a stable edge: {sample}"
            );
            continue;
        }
        if old_depth != 128 {
            assert_eq!(result[1][12 * 4 + 3], 0);
        }
        if step {
            // Pixel center is 3/8 of the way from 16 towards 240.
            assert!(sample.abs_diff(100) <= 1, "depth step resolved to {sample}");
        } else if old_depth == 128 {
            assert!(
                result[1][12 * 4 + 3] > 100,
                "high contrast line should acquire coverage"
            );
            let lock = result[1][12 * 4 + 3];
            match slope {
                128 => {
                    assert_eq!(result[1][12 * 4], 255);
                    assert_eq!(
                        result[1][6 * 4 + 3],
                        0,
                        "flat region should not acquire a lock"
                    );
                }
                255 => {
                    assert!(
                        lock > 192,
                        "an alternating thin line should accumulate confidence"
                    );
                    assert!(
                        result[1][12 * 4] < 190,
                        "coverage must follow valid history"
                    );
                }
                _ => assert!(lock < 192, "a monotonic change must decay"),
            }
            assert!(sample > 100);
        } else {
            assert_eq!(sample, 16, "old ID {old_id} depth {old_depth}");
        }
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn feature_storage_tracks_sampling_and_ids_rotate_only_on_acceptance()
-> Result<(), Box<dyn std::error::Error>> {
    let ctx = crate::scene3d::lifetime_tests::context()?;
    let mut renderer = Renderer3D::new(&ctx);
    renderer.set_anti_aliasing(AntiAliasing::Taa);
    for enabled in [true, false, true] {
        renderer.set_thin_geometry(enabled);
        let p = &mut renderer.post;
        p.begin(&ctx, [33, 17], Mat4::IDENTITY)?;
        let history = |p: &Post| {
            p.storage
                .as_ref()
                .unwrap()
                .history
                .as_ref()
                .unwrap()
                .objects
                .clone()
        };
        let ids = history(p);
        let mut depth = ctx.create_texture(33, 17)?;
        let input = depth.clone();
        let previous = p
            .storage
            .as_ref()
            .unwrap()
            .history
            .as_ref()
            .unwrap()
            .depth
            .clone();
        let h = p.storage.as_ref().unwrap().history.as_ref().unwrap();
        assert_eq!(
            h.confidence[0].size(),
            if enabled { (33, 17) } else { (1, 1) }
        );
        assert_eq!(h.frame, 0);
        p.begin(&ctx, [33, 17], Mat4::IDENTITY)?;
        assert!(std::rc::Rc::ptr_eq(&ids.state, &history(p).state));
        p.commit_private_depth(&mut depth, None);
        assert!(!std::rc::Rc::ptr_eq(&ids.state, &history(p).state));
        assert!(std::rc::Rc::ptr_eq(&depth.state, &previous.state));
        p.commit_private_depth(&mut depth, None);
        assert!(std::rc::Rc::ptr_eq(&depth.state, &input.state));
        assert!(std::rc::Rc::ptr_eq(&ids.state, &history(p).state));
    }
    Ok(())
}

#[test]
fn temporal_detail_packs_four_luminances_and_discards_old_sites()
-> Result<(), Box<dyn std::error::Error>> {
    let ctx = crate::scene3d::lifetime_tests::context()?;
    let mut r = Renderer3D::new(&ctx);
    r.set_anti_aliasing(AntiAliasing::Tsr);
    assert!(r.post.begin(&ctx, [u32::MAX, 2], Mat4::IDENTITY).is_err());
    for size in [[1, 1], [13, 15], [15, 13]] {
        r.post.begin(&ctx, size, Mat4::IDENTITY)?;
        let h = r.post.storage.as_ref().unwrap().history.as_ref().unwrap();
        let pair = &h.detail.as_ref().unwrap().sites;
        assert_eq!(pair[0].size(), (size[0], size[1]));
        assert_eq!(h.frame, 0);
        assert_eq!(r.post.attachment_bytes(AntiAliasing::Tsr, 1), Some(40));
        r.post.accepted(None);
    }
    r.set_anti_aliasing(AntiAliasing::Taa);
    r.post.begin(&ctx, [15, 13], Mat4::IDENTITY)?;
    assert!(
        r.post
            .storage
            .as_ref()
            .unwrap()
            .history
            .as_ref()
            .unwrap()
            .detail
            .is_none()
    );
    Ok(())
}

#[test]
fn settled_detail_does_not_reintegrate_jitter_or_recycle_display_sharpening()
-> Result<(), Box<dyn std::error::Error>> {
    let ctx = crate::scene3d::lifetime_tests::context()?;
    let size = [5, 5];
    let kernel = pipeline::build(size, AntiAliasing::Tsr)?;
    let mut displays = Vec::new();
    for (sample, output) in [(0u8, 5), (255, 5), (0, 9)] {
        let mut b = NativeShaderBatch::new(&ctx);
        let cfg = Params {
            jitter: [0.25, 0., 0., 0.],
            extent: [5, 5, 1, 8],
            stable: [0.; 4],
            water: motion::Water::default(),
        };
        let params = b.buffer(bytemuck::bytes_of(&cfg).to_vec())?;
        let ids = b.texture_rgba8(size, [1, 0, 0, 255].repeat(25))?;
        let color = b.texture_rgba8(size, [sample, sample, sample, 255].repeat(25))?;
        let mut prior = [80, 80, 80, 255].repeat(25);
        prior[52..55].fill(220);
        let old = b.texture_rgba8(size, prior)?;
        let table = b.buffer(vec![0; 160])?;
        let out = b.overwrite_texture(&ctx.create_texture(output, output)?)?;
        let updated = b.overwrite_texture(&ctx.create_texture(5, 5)?)?;
        let sites = b.texture_rgba8([5, 5], [90, 50, 110, 130].repeat(25))?;
        let next = b.overwrite_texture(&ctx.create_texture(5, 5)?)?;
        let base = b.overwrite_texture(&ctx.create_texture(5, 5)?)?;
        b.record(
            &kernel,
            &[
                params, color, ids, old, ids, ids, ids, table, out, ids, ids, updated, sites, next,
                base,
            ],
        )?;
        for image in [out, next, base] {
            b.batch.readback(image.0)?;
        }
        let images = b.submit()?.readback()?;
        assert_eq!(images[2][48], 80);
        assert_eq!(&images[1][48..52], &[90, 50, 110, 130]);
        if output == 5 {
            displays.push(images[0][48]);
        } else {
            assert_eq!(images[0].len(), 9 * 9 * 4);
            assert!(images[0].chunks_exact(4).all(|p| p[3] == 255));
        }
    }
    assert_eq!(displays[0], displays[1]);
    Ok(())
}

#[test]
fn half_resolution_pbr_accepts_odd_display_and_rejects_input_sized_destination()
-> Result<(), Box<dyn std::error::Error>> {
    use crate::scene3d::{Lighting, Msaa, View, pbr};
    let ctx = crate::scene3d::lifetime_tests::context()?;
    let mut renderer = Renderer3D::new(&ctx);
    renderer.set_anti_aliasing(AntiAliasing::Tsr2);
    let size = [33, 27];
    assert_eq!(renderer.render_resolution(size), [17, 14]);
    let env = ctx.create_texture(1, 1)?;
    env.upload_rgba8(vec![120, 120, 120, 255])?.wait()?;
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &[pbr::Material::default()],
        instances: &[],
        msaa: Msaa::Off,
        max_error_pixels: 1.,
        contact_radius: 0.,
        max_transparent_layers: 1,
    };
    let small = ctx.create_texture(17, 14)?;
    assert!(
        scene
            .render(
                &mut renderer,
                &small,
                size,
                View::default(),
                Lighting::new(&env)
            )
            .is_err()
    );
    let out = ctx.create_texture(33, 27)?;
    for _ in 0..2 {
        scene
            .render(
                &mut renderer,
                &out,
                size,
                View::default(),
                Lighting::new(&env),
            )?
            .wait()?;
    }
    ctx.check_validation()?;
    Ok(())
}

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
    };
    let mut motion = [[0u32; 20]; 2];
    motion[1][..16].copy_from_slice(&Mat4::IDENTITY.to_cols_array().map(f32::to_bits));
    motion[1][16] = 1;
    for (old_id, old_depth, accept) in [(0, 0, false), (1, 240, false), (1, 128, true)] {
        let mut b = NativeShaderBatch::new(&ctx);
        let mut pixels = [240u8, 240, 240, 255].repeat(25);
        pixels[12 * 4..12 * 4 + 3].fill(16);
        let color = b.texture_rgba8(size, pixels)?;
        let history = b.texture_rgba8(size, [200, 200, 200, 255].repeat(25))?;
        let ids = b.texture_rgba8(size, [1, 0, 0, 255].repeat(25))?;
        let prior = b.texture_rgba8(
            size,
            [old_id, 0, 0, if old_id == 0 { 0 } else { 255 }].repeat(25),
        )?;
        let z = b.texture_rgba8(size, [0, 0, 128, 255].repeat(25))?;
        let prior_z = b.texture_rgba8(size, [0, 0, old_depth, 255].repeat(25))?;
        let params = b.buffer(bytemuck::bytes_of(&cfg).to_vec())?;
        let table = b.buffer(bytemuck::cast_slice(&motion).to_vec())?;
        let out = b.overwrite_texture(&ctx.create_texture(5, 5)?)?;
        b.record(
            &kernel,
            &[
                params, color, z, history, prior_z, ids, prior, table, out, ids,
            ],
        )?;
        b.batch.readback(out.0)?;
        let sample = b.submit()?.readback()?[0][12 * 4];
        if accept {
            assert!(sample > 100);
        } else {
            assert_eq!(sample, 16, "old ID {old_id} depth {old_depth}");
        }
    }
    ctx.check_validation()?;
    Ok(())
}

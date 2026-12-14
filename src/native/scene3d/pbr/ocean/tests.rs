use super::*;
use crate::native::scene3d::{ComputeBatch, Vec3, lifetime_tests::context};
#[test]
fn wave_normals_and_breaking_use_both_horizontal_displacements() -> Result<(), NativeError> {
    let ctx = context()?;
    let mut field = Field::new(&ctx)?;
    let ocean = Ocean {
        time: 2.15,
        direction: 1.4,
        ..Ocean::default()
    };
    field.update(&ctx, ocean)?.unwrap().wait()?;
    assert!(field.update(&ctx, ocean)?.is_none());
    let mut read = ComputeBatch::new();
    for t in [&field.displacement, &field.surface] {
        let id = read.import_texture(t).map_err(NativeError::Recording)?;
        read.readback(id).map_err(NativeError::Recording)?;
    }
    let data = ctx.submit_compute(&read)?.readback()?;
    for (band, period) in [256., 32., 4.].into_iter().enumerate() {
        let pixel = |map: usize, x: usize, z: usize| {
            let offset = (65536 * band + 256 * (z % 256) + x % 256) * 16;
            bytemuck::pod_read_unaligned::<[f32; 4]>(&data[map][offset..offset + 16])
        };
        let disp = |x, z| {
            let [h, imaginary, dx, dz] = pixel(0, x, z);
            assert!(imaginary.abs() < 1e-5);
            Vec3::new(dx, h, dz)
        };
        for (x, z) in [(0, 0), (255, 255), (74, 99), (63, 16), (128, 48)] {
            let dx = Vec3::X + (disp(x + 1, z) - disp(x + 255, z)) * (128. / period);
            let dz = Vec3::Z + (disp(x, z + 1) - disp(x, z + 255)) * (128. / period);
            let n = dz.cross(dx);
            let [_, sx, sz, j] = pixel(1, x, z);
            assert!(
                (j - n.y).abs() < 1e-5,
                "band {band}, ({x},{z}): {j} vs {}",
                n.y
            );
            assert!((sx + n.x / n.y.max(0.2)).abs() < 1e-5);
            assert!((sz + n.z / n.y.max(0.2)).abs() < 1e-5);
        }
    }
    ctx.check_validation()
}

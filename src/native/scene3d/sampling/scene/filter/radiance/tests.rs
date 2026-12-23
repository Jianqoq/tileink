use super::super::{FilterStage, RayFilter, RayModel, pipeline};
use super::{F, Result};
use crate::native::runtime::compute::ComputeBatch;
use crate::scene3d::sampling::SamplingDevice;
use crate::{NativeBackend, NativeContext, NativeContextOptions, NativeError, NativeShaderBatch};

// Drive the real GPU resolve with known samples and a controlled SDK estimate.
// No neural network or model version is needed to reproduce the brightness loss.
#[test]
fn rr_resolve_recovers_broad_bias_without_reintroducing_outliers() -> Result<()> {
    let api = if cfg!(feature = "dx12") {
        NativeBackend::Dx12
    } else {
        NativeBackend::Vulkan
    };
    let ctx = NativeContext::new(api, &NativeContextOptions::default())?;
    let device = SamplingDevice::new(&ctx);
    let size = [191, 159];
    let len = (size[0] * size[1]) as usize;
    let center = len / 2;
    let raw = [9., 10., 11., 0.5];
    let combined = device.upload(size, &vec![raw; len])?;
    let compose = pipeline(
        RayFilter::RayReconstruction(RayModel::F),
        size,
        FilterStage::Compose,
    )?;
    // Half-float radiance. Alternating 0 and 0.5 gives a mean of 0.25.
    const QUARTER: u16 = 0x3400;
    const HALF: u16 = 0x3800;
    let mut guide = vec![[0u16; 4]; len];
    guide[0][3] = 0x3c00; // Exact coverage bypass.
    for (level, expected) in [(0x3000, 0.125), (HALF, 0.5), (QUARTER, 0.25), (0, 0.)] {
        let estimate = vec![[level; 4]; len];
        let mut samples: Vec<_> = (0..len)
            .map(|i| [if i % 2 == 0 { HALF } else { 0 }; 4])
            .collect();
        if level == QUARTER {
            samples.fill([QUARTER; 4]);
            samples[center] = [0x7bff; 4]; // An isolated HDR firefly.
        }
        samples[0] = [0x7bff; 4];
        let mut upload = ComputeBatch::new();
        let mut plane = |pixels: &[[u16; 4]]| {
            let t = ctx.create_texture_format(size, 1, false, F::Rgba16Float)?;
            upload
                .add_upload(&t, bytemuck::cast_slice(pixels).to_vec())
                .map_err(NativeError::Recording)?;
            Ok::<_, NativeError>(t)
        };
        // Exercise both a diffuse receiver and a purely reflective one.
        let reflectance = [QUARTER, QUARTER, QUARTER, 0];
        let specular = plane(&vec![if level == HALF { reflectance } else { [0; 4] }; len])?;
        guide[1..].fill(if level == HALF { [0; 4] } else { reflectance });
        let mask = plane(&guide)?;
        let estimate = plane(&estimate)?;
        let samples = plane(&samples)?;
        ctx.submit_compute(&upload)?.wait()?;
        let mut b = NativeShaderBatch::new(&ctx);
        let src = b.import_texture(&combined)?;
        let dest =
            b.overwrite_texture(&ctx.create_texture_format(size, 1, false, F::Rgba32Float)?)?;
        let args = [
            src,
            src,
            b.import_texture(&mask)?,
            b.import_texture(&estimate)?,
            dest,
            b.import_texture(&samples)?,
            b.import_texture(&specular)?,
        ];
        b.record(&compose, &args)?;
        b.batch.readback(dest.0).map_err(NativeError::Recording)?;
        let data = b.submit()?.readback()?;
        assert_eq!(data[0].len(), len * 16);
        for (i, pixel) in data[0].chunks_exact(16).enumerate() {
            let rgba: [f32; 4] = bytemuck::pod_read_unaligned(pixel);
            assert_eq!(rgba[3], raw[3]);
            if i == 0 {
                assert_eq!(rgba, raw);
            } else if level == QUARTER || level == 0 {
                assert_eq!(rgba[..3], [expected; 3]);
            } else {
                assert!(
                    rgba[..3]
                        .iter()
                        .all(|v| v.is_finite() && (*v - 0.25).abs() <= (expected - 0.25_f32).abs())
                );
                if i == center {
                    assert!((rgba[0] - 0.25).abs() < 0.001, "{rgba:?}");
                }
            }
        }
    }
    ctx.check_validation()?;
    Ok(())
}

use super::*;
use crate::scene3d::sampling::SamplingDevice;

#[test]
fn ray_meter_rejects_invalid_profiles() {
    let p = RayMetering::default();
    assert!(p.validate().is_ok());
    for percentiles in [[0., 0.], [0.95, 0.9], [-0.1, 0.8], [0., f32::NAN]] {
        assert!(RayMetering { percentiles, ..p }.validate().is_err());
    }
    for v in [f32::NAN, f32::INFINITY, -1., 0.] {
        assert!(
            RayMetering {
                target_luminance: v,
                ..p
            }
            .validate()
            .is_err()
        );
        assert!(
            RayMetering {
                adaptation: Some(EyeAdaptation {
                    transition: v,
                    ..EyeAdaptation::default()
                }),
                ..p
            }
            .validate()
            .is_err()
        );
    }
}

#[test]
fn ray_meter_histogram_limits_highlights_and_adapts_by_time() -> Result<()> {
    let ctx = crate::scene3d::lifetime_tests::context()?;
    let device = SamplingDevice::new(&ctx);
    // Deliberately odd extent with an almost-empty edge tile.
    let size = [65, 33];
    let color = ctx.create_texture_format(size, 1, false, F::Rgba32Float)?;
    let fill = ShaderPipeline::new(
        vec![
            ShaderResource::External {
                index: 0,
                kind: R::Buffer,
            },
            ShaderResource::External {
                index: 1,
                kind: R::Texture(F::Rgba32Float),
            },
        ],
        vec![output::pass(
            r#"
cbuffer Fill:register(b0){float4 colors;}
#ifdef __spirv__
[[vk::image_format("rgba32f")]]
#endif
RWTexture2D<float4> hdr:register(u1);
[numthreads(8,8,1)]
void main(uint2 p:SV_DispatchThreadID) {
    if(p.x>=65 || p.y>=33)return;
    float value=p.x<colors.z ? colors.y : colors.x;
    if(colors.w>0 && abs(int(p.x)-32)<10)value=colors.w;
    hdr[p]=float4(value,value,value,1);
}
"#
            .into(),
            [8, 8, 1],
            [9, 5, 1],
            &[
                ("Fill", B::Uniform(16), 0),
                ("hdr", B::WriteTexture(F::Rgba32Float), 1),
            ],
        )?],
    )
    .map_err(|e| invalid(&e.to_string()))?;
    let histogram = Histogram::new(&ctx, size)?;
    let submit =
        |values: [f32; 4], profile: RayMetering, now: Option<Instant>, limits: [f32; 3]| {
            let mut b = NativeShaderBatch::new(&ctx);
            let params = b.buffer(bytemuck::bytes_of(&values).to_vec())?;
            let src = b.overwrite_texture(&color)?;
            b.record(&fill, &[params, src])?;
            histogram.record(&mut b, src, profile, limits, now)?;
            b.submit()?.wait()?;
            if let Some(t) = now {
                histogram.publish(t);
            }
            let i = histogram.latest.get().unwrap().0;
            Ok::<_, crate::NativeError>(device.read_f32(&histogram.state[i])?[0])
        };
    let default = RayMetering {
        center_weight: 0.,
        target_luminance: 0.125,
        ..RayMetering::default()
    };
    let full = RayMetering {
        percentiles: [0., 1.],
        adaptation: None,
        ..default
    };
    let lo = [0., -6., 6.];
    let start = Instant::now();
    let base = [0.125, 65504., 2., 0.];
    let trimmed = submit(base, default, Some(start), lo)?;
    assert!((trimmed[0] - 1.).abs() < 0.001, "{trimmed:?}");
    let all = submit(base, full, Some(start), lo)?;
    assert!(all[0] < 0.8, "{all:?}");
    let centre = [0.125, 0., 0., 1.];
    let flat = submit(centre, full, Some(start), lo)?;
    let spot = submit(
        centre,
        RayMetering {
            center_weight: 1.,
            ..full
        },
        Some(start),
        lo,
    )?;
    assert!(spot[3] > flat[3] + 0.5);
    let black = submit([0.; 4], full, Some(start), [0.5, -2., 1.])?;
    assert!(black.iter().all(|v| v.is_finite()));
    assert!((black[0] - 2f32.powf(1.5)).abs() < 0.001);
    let light = [2., 0., 0., 0.];
    let dark = [0.125, 0., 0., 0.];
    let at = |s| Some(start + Duration::from_secs_f64(s));
    let profile = RayMetering {
        adaptation: Some(EyeAdaptation {
            transition: 1.5,
            to_bright: 3.,
            to_dark: 1.,
            frame_interval: None,
        }),
        ..default
    };
    histogram.reset();
    submit(dark, profile, at(0.), lo)?;
    let mid = submit(light, profile, at(0.5), lo)?;
    assert!((mid[1] + 1.5).abs() < 0.001);
    // A diagnostic export cannot change the exposure.
    assert_eq!(submit(dark, profile, None, lo)?, mid);
    let reference = submit(light, profile, at(1.), lo)?;
    let expected = -4. + 1.5 * (-0.5f32 / 1.5).exp();
    assert!((reference[1] - expected).abs() < 0.001);
    for rate in [60, 120] {
        histogram.reset();
        submit(dark, profile, at(0.), lo)?;
        let mut last = 0.;
        for i in 1..=rate {
            let now = submit(light, profile, at(f64::from(i) / f64::from(rate)), lo)?;
            assert!(now[1] < last && now[1] >= -4.);
            last = now[1];
        }
        assert!((last - expected).abs() < 1e-4, "{rate}: {last}");
        eprintln!("Meter at {rate} fps: {last:.6} EV after 1 s");
    }
    histogram.reset();
    let first = submit(light, profile, at(0.), lo)?;
    let lighter = submit(dark, profile, at(1.), lo)?;
    assert!((first[1] + 4.).abs() < 1e-4 && (lighter[1] + 3.).abs() < 1e-4);
    Ok(())
}

//! Compare the actual Studio PBR path, without window compositing or readback
//! inside the GPU timing interval. Pass a model path to replace the built-in asset.

use serde_json::json;
use std::{env, error::Error};
use tileink::{NativeBackend, NativeContext, NativeContextOptions, NativeTexture};
use tileink_runtime::{
    asset::Model,
    studio::{Filter, Studio},
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const W: u32 = 640;
const H: u32 = 400;
const QUALITY: usize = 16;
const FRAMES: usize = 32;
const WARMUP: usize = 8;
type Frame = Vec<[f32; 4]>;

// A 4x4 box reference in the same premultiplied display space as Canvas.
// Keep fractional output so the oracle never introduces 8-bit rounding noise.
fn capture(image: &NativeTexture, scale: u32) -> Result<Frame> {
    let pixels = image.readback()?.readback()?.pixels;
    let mut samples = vec![[0.; 4]; (W * H) as usize];
    for (i, p) in pixels.into_iter().enumerate() {
        let i = i as u32;
        let dest = (i / (scale * W) / scale) * W + (i % (scale * W)) / scale;
        for (a, b) in samples[dest as usize].iter_mut().zip(p.to_le_bytes()) {
            *a += f32::from(b) / (scale * scale) as f32;
        }
    }
    Ok(samples)
}
fn pose(view: &mut Studio, i: usize) {
    // Move each root by 0.375 pixels per frame at the focal plane.
    let mut camera = view.camera;
    camera.pan(glam::Vec2::new(-0.375 * i as f32, 0.), H as f32);
    let offset = camera.center - view.camera.center;
    for i in 0..view.scene.len() {
        if view.scene.parent(i).is_none() {
            let mut pose = view.scene.pose(i);
            pose.translation = view.model.nodes[view.scene.object(i).source]
                .local
                .w_axis
                .truncate()
                + offset;
            view.scene.set_pose(i, pose);
        }
    }
}
fn render(
    view: &mut Studio,
    ctx: &NativeContext,
    scale: u32,
    i: usize,
) -> Result<(NativeTexture, Option<f64>, u64)> {
    pose(view, i);
    let image = view.render(ctx, [W * scale, H * scale])?;
    let (gpu_ms, bytes) = view.finish_frame()?;
    Ok((image, gpu_ms, bytes))
}

fn measure(
    view: &mut Studio,
    ctx: &NativeContext,
    mode: Filter,
    reference: &[Frame],
) -> Result<serde_json::Value> {
    view.settings.filter = mode;
    view.reset_history();
    for _ in 0..WARMUP {
        render(view, ctx, 1, 0)?;
    }
    let mut times = Vec::new();
    let mut bytes = 0;
    let mut memory = None;
    for i in 0..FRAMES {
        let (_, time, size) = render(view, ctx, 1, i)?;
        bytes = size;
        memory = memory.max(ctx.memory_usage().map(|m| m.used_bytes));
        if let Some(time) = time {
            times.push(time);
        }
    }
    times.sort_by(f64::total_cmp);
    // Warm up from rest again for the independent quality pass.
    view.reset_history();
    for _ in 1..WARMUP {
        render(view, ctx, 1, 0)?;
    }
    let mut static_error = 0.;
    let mut temporal_error = 0.;
    let mut previous = vec![[0.; 4]; (W * H) as usize];
    for (i, expected) in reference.iter().enumerate() {
        let actual = capture(&render(view, ctx, 1, i)?.0, 1)?;
        for ((a, b), last) in actual.iter().zip(expected).zip(&mut previous) {
            for k in 0..4 {
                let residual = a[k] - b[k];
                if i == 0 {
                    static_error += f64::from(residual).powi(2);
                } else {
                    temporal_error += f64::from(residual - last[k]).powi(2);
                }
                last[k] = residual;
            }
        }
    }
    let n = f64::from(W * H * 4);
    let percentile = |q: usize| {
        times
            .get((times.len() * q).div_ceil(100).saturating_sub(1))
            .copied()
    };
    Ok(
        json!({"mode":mode.label(),"attachment_bytes":bytes,"driver_used_bytes_max":memory,
        "gpu_ms_p50":percentile(50),"gpu_ms_p95":percentile(95),"timestamp_samples":times.len(),
        "static_rmse":(static_error/n).sqrt(),"temporal_residual_rmse":(temporal_error/(n*(QUALITY-1)as f64)).sqrt()}),
    )
}
fn main() -> Result<()> {
    let backend = if cfg!(feature = "dx12") {
        NativeBackend::Dx12
    } else if cfg!(feature = "vulkan") {
        NativeBackend::Vulkan
    } else {
        NativeBackend::Metal
    };
    let adapter = env::var("TILEINK_NATIVE_GPU").ok();
    let ctx = NativeContext::new(
        backend,
        &NativeContextOptions {
            physical_adapter: adapter.clone(),
            validation: false,
        },
    )?;
    let mut view = if let Some(file) = env::args_os().nth(1) {
        Studio::new(Model::load(file)?)
    } else {
        Studio::default()
    };
    view.settings.filter = Filter::Off;
    let mut reference = Vec::new();
    for i in 0..QUALITY {
        reference.push(capture(&render(&mut view, &ctx, 4, i)?.0, 4)?);
    }
    let mut results = vec![];
    for mode in Filter::ALL {
        if !ctx.supports_msaa(mode.coverage()) {
            results.push(json!({"mode":mode.label(),"supported":false}));
            continue;
        }
        eprintln!("measuring {}", mode.label());
        results.push(measure(&mut view, &ctx, mode, &reference)?);
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({"backend":format!("{backend:?}"),"adapter":adapter,
        "scene":view.model.name,"size":[W,H],"warmup":WARMUP,"frames":FRAMES,"quality_frames":QUALITY,
        "reference_samples":16,"results":results}))?
    );
    Ok(())
}
